use super::{canvas::Canvas, App, MOUSE_LEAVE};
use crate::config::{DELAY_STEP_MS, MAX_DELAY_MS, MIN_DELAY_MS};
use std::cell::{Cell, RefCell};
use windows::Win32::{
    Foundation::{POINT, RECT},
    Graphics::{
        Direct2D::Common::D2D_RECT_F,
        DirectWrite::IDWriteTextFormat,
        Gdi::{
            InvalidateRect, PtInRect, DRAW_TEXT_FORMAT, DT_CENTER, DT_LEFT, DT_RIGHT, DT_WORDBREAK,
        },
    },
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Back,
    AutoHide,
    Delay(u32),
    EdgeHide,
    HideInactive,
    Tray,
    AutoLandscape,
    HideLeftNav,
    HideTopBar,
    HideRightBar,
    Clean,
    Mini,
    ResetPosition,
    Reapply,
    OpenFolder,
    Reset,
    ClearData,
    Update,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    Tab(usize),
    Shortcut(usize),
    DelayDown,
    DelayUp,
    Action(Command),
    Confirm,
    Cancel,
}

const TABS: [&str; 4] = ["窗口", "快捷键", "页面", "数据"];
const HEADER: i32 = 90;
const SHORTCUT_OFFSET: i32 = 32;
const SHORTCUT_STRIDE: i32 = 57;
const SHORTCUT_HEIGHT: i32 = 51;
const PAGE: u32 = 0x191616;
const CARD: u32 = 0x252222;
const HOVER: u32 = 0x373333;
const ACTIVE: u32 = 0x383f27;
const TEXT: u32 = 0xf6f5f5;
const MUTED: u32 = 0xb3acab;
const ACCENT: u32 = 0xc3e974;
const DANGER: u32 = 0x8c8bff;
const DISABLED: u32 = 0x837e7e;
const ROW: i32 = 55;
const WINDOW_OPTIONS: i32 = 140;
const RESET_POSITION: i32 = WINDOW_OPTIONS + 5 * ROW + 4;
const UPDATE_BUTTON: i32 = 80;

fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
    RECT {
        left,
        top,
        right,
        bottom,
    }
}

#[derive(Default)]
pub struct Settings {
    tab: Cell<usize>,
    scroll: Cell<i32>,
    hover: Cell<Option<Target>>,
    pressed: Cell<Option<Target>>,
    focus: Cell<Option<Target>>,
    confirm: Cell<Option<Command>>,
    pub capture: Cell<Option<usize>>,
    notice: RefCell<String>,
    // Use the same logical rectangles for painting, pointer input and keyboard navigation.
    controls: RefCell<Vec<(Target, RECT)>>,
}

struct View {
    top: i32,
    dpi: i32,
    width: i32,
    height: i32,
    bottom: i32,
    max_scroll: i32,
}

impl View {
    fn invalidate(&self, app: &App, bounds: RECT) {
        let px = |value: i32| (value * self.dpi + 48) / 96;
        let dirty = rect(
            px(bounds.left - 2),
            self.top + px(bounds.top - 2),
            px(bounds.right + 2),
            self.top + px(bounds.bottom + 2),
        );
        unsafe {
            let _ = InvalidateRect(Some(app.hwnd), Some(&dirty), false);
        }
    }
}

impl Settings {
    pub fn reset(&self) {
        self.tab.set(0);
        self.scroll.set(0);
        self.hover.set(None);
        if self.pressed.take().is_some() {
            unsafe {
                let _ = ReleaseCapture();
            }
        }
        self.focus.set(None);
        self.confirm.set(None);
        self.capture.set(None);
        self.notice("");
        self.controls.borrow_mut().clear();
    }

    pub fn notice(&self, text: &str) {
        text.clone_into(&mut self.notice.borrow_mut());
    }

    fn view(&self, app: &App) -> Option<View> {
        let mut client = RECT::default();
        unsafe {
            GetClientRect(app.hwnd, &mut client).ok()?;
        }
        let top = app.toolbar.height();
        let height = client.bottom - top;
        if client.right <= 0 || height <= 0 {
            return None;
        }
        let dpi = app.toolbar.layout_dpi().min(height * 96 / 200).max(1);
        let width = client.right * 96 / dpi;
        let height = height * 96 / dpi;
        let bottom = height
            - if self.notice.borrow().is_empty() {
                6
            } else {
                46
            };
        let content_height = [RESET_POSITION + 50, 324, 276, 322][self.tab.get()];
        let max_scroll = (HEADER + content_height - bottom).max(0);
        Some(View {
            top,
            dpi,
            width,
            height,
            bottom,
            max_scroll,
        })
    }

