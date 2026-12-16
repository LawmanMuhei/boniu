use super::{canvas::Canvas, App};
use std::cell::Cell;
use windows::{
    core::{w, Result, PWSTR},
    Win32::{
        Foundation::{COLORREF, HWND, LPARAM, POINT, RECT, WPARAM},
        Graphics::{Direct2D::Common::D2D_RECT_F, Gdi::*},
        UI::{
            Controls::{
                InitCommonControlsEx, SetWindowTheme, ICC_BAR_CLASSES, INITCOMMONCONTROLSEX,
                TOOLTIPS_CLASSW, TTF_TRACK, TTF_TRANSPARENT, TTM_ADDTOOLW, TTM_SETTIPBKCOLOR,
                TTM_SETTIPTEXTCOLOR, TTM_TRACKACTIVATE, TTM_TRACKPOSITION, TTS_ALWAYSTIP,
                TTS_NOANIMATE, TTS_NOFADE, TTS_NOPREFIX, TTTOOLINFOW,
            },
            Input::KeyboardAndMouse::*,
            WindowsAndMessaging::*,
        },
    },
};

pub const MOUSE_LEAVE: u32 = 0x02a3;
pub const MOUSE_HOVER: u32 = 0x02a1;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Reload,
    Back,
    Pin,
    Mute,
    Clean,
    Settings,
    Mini,
    Chrome,
    Hide,
    Close,
}

// Segoe MDL2 glyphs, ordered from right to left.
const BUTTONS: [(Action, u16); 9] = [
    (Action::Close, 0xe8bb),
    (Action::Hide, 0xe70d),
    (Action::Mini, 0xe740),
    (Action::Settings, 0xe713),
    (Action::Clean, 0xe790),
    (Action::Mute, 0xe767),
    (Action::Pin, 0xe718),
    (Action::Back, 0xe72b),
    (Action::Reload, 0xe72c),
];

impl Action {
    fn hint(self, app: &App) -> String {
        let config = app.config.borrow();
        let (title, shortcut) = match self {
            Self::Reload => ("刷新页面", None),
            Self::Back if app.settings_open.get() => ("返回播放页面", None),
            Self::Back => ("后退", None),
            Self::Pin if config.pinned => ("取消置顶", None),
            Self::Pin => ("窗口置顶", None),
            Self::Mute if config.muted => ("恢复声音", Some(2)),
            Self::Mute => ("静音", Some(2)),
            Self::Clean if app.clean_active() => ("退出清爽模式", Some(3)),
            Self::Clean => ("开启清爽模式", Some(3)),
            Self::Settings if app.settings_open.get() => ("关闭设置", None),
            Self::Settings => ("设置", None),
            Self::Mini if config.mini => ("退出迷你小窗", Some(4)),
            Self::Mini => ("迷你小窗", Some(4)),
            Self::Chrome => ("隐藏工具栏", Some(1)),
            Self::Hide if !app.can_restore() => ("请先设置显示快捷键或启用托盘", None),
            Self::Hide => ("隐藏窗口", Some(0)),
            Self::Close => ("退出程序", None),
        };
        let key = shortcut
            .filter(|&i| app.hotkeys.available(i))
            .and_then(|i| config.shortcuts[i]);
        match key {
            Some(key) => format!("{title}    {key}"),
            None => title.into(),
        }
    }
}

// The owner destroys its popups during teardown. Keep the UTF-16 text allocated
// until the tooltip is explicitly dismissed or the owner has been destroyed.
struct Hint {
    hwnd: HWND,
    _text: Vec<u16>,
}

impl Hint {
    unsafe fn show(owner: HWND, mut pos: POINT, title: &str) -> Option<Self> {
        if !ClientToScreen(owner, &mut pos).as_bool() {
            return None;
        }
        let init = INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_BAR_CLASSES,
        };
        if !InitCommonControlsEx(&init).as_bool() {
            return None;
        }
        let hwnd = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOPMOST,
            TOOLTIPS_CLASSW,
            w!(""),
            WS_POPUP | WINDOW_STYLE(TTS_ALWAYSTIP | TTS_NOPREFIX | TTS_NOANIMATE | TTS_NOFADE),
            0,
            0,
            0,
            0,
            Some(owner),
            None,
            None,
            None,
        )
        .ok()?;
        let mut text: Vec<u16> = title.encode_utf16().chain([0]).collect();
        let info = TTTOOLINFOW {
            // The V2 size also works without a common-controls v6 manifest.
            cbSize: std::mem::offset_of!(TTTOOLINFOW, lpReserved) as u32,
            uFlags: TTF_TRACK | TTF_TRANSPARENT,
            hwnd: owner,
            uId: 1,
            lpszText: PWSTR(text.as_mut_ptr()),
            ..Default::default()
        };
        let tool = Some(LPARAM(std::ptr::from_ref(&info) as isize));
        if SendMessageW(hwnd, TTM_ADDTOOLW, None, tool).0 == 0 {
            let _ = DestroyWindow(hwnd);
            return None;
        }
        let _ = SetWindowTheme(hwnd, w!(""), w!(""));
        SendMessageW(hwnd, TTM_SETTIPBKCOLOR, Some(WPARAM(0x302c2c)), None);
        SendMessageW(hwnd, TTM_SETTIPTEXTCOLOR, Some(WPARAM(0xf6f5f5)), None);
        let xy = (pos.x & 0xffff) | (pos.y << 16);
        SendMessageW(hwnd, TTM_TRACKPOSITION, None, Some(LPARAM(xy as isize)));
        SendMessageW(hwnd, TTM_TRACKACTIVATE, Some(WPARAM(1)), tool);
        Some(Self { hwnd, _text: text })
    }
}

