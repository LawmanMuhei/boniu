use crate::window::{current, App};
use std::{cell::Cell, path::PathBuf};
use webview2_com::{
    take_pwstr, AddScriptToExecuteOnDocumentCreatedCompletedHandler,
    ClearBrowsingDataCompletedHandler, CoreWebView2EnvironmentOptions,
    CreateCoreWebView2ControllerCompletedHandler, CreateCoreWebView2EnvironmentCompletedHandler,
    DOMContentLoadedEventHandler, DownloadStartingEventHandler, Microsoft::Web::WebView2::Win32::*,
    NavigationCompletedEventHandler, NavigationStartingEventHandler,
    NewWindowRequestedEventHandler, PermissionRequestedEventHandler, SourceChangedEventHandler,
    TrySuspendCompletedHandler, WebMessageReceivedEventHandler,
};
use windows::{
    core::{w, Error, Interface, Result, BOOL, HSTRING, PCWSTR, PWSTR},
    Win32::{
        Foundation::{E_FAIL, E_POINTER, RECT},
        System::Com::{CreateUri, Uri_CREATE_CANONICALIZE},
    },
};

fn douyin_url(url: &str) -> bool {
    unsafe {
        let Ok(uri) = CreateUri(&HSTRING::from(url), Uri_CREATE_CANONICALIZE, None) else {
            return false;
        };
        let (Ok(scheme), Ok(host)) = (uri.GetSchemeName(), uri.GetHost()) else {
            return false;
        };
        let host = host.to_string().to_ascii_lowercase();
        scheme.to_string().eq_ignore_ascii_case("https")
            && (host == "douyin.com" || host.ends_with(".douyin.com"))
    }
}

fn allowed(url: &str) -> bool {
    #[cfg(feature = "benchmark")]
    if crate::benchmark::fixture() {
        return url == "about:blank" || url.starts_with("data:text/html");
    }
    douyin_url(url)
}

fn profile() -> Result<PathBuf> {
    #[cfg(feature = "benchmark")]
    if let Some(dir) = crate::benchmark::directory() {
        return Ok(dir.join("profile"));
    }
    let root = std::env::var_os("LOCALAPPDATA")
        .ok_or_else(|| Error::new(E_FAIL, "无法定位本地应用数据目录"))?;
    Ok(PathBuf::from(root).join("BoniuNative/UserData"))
}

// All callbacks run on the window's STA. Look the app up again after each async
// boundary so a closed window never retains a controller through an event handler.
fn complete(operation: impl FnOnce(&App) -> Result<()>) -> Result<()> {
    if let Some(app) = current() {
        if let Err(error) = operation(&app) {
            app.fail(error);
        }
    }
    Ok(())
}

pub fn start() -> Result<()> {
    let options: ICoreWebView2EnvironmentOptions = CoreWebView2EnvironmentOptions::default().into();
    let created =
        CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(|status, environment| {
            complete(|app| unsafe {
                status?;
                let environment = environment.ok_or_else(|| Error::from(E_POINTER))?;
                let ready = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
                    |status, controller| {
                        complete(|app| {
                            status?;
                            let controller = controller.ok_or_else(|| Error::from(E_POINTER))?;
                            let browser = Browser::new(controller)?;
                            app.browser.set(browser).map_err(|_| Error::from(E_FAIL))?;
                            app.layout();
                            app.sync_visibility();
                            Ok(())
                        })
                    },
                ));
                environment.CreateCoreWebView2Controller(app.hwnd, &ready)
            })
        }));
    unsafe {
        options.SetAdditionalBrowserArguments(w!("--autoplay-policy=no-user-gesture-required --disable-features=HardwareMediaKeyHandling"))?;
        CreateCoreWebView2EnvironmentWithOptions(
            PCWSTR::null(),
            &HSTRING::from(profile()?.as_os_str()),
            &options,
            &created,
        )
    }
}

pub struct Browser {
    controller: ICoreWebView2Controller,
    core: ICoreWebView2_8,
    revision: Cell<u64>,
    bounds: Cell<RECT>,
    pending: Cell<bool>,
    suspended: Cell<bool>,
}