    fn hit(&self, app: &App, pos: POINT) -> Option<Target> {
        let view = self.view(app)?;
        if pos.y < view.top {
            return None;
        }
        let point = POINT {
            x: pos.x * 96 / view.dpi,
            y: (pos.y - view.top) * 96 / view.dpi,
        };
        self.controls.borrow().iter().find_map(|&(target, bounds)| {
            let fixed = matches!(target, Target::Tab(_) | Target::Action(Command::Back));
            let body = (HEADER..view.bottom).contains(&point.y);
            if self.confirm.get().is_none() && !fixed && !body {
                return None;
            }
            unsafe { PtInRect(&bounds, point).as_bool().then_some(target) }
        })
    }

    fn invalidate_control(&self, app: &App, target: Option<Target>) {
        let Some(target) = target else { return };
        let Some(view) = self.view(app) else { return };
        let controls = self.controls.borrow();
        let Some((_, bounds)) = controls.iter().find(|(item, _)| *item == target) else {
            return;
        };
        view.invalidate(app, *bounds);
    }

    pub fn update_changed(&self, app: &App) {
        if !app.settings_open.get() || self.tab.get() != 3 || self.confirm.get().is_some() {
            return;
        }
        let Some(view) = self.view(app) else { return };
        let y = HEADER + 2 - self.scroll.get();
        let top = (y + 25).max(HEADER);
        let bottom = (y + UPDATE_BUTTON + 42).min(view.bottom);
        if top < bottom {
            view.invalidate(app, rect(12, top, view.width - 12, bottom));
        }
    }

    fn activate(&self, app: &App, target: Target) -> Option<Command> {
        let capture = self.capture.take();
        self.notice("");
        let mut command = None;
        match target {
            Target::Tab(index) => {
                self.tab.set(index);
                self.scroll.set(0);
                self.hover.set(None);
                self.controls.borrow_mut().clear();
            }
            Target::Shortcut(index) => {
                if capture != Some(index) {
                    self.capture.set(Some(index));
                }
            }
            Target::DelayDown | Target::DelayUp => {
                let config = app.config.borrow();
                if !config.auto_hide || config.edge_hide || !app.hotkeys.available(0) {
                    return None;
                }
                let delay = config.delay_ms;
                let next = if target == Target::DelayDown {
                    delay.saturating_sub(DELAY_STEP_MS).max(MIN_DELAY_MS)
                } else {
                    (delay + DELAY_STEP_MS).min(MAX_DELAY_MS)
                };
                if self.focus.get() == Some(target) {
                    if next == MIN_DELAY_MS {
                        self.focus.set(Some(Target::DelayUp));
                    } else if next == MAX_DELAY_MS {
                        self.focus.set(Some(Target::DelayDown));
                    }
                }
                command = Some(Command::Delay(next));
            }
            Target::Action(action @ (Command::Reset | Command::ClearData)) => {
                self.confirm.set(Some(action));
                self.focus.set(Some(Target::Cancel));
                self.controls.borrow_mut().clear();
            }
            Target::Action(action) => command = Some(action),
            Target::Confirm | Target::Cancel => {
                let pending = self.confirm.take();
                self.focus.set(pending.map(Target::Action));
                self.controls.borrow_mut().clear();
                if target == Target::Confirm {
                    command = pending;
                }
            }
        }
        app.redraw();
        command
    }

