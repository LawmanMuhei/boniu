use crate::{browser, config::Config, hotkey::{self, Hotkeys}, update::Updates};
use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};
use windows::{
    core::{w, Error, Result, HSTRING, PCWSTR},
    Win32::{
        Foundation::{E_FAIL, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::Gdi::{GetStockObject, InvalidateRect, ScreenToClient, BLACK_BRUSH, HBRUSH},
        System::LibraryLoader::GetModuleHandleW,
        UI::{HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::*, Shell::ShellExecuteW,
            WindowsAndMessaging::*},
    },
};

mod canvas;
mod geometry;
mod lifecycle;
mod recovery;
mod settings;
mod toolbar;
use recovery::Instance;
pub(crate) use toolbar::Action;
use geometry::{Mode, Side};
use recovery::Recovery;
use toolbar::{Toolbar, MOUSE_LEAVE};

const CLASS_NAME: windows::core::PCWSTR = w!("BoniuNative");
const APP_ICON: PCWSTR = PCWSTR(std::ptr::without_provenance(1));
const INACTIVE: u32 = WM_APP + 2;
const AUTOHIDE_TIMER: usize = 1;
const SAVE_TIMER: usize = 4;
const SUSPEND_TIMER: usize = 3;
const MEMORY_TIMER: usize = 8;
const MEMORY_IDLE_MS: u32 = 60000;
const GRACE_MS: u64 = 2200;
const SUSPEND_MS: u32 = 10000;
const OUTSIDE_MARGIN: i32 = 18;
const SNAP_DISTANCE: i32 = 16;
const REVEAL_BAND: i32 = 4;
const REVEAL_PADDING: i32 = 8;
const DOCK_LEAVE_MS: u64 = 300;

thread_local! {
    static APP: RefCell<Option<Rc<App>>> = const { RefCell::new(None) };
}

pub(crate) fn current() -> Option<Rc<App>> { APP.with_borrow(Clone::clone) }

pub struct App {
    pub hwnd: HWND,
    pub browser: browser::Session,
    pub config: RefCell<Config>,
    pub settings_open: Cell<bool>,
    pub visible: Cell<bool>,
    pub live: Cell<bool>,
    pub fallback_active: Cell<bool>,
    pub toolbar: Toolbar,
    pub hotkeys: Hotkeys,
    pub updates: Updates,
    pub(crate) recovery: Recovery,
    config_dir: PathBuf,
    can_save: bool,
    config_notice: Cell<&'static str>,
    settings: settings::Settings,
    mode: Cell<Mode>,
    dock_side: Cell<Option<Side>>,
    dock_anchor: Cell<Option<RECT>>,
    reveal_armed: Cell<bool>,
    reveal_since: Cell<Option<Instant>>,
    pointer_interval: Cell<u32>,
    applying_bounds: Cell<bool>,
    leave_since: Cell<Option<Instant>>,
    grace_until: Cell<Instant>,
    moving: Cell<bool>,
    dirty: Cell<bool>,
    clearing: Cell<bool>,
    error: RefCell<Option<Error>>,
    #[cfg(feature = "benchmark")]
    pub samples: Cell<u32>,
}

impl App {
    fn new(hwnd: HWND, icon: HICON, mut config: Config, config_dir: PathBuf,
        notice: &'static str, can_save: bool) -> Self {
        let hotkeys = Hotkeys::new(hwnd, benchmarking(), &config.shortcuts);
        config.chrome_hidden &= hotkeys.available(1);
        let updates = Updates::default();
        let recovery = Recovery::new(icon);
        let mode = Mode::for_page(&config, false);
        let app = Self {
            hwnd, browser: browser::Session::default(), config: RefCell::new(config),
            settings_open: Cell::new(false), visible: Cell::new(true), live: Cell::new(false),
            fallback_active: Cell::new(false), toolbar: Toolbar::new(), hotkeys, updates,
            recovery, config_dir, settings: settings::Settings::default(),
            can_save, config_notice: Cell::new(notice),
            mode: Cell::new(mode), dock_side: Cell::new(None), dock_anchor: Cell::new(None),
            reveal_armed: Cell::new(false), leave_since: Cell::new(None),
            reveal_since: Cell::new(None), pointer_interval: Cell::new(0), applying_bounds: Cell::new(false),
            grace_until: Cell::new(Instant::now() + Duration::from_millis(GRACE_MS)),
            moving: Cell::new(false), dirty: Cell::new(false), clearing: Cell::new(false), error: RefCell::default(),
            #[cfg(feature = "benchmark")]
            samples: Cell::new(0),
        };
        app.recovery.register_session(hwnd);
        app.update_tray();
        app.arm_pointer_timer();
        app
    }

    pub fn fail(&self, error: Error) {
        *self.error.borrow_mut() = Some(error);
        unsafe { let _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)); }
    }

    pub fn redraw(&self) {
        unsafe { let _ = InvalidateRect(Some(self.hwnd), None, false); }
    }

    pub fn page_visible(&self) -> bool { self.visible.get() && !self.settings_open.get() }

    pub fn clean_active(&self) -> bool {
        let settings = self.config.borrow();
        settings.immersive && !self.fallback_active.get()
    }

    pub fn browser_ready(&self) {
        if !benchmarking() && self.error.borrow().is_none() {
            crate::update::mark_healthy();
            self.updates.start(self.hwnd, false);
        }
    }

    pub fn browser_replacing(&self) {
        if self.clearing.get() { self.data_cleared(false); }
        self.fallback_active.set(false);
    }

    pub fn browser_status(&self, status: &'static str) {
        self.toolbar.status.set(status);
        self.redraw();
    }

    pub fn fallback(&self) {
        if self.fallback_active.replace(true) {
            return;
        }
        self.toolbar.status.set("已恢复标准布局");
        self.redraw();
    }

    pub fn live_changed(&self, live: bool) {
        if self.live.replace(live) == live { return; }
        if !self.moving.get() { self.resize_mode(); }
        self.redraw();
    }

    pub fn data_cleared(&self, success: bool) {
        let notice = if success { "登录数据已清除" } else { "清除数据失败" };
        self.clearing.set(false);
        self.settings.notice(notice);
        self.redraw();
    }

    pub fn sync_visibility(&self) {
        if let Some(browser) = self.browser.get() {
            if let Err(error) = browser.show(self) { self.browser.problem(self, error); }
        }
        self.browser.visibility_changed(self);
        self.arm_suspend_timer();
        unsafe {
            let _ = KillTimer(Some(self.hwnd), MEMORY_TIMER);
            if !self.page_visible() {
                SetTimer(Some(self.hwnd), MEMORY_TIMER, MEMORY_IDLE_MS, None);
            }
        }
    }

    pub fn retry_suspend(&self) { self.arm_suspend_timer(); }

    fn arm_suspend_timer(&self) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), SUSPEND_TIMER);
            if !self.page_visible() { SetTimer(Some(self.hwnd), SUSPEND_TIMER, SUSPEND_MS, None); }
        }
    }

    fn schedule_save(&self) {
        if !self.can_save || !persistence_enabled() { return; }
        self.dirty.set(true);
        unsafe { SetTimer(Some(self.hwnd), SAVE_TIMER, 350, None); }
    }

    fn save(&self) {
        unsafe { let _ = KillTimer(Some(self.hwnd), SAVE_TIMER); }
        if !self.dirty.get() { return; }
        if self.config.borrow().save(&self.config_dir).is_err() {
            self.toolbar.status.set("设置保存失败");
            self.settings.notice("设置保存失败，请检查本地数据目录");
            self.redraw();
        } else { self.dirty.set(false); }
    }

    fn toolbar_visible(&self) -> bool {
        self.settings_open.get() || !self.config.borrow().chrome_hidden
    }

    pub fn layout(&self) {
        let mut client = RECT::default();
        if unsafe { GetClientRect(self.hwnd, &mut client) }.is_err() { return; }
        let dpi = unsafe { GetDpiForWindow(self.hwnd) } as i32;
        self.toolbar.resize(client.right, dpi);
        if let Some(browser) = self.browser.get().filter(|_| self.page_visible()) {
            #[cfg(feature = "benchmark")]
            let fixture = crate::benchmark::fixture();
            #[cfg(not(feature = "benchmark"))]
            let fixture = false;
            let grip = if fixture { 1 } else { self.toolbar.grip() };
            let top = if self.toolbar_visible() { self.toolbar.height() + i32::from(fixture) } else { grip };
            let bounds = RECT { left: grip, top, right: client.right - grip, bottom: client.bottom - grip };
            if bounds.right > bounds.left && bounds.bottom > bounds.top {
                if let Err(error) = browser.resize(bounds, client.right) { self.browser.problem(self, error); }
            }
        }
        self.redraw();
    }

    fn set_settings(&self, open: bool) {
        if self.settings_open.replace(open) == open { return; }
        if open {
            let notice = self.config_notice.get();
            if !notice.is_empty() {
                self.settings.notice(notice);
                if self.can_save { self.config_notice.set(""); }
            }
            self.sync_visibility();
            unsafe { let _ = SetFocus(Some(self.hwnd)); }
            self.redraw();
        } else {
            self.settings.reset();
            self.grace();
            self.layout();
            self.sync_visibility();
        }
        self.arm_pointer_timer();
    }

    fn set_pinned(&self, pinned: bool) -> Result<()> {
        let after = if pinned { HWND_TOPMOST } else { HWND_NOTOPMOST };
        unsafe {
            SetWindowPos(self.hwnd, Some(after), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE)?;
        }
        self.config.borrow_mut().pinned = pinned;
        Ok(())
    }

    pub fn action(&self, action: Action) -> Result<()> {
        self.toolbar.hide_hint();
        match action {
            Action::Reload => {
                if self.settings_open.get() { self.set_settings(false); }
                self.browser.refresh(self);
            }
            Action::Back if self.settings_open.get() => self.set_settings(false),
            Action::Back => if let Some(browser) = self.browser.get() { browser.back()?; },
            Action::Pin => {
                let pinned = !self.config.borrow().pinned;
                self.set_pinned(pinned)?;
            }
            Action::Mute => {
                let muted = !self.config.borrow().muted;
                if let Some(browser) = self.browser.get() { browser.mute(muted || !self.page_visible())?; }
                self.config.borrow_mut().muted = muted;
            }
            Action::Clean => {
                let immersive = !self.config.borrow().immersive;
                self.config.borrow_mut().immersive = immersive;
                self.fallback_active.set(false);
                self.toolbar.status.set("");
                if let Some(browser) = self.browser.get().filter(|_| self.page_visible()) { browser.send_state(self)?; }
            }
            Action::Mini => {
                if self.dock_side.get().is_some() { self.restore(); }
                let mini = !self.config.borrow().mini;
                self.config.borrow_mut().mini = mini;
                self.resize_mode();
                self.set_settings(false);
                self.grace();
            }
            Action::Chrome => {
                let hidden = !self.config.borrow().chrome_hidden && self.hotkeys.available(1);
                self.config.borrow_mut().chrome_hidden = hidden;
                if hidden { self.set_settings(false); }
                self.layout();
            }
            Action::Settings => self.set_settings(!self.settings_open.get()),
            Action::Hide if !self.visible.get() => self.restore(),
            Action::Hide if self.can_restore() => self.hide(),
            Action::Hide => return Ok(()),
            Action::Close => unsafe { PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0))?; },
        }
        if matches!(action, Action::Pin | Action::Mute | Action::Clean | Action::Mini | Action::Chrome) { self.schedule_save(); }
        self.redraw();
        Ok(())
    }

    fn dispatch(&self, action: Action) {
        if let Err(error) = self.action(action) {
            if matches!(action, Action::Back | Action::Mute | Action::Clean) {
                self.browser.problem(self, error);
            } else { self.fail(error); }
        }
    }

    fn handle_settings(&self, command: settings::Command) {
        use settings::Command::*;
        match command {
            Back => self.set_settings(false),
            Clean => self.dispatch(Action::Clean),
            Mini => self.dispatch(Action::Mini),
            Reapply => {
                self.fallback_active.set(false);
                self.toolbar.status.set("");
                self.set_settings(false);
            }
            OpenFolder => {
                let folder = HSTRING::from(self.config_dir.as_os_str());
                if std::fs::create_dir_all(&self.config_dir).is_err() || unsafe {
                    ShellExecuteW(Some(self.hwnd), w!("open"), &folder, PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL).0 as usize <= 32
                } { self.settings.notice("打开本地数据目录失败"); }
            }
            Reset => self.reset_config(),
            ResetPosition => self.reset_position(),
            ClearData => {
                if !self.clearing.replace(true) {
                    self.settings.notice("正在清除登录和网页缓存…");
                    if !self.browser.get().is_some_and(|browser| browser.clear_data().is_ok()) { self.data_cleared(false); }
                }
            }
            Update => self.updates.start(self.hwnd, true),
            _ => {
                let mut config = self.config.borrow_mut();
                match command {
                    AutoHide => config.auto_hide = !config.auto_hide,
                    Delay(ms) => config.delay_ms = ms,
                    EdgeHide => config.edge_hide = !config.edge_hide,
                    HideInactive => config.hide_inactive = !config.hide_inactive,
                    Tray => config.tray = !config.tray,
                    AutoLandscape => config.auto_landscape = !config.auto_landscape,
                    HideLeftNav => config.hide_left_nav = !config.hide_left_nav,
                    HideTopBar => config.hide_top_bar = !config.hide_top_bar,
                    HideRightBar => config.hide_right_bar = !config.hide_right_bar,
                    _ => unreachable!(),
                }
                drop(config);
                if command == Tray { self.update_tray(); }
                if command == EdgeHide { self.undock(); }
                if command == AutoLandscape { self.resize_mode(); }
                self.schedule_save();
            }
        }
        self.redraw();
    }

    fn set_shortcut(&self, index: usize, key: Option<hotkey::Shortcut>) {
        let keys = self.config.borrow().shortcuts;
        match self.hotkeys.replace(index, key, &keys) {
            Ok(()) => {
                self.config.borrow_mut().shortcuts[index] = key;
                self.settings.capture.set(None);
                self.settings.notice("");
                self.update_tray();
                self.schedule_save();
            }
            Err(notice) => self.settings.notice(notice),
        }
        self.redraw();
    }

    fn reset_config(&self) {
        let config = Config::default();
        self.hotkeys.reset(&config.shortcuts);
        *self.config.borrow_mut() = config;
        self.mode.set(Mode::Normal);
        self.undock();
        self.fallback_active.set(false);
        self.toolbar.status.set("");
        self.fit_window();
        if let Err(error) = self.set_pinned(true) { self.fail(error); }
        self.update_tray();
        self.settings.reset();
        self.settings.notice("已恢复默认设置");
        self.schedule_save();
    }

    fn register_capture(&self, virtual_key: u16) {
        let Some(index) = self.settings.capture.get() else { return; };
        if virtual_key == VK_ESCAPE.0 {
            self.settings.capture.set(None);
            self.settings.notice("");
        } else if let Some(result) = hotkey::Shortcut::capture(virtual_key) {
            match result {
                Ok(key) => self.set_shortcut(index, key),
                Err(error) => self.settings.notice(error),
            }
        }
        self.redraw();
    }

    fn hit_test(&self, x: i32, y: i32) -> u32 {
        let mut rect = RECT::default();
        if unsafe { GetClientRect(self.hwnd, &mut rect) }.is_err() { return HTCLIENT; }
        let grip = self.toolbar.grip();
        match (x < grip, x >= rect.right - grip, y < grip, y >= rect.bottom - grip) {
            (true, _, true, _) => HTTOPLEFT, (_, true, true, _) => HTTOPRIGHT,
            (true, _, _, true) => HTBOTTOMLEFT, (_, true, _, true) => HTBOTTOMRIGHT,
            (true, ..) => HTLEFT, (_, true, ..) => HTRIGHT, (_, _, true, _) => HTTOP,
            (_, _, _, true) => HTBOTTOM,
            _ if self.toolbar_visible() && y < self.toolbar.height() && self.toolbar.button(x, y).is_none() => HTCAPTION,
            _ => HTCLIENT,
        }
    }
}

