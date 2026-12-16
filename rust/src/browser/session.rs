use super::*;
use std::{cell::RefCell, rc::Rc, time::{Duration, Instant}};
use windows::{
    Networking::Connectivity::{NetworkConnectivityLevel, NetworkInformation, NetworkStatusChangedEventHandler},
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        UI::WindowsAndMessaging::{KillTimer, PostMessageW, SetTimer, WM_APP},
    },
};

pub const RETRY_PAGE: usize = 7;
pub const NETWORK_CHANGED: u32 = WM_APP + 3;
const RETRY_DELAYS: [u32; 3] = [2000, 5000, 12000];
const RETRY_MANUALLY: &str = "加载失败，点击刷新";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Retry {
    Network,
    Reload,
    Rebuild,
}

// The window and the WebView have different lifetimes. Keep only the last allowed
// URL in memory, and never hold a RefCell borrow across a call into WebView2.
#[derive(Default)]
pub struct Session {
    view: RefCell<Option<Rc<Browser>>>,
    generation: Cell<usize>,
    location: RefCell<String>,
    initialized: Cell<bool>,
    creating: Cell<bool>,
    needs_rebuild: Cell<bool>,
    pending: Cell<Option<Retry>>,
    retries: Cell<usize>,
    network_cookie: Cell<Option<i64>>,
    last_hang: Cell<Option<Instant>>,
    recoveries: Cell<Option<(Instant, u8)>>,
}

impl Session {
    pub(super) fn active(&self, generation: usize) -> bool {
        self.generation.get() == generation && !self.needs_rebuild.get()
    }

    pub fn get(&self) -> Option<Rc<Browser>> {
        self.view.borrow().clone()
    }

    pub fn start(&self, app: &App) {
        self.creating.set(true);
        self.needs_rebuild.set(false);
        self.generation.set(self.generation.get().wrapping_add(1));
        drop(self.view.take());
        app.browser_replacing();
        let generation = self.generation.get();
        if let Err(error) = create(generation) {
            if self.active(generation) { self.problem(app, error); }
        }
    }

    pub fn close(&self, app: &App) {
        // Destroying the parent can synchronously abort an outstanding controller creation.
        self.generation.set(self.generation.get().wrapping_add(1));
        self.cancel(app);
        drop(self.view.take());
    }

    pub(super) fn install(&self, browser: Browser) {
        self.view.replace(Some(Rc::new(browser)));
    }

    pub(super) fn ready(&self, app: &App) {
        self.creating.set(false);
        if !self.initialized.replace(true) {
            app.browser_ready();
        }
    }

    pub(super) fn remember_url(&self, url: String) {
        if douyin_url(&url) {
            self.location.replace(url);
        }
    }

    pub(super) fn clear_location(&self, app: &App) {
        self.location.borrow_mut().clear();
        self.cancel(app);
        self.retries.set(0);
        self.recoveries.set(None);
    }

    pub(super) fn open(&self, view: &Browser) -> Result<()> {
        let url = self.location.borrow().clone();
        if url.is_empty() {
            view.navigate()
        } else {
            unsafe { view.core.Navigate(&HSTRING::from(url)) }
        }
    }

    pub(super) fn navigating(&self, app: &App, url: String, initiated: bool, redirected: bool) -> bool {
        let same_url = *self.location.borrow() == url;
        let waiting = self.pending.get() == Some(Retry::Network);
        // The built-in error page can retry the same URL on its own after one second.
        // Keep the host timer in charge of backoff, including after the last attempt.
        if same_url && !initiated && !redirected && (waiting || self.retries.get() > RETRY_DELAYS.len()) {
            return false;
        }
        self.cancel(app);
        // WebView2 also marks Navigate() calls made by retry() as user initiated.
        if initiated && !redirected && (!same_url || waiting) {
            self.retries.set(0);
        }
        // NavigationStarting has already checked the origin. Keep local fixtures out of history.
        if url.starts_with("https://") { self.location.replace(url); }
        self.last_hang.set(None);
        true
    }

    pub(super) fn navigation_finished(&self, app: &App, success: bool, status: COREWEBVIEW2_WEB_ERROR_STATUS) {
        if success {
            self.cancel(app);
            self.retries.set(0);
            app.browser_status("");
            return;
        }
        app.live_changed(false);
        if self.needs_rebuild.get() { return; }
        let transient = matches!(status,
            COREWEBVIEW2_WEB_ERROR_STATUS_TIMEOUT | COREWEBVIEW2_WEB_ERROR_STATUS_DISCONNECTED
            | COREWEBVIEW2_WEB_ERROR_STATUS_CANNOT_CONNECT | COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_ABORTED
            | COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_RESET | COREWEBVIEW2_WEB_ERROR_STATUS_HOST_NAME_NOT_RESOLVED
            | COREWEBVIEW2_WEB_ERROR_STATUS_SERVER_UNREACHABLE);
        if !transient || self.retries.get() > RETRY_DELAYS.len() {
            self.cancel(app);
            app.browser_status(RETRY_MANUALLY);
            return;
        }
        self.watch_network(app.hwnd);
        self.pending.set(Some(Retry::Network));
        if let Some(&delay) = RETRY_DELAYS.get(self.retries.get()) {
            app.browser_status("网络异常，稍后重试");
            self.arm(app, delay);
        } else {
            // After the timed retries, allow just one attempt on a real reconnect.
            app.browser_status(RETRY_MANUALLY);
        }
    }