    pub fn mouse(&self, app: &App, msg: u32, pos: POINT) -> Option<Command> {
        match msg {
            WM_MOUSEMOVE => {
                let hit = self.hit(app, pos);
                let previous = self.hover.replace(hit);
                if previous == hit {
                    return None;
                }
                if hit.is_some() {
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: app.hwnd,
                        ..Default::default()
                    };
                    unsafe {
                        let _ = TrackMouseEvent(&mut track);
                    }
                }
                self.invalidate_control(app, previous);
                self.invalidate_control(app, hit);
                return None;
            }
            WM_LBUTTONDOWN => {
                let hit = self.hit(app, pos)?;
                self.focus.set(None);
                self.pressed.set(Some(hit));
                unsafe {
                    SetCapture(app.hwnd);
                }
            }
            WM_LBUTTONUP => {
                let pressed = self.pressed.take()?;
                unsafe {
                    let _ = ReleaseCapture();
                }
                if self.hit(app, pos) == Some(pressed) {
                    return self.activate(app, pressed);
                }
            }
            WM_CAPTURECHANGED => {
                self.pressed.take()?;
            }
            MOUSE_LEAVE => {
                self.invalidate_control(app, self.hover.take());
                return None;
            }
            _ => return None,
        }
        app.redraw();
        None
    }

    fn scroll_to(&self, app: &App, view: &View, target: i32) {
        let next = target.clamp(0, view.max_scroll);
        let previous = self.scroll.replace(next);
        if previous != next {
            self.hover.set(None);
            // Win32 coalesces repaints. Keep hit testing current between wheel/key events.
            for (target, bounds) in self.controls.borrow_mut().iter_mut() {
                if !matches!(target, Target::Tab(_) | Target::Action(Command::Back)) {
                    bounds.top += previous - next;
                    bounds.bottom += previous - next;
                }
            }
            app.redraw();
        }
    }

    pub fn wheel(&self, app: &App, delta: i16) {
        if self.confirm.get().is_some() {
            return;
        }
        if let Some(view) = self.view(app) {
            self.scroll_to(app, &view, self.scroll.get() - i32::from(delta) * 3 / 4);
        }
    }

    pub fn key(&self, app: &App, vk: u16) -> Option<Command> {
        let key = VIRTUAL_KEY(vk);
        if key == VK_ESCAPE {
            if self.confirm.get().is_some() {
                return self.activate(app, Target::Cancel);
            }
            return Some(Command::Back);
        }
        if matches!(key, VK_RETURN | VK_SPACE) {
            let target = self.focus.get()?;
            if self
                .controls
                .borrow()
                .iter()
                .any(|&(item, _)| item == target)
            {
                return self.activate(app, target);
            }
            return None;
        }
        if matches!(self.focus.get(), Some(Target::DelayDown | Target::DelayUp))
            && matches!(key, VK_LEFT | VK_RIGHT)
        {
            let target = if key == VK_LEFT {
                Target::DelayDown
            } else {
                Target::DelayUp
            };
            self.focus.set(Some(target));
            return self.activate(app, target);
        }
        let view = self.view(app)?;
        if matches!(key, VK_PRIOR | VK_NEXT | VK_HOME | VK_END) {
            if self.confirm.get().is_none() {
                let page = (view.bottom - HEADER - 24).max(36);
                let next = match key {
                    VK_PRIOR => self.scroll.get() - page,
                    VK_NEXT => self.scroll.get() + page,
                    VK_END => view.max_scroll,
                    _ => 0,
                };
                self.focus.set(None);
                self.scroll_to(app, &view, next);
            }
            return None;
        }
        let backward = match key {
            VK_LEFT | VK_UP => true,
            VK_RIGHT | VK_DOWN => false,
            VK_TAB => unsafe { GetKeyState(VK_SHIFT.0 as i32) < 0 },
            _ => return None,
        };
        let (target, bounds) = {
            let controls = self.controls.borrow();
            let count = controls.len();
            if count == 0 {
                return None;
            }
            let current = controls
                .iter()
                .position(|&(target, _)| Some(target) == self.focus.get());
            let index = if backward {
                (current.unwrap_or(0) + count - 1) % count
            } else {
                (current.unwrap_or(count - 1) + 1) % count
            };
            controls[index]
        };
        self.focus.set(Some(target));
        if self.confirm.get().is_none()
            && !matches!(target, Target::Tab(_) | Target::Action(Command::Back))
        {
            let adjustment = (bounds.top - HEADER).min(0) + (bounds.bottom - view.bottom).max(0);
            self.scroll_to(app, &view, self.scroll.get() + adjustment);
        }
        app.redraw();
        None
    }
}

struct Panel<'a> {
    settings: &'a Settings,
    canvas: &'a Canvas,
    dirty: RECT,
    width: i32,
    scale: f32,
    top: f32,
}

