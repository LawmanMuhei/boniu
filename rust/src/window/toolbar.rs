use super::{canvas::Canvas, App};
use std::cell::Cell;
use windows::{
    core::Result,
    Win32::{
        Foundation::{COLORREF, POINT, RECT},
        Graphics::{Direct2D::Common::D2D_RECT_F, Gdi::*},
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
};

pub const MOUSE_LEAVE: u32 = 0x02a3;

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

// Right to left, using the same Segoe MDL2 glyphs as the WinForms toolbar.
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

pub struct Toolbar {
    canvas: Cell<Option<Canvas>>,
    width: Cell<i32>,
    dpi: Cell<i32>,
    hover: Cell<Option<Action>>,
    pressed: Cell<Option<Action>>,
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
            status: Cell::new("正在加载…"),
        }
    }

    pub fn resize(&self, width: i32, dpi: i32) {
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

    pub unsafe fn mouse(&self, app: &App, msg: u32, pos: POINT) -> Option<Action> {
        let button = self.button(pos.x, pos.y);
        match msg {
            WM_LBUTTONDOWN if button.is_some() => {
                self.pressed.set(button);
                SetCapture(app.hwnd);
            }
            WM_LBUTTONUP => {
                let pressed = self.pressed.take();
                if pressed.is_some() {
                    let _ = ReleaseCapture();
                }
                app.redraw();
                return pressed.filter(|_| pressed == button);
            }
            WM_CAPTURECHANGED => self.pressed.set(None),
            MOUSE_LEAVE => self.hover.set(None),
            WM_MOUSEMOVE => {
                if self.hover.replace(button) == button {
                    return None;
                }
                let mut track = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: app.hwnd,
                    ..Default::default()
                };
                let _ = TrackMouseEvent(&mut track);
            }
            _ => return None,
        }
        app.redraw();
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

    unsafe fn render(&self, app: &App, dc: HDC, mut dirty: RECT) -> Result<()> {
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
            dirty.top = dirty.top.max(area.bottom);
            if dirty.top < dirty.bottom {
                SetDCBrushColor(dc, COLORREF(BACKGROUND));
                FillRect(dc, &dirty, HBRUSH(GetStockObject(DC_BRUSH).0));
            }
            if area.bottom == 0 {
                return Ok(());
            }
        }
        let logo_size = self.layout_scale(22) as u32;
        let draw = |canvas: &mut Canvas| {
            canvas.draw(dc, area, BACKGROUND, logo_size, |canvas| {
                self.draw(app, canvas);
                if app.settings_open.get() {
                    app.settings.paint(app, canvas);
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

    fn draw(&self, app: &App, canvas: &Canvas) {
        let dpi = self.layout_dpi();
        canvas.scale(dpi);
        let scale = dpi as f32 / 96.0;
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
        let first = self.bounds(BUTTONS.len() - 1);
        let title = D2D_RECT_F {
            left: self.layout_scale(38) as f32 / scale,
            top: 0.0,
            right: (first.left - self.grip()) as f32 / scale,
            bottom: self.height() as f32 / scale,
        };
        let label: Vec<_> = label.encode_utf16().collect();
        if canvas.label_fits(&label, title.right - title.left) {
            canvas.text(title, &label, &canvas.caption, 0xccc6c6, DT_LEFT);
        }

        for (index, &(button, mut glyph)) in BUTTONS.iter().enumerate() {
            let r = self.bounds(index);
            let bounds = D2D_RECT_F {
                left: r.left as f32 / scale,
                top: r.top as f32 / scale,
                right: r.right as f32 / scale,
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
                canvas.fill(bounds, color, 6.0);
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
}