    fn watch_network(&self, hwnd: HWND) {
        if self.network_cookie.get().is_some() { return; }
        let raw = hwnd.0 as usize;
        let handler = NetworkStatusChangedEventHandler::new(move |_| {
            let level = NetworkInformation::GetInternetConnectionProfile()
                .and_then(|profile| profile.GetNetworkConnectivityLevel());
            if matches!(level, Ok(NetworkConnectivityLevel::InternetAccess)) {
                unsafe {
                    let _ = PostMessageW(Some(HWND(raw as _)), NETWORK_CHANGED, WPARAM(0), LPARAM(0));
                }
            }
            Ok(())
        });
        self.network_cookie.set(NetworkInformation::NetworkStatusChanged(&handler).ok());
    }

    fn unwatch_network(&self) {
        if let Some(cookie) = self.network_cookie.take() {
            let _ = NetworkInformation::RemoveNetworkStatusChanged(cookie);
        }
    }

    pub fn network_changed(&self, app: &App) {
        if self.pending.get() == Some(Retry::Network) {
            self.unwatch_network();
            self.arm(app, 350);
        }
    }

    pub(super) fn process_failed(&self, app: &App, kind: COREWEBVIEW2_PROCESS_FAILED_KIND) {
        match kind {
            COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED => self.recover(app, Retry::Rebuild),
            COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED => self.recover(app, Retry::Reload),
            COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE if app.page_visible() => {
                // WebView2 repeats this notification while a renderer remains blocked.
                let now = Instant::now();
                if self.last_hang.replace(Some(now)).is_some_and(|last| now.duration_since(last) < Duration::from_secs(15)) {
                    self.last_hang.set(None);
                    self.recover(app, Retry::Rebuild);
                }
            }
            _ => {}
        }
    }

    pub(super) fn blank(&self, app: &App) {
        if self.pending.get().is_none() {
            self.recover(app, Retry::Reload);
        }
    }

    pub fn problem(&self, app: &App, error: Error) {
        if !self.initialized.get() || crate::window::benchmarking() {
            app.fail(error);
            return;
        }
        self.recover(app, Retry::Rebuild);
    }

    fn recover(&self, app: &App, kind: Retry) {
        if kind == Retry::Rebuild {
            self.creating.set(false);
            self.needs_rebuild.set(true);
        }
        match self.pending.get() {
            Some(Retry::Rebuild) => return,
            Some(Retry::Reload) => {
                self.pending.set(Some(kind));
                return;
            }
            _ => {}
        }
        self.cancel(app);
        let now = Instant::now();
        let (since, attempts) = self.recoveries.get()
            .filter(|(start, _)| now.duration_since(*start) < Duration::from_secs(60))
            .unwrap_or((now, 0));
        if attempts >= 3 {
            self.needs_rebuild.set(true);
            self.creating.set(false);
            app.browser_status(RETRY_MANUALLY);
            return;
        }
        self.recoveries.set(Some((since, attempts + 1)));
        self.pending.set(Some(kind));
        app.browser_status("正在恢复页面…");
        // Defer controller destruction until after the COM event handler returns.
        self.arm(app, [300, 1500, 4000][usize::from(attempts)]);
    }

    fn arm(&self, app: &App, delay: u32) {
        if app.page_visible() {
            unsafe { SetTimer(Some(app.hwnd), RETRY_PAGE, delay, None); }
        }
    }

    fn cancel(&self, app: &App) {
        if self.pending.take().is_none() { return; }
        self.unwatch_network();
        unsafe { let _ = KillTimer(Some(app.hwnd), RETRY_PAGE); }
    }

    pub fn visibility_changed(&self, app: &App) {
        if !app.page_visible() {
            self.last_hang.set(None);
            unsafe { let _ = KillTimer(Some(app.hwnd), RETRY_PAGE); }
        } else if self.pending.get().is_some() {
            if self.pending.get() == Some(Retry::Network) && self.retries.get() >= RETRY_DELAYS.len()
                && self.network_cookie.get().is_some() { return; }
            self.arm(app, 300);
        }
    }

    pub fn retry(&self, app: &App) {
        unsafe { let _ = KillTimer(Some(app.hwnd), RETRY_PAGE); }
        if !app.page_visible() { return; }
        let Some(kind) = self.pending.take() else { return };
        self.unwatch_network();
        app.browser_status("正在加载…");
        if kind == Retry::Rebuild {
            self.start(app);
        } else if let Some(view) = self.get() {
            let result = if kind == Retry::Network {
                self.retries.set(self.retries.get() + 1);
                #[cfg(feature = "benchmark")]
                crate::benchmark::record(&format!("network:retry:{}", self.retries.get()));
                self.open(&view)
            } else {
                view.reload()
            };
            if let Err(error) = result { self.problem(app, error); }
        }
    }

    pub fn refresh(&self, app: &App) {
        if self.creating.get() { return; }
        let rebuild = self.needs_rebuild.get();
        self.cancel(app);
        self.retries.set(0);
        self.recoveries.set(None);
        app.browser_status("正在加载…");
        if let Some(view) = self.get().filter(|_| !rebuild) {
            if let Err(error) = view.reload() { self.problem(app, error); }
        } else {
            self.start(app);
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.unwatch_network();
    }
}