impl Settings {
    pub fn paint(&self, app: &App, canvas: &Canvas, dirty: RECT) {
        let Some(view) = self.view(app) else { return };
        canvas.scale(view.dpi);
        let panel = Panel {
            settings: self,
            canvas,
            dirty,
            width: view.width,
            scale: view.dpi as f32 / 96.0,
            top: view.top as f32,
        };
        self.controls.borrow_mut().clear();
        panel.fill(rect(0, 0, view.width + 2, view.height + 2), PAGE, 0);
        if let Some(command) = self.confirm.get() {
            panel.confirmation(command, view.height);
        } else {
            panel.draw(app, &view);
        }
    }
}

impl Panel<'_> {
    // Keep straight edges on physical pixel boundaries, including at fractional DPI.
    fn bounds(&self, r: RECT) -> D2D_RECT_F {
        let pixels = |value: i32| (value as f32 * self.scale).round();
        D2D_RECT_F {
            left: pixels(r.left) / self.scale,
            top: (self.top + pixels(r.top)) / self.scale,
            right: pixels(r.right) / self.scale,
            bottom: (self.top + pixels(r.bottom)) / self.scale,
        }
    }

    fn fill(&self, bounds: RECT, color: u32, radius: i32) {
        self.canvas.fill(self.bounds(bounds), color, radius as f32);
    }

    fn text(
        &self,
        bounds: RECT,
        text: &str,
        font: &IDWriteTextFormat,
        color: u32,
        align: DRAW_TEXT_FORMAT,
    ) {
        let bounds = self.bounds(bounds);
        if text.is_empty()
            || bounds.bottom * self.scale <= self.dirty.top as f32
            || bounds.top * self.scale >= self.dirty.bottom as f32
            || bounds.right * self.scale <= self.dirty.left as f32
            || bounds.left * self.scale >= self.dirty.right as f32
        {
            return;
        }
        self.canvas.text(
            bounds,
            &text.encode_utf16().collect::<Vec<_>>(),
            font,
            color,
            align,
        );
    }

    fn button(&self, bounds: RECT, target: Target, enabled: bool, face: u32) {
        if enabled {
            self.settings.controls.borrow_mut().push((target, bounds));
        }
        let radius = if bounds.bottom - bounds.top <= 34 {
            7
        } else {
            10
        };
        if enabled && self.settings.focus.get() == Some(target) {
            self.fill(
                rect(
                    bounds.left - 1,
                    bounds.top - 1,
                    bounds.right + 1,
                    bounds.bottom + 1,
                ),
                ACCENT,
                radius + 1,
            );
        }
        let color = if enabled && self.settings.pressed.get() == Some(target) {
            0x424b32
        } else if enabled && self.settings.hover.get() == Some(target) {
            if face == ACTIVE {
                0x454f30
            } else {
                HOVER
            }
        } else {
            face
        };
        self.fill(bounds, color, radius);
    }

    fn toggle(&self, y: i32, command: Command, title: &str, hint: &str, on: bool, enabled: bool) {
        self.button(
            rect(12, y, self.width - 12, y + 49),
            Target::Action(command),
            enabled,
            CARD,
        );
        let right = self.width - 24;
        let title_height = if hint.is_empty() { 49 } else { 29 };
        self.text(
            rect(24, y, right - 48, y + title_height),
            title,
            &self.canvas.body,
            if enabled { TEXT } else { DISABLED },
            DT_LEFT,
        );
        self.text(
            rect(24, y + 24, right - 44, y + 44),
            hint,
            &self.canvas.caption,
            MUTED,
            DT_LEFT,
        );
        let color = if !enabled {
            HOVER
        } else if on {
            ACCENT
        } else {
            0x585354
        };
        // Use one snapped track height for both end caps and the concentric thumb.
        let mut track = self.bounds(rect(right - 36, y + 14, right, y + 35));
        let height = (21.0 * self.scale).round() / self.scale;
        track.bottom = track.top + height;
        let radius = height * 0.5;
        self.canvas.fill(track, color, radius);
        let center = if on {
            track.right - radius
        } else {
            track.left + radius
        };
        let thumb = if !enabled {
            MUTED
        } else if on {
            PAGE
        } else {
            TEXT
        };
        self.canvas.circle(center, track.top + radius, radius - 3.0, thumb);
    }

    fn action(&self, y: i32, command: Command, title: &str, color: u32, enabled: bool) {
        let r = rect(12, y, self.width - 12, y + 42);
        self.button(r, Target::Action(command), enabled, CARD);
        self.text(
            r,
            title,
            &self.canvas.body,
            if enabled { color } else { MUTED },
            DT_CENTER,
        );
    }

    fn draw(&self, app: &App, view: &View) {
        let width = self.width;
        let tab = self.settings.tab.get();
        self.text(
            rect(16, 4, width - 86, 48),
            "设置",
            &self.canvas.title,
            TEXT,
            DT_LEFT,
        );
        let back = rect(width - 76, 11, width - 12, 42);
        self.button(back, Target::Action(Command::Back), true, CARD);
        self.text(back, "返回", &self.canvas.body, ACCENT, DT_CENTER);
        for (i, title) in TABS.iter().enumerate() {
            let x = |index: usize| 12 + (width - 20) * index as i32 / TABS.len() as i32;
            let bounds = rect(x(i), 49, x(i + 1) - 4, 81);
            self.button(
                bounds,
                Target::Tab(i),
                true,
                if tab == i { ACTIVE } else { PAGE },
            );
            self.text(
                bounds,
                title,
                &self.canvas.body,
                if tab == i { ACCENT } else { MUTED },
                DT_CENTER,
            );
        }
        let mut scroll = self.settings.scroll.get().min(view.max_scroll);
        if let Some(index) = self.settings.capture.get() {
            // Keep the edited row visible when an error banner reduces the viewport.
            let row = SHORTCUT_OFFSET + index as i32 * SHORTCUT_STRIDE + 2;
            let minimum = HEADER + row + SHORTCUT_HEIGHT - view.bottom;
            scroll = scroll.clamp(minimum, row);
        }
        self.settings.scroll.set(scroll);
        let body = self.bounds(rect(0, HEADER, width, view.bottom));
        let y = HEADER + 2 - scroll;
        self.canvas.clip(body, || match tab {
            0 => self.window(app, y),
            1 => self.shortcuts(app, y),
            2 => self.page(app, y),
            _ => self.data(app, y),
        });
        if view.max_scroll > 0 {
            let visible = view.bottom - HEADER;
            let thumb = (visible * visible / (visible + view.max_scroll)).max(16);
            let y = HEADER + (visible - thumb) * scroll / view.max_scroll;
            self.fill(rect(width - 8, y, width - 5, y + thumb), MUTED, 2);
        }
        let message = self.settings.notice.borrow();
        if !message.is_empty() {
            let banner = rect(12, view.bottom + 4, width - 12, view.height - 6);
            self.fill(banner, HOVER, 7);
            self.text(
                banner,
                &message,
                &self.canvas.caption,
                TEXT,
                DT_CENTER | DT_WORDBREAK,
            );
        }
    }

    fn window(&self, app: &App, y: i32) {
        let config = app.config.borrow();
        let available = app.hotkeys.available(0);
        let enabled = available && !config.edge_hide;
        let hint = if config.edge_hide {
            "贴边模式已接管"
        } else if !available {
            "请先设置可用的显示快捷键"
        } else {
            ""
        };
        self.toggle(
            y,
            Command::AutoHide,
            "鼠标移出自动隐藏",
            hint,
            config.auto_hide && enabled,
            enabled,
        );
        self.delay(y + ROW, config.delay_ms, enabled && config.auto_hide);
        let options = y + WINDOW_OPTIONS;
        self.toggle(
            options,
            Command::EdgeHide,
            "贴边自动隐藏",
            "拖到左右边缘，停留唤回",
            config.edge_hide,
            true,
        );
        self.toggle(
            options + ROW,
            Command::HideInactive,
            "失去焦点时隐藏",
            "",
            config.hide_inactive,
            true,
        );
        self.toggle(
            options + 2 * ROW,
            Command::Tray,
            "托盘恢复入口",
            if available {
                "双击托盘图标恢复窗口"
            } else {
                "显示键不可用，自动启用托盘"
            },
            config.tray || !available,
            available,
        );
        self.toggle(
            options + 3 * ROW,
            Command::Mini,
            "迷你小窗",
            "再次切换可恢复原窗口",
            config.mini,
            true,
        );
        self.toggle(
            options + 4 * ROW,
            Command::AutoLandscape,
            "直播自动横屏",
            if app.live.get() {
                "正在直播间"
            } else {
                "适用于直播间和直播弹层"
            },
            config.auto_landscape,
            true,
        );
        self.action(
            y + RESET_POSITION,
            Command::ResetPosition,
            "恢复窗口位置",
            ACCENT,
            true,
        );
    }

    fn delay(&self, y: i32, delay_ms: u32, enabled: bool) {
        let right = self.width - 20;
        self.fill(rect(12, y, self.width - 12, y + 79), CARD, 10);
        self.text(
            rect(24, y + 4, right - 136, y + 36),
            "隐藏延迟",
            &self.canvas.body,
            if enabled { TEXT } else { DISABLED },
            DT_LEFT,
        );
        self.text(
            rect(right - 100, y + 4, right - 32, y + 36),
            &format!("{delay_ms} 毫秒"),
            &self.canvas.caption,
            if enabled { ACCENT } else { MUTED },
            DT_CENTER,
        );
        for (target, x, symbol, allowed) in [
            (Target::DelayDown, right - 132, "−", delay_ms > MIN_DELAY_MS),
            (Target::DelayUp, right - 32, "+", delay_ms < MAX_DELAY_MS),
        ] {
            let bounds = rect(x, y + 5, x + 32, y + 35);
            let active = enabled && allowed;
            self.button(bounds, target, active, PAGE);
            self.text(
                bounds,
                symbol,
                &self.canvas.body,
                if active { TEXT } else { DISABLED },
                DT_CENTER,
            );
        }
        for (index, ms) in [100, 300, 500].into_iter().enumerate() {
            let x = |i: usize| 20 + (self.width - 34) * i as i32 / 3;
            let bounds = rect(x(index), y + 41, x(index + 1) - 6, y + 71);
            let selected = delay_ms == ms && enabled;
            self.button(
                bounds,
                Target::Action(Command::Delay(ms)),
                enabled,
                if selected { ACTIVE } else { PAGE },
            );
            let color = if !enabled {
                DISABLED
            } else if selected {
                ACCENT
            } else {
                MUTED
            };
            self.text(
                bounds,
                ["0.1 秒", "0.3 秒", "0.5 秒"][index],
                &self.canvas.caption,
                color,
                DT_CENTER,
            );
        }
    }

    fn shortcuts(&self, app: &App, y: i32) {
        let config = app.config.borrow();
        let titles = [
            "隐藏或显示程序",
            "隐藏或显示工具栏",
            "静音或恢复声音",
            "清爽模式",
            "迷你小窗",
        ];
        self.text(
            rect(16, y, self.width - 12, y + 26),
            "点击录入组合键，Esc 取消，Del 禁用",
            &self.canvas.caption,
            MUTED,
            DT_LEFT,
        );
        for (index, title) in titles.into_iter().enumerate() {
            let top = y + SHORTCUT_OFFSET + index as i32 * SHORTCUT_STRIDE;
            let bounds = rect(12, top, self.width - 12, top + SHORTCUT_HEIGHT);
            let capturing = self.settings.capture.get() == Some(index);
            self.button(
                bounds,
                Target::Shortcut(index),
                true,
                if capturing { ACTIVE } else { CARD },
            );
            let key = config.shortcuts[index];
            let conflict = key.is_some() && !app.hotkeys.available(index) && !capturing;
            let value = if capturing {
                "请按下组合键".into()
            } else {
                key.map(|k| k.to_string())
                    .unwrap_or_else(|| "已禁用".into())
            };
            let stacked = self.width < 320 || value.len() > 15 || conflict;
            let right = self.width - 24;
            self.text(
                rect(
                    24,
                    top,
                    right,
                    top + if stacked { 30 } else { SHORTCUT_HEIGHT },
                ),
                title,
                &self.canvas.body,
                TEXT,
                DT_LEFT,
            );
            if conflict {
                self.text(
                    rect(24, top, right, top + 30),
                    "被占用",
                    &self.canvas.caption,
                    DANGER,
                    DT_RIGHT,
                );
            }
            let color = if conflict {
                DANGER
            } else if key.is_some() || capturing {
                ACCENT
            } else {
                MUTED
            };
            self.text(
                rect(
                    24,
                    top + if stacked { 20 } else { 0 },
                    right,
                    top + SHORTCUT_HEIGHT,
                ),
                &value,
                &self.canvas.caption,
                color,
                if stacked { DT_LEFT } else { DT_RIGHT },
            );
        }
    }

    fn page(&self, app: &App, y: i32) {
        let config = app.config.borrow();
        self.toggle(
            y,
            Command::HideLeftNav,
            "隐藏左侧导航栏",
            "",
            config.hide_left_nav,
            true,
        );
        self.toggle(
            y + 55,
            Command::HideTopBar,
            "隐藏顶部搜索栏",
            "",
            config.hide_top_bar,
            true,
        );
        self.toggle(
            y + 110,
            Command::HideRightBar,
            "隐藏右侧互动区",
            "",
            config.hide_right_bar,
            true,
        );
        self.toggle(
            y + 165,
            Command::Clean,
            "清爽模式",
            if app.fallback_active.get() {
                "布局异常，可重新应用样式"
            } else {
                "保留原生播放器布局"
            },
            config.immersive,
            true,
        );
        self.action(y + 228, Command::Reapply, "重新应用页面样式", ACCENT, true);
    }

    fn data(&self, app: &App, y: i32) {
        let arch = if cfg!(target_arch = "x86") {
            "x86"
        } else {
            "x64"
        };
        let version = format!("波妞摸鱼 v{} · {arch}", env!("CARGO_PKG_VERSION"));
        self.text(
            rect(16, y, self.width - 12, y + 29),
            &version,
            &self.canvas.body,
            TEXT,
            DT_LEFT,
        );
        self.text(
            rect(16, y + 25, self.width - 16, y + 64),
            &app.updates.status(),
            &self.canvas.caption,
            MUTED,
            DT_LEFT | DT_WORDBREAK,
        );
        if let Some(percent) = app.updates.progress() {
            let track = rect(16, y + 68, self.width - 16, y + 72);
            self.fill(track, HOVER, 2);
            if percent > 0 {
                let width = ((track.right - track.left) * i32::from(percent) + 50) / 100;
                self.fill(
                    RECT { right: track.left + width, ..track },
                    ACCENT,
                    2,
                );
            }
        }
        self.action(
            y + UPDATE_BUTTON,
            Command::Update,
            &app.updates.button(),
            ACCENT,
            !app.updates.busy(),
        );
        self.text(
            rect(16, y + 132, self.width - 12, y + 162),
            "本地数据",
            &self.canvas.caption,
            MUTED,
            DT_LEFT,
        );
        self.action(y + 166, Command::OpenFolder, "打开本地数据目录", TEXT, true);
        self.action(y + 217, Command::Reset, "恢复程序默认设置", TEXT, true);
        self.action(
            y + 268,
            Command::ClearData,
            "清除登录和网页缓存",
            DANGER,
            !app.clearing.get(),
        );
    }

    fn confirmation(&self, command: Command, height: i32) {
        let width = self.width;
        let left = 12.max((width - 360) / 2);
        let right = width - left;
        let top = (height - 164) / 2;
        let (title, detail, action) = if command == Command::ClearData {
            (
                "清除登录和网页缓存？",
                "清除后需要重新登录，操作无法撤销。",
                "清除数据",
            )
        } else {
            (
                "恢复默认设置？",
                "重置窗口、快捷键和页面，保留登录。",
                "恢复默认",
            )
        };
        self.fill(rect(left, top, right, top + 164), CARD, 14);
        self.text(
            rect(left, top + 16, right, top + 58),
            title,
            &self.canvas.body,
            TEXT,
            DT_CENTER,
        );
        self.text(
            rect(left + 12, top + 50, right - 12, top + 94),
            detail,
            &self.canvas.caption,
            MUTED,
            DT_CENTER | DT_WORDBREAK,
        );
        let cancel = rect(left + 12, top + 106, width / 2 - 5, top + 148);
        let confirm = rect(width / 2 + 5, top + 106, right - 12, top + 148);
        self.button(cancel, Target::Cancel, true, PAGE);
        self.button(confirm, Target::Confirm, true, PAGE);
        self.text(cancel, "取消", &self.canvas.body, TEXT, DT_CENTER);
        self.text(confirm, action, &self.canvas.body, DANGER, DT_CENTER);
    }
}
