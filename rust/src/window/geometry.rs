use crate::config::Config;
use windows::Win32::{
    Foundation::{POINT, RECT},
    Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MonitorFromRect, MONITORINFO,
        MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL},
    UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode { Normal, Mini, Landscape }

impl Mode {
    pub fn for_page(settings: &Config, live: bool) -> Self {
        if settings.mini { Self::Mini }
        else if live && settings.auto_landscape { Self::Landscape }
        else { Self::Normal }
    }

    pub fn minimum(self) -> POINT {
        let (x, y) = match self {
            Self::Normal => (280, 460),
            Self::Mini => (260, 300),
            Self::Landscape => (640, 360),
        };
        POINT { x, y }
    }

    pub fn remember(self, settings: &mut Config, bounds: RECT) {
        let (rect, scale) = match self {
            Self::Mini => (&mut settings.mini_bounds, &mut settings.mini_dpi),
            Self::Landscape => (&mut settings.live_bounds, &mut settings.live_dpi),
            Self::Normal => (&mut settings.normal_bounds, &mut settings.normal_dpi),
        };
        *rect = Some(bounds);
        *scale = monitor_dpi(bounds);
    }

    pub fn target(self, settings: &Config, current: RECT) -> RECT {
        let (saved, dpi) = match self {
            Self::Mini => (settings.mini_bounds, settings.mini_dpi),
            Self::Landscape => (settings.live_bounds, settings.live_dpi),
            Self::Normal => (settings.normal_bounds, settings.normal_dpi),
        };
        let area = work_area(saved.unwrap_or(current));
        let saved = saved.map(|bounds| rescale(bounds, dpi, monitor_dpi(area)));
        self.fit(saved, current, area)
    }

    pub fn centered(self, current: RECT) -> RECT {
        let area = work_area(RECT { right: 1, bottom: 1, ..Default::default() });
        let scaled = rescale(current, monitor_dpi(current), monitor_dpi(area));
        let size = self.fit(Some(scaled), current, area);
        let width = size.right - size.left;
        let height = size.bottom - size.top;
        let left = area.left + (area.right - area.left - width) / 2;
        let top = area.top + (area.bottom - area.top - height) / 2;
        RECT { left, top, right: left + width, bottom: top + height }
    }

    pub fn constrain(self, bounds: RECT) -> RECT {
        self.fit(Some(bounds), bounds, work_area(bounds))
    }

    fn fit(self, saved: Option<RECT>, current: RECT, area: RECT) -> RECT {
        let min = self.minimum();
        let (width, height) = match (saved, self) {
            (Some(r), _) => (r.right - r.left, r.bottom - r.top),
            (_, Self::Normal) => (420, 760),
            (_, Self::Mini) => (340, 600),
            (_, Self::Landscape) => {
                let width = (current.right - current.left).max(current.bottom - current.top)
                    .max(min.x).min(area.right - area.left);
                (width, (width * 9 + 8) / 16)
            }
        };
        let width = width.max(min.x).min(area.right - area.left);
        let height = height.max(min.y).min(area.bottom - area.top);
        let (x, y) = match (saved, self) {
            (Some(r), _) => (r.left, r.top),
            (_, Self::Landscape) => ((current.left + current.right - width) / 2,
                (current.top + current.bottom - height) / 2),
            _ => (area.right - width - 16, area.bottom - height - 16),
        };
        let left = x.clamp(area.left, area.right - width);
        let top = y.clamp(area.top, area.bottom - height);
        RECT { left, top, right: left + width, bottom: top + height }
    }
}

fn monitor_dpi(bounds: RECT) -> u32 {
    let (mut x, mut y) = (0, 0);
    unsafe {
        let monitor = MonitorFromRect(&bounds, MONITOR_DEFAULTTONEAREST);
        if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y).is_ok() { x } else { 0 }
    }
}

// Coordinates are virtual-desktop pixels. Only scale the dimensions. A zero
// DPI comes from a pre-2.0.2 configuration or a monitor that just disappeared.
fn rescale(mut bounds: RECT, from: u32, to: u32) -> RECT {
    if from == 0 || to == 0 || from == to { return bounds; }
    let scaled = |n: i32| ((i64::from(n) * i64::from(to) + i64::from(from / 2)) / i64::from(from)) as i32;
    bounds.right = bounds.left + scaled(bounds.right - bounds.left);
    bounds.bottom = bounds.top + scaled(bounds.bottom - bounds.top);
    bounds
}

pub fn work_area(rect: RECT) -> RECT {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        let monitor = MonitorFromRect(&rect, MONITOR_DEFAULTTONEAREST);
        if GetMonitorInfoW(monitor, &mut info).as_bool() { return info.rcWork; }
    }
    // The display can disappear during WM_DISPLAYCHANGE.
    if rect.right > rect.left && rect.bottom > rect.top { rect }
    else { RECT { left: 0, top: 0, right: 420, bottom: 760 } }
}