pub struct Toolbar {
    canvas: Cell<Option<Canvas>>,
    width: Cell<i32>,
    dpi: Cell<i32>,
    hover: Cell<Option<Action>>,
    pressed: Cell<Option<Action>>,
    hint: Cell<Option<Hint>>,
    pub status: Cell<&'static str>,
}

impl Toolbar {
    pub fn new() -> Self {
        Self {
            canvas: Cell::default(),
            width: Cell::new(420),
            dpi: Cell::new(96),
            hover: Cell::new(None),
            pressed: Cell::new(None),
            hint: Cell::new(None),
            status: Cell::new("正在加载…"),
        }
    }

    pub fn resize(&self, width: i32, dpi: i32) {
        if self.width.get() != width || self.dpi.get() != dpi {
            self.hide_hint();
        }
        self.width.set(width);
        self.dpi.set(dpi);
    }

    pub fn scale(&self, n: i32) -> i32 {
        (n * self.dpi.get() + 48) / 96
    }

    // Fit the nine buttons and the settings rows even at the physical mini-window minimum.
    pub fn layout_dpi(&self) -> i32 {
        self.dpi.get().min(self.width.get() * 96 / 252).max(96)
    }

    fn layout_scale(&self, n: i32) -> i32 {
        (n * self.layout_dpi() + 48) / 96
    }

    pub fn capture_active(&self) -> bool {
        self.pressed.get().is_some()
    }

    pub fn hide_hint(&self) {
        if let Some(hint) = self.hint.take() {
            unsafe {
                let _ = DestroyWindow(hint.hwnd);
            }
        }
        self.hover.set(None);
    }

    fn invalidate(&self, app: &App, action: Option<Action>) {
        let Some(action) = action else { return };
        if let Some(index) = BUTTONS.iter().position(|&(item, _)| item == action) {
            unsafe {
                let _ = InvalidateRect(Some(app.hwnd), Some(&self.bounds(index)), false);
            }
        }
    }

    pub fn height(&self) -> i32 {
        self.layout_scale(36)
    }

    pub fn grip(&self) -> i32 {
        self.layout_scale(4)
    }

    fn bounds(&self, index: usize) -> RECT {
        let width = self
            .layout_scale(32)
            .min((self.width.get() - self.layout_scale(40)) / BUTTONS.len() as i32);
        let right = self.width.get() - self.grip() - width * index as i32;
        RECT {
            left: right - width,
            top: self.grip(),
            right,
            bottom: self.height() - self.grip(),
        }
    }

    pub fn button(&self, x: i32, y: i32) -> Option<Action> {
        BUTTONS.iter().enumerate().find_map(|(index, (action, _))| {
            let r = self.bounds(index);
            (x >= r.left && x < r.right && y >= r.top && y < r.bottom).then_some(*action)
        })
    }