impl Drop for Browser {
    fn drop(&mut self) {
        unsafe {
            let _ = self.controller.Close();
        }
    }
}

impl Browser {
    fn new(controller: ICoreWebView2Controller) -> Result<Self> {
        let core: ICoreWebView2_8 = unsafe { controller.CoreWebView2()?.cast()? };
        let browser = Self {
            controller,
            core,
            revision: Cell::new(0),
            bounds: Cell::default(),
            pending: Cell::new(false),
            suspended: Cell::new(false),
        };
        browser.configure()?;
        Ok(browser)
    }

    fn configure(&self) -> Result<()> {
        let core = &self.core;
        let mut token = 0;
        unsafe {
            let settings: ICoreWebView2Settings3 = core.Settings()?.cast()?;
            settings.SetIsStatusBarEnabled(false)?;
            settings.SetIsZoomControlEnabled(false)?;
            settings.SetAreDevToolsEnabled(false)?;
            settings.SetAreBrowserAcceleratorKeysEnabled(false)?;
            core.add_PermissionRequested(
                &PermissionRequestedEventHandler::create(Box::new(|_, args| {
                    if let Some(args) = args {
                        args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)?;
                        args.cast::<ICoreWebView2PermissionRequestedEventArgs2>()?
                            .SetHandled(true)?;
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            core.add_DownloadStarting(
                &DownloadStartingEventHandler::create(Box::new(|_, args| {
                    if let Some(args) = args {
                        args.SetCancel(true)?;
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            core.add_NavigationStarting(
                &NavigationStartingEventHandler::create(Box::new(|_, args| {
                    if let Some(args) = args {
                        let mut uri = PWSTR::null();
                        let valid = args.Uri(&mut uri).is_ok() && allowed(&take_pwstr(uri));
                        args.SetCancel(!valid)?;
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            core.add_SourceChanged(
                &SourceChangedEventHandler::create(Box::new(|_, args| {
                    let (Some(app), Some(args)) = (current(), args) else {
                        return Ok(());
                    };
                    let Some(browser) = app.browser.get() else {
                        return Ok(());
                    };
                    let mut new_document = BOOL::default();
                    args.IsNewDocument(&mut new_document)?;
                    if new_document.as_bool() {
                        // Invalidate queued reports only when the old document is replaced.
                        // A canceled navigation or hash change keeps its original script.
                        browser.revision.set(browser.revision.get() + 1);
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            core.add_NewWindowRequested(
                &NewWindowRequestedEventHandler::create(Box::new(|sender, args| {
                    if let Some(args) = args {
                        args.SetHandled(true)?;
                        let mut uri = PWSTR::null();
                        args.Uri(&mut uri)?;
                        let url = take_pwstr(uri);
                        if let Some(core) = sender.filter(|_| allowed(&url)) {
                            core.Navigate(&HSTRING::from(url))?;
                        }
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            core.add_DOMContentLoaded(
                &DOMContentLoadedEventHandler::create(Box::new(|_, _| {
                    complete(|app| {
                        if let Some(browser) = app.browser.get() {
                            app.fallback_active.set(false);
                            browser.send_state(app)?;
                        }
                        Ok(())
                    })
                })),
                &mut token,
            )?;
            core.add_NavigationCompleted(
                &NavigationCompletedEventHandler::create(Box::new(|_, args| {
                    if let (Some(app), Some(args)) = (current(), args) {
                        let mut success = BOOL::default();
                        let mut status = COREWEBVIEW2_WEB_ERROR_STATUS_UNKNOWN;
                        args.IsSuccess(&mut success)?;
                        args.WebErrorStatus(&mut status)?;
                        if status != COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED {
                            app.navigation_finished(success.as_bool());
                            if !success.as_bool() {
                                app.live_changed(false);
                            }
                            #[cfg(feature = "benchmark")]
                            if crate::benchmark::douyin_smoke() {
                                crate::benchmark::record(&format!(
                                    "navigation:{}:{}",
                                    success.as_bool(),
                                    status.0
                                ));
                            }
                        }
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            core.add_WebMessageReceived(
                &WebMessageReceivedEventHandler::create(Box::new(|_, args| {
                    let (Some(app), Some(args)) = (current(), args) else {
                        return Ok(());
                    };
                    let mut text = PWSTR::null();
                    args.Source(&mut text)?;
                    if !allowed(&take_pwstr(text)) {
                        return Ok(());
                    }
                    let mut message = PWSTR::null();
                    if args.TryGetWebMessageAsString(&mut message).is_err() {
                        return Ok(());
                    }
                    let message = take_pwstr(message);
                    #[cfg(feature = "benchmark")]
                    if crate::benchmark::fixture() && message.starts_with("bench:") {
                        crate::benchmark::record(&message);
                    }
                    let Some((event, revision)) = message.rsplit_once(':') else {
                        return Ok(());
                    };
                    let Some(browser) = app.browser.get() else {
                        return Ok(());
                    };
                    if !app.page_visible() || revision.parse::<u64>() != Ok(browser.revision.get())
                    {
                        return Ok(());
                    }
                    match event {
                        "boniu:fallback" if app.clean_active() => app.fallback(),
                        "boniu:live" => app.live_changed(true),
                        "boniu:feed" => app.live_changed(false),
                        _ => {}
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            let installed = AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(
                |status, _| {
                    complete(|app| {
                        status?;
                        let browser = app.browser.get().ok_or_else(|| Error::from(E_POINTER))?;
                        browser.navigate()?;
                        app.browser_ready();
                        Ok(())
                    })
                },
            ));
            core.AddScriptToExecuteOnDocumentCreated(
                &HSTRING::from(include_str!("page.js")),
                &installed,
            )
        }
    }

    fn navigate(&self) -> Result<()> {
        #[cfg(feature = "benchmark")]
        if let Some(path) = crate::benchmark::directory().filter(|_| crate::benchmark::fixture()) {
            let html = std::fs::read_to_string(path.join("fixture.html"))
                .map_err(|error| Error::new(E_FAIL, error.to_string()))?;
            return unsafe { self.core.NavigateToString(&HSTRING::from(html)) };
        }
        unsafe {
            self.core
                .Navigate(w!("https://www.douyin.com/?recommend=1"))
        }
    }

    #[cfg(feature = "benchmark")]
    pub fn sample_page(&self) -> Result<()> {
        let callback =
            webview2_com::ExecuteScriptCompletedHandler::create(Box::new(|status, result| {
                status?;
                crate::benchmark::record(&format!("page:{result}"));
                Ok(())
            }));
        unsafe {
            self.core.ExecuteScript(
                &HSTRING::from(include_str!("../bench/sample.js")),
                &callback,
            )
        }
    }

    pub fn reload(&self) -> Result<()> {
        unsafe { self.core.Reload() }
    }

    pub fn back(&self) -> Result<()> {
        let mut can_go_back = BOOL::default();
        unsafe {
            self.core.CanGoBack(&mut can_go_back)?;
            if can_go_back.as_bool() {
                self.core.GoBack()?;
            }
        }
        Ok(())
    }

    pub fn clear_data(&self) -> Result<()> {
        let cleared = ClearBrowsingDataCompletedHandler::create(Box::new(|status| {
            if let Some(app) = current() {
                let result = status.and_then(|_| {
                    let browser = app.browser.get().ok_or_else(|| Error::from(E_POINTER))?;
                    browser.resume()?;
                    browser.navigate()?;
                    app.sync_visibility();
                    Ok(())
                });
                app.data_cleared(result.is_ok());
            }
            Ok(())
        }));
        unsafe {
            let profile: ICoreWebView2Profile2 =
                self.core.cast::<ICoreWebView2_13>()?.Profile()?.cast()?;
            profile.ClearBrowsingDataAll(&cleared)
        }
    }

    pub fn resize(&self, bounds: RECT, width: i32) -> Result<()> {
        if self.bounds.get() != bounds {
            let zoom = ((width as f64 / 726.0).clamp(0.44, 1.0) * 100.0).round() / 100.0;
            unsafe {
                self.controller.SetBoundsAndZoomFactor(bounds, zoom)?;
            }
            #[cfg(feature = "benchmark")]
            if crate::benchmark::douyin_smoke() {
                let mut actual = RECT::default();
                let mut actual_zoom = 0.0;
                unsafe {
                    self.controller.Bounds(&mut actual)?;
                    self.controller.ZoomFactor(&mut actual_zoom)?;
                }
                if actual != bounds || (actual_zoom - zoom).abs() > 0.001 {
                    return Err(Error::new(E_FAIL, "WebView2 resize mismatch"));
                }
            }
            self.bounds.set(bounds);
        }
        Ok(())
    }

    pub fn moved(&self) {
        unsafe {
            let _ = self.controller.NotifyParentWindowPositionChanged();
        }
    }

    pub fn mute(&self, muted: bool) -> Result<()> {
        unsafe {
            self.core.SetIsMuted(muted)?;
        }
        #[cfg(feature = "benchmark")]
        if crate::benchmark::enabled() {
            let mut actual = BOOL::default();
            unsafe {
                self.core.IsMuted(&mut actual)?;
            }
            if actual.as_bool() != muted {
                return Err(Error::new(E_FAIL, "mute mismatch"));
            }
        }
        Ok(())
    }

    fn resume(&self) -> Result<()> {
        if self.suspended.get() {
            unsafe { self.core.Resume()? };
            self.suspended.set(false);
        }
        Ok(())
    }

    pub fn show(&self, app: &App) -> Result<()> {
        if !app.page_visible() {
            self.mute(true)?;
            self.send_state(app)?;
            return unsafe { self.controller.SetIsVisible(false) };
        }
        self.resume()?;
        unsafe { self.controller.SetIsVisible(true)? };
        let muted = app.config.borrow().muted;
        self.mute(muted)?;
        self.send_state(app)
    }

    pub fn send_state(&self, app: &App) -> Result<()> {
        if self.suspended.get() {
            return Ok(());
        }
        let next = self.revision.get() + 1;
        self.revision.set(next);
        let state = {
            let config = app.config.borrow();
            format!(
                "{next},{},{},{},{},{},{}",
                app.page_visible(),
                app.clean_active(),
                config.hide_left_nav,
                config.hide_top_bar,
                config.hide_right_bar,
                app.fallback_active.get(),
            )
        };
        unsafe { self.core.PostWebMessageAsString(&HSTRING::from(state)) }
    }

    pub fn suspend(&self, app: &App) {
        if app.page_visible() || self.suspended.get() || self.pending.replace(true) {
            return;
        }
        let revision = self.revision.get();
        let callback = TrySuspendCompletedHandler::create(Box::new(move |status, succeeded| {
            complete(|app| {
                let Some(browser) = app.browser.get() else {
                    return Ok(());
                };
                browser.pending.set(false);
                if status.is_ok() && succeeded {
                    if app.page_visible() || revision != browser.revision.get() {
                        unsafe {
                            browser.core.Resume()?;
                        }
                        browser.send_state(app)?;
                    } else {
                        browser.suspended.set(true);
                        #[cfg(feature = "benchmark")]
                        crate::benchmark::record("suspended");
                        return Ok(());
                    }
                }
                app.retry_suspend();
                Ok(())
            })
        }));
        if unsafe { self.core.TrySuspend(&callback) }.is_err() {
            self.pending.set(false);
            app.retry_suspend();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::douyin_url;

    #[test]
    fn only_douyin_https_navigation() {
        for url in [
            "https://douyin.com",
            "https://WWW.DOUYIN.COM/?recommend=1",
            "https://live.douyin.com/123",
        ] {
            assert!(douyin_url(url), "{url}");
        }
        for url in [
            "about:blank",
            "data:text/html,ok",
            "file:///douyin.com",
            "http://douyin.com",
            "https://notdouyin.com",
            "https://douyin.com.example.com",
            "https://douyin.com@example.com",
        ] {
            assert!(!douyin_url(url), "{url}");
        }
    }
}