pub fn contains(rect: RECT, point: POINT, margin: i32) -> bool {
    (rect.left - margin..rect.right + margin).contains(&point.x)
        && (rect.top - margin..rect.bottom + margin).contains(&point.y)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side { Left, Right }

impl Side {
    pub fn shared_edge(self, area: RECT, y: i32) -> bool {
        let x = match self { Self::Left => area.left - 1, Self::Right => area.right };
        unsafe {
            let other = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONULL);
            !other.0.is_null() && other != MonitorFromRect(&area, MONITOR_DEFAULTTONEAREST)
        }
    }

    // Allow the window to cross a seam instead of clamping every overshoot
    // to the first display and immediately docking on release.
    pub fn crossing(rect: RECT, area: RECT) -> bool {
        let side = if rect.left < area.left { Self::Left }
            else if rect.right > area.right { Self::Right }
            else { return false; };
        side.shared_edge(area, (rect.top + rect.bottom) / 2)
    }

    pub fn near(rect: RECT, area: RECT, threshold: i32) -> Option<Self> {
        let left = rect.left - area.left;
        let right = area.right - rect.right;
        if left <= threshold && (right > threshold || left.abs() <= right.abs()) { Some(Self::Left) }
        else if right <= threshold { Some(Self::Right) }
        else { None }
    }

    pub fn snap(rect: &mut RECT, current: RECT, area: RECT, threshold: i32) {
        let width = rect.right - rect.left;
        if width >= area.right - area.left { return; }
        match Self::near(*rect, area, threshold) {
            Some(Self::Left) if rect.left <= current.left || rect.left < area.left => rect.left = area.left,
            Some(Self::Right) if rect.right >= current.right || rect.right > area.right => rect.left = area.right - width,
            _ => return,
        }
        rect.right = rect.left + width;
    }

    pub fn anchor(self, rect: RECT, area: RECT) -> RECT {
        let width = (rect.right - rect.left).min(area.right - area.left);
        let height = (rect.bottom - rect.top).min(area.bottom - area.top);
        let left = match self { Self::Left => area.left, Self::Right => area.right - width };
        let top = rect.top.clamp(area.top, area.bottom - height);
        RECT { left, top, right: left + width, bottom: top + height }
    }

    pub fn zone(self, anchor: RECT, area: RECT, band: i32, padding: i32) -> RECT {
        let left = match self { Self::Left => area.left, Self::Right => area.right - band };
        RECT { left, right: left + band, top: area.top.max(anchor.top - padding), bottom: area.bottom.min(anchor.bottom + padding) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const AREA: RECT = RECT { left: -1920, top: 0, right: 0, bottom: 1040 };
    const WINDOW: RECT = RECT { left: -440, top: 30, right: -20, bottom: 790 };

    #[test]
    fn dpi_changes_scale_size_only_and_keep_legacy_bounds() {
        let scaled = rescale(WINDOW, 96, 144);
        assert_eq!(scaled, RECT { left: -440, top: 30, right: 190, bottom: 1170 });
        assert_eq!(rescale(scaled, 144, 96), WINDOW);
        assert_eq!(rescale(WINDOW, 0, 144), WINDOW);
        assert_eq!(rescale(WINDOW, 120, 0), WINDOW);
        let clamped = Mode::Normal.fit(Some(scaled), WINDOW, AREA);
        assert_eq!(clamped, RECT { left: -630, top: 0, right: 0, bottom: 1040 });
    }

    #[test]
    fn snap_clamps_overshoot_and_releases_immediately() {
        let mut moved = RECT { left: -390, right: 30, ..WINDOW };
        Side::snap(&mut moved, WINDOW, AREA, 16);
        assert_eq!((moved.left, moved.right), (-420, 0));
        let mut inward = RECT { left: -421, right: -1, ..WINDOW };
        Side::snap(&mut inward, moved, AREA, 16);
        assert_eq!(inward.right, -1);
        let zone = Side::Right.zone(moved, AREA, 4, 8);
        assert!(contains(zone, POINT { x: -1, y: 22 }, 0));
        assert!(!contains(zone, POINT { x: -1, y: 800 }, 0));
        assert!(!contains(zone, POINT { x: -5, y: 40 }, 0));
    }

    #[test]
    fn separate_bounds_and_mini_precedence() {
        let mut settings = Config { mini: true, auto_landscape: true, ..Default::default() };
        let mini = Mode::Mini.fit(None, WINDOW, AREA);
        assert_eq!((mini.left, mini.top, mini.right, mini.bottom), (-356, 424, -16, 1024));
        Mode::Normal.remember(&mut settings, WINDOW);
        Mode::Mini.remember(&mut settings, mini);
        assert_eq!(Mode::for_page(&settings, true), Mode::Mini);
        settings.mini = false;
        assert_eq!(Mode::for_page(&settings, true), Mode::Landscape);
        assert_eq!(Mode::for_page(&settings, false), Mode::Normal);
        let live = Mode::Landscape.fit(None, WINDOW, AREA);
        assert_eq!((live.right - live.left, live.bottom - live.top), (760, 428));
        assert_eq!(Mode::Normal.fit(settings.normal_bounds, live, AREA), WINDOW);
        let small = RECT { left: 0, top: 0, right: 300, bottom: 200 };
        assert_eq!(Mode::Landscape.fit(Some(live), WINDOW, small), small);
    }
}