    pub unsafe fn mouse(&self, app: &App, msg: u32, mut pos: POINT) -> Option<Action> {
        let button = self.button(pos.x, pos.y);
        match msg {
            WM_LBUTTONDOWN if button.is_some() => {
                self.hide_hint();
                self.hover.set(button);
                self.pressed.set(button);
                SetCapture(app.hwnd);
                self.invalidate(app, button);
            }
            WM_LBUTTONUP => {
                let pressed = self.pressed.take()?;
                let _ = ReleaseCapture();
                self.invalidate(app, Some(pressed));
                return button.filter(|&action| pressed == action);
            }
            WM_CAPTURECHANGED => self.invalidate(app, self.pressed.take()),
            MOUSE_LEAVE => {
                self.invalidate(app, self.hover.get());
                self.hide_hint();
            }
            MOUSE_HOVER
                if app.visible.get() && self.hover.get() == button && !self.capture_active() =>
            {
                let action = button?;
                self.hide_hint();
                self.hover.set(button);
                pos.y = self.height();
                self.hint.set(Hint::show(app.hwnd, pos, &action.hint(app)));
            }
            WM_MOUSEMOVE => {
                if self.hover.get() == button {
                    return None;
                }
                self.invalidate(app, self.hover.get());
                self.hide_hint();
                let action = button?;
                self.hover.set(Some(action));
                self.invalidate(app, button);
                let mut track = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE | TME_HOVER,
                    hwndTrack: app.hwnd,
                    dwHoverTime: 350,
                };
                let _ = TrackMouseEvent(&mut track);
            }
            _ => return None,
        }
        None
    }

    pub unsafe fn paint(&self, app: &App) {
        let mut paint = PAINTSTRUCT::default();
        let dc = BeginPaint(app.hwnd, &mut paint);
        let result = self.render(app, dc, paint.rcPaint);
        let _ = EndPaint(app.hwnd, &paint);
        if let Err(error) = result {
            app.fail(error);
        }
    }

    unsafe fn render(&self, app: &App, dc: HDC, dirty: RECT) -> Result<()> {
        const BACKGROUND: u32 = 0x201c1c;
        let mut area = RECT::default();
        GetClientRect(app.hwnd, &mut area)?;
        if area.right == 0
            || area.bottom == 0
            || dirty.right <= dirty.left
            || dirty.bottom <= dirty.top
        {
            return Ok(());
        }
        if !app.settings_open.get() {
            area.bottom = if app.toolbar_visible() {
                self.height().min(area.bottom)
            } else {
                0
            };
            // The WebView child clips out the video. Only the exposed frame needs a fill.
            let frame = RECT {
                top: dirty.top.max(area.bottom),
                ..dirty
            };
            if frame.top < frame.bottom {
                SetDCBrushColor(dc, COLORREF(BACKGROUND));
                FillRect(dc, &frame, HBRUSH(GetStockObject(DC_BRUSH).0));
            }
        }
        let mut paint = RECT::default();
        if !IntersectRect(&mut paint, &area, &dirty).as_bool() {
            return Ok(());
        }
        let logo_size = self.layout_scale(22) as u32;
        let draw = |canvas: &mut Canvas| {
            canvas.draw(dc, paint, BACKGROUND, logo_size, |canvas| {
                if paint.top < self.height() {
                    self.draw(app, canvas, paint);
                }
                if app.settings_open.get() && paint.bottom > self.height() {
                    app.settings.paint(app, canvas, paint);
                }
            })
        };
        // A display change can invalidate resources bound to the old target.
        let mut canvas = match self.canvas.take() {
            Some(canvas) => canvas,
            None => Canvas::new(logo_size)?,
        };
        if draw(&mut canvas).is_err() {
            canvas = Canvas::new(logo_size)?;
            draw(&mut canvas)?;
        }
        self.canvas.set(Some(canvas));
        Ok(())
    }

    fn draw(&self, app: &App, canvas: &Canvas, dirty: RECT) {
        let dpi = self.layout_dpi();
        canvas.scale(dpi);
        let scale = dpi as f32 / 96.0;
        let first = self.bounds(BUTTONS.len() - 1);
        if dirty.left < first.left {
            self.title(app, canvas, scale, first.left);
        }

        for (index, &(button, mut glyph)) in BUTTONS.iter().enumerate() {
            let r = self.bounds(index);
            if r.left >= dirty.right || r.right <= dirty.left {
                continue;
            }
            let bounds = D2D_RECT_F {
                left: (r.left + 1) as f32 / scale,
                top: r.top as f32 / scale,
                right: (r.right - 1) as f32 / scale,
                bottom: r.bottom as f32 / scale,
            };
            let disabled = button == Action::Hide && !app.can_restore();
            let active = match button {
                Action::Pin if app.config.borrow().pinned => true,
                Action::Mute if app.config.borrow().muted => {
                    glyph = 0xe74f;
                    true
                }
                Action::Clean => app.clean_active(),
                Action::Settings if app.settings_open.get() => true,
                Action::Mini if app.config.borrow().mini => true,
                _ => false,
            };
            if self.hover.get() == Some(button) && !disabled {
                let color = if button == Action::Close {
                    0x4236bf
                } else if self.pressed.get() == Some(button) {
                    0x302b2b
                } else {
                    0x484040
                };
                canvas.fill(bounds, color, 7.0);
            } else if active {
                canvas.fill(bounds, 0x332e22, 7.0);
            }
            let color = if disabled {
                0x655e5e
            } else if active {
                0xc3e974
            } else {
                0xe7e3e3
            };
            canvas.text(bounds, &[glyph], &canvas.symbols, color, DT_CENTER);
        }
    }

    fn title(&self, app: &App, canvas: &Canvas, scale: f32, limit: i32) {
        let size = self.layout_scale(22);
        let left = self.layout_scale(9);
        let top = (self.height() - size) / 2;
        canvas.logo(D2D_RECT_F {
            left: left as f32 / scale,
            top: top as f32 / scale,
            right: (left + size) as f32 / scale,
            bottom: (top + size) as f32 / scale,
        });
        let label = if !app.hotkeys.available(0) {
            "托盘恢复"
        } else if self.status.get().is_empty() {
            "波妞摸鱼"
        } else {
            self.status.get()
        };
        let title = D2D_RECT_F {
            left: self.layout_scale(38) as f32 / scale,
            top: 0.0,
            right: (limit - self.grip()) as f32 / scale,
            bottom: self.height() as f32 / scale,
        };
        let label: Vec<_> = label.encode_utf16().collect();
        if canvas.label_fits(&label, title.right - title.left) {
            canvas.text(title, &label, &canvas.caption, 0xccc6c6, DT_LEFT);
        }
    }
}
