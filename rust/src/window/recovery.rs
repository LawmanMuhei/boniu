use super::{benchmarking, App, CLASS_NAME};
use std::cell::Cell;
use windows::{
    core::{w, Error, Result, HSTRING, PCWSTR},
    Win32::{
        Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HWND, LPARAM, POINT, WAIT_OBJECT_0, WAIT_FAILED, WPARAM},
        System::{RemoteDesktop::*, Threading::{CreateEventW, SetEvent, INFINITE}},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
};

pub const TRAY: u32 = WM_APP + 1;
pub const RETRY_SESSION: usize = 5;
pub const RETRY_TRAY: usize = 6;

// A named auto-reset event both elects the first process and remembers a restore
// request that arrives before that process has created its window.
pub struct Instance(HANDLE);

impl Instance {
    pub fn enter() -> Result<Option<Self>> {
        let name = HSTRING::from("Local\\BoniuNative.ShowWindow");
        #[cfg(feature = "benchmark")]
        let name = if let Some(dir) = crate::benchmark::directory() {
            let hash = std::hash::BuildHasher::hash_one(&std::hash::BuildHasherDefault::<std::hash::DefaultHasher>::default(), dir);
            HSTRING::from(format!("Local\\BoniuNative.Test.{hash}"))
        } else { name };
        unsafe {
            let event = Self(CreateEventW(None, false, false, &name)?);
            if GetLastError() != ERROR_ALREADY_EXISTS { return Ok(Some(event)); }
            if !benchmarking() {
                if let Ok(hwnd) = FindWindowW(CLASS_NAME, PCWSTR::null()) {
                    let mut pid = 0;
                    GetWindowThreadProcessId(hwnd, Some(&mut pid));
                    if pid != 0 { let _ = AllowSetForegroundWindow(pid); }
                }
            }
            SetEvent(event.0)?;
            Ok(None)
        }
    }

    pub fn pump(&self, app: &App) -> Result<()> {
        let mut message = MSG::default();
        unsafe {
            loop {
                match MsgWaitForMultipleObjectsEx(Some(&[self.0]), INFINITE, QS_ALLINPUT, MWMO_INPUTAVAILABLE) {
                    WAIT_FAILED => return Err(Error::from_thread()),
                    WAIT_OBJECT_0 => app.restore(),
                    _ => {}
                }
                while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                    if message.message == WM_QUIT { return Ok(()); }
                    let _ = TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
        }
    }
}

impl Drop for Instance {
    fn drop(&mut self) { unsafe { let _ = CloseHandle(self.0); } }
}

pub struct Recovery {
    pub taskbar_created: u32,
    icon: HICON,
    pub installed: Cell<bool>,
    listening: Cell<bool>,
    pub menu_open: Cell<bool>,
}

impl Recovery {
    pub fn new(icon: HICON) -> Self {
        Self {
            taskbar_created: unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) },
            icon,
            installed: Cell::new(false),
            listening: Cell::new(false),
            menu_open: Cell::new(false),
        }
    }

    pub fn register_session(&self, hwnd: HWND) {
        if benchmarking() || self.listening.get() { return; }
        unsafe {
            if WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION).is_ok() {
                self.listening.set(true);
                let _ = KillTimer(Some(hwnd), RETRY_SESSION);
            } else {
                SetTimer(Some(hwnd), RETRY_SESSION, 10000, None);
            }
        }
    }

    pub fn set_icon(&self, hwnd: HWND, show: bool) {
        if benchmarking() { return; }
        unsafe { let _ = KillTimer(Some(hwnd), RETRY_TRAY); }
        if show == self.installed.get() { return; }
        let mut tip = [0; 128];
        for (slot, ch) in tip.iter_mut().zip("波妞摸鱼 · 双击恢复窗口".encode_utf16()) { *slot = ch; }
        let data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd, uID: 1, uCallbackMessage: TRAY, hIcon: self.icon,
            uFlags: NIF_ICON | NIF_TIP | NIF_MESSAGE, szTip: tip,
            ..Default::default()
        };
        unsafe {
            if !show {
                let _ = Shell_NotifyIconW(NIM_DELETE, &data);
                self.installed.set(false);
            } else if Shell_NotifyIconW(NIM_ADD, &data).as_bool() || Shell_NotifyIconW(NIM_MODIFY, &data).as_bool() {
                self.installed.set(true);
            } else {
                SetTimer(Some(hwnd), RETRY_TRAY, 5000, None);
            }
        }
    }

    pub fn dispose(&self, hwnd: HWND) {
        self.set_icon(hwnd, false);
        if self.listening.take() { unsafe { let _ = WTSUnRegisterSessionNotification(hwnd); } }
    }
}

impl App {
    pub(super) fn update_tray(&self) {
        let show = self.config.borrow().tray || !self.hotkeys.available(0);
        self.recovery.set_icon(self.hwnd, show);
        self.redraw();
    }

    pub(super) fn tray_event(&self, event: u32) {
        if event == WM_LBUTTONDBLCLK { self.restore(); return; }
        if event != WM_RBUTTONUP || self.recovery.menu_open.get() { return; }
        unsafe {
            let mut pos = POINT::default();
            if GetCursorPos(&mut pos).is_err() { return; }
            let Ok(menu) = CreatePopupMenu() else { return; };
            let _ = AppendMenuW(menu, MF_STRING, 1, w!("显示窗口"));
            let _ = AppendMenuW(menu, MF_STRING, 2, w!("隐藏窗口"));
            let _ = AppendMenuW(menu, MF_STRING, 3, w!("恢复工具栏并打开设置"));
            let _ = AppendMenuW(menu, MF_STRING, 5, w!("恢复窗口位置"));
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(menu, MF_STRING, 4, w!("退出"));
            self.recovery.menu_open.set(true);
            let _ = SetForegroundWindow(self.hwnd);
            let choice = TrackPopupMenu(menu, TPM_RIGHTBUTTON | TPM_RETURNCMD, pos.x, pos.y, None, self.hwnd, None).0;
            self.recovery.menu_open.set(false);
            let _ = DestroyMenu(menu);
            let _ = PostMessageW(Some(self.hwnd), WM_NULL, WPARAM(0), LPARAM(0));
            self.grace();
            match choice {
                1 => self.restore(),
                2 => self.hide(),
                3 => {
                    self.config.borrow_mut().chrome_hidden = false;
                    self.restore();
                    self.set_settings(true);
                    self.schedule_save();
                }
                4 => { let _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)); }
                5 => {
                    self.reset_position();
                    self.restore();
                }
                _ => {}
            }
        }
    }
}
