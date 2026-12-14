use super::*;
use geometry::{contains, work_area};

impl App {
    pub(super) fn arm_pointer_timer(&self) {
        let config = self.config.borrow();
        let docked = self.dock_side.get().is_some();
        let watch_leave = config.auto_hide && !config.edge_hide && self.hotkeys.available(0);
        let active = !self.settings_open.get() && !self.moving.get()
            && (docked || (self.visible.get() && watch_leave));
        unsafe {
            let _ = KillTimer(Some(self.hwnd), AUTOHIDE_TIMER);
            if active {
                let interval = if self.visible.get() { 40 } else { DOCK_POLL_MS };
                SetTimer(Some(self.hwnd), AUTOHIDE_TIMER, interval, None);
            }
        }
        self.leave_since.set(None);
    }

    pub(super) fn grace(&self) {
        self.grace_until.set(Instant::now() + Duration::from_millis(GRACE_MS));
        self.leave_since.set(None);
    }

    pub(super) fn current_bounds(&self) -> Option<RECT> {
        let mut bounds = RECT::default();
        unsafe { GetWindowRect(self.hwnd, &mut bounds).ok().map(|_| bounds) }
    }

    pub(super) fn remember(&self) {
        if unsafe { IsIconic(self.hwnd) }.as_bool() { return; }
        if let Some(bounds) = self.current_bounds() {
            self.mode.get().remember(&mut self.config.borrow_mut(), bounds);
            self.schedule_save();
        }
    }

    pub(super) fn resize_mode(&self) {
        let next = Mode::for_page(&self.config.borrow(), self.live.get());
        if next == self.mode.get() { return; }
        self.remember();
        self.mode.set(next);
        self.fit_window();
    }

    pub(super) fn fit_window(&self) {
        let Some(current) = self.current_bounds() else { return };
        let mut target = self.mode.get().target(&self.config.borrow(), current);
        if let Some(side) = self.dock_side.get() {
            target = side.anchor(target, work_area(target));
            self.dock_anchor.set(Some(target));
        }
        self.set_bounds(target);
        self.remember();
    }

    pub(super) fn set_bounds(&self, rect: RECT) {
        unsafe {
            let _ = SetWindowPos(self.hwnd, None, rect.left, rect.top,
                rect.right - rect.left, rect.bottom - rect.top, SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }

    pub(super) fn can_restore(&self) -> bool {
        self.hotkeys.available(0) || self.recovery.installed.get()
    }

    pub(super) fn undock(&self) {
        self.dock_side.set(None);
        self.dock_anchor.set(None);
        self.reveal_armed.set(false);
    }

    pub(super) fn restore(&self) {
        self.undock();
        self.show();
    }

    fn show(&self) {
        self.grace();
        let was_visible = self.visible.replace(true);
        unsafe {
            let _ = ShowWindow(self.hwnd, if benchmarking() { SW_SHOWNOACTIVATE } else { SW_SHOW });
            if !benchmarking() { let _ = SetForegroundWindow(self.hwnd); }
        }
        if !was_visible {
            self.layout();
            self.sync_visibility();
        }
        self.arm_pointer_timer();
    }

    pub(super) fn hide(&self) {
        self.undock();
        self.conceal();
    }

    fn conceal(&self) {
        if self.recovery.menu_open.get() { unsafe { let _ = EndMenu(); } }
        if self.visible.replace(false) {
            // Hide the native window before touching COM or waiting on the page.
            unsafe { let _ = ShowWindow(self.hwnd, SW_HIDE); }
            if self.settings_open.take() { self.settings.reset(); }
            self.sync_visibility();
        }
        self.reveal_armed.set(false);
        self.arm_pointer_timer();
    }

    pub(super) fn dock_end(&self) {
        self.moving.set(false);
        self.undock();
        self.arm_pointer_timer();
        self.remember();
        if !self.visible.get() || !self.config.borrow().edge_hide || self.mode.get() == Mode::Mini
            || self.settings_open.get() || !self.can_restore() { return; }
        let Some(bounds) = self.current_bounds() else { return };
        let area = work_area(bounds);
        let Some(side) = Side::near(bounds, area, self.toolbar.scale(SNAP_DISTANCE)) else { return };
        let anchor = side.anchor(bounds, area);
        self.dock_side.set(Some(side));
        self.dock_anchor.set(Some(anchor));
        self.set_bounds(anchor);
        self.conceal();
    }

    pub(super) fn pointer_tick(&self) {
        if self.recovery.menu_open.get() || self.settings_open.get() || self.moving.get()
            || self.toolbar.capture_active() || [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON, VK_XBUTTON1, VK_XBUTTON2]
                .iter().any(|key| unsafe { GetAsyncKeyState(key.0 as i32) } < 0) {
            self.leave_since.set(None);
            return;
        }
        let mut cursor = POINT::default();
        if unsafe { GetCursorPos(&mut cursor) }.is_err() { return; }
        self.pointer_at(cursor, Instant::now());
    }

    fn pointer_at(&self, cursor: POINT, now: Instant) {
        let docked = self.dock_side.get().zip(self.dock_anchor.get());
        if !self.visible.get() {
            let Some((side, anchor)) = docked else { return };
            let zone = side.zone(anchor, work_area(anchor), self.toolbar.scale(REVEAL_BAND), self.toolbar.scale(REVEAL_PADDING));
            if !contains(zone, cursor, 0) { self.reveal_armed.set(true); }
            else if self.reveal_armed.get() { self.show(); }
            return;
        }
        let delay = if docked.is_some() {
            DOCK_LEAVE_MS
        } else {
            let config = self.config.borrow();
            if config.edge_hide || !config.auto_hide || !self.hotkeys.available(0) || now < self.grace_until.get() { return; }
            u64::from(config.delay_ms)
        };
        let Some(bounds) = self.current_bounds() else { return };
        if contains(bounds, cursor, self.toolbar.scale(OUTSIDE_MARGIN)) {
            self.leave_since.set(None);
            return;
        }
        if let Some(started) = self.leave_since.get() {
            if now.saturating_duration_since(started) >= Duration::from_millis(delay) && self.can_restore() {
                self.conceal();
            }
        } else {
            self.leave_since.set(Some(now));
        }
    }

    pub(super) fn deactivate(&self) {
        if self.config.borrow().hide_inactive && self.visible.get() && self.can_restore()
            && !self.recovery.menu_open.get() && !self.moving.get() && self.settings.capture.get().is_none() {
            self.hide();
        }
    }
}