pub(crate) fn benchmarking() -> bool {
    #[cfg(feature = "benchmark")]
    { crate::benchmark::enabled() }
    #[cfg(not(feature = "benchmark"))]
    { false }
}

fn persistence_enabled() -> bool {
    #[cfg(feature = "benchmark")]
    { !benchmarking() || crate::benchmark::window_smoke() }
    #[cfg(not(feature = "benchmark"))]
    { true }
}

fn point(value: LPARAM) -> POINT {
    POINT { x: value.0 as i16 as i32, y: (value.0 >> 16) as i16 as i32 }
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_NCCALCSIZE { return LRESULT(0); }
    let Some(app) = current() else { return DefWindowProcW(hwnd, msg, wp, lp); };
    match msg {
        WM_GETMINMAXINFO => {
            let info = &mut *(lp.0 as *mut MINMAXINFO);
            info.ptMinTrackSize = app.mode.get().minimum();
        }
        WM_NCHITTEST => {
            let mut pos = point(lp);
            let _ = ScreenToClient(hwnd, &mut pos);
            return LRESULT(app.hit_test(pos.x, pos.y) as isize);
        }
        WM_SIZE | WM_MOVE => {
            if msg == WM_SIZE { app.layout(); }
            else if let Some(browser) = app.browser.get() { browser.moved(); }
            if !app.moving.get() && !app.applying_bounds.get() { app.remember(); }
        }
        WM_DPICHANGED if lp.0 != 0 => {
            if !app.applying_bounds.get() { app.dpi_changed(*(lp.0 as *const RECT)); }
            app.layout();
        }
        WM_DISPLAYCHANGE => app.display_changed(),
        WM_SETTINGCHANGE if wp.0 == SPI_SETWORKAREA.0 as usize => app.display_changed(),
        WM_ACTIVATEAPP if wp.0 == 0 => {
            // Defer the transition until Win32 has finished changing focus.
            let _ = PostMessageW(Some(hwnd), INACTIVE, WPARAM(0), LPARAM(0));
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        INACTIVE if GetForegroundWindow() != hwnd => app.deactivate(),
        WM_ENTERSIZEMOVE => {
            app.toolbar.hide_hint();
            app.moving.set(true);
            app.arm_pointer_timer();
        }
        WM_MOVING if lp.0 != 0 => {
            let rect = &mut *(lp.0 as *mut RECT);
            let current = app.current_bounds().unwrap_or(*rect);
            let area = geometry::work_area(*rect);
            if !Side::crossing(*rect, area) {
                Side::snap(rect, current, area, app.toolbar.scale(SNAP_DISTANCE));
            }
            return LRESULT(1);
        }
        WM_EXITSIZEMOVE => app.dock_end(),
        WM_HOTKEY => {
            if let Some(index) = app.hotkeys.index(wp.0) {
                if let Some(target) = app.settings.capture.get() {
                    let key = app.config.borrow().shortcuts[index];
                    app.set_shortcut(target, key);
                } else {
                    app.dispatch([Action::Hide, Action::Chrome, Action::Mute, Action::Clean, Action::Mini][index]);
                }
            }
        }
        WM_KEYDOWN | WM_SYSKEYDOWN if app.settings.capture.get().is_some() => {
            if lp.0 & (1 << 30) == 0 { app.register_capture(wp.0 as u16); }
        }
        WM_KEYDOWN if app.settings_open.get() => {
            let key = wp.0 as u16;
            if lp.0 & (1 << 30) == 0 || !matches!(VIRTUAL_KEY(key), VK_RETURN | VK_SPACE) {
                if let Some(command) = app.settings.key(&app, key) { app.handle_settings(command); }
            }
        }
        WM_MOUSEWHEEL if app.settings_open.get() => app.settings.wheel(&app, (wp.0 >> 16) as i16),
        WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_CAPTURECHANGED | MOUSE_LEAVE | toolbar::MOUSE_HOVER => {
            let pos = point(lp);
            if app.settings_open.get() {
                if let Some(command) = app.settings.mouse(&app, msg, pos) { app.handle_settings(command); }
            }
            if app.toolbar_visible() {
                if let Some(action) = app.toolbar.mouse(&app, msg, pos) { app.dispatch(action); }
            }
        }
        WM_PAINT => app.toolbar.paint(&app),
        WM_ERASEBKGND => return LRESULT(1),
        WM_TIMER if wp.0 == AUTOHIDE_TIMER => app.pointer_tick(),
        WM_TIMER if wp.0 == SAVE_TIMER => app.save(),
        WM_TIMER if wp.0 == SUSPEND_TIMER => {
            let _ = KillTimer(Some(hwnd), SUSPEND_TIMER);
            if let Some(browser) = app.browser.get() { browser.suspend(&app); }
        }
        WM_TIMER if wp.0 == MEMORY_TIMER => {
            let _ = KillTimer(Some(hwnd), MEMORY_TIMER);
            if let Some(browser) = app.browser.get().filter(|_| !app.page_visible()) { browser.low_memory(true); }
        }
        WM_TIMER if wp.0 == browser::RETRY_PAGE => app.browser.retry(&app),
        browser::NETWORK_CHANGED => app.browser.network_changed(&app),
        WM_TIMER if wp.0 == recovery::RETRY_SESSION => app.recovery.register_session(hwnd),
        WM_TIMER if wp.0 == recovery::RETRY_TRAY => app.update_tray(),
        #[cfg(feature = "benchmark")]
        WM_TIMER if wp.0 == crate::benchmark::PAGE_SAMPLE && crate::benchmark::douyin_smoke() => {
            if let Err(error) = crate::benchmark::sample(&app) { app.fail(error); }
        }
        WM_WTSSESSION_CHANGE if matches!(wp.0 as u32, WTS_SESSION_LOCK | WTS_CONSOLE_DISCONNECT | WTS_REMOTE_DISCONNECT) => app.hide(),
        WM_QUERYENDSESSION => { app.save(); return LRESULT(1); }
        WM_CLOSE => {
            app.toolbar.hide_hint();
            app.save();
            app.browser.close(&app);
            app.hotkeys.unregister_all();
            app.recovery.dispose(hwnd);
            let _ = DestroyWindow(hwnd);
        }
        WM_DESTROY => PostQuitMessage(0),
        crate::update::FINISHED => {
            if app.updates.finish() { app.dispatch(Action::Close); }
            else { app.settings.update_changed(&app); }
        }
        recovery::TRAY => app.tray_event(lp.0 as u32),
        _ if msg != 0 && msg == app.recovery.taskbar_created => { app.recovery.installed.set(false); app.update_tray(); }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    LRESULT(0)
}

pub fn run() -> Result<()> {
    let Some(singleton) = Instance::enter()? else { return Ok(()) };
    let dir = Config::directory().ok_or_else(|| Error::new(E_FAIL, "无法定位本地应用数据目录"))?;
    let (mut config, notice, can_save) = Config::load_with_recovery(&dir);
    if benchmarking() {
        config.auto_hide = false;
        #[cfg(feature = "benchmark")]
        if crate::benchmark::window_smoke() && !dir.join("settings.json").exists() { config.auto_landscape = true; }
    }
    unsafe {
        let instance = HINSTANCE(GetModuleHandleW(None)?.0);
        let class = WNDCLASSW {
            hInstance: instance,
            lpszClassName: CLASS_NAME,
            lpfnWndProc: Some(wnd_proc),
            hIcon: LoadIconW(Some(instance), APP_ICON)?,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 { return Err(Error::from_thread()); }
        let initial = Mode::for_page(&config, false).target(&config, RECT::default());
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | if config.pinned { WS_EX_TOPMOST } else { WINDOW_EX_STYLE(0) },
            class.lpszClassName, w!("波妞摸鱼"),
            WS_POPUP | WS_CLIPCHILDREN | WS_THICKFRAME,
            initial.left, initial.top, initial.right - initial.left, initial.bottom - initial.top,
            None, None, Some(instance), None,
        )?;
        let app = Rc::new(App::new(hwnd, class.hIcon, config, dir, notice, can_save));
        APP.with_borrow_mut(|slot| *slot = Some(app.clone()));
        #[cfg(feature = "benchmark")]
        if crate::benchmark::douyin_smoke() {
            let area = geometry::work_area(initial);
            let center = (area.left + area.right - (initial.right - initial.left)) / 2;
            if let Err(error) = crate::benchmark::start_smoke(&app, center, area.top + 24) { app.fail(error); }
        }
        let _ = ShowWindow(hwnd, if benchmarking() { SW_SHOWNOACTIVATE } else { SW_SHOW });
        if !IsWindowVisible(hwnd).as_bool() { let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE); }
        app.layout();
        #[cfg(feature = "benchmark")]
        crate::benchmark::record(&format!("window:{}", hwnd.0 as usize));
        app.browser.start(&app);
        let pump = singleton.pump(&app);
        APP.with_borrow_mut(Option::take);
        pump?;
        app.error.take().map_or(Ok(()), Err)
    }
}

pub fn show_error(message: &str) {
    #[cfg(feature = "benchmark")]
    if crate::benchmark::enabled() {
        crate::benchmark::record(&format!("error:{message}"));
        return;
    }
    let text = HSTRING::from(format!("启动失败，请检查 WebView2 运行时和本地数据目录。\r\n{message}"));
    unsafe { MessageBoxW(None, &text, w!("波妞摸鱼"), MB_ICONERROR | MB_OK); }
}
