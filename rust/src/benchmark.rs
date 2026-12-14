use crate::window::{Action, App};
use std::{env, fs::OpenOptions, io::Write, path::PathBuf, sync::OnceLock, time::SystemTime};
use windows::{
    core::{Error, Result},
    Win32::{
        Foundation::{E_FAIL, RECT},
        UI::WindowsAndMessaging::*,
    },
};

pub fn directory() -> Option<&'static PathBuf> {
    static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
    DIR.get_or_init(|| env::var_os("BONIU_BENCH_DIR").map(PathBuf::from))
        .as_ref()
}

pub fn enabled() -> bool {
    directory().is_some()
}

pub fn douyin_smoke() -> bool {
    enabled() && env::args_os().any(|argument| argument == "--douyin-smoke")
}

pub fn fixture() -> bool {
    enabled() && !douyin_smoke()
}

pub fn window_smoke() -> bool {
    enabled() && env::args_os().any(|arg| arg == "--window-smoke")
}

pub fn start_smoke(app: &App, center: i32, top: i32) -> Result<()> {
    app.config.borrow_mut().muted = true;
    unsafe {
        SetWindowPos(
            app.hwnd,
            None,
            center,
            top,
            0,
            0,
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOSIZE,
        )?;
        SetTimer(Some(app.hwnd), PAGE_SAMPLE, 1500, None);
    }
    Ok(())
}

pub const PAGE_SAMPLE: usize = 2;

fn check_window(app: &App) -> Result<()> {
    let mut old = RECT::default();
    unsafe {
        GetWindowRect(app.hwnd, &mut old)?;
        for expected in [false, true] {
            app.action(Action::Pin)?;
            let style = GetWindowLongW(app.hwnd, GWL_EXSTYLE) as u32;
            if (style & WS_EX_TOPMOST.0 != 0) != expected || style & WS_EX_TOOLWINDOW.0 == 0 {
                return Err(Error::new(E_FAIL, "unexpected pin or tool window style"));
            }
        }
        let flags = SWP_NOACTIVATE | SWP_NOZORDER;
        SetWindowPos(app.hwnd, None, old.left + 12, old.top + 12, 360, 620, flags)?;
        let mut resized = RECT::default();
        GetWindowRect(app.hwnd, &mut resized)?;
        if resized.left != old.left + 12
            || resized.right - resized.left != 360
            || resized.bottom - resized.top != 620
        {
            return Err(Error::new(E_FAIL, "move/resize mismatch"));
        }
        SetWindowPos(
            app.hwnd,
            None,
            old.left,
            old.top,
            old.right - old.left,
            old.bottom - old.top,
            flags,
        )?;
    }
    record("window-check:pin,move,resize");
    Ok(())
}

pub fn sample(app: &App) -> Result<()> {
    let sample = app.samples.get() + 1;
    app.samples.set(sample);
    match sample {
        2 => check_window(app)?,
        14 | 20 => app.action(Action::Clean)?,
        22 | 31 => {
            app.action(Action::Hide)?;
            record(if app.visible.get() { "shown" } else { "hidden" });
        }
        35 => {
            for _ in 0..20 {
                app.action(Action::Hide)?;
                app.action(Action::Hide)?;
            }
            record("rapid-toggle:20");
        }
        39 => return app.action(Action::Close),
        _ => {}
    }
    // Do not dispatch any script into a suspended controller.
    if app.visible.get() || sample == 23 {
        if let Some(browser) = app.browser.get() {
            browser.sample_page()?;
        }
    }
    Ok(())
}

pub fn record(event: &str) {
    if let Some(dir) = directory() {
        let time = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_micros();
        if let Ok(mut file) = OpenOptions::new()
            .append(true)
            .create(true)
            .open(dir.join("events.txt"))
        {
            let _ = writeln!(file, "{time} {event}");
        }
    }
}
