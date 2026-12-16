use super::*;
use geometry::{contains, work_area};

impl App {
    fn poll_pointer(&self, interval: u32) {
        if self.pointer_interval.get() == interval { return; }
        unsafe {
            if interval == 0 {
                let _ = KillTimer(Some(self.hwnd), AUTOHIDE_TIMER);
            } else if SetTimer(Some(self.hwnd), AUTOHIDE_TIMER, interval, None) == 0 {
                return;
            }
        }
        self.pointer_interval.set(interval);
    }

    pub(super) fn arm_pointer_timer(&self) {
        let config = self.config.borrow();
        let docked = self.dock_side.get().is_some();
        let watch_leave = config.auto_hide && !config.edge_hide && self.hotkeys.available(0);
        let active = !self.settings_open.get() && !self.moving.get()
            && (docked || (self.visible.get() && watch_leave));
        self.poll_pointer(if active { 32 } else { 0 });
        self.leave_since.set(None);
        self.reveal_since.set(None);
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
        let target = self.mode.get().target(&self.config.borrow(), current);
        self.place_window(target);
    }

    fn place_window(&self, mut target: RECT) {
        let dock = self.dock_side.get().filter(|_| !self.moving.get());
        if let Some(side) = dock {
            target = side.anchor(target, work_area(target));
        }
        self.set_bounds(target);
        if dock.is_some() {
            self.dock_anchor.set(self.current_bounds().or(Some(target)));
            self.reveal_since.set(None);
        }
        if !self.moving.get() { self.remember(); }
    }

    pub(super) fn dpi_changed(&self, suggested: RECT) {
        let target = if self.moving.get() { suggested } else { self.mode.get().constrain(suggested) };
        self.place_window(target);
    }

    pub(super) fn display_changed(&self) {
        if self.moving.get() || self.applying_bounds.get() { return; }
        self.fit_window();
        self.layout();
        self.arm_pointer_timer();
    }

    pub(super) fn reset_position(&self) {
        let Some(current) = self.current_bounds() else { return };
        self.undock();
        let target = self.mode.get().centered(current);
        self.place_window(target);
        self.grace();
        self.arm_pointer_timer();
        if self.settings_open.get() {
            let notice = if self.current_bounds() == Some(target) { "窗口已移到主屏幕中央" }
                else { "窗口位置恢复失败，请重试" };
            self.settings.notice(notice);
            self.redraw();
        }
    }

    fn set_bounds(&self, rect: RECT) {
        if self.current_bounds() == Some(rect) || self.applying_bounds.replace(true) { return; }
        unsafe {
            let _ = SetWindowPos(self.hwnd, None, rect.left, rect.top,
                rect.right - rect.left, rect.bottom - rect.top, SWP_NOZORDER | SWP_NOACTIVATE);
        }
        self.applying_bounds.set(false);
    }

    pub(super) fn can_restore(&self) -> bool {
        self.hotkeys.available(0) || self.recovery.installed.get()
    }

    pub(super) fn undock(&self) {
        self.dock_side.set(None);
        self.dock_anchor.set(None);
        self.reveal_armed.set(false);
        self.reveal_since.set(None);
    }

    pub(super) fn restore(&self) {
        self.undock();
        if let Some(bounds) = self.current_bounds() {
            let area = work_area(bounds);
            if bounds.right <= area.left || bounds.left >= area.right || bounds.top < area.top
                || bounds.top + self.toolbar.height() > area.bottom {
                self.place_window(self.mode.get().constrain(bounds));
            }
        }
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
            self.toolbar.hide_hint();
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
        // A delayed live/feed notification must not resize a window mid-drag.
        if self.mode.get() != Mode::for_page(&self.config.borrow(), self.live.get()) {
            self.resize_mode();
            return;
        }
        self.remember();
        if !self.visible.get() || !self.config.borrow().edge_hide || self.mode.get() == Mode::Mini
            || self.settings_open.get() || !self.can_restore() { return; }
        let Some(bounds) = self.current_bounds() else { return };
        let area = work_area(bounds);
        if Side::crossing(bounds, area) { return; }
        let Some(side) = Side::near(bounds, area, self.toolbar.scale(SNAP_DISTANCE)) else { return };
        self.dock_side.set(Some(side));
        self.place_window(bounds);
        self.conceal();
    }

    pub(super) fn pointer_tick(&self) {
        if self.pointer_interval.get() == 0 { return; }
        if self.recovery.menu_open.get() || self.settings_open.get() || self.moving.get()
            || self.toolbar.capture_active() || [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON, VK_XBUTTON1, VK_XBUTTON2]
                .iter().any(|key| unsafe { GetAsyncKeyState(key.0 as i32) } < 0) {
            self.leave_since.set(None);
            self.reveal_since.set(None);
            self.poll_pointer(60);
            return;
        }
        let mut cursor = POINT::default();
        if unsafe { GetCursorPos(&mut cursor) }.is_err() {
            self.reveal_since.set(None);
            self.leave_since.set(None);
            self.poll_pointer(120);
            return;
        }
        self.pointer_at(cursor, Instant::now());
    }

    fn pointer_at(&self, cursor: POINT, now: Instant) {
        let docked = self.dock_side.get().zip(self.dock_anchor.get());
        if !self.visible.get() {
            let Some((side, anchor)) = docked else { return };
            self.watch_edge(side, anchor, cursor, now);
            return;
        }
        let delay = if docked.is_some() {
            DOCK_LEAVE_MS
        } else {
            let config = self.config.borrow();
            if config.edge_hide || !config.auto_hide || !self.hotkeys.available(0) { return; }
            if now < self.grace_until.get() {
                self.poll_pointer(100);
                return;
            }
            u64::from(config.delay_ms)
        };
        let Some(bounds) = self.current_bounds() else { return };
        if contains(bounds, cursor, self.toolbar.scale(OUTSIDE_MARGIN)) {
            self.leave_since.set(None);
            let inside = contains(bounds, cursor, -self.toolbar.scale(48));
            self.poll_pointer(if inside { (delay / 2).clamp(30, 80) as u32 } else { 20 });
            return;
        }
        let started = self.leave_since.get().unwrap_or(now);
        self.leave_since.set(Some(started));
        let elapsed = now.saturating_duration_since(started).as_millis() as u64;
        if elapsed >= delay {
            if self.can_restore() { self.conceal(); } else { self.poll_pointer(100); }
        } else {
            self.poll_pointer((delay - elapsed).clamp(10, 40) as u32);
        }
    }

    fn watch_edge(&self, side: Side, anchor: RECT, cursor: POINT, now: Instant) {
        // Far from the edge, skip monitor queries and wake the UI thread less often.
        let edge = if side == Side::Left { anchor.left } else { anchor.right };
        if (cursor.x - edge).abs() > self.toolbar.scale(96) {
            self.reveal_since.set(None);
            self.reveal_armed.set(true);
            self.poll_pointer(100);
            return;
        }
        let area = work_area(anchor);
        let zone = side.zone(anchor, area, self.toolbar.scale(REVEAL_BAND), self.toolbar.scale(REVEAL_PADDING));
        if !contains(zone, cursor, 0) {
            self.reveal_since.set(None);
            self.reveal_armed.set(true);
            self.poll_pointer(32);
        } else if self.reveal_armed.get() {
            // Crossing between monitors should not bring a hidden window to the foreground.
            let dwell = if side.shared_edge(area, cursor.y) { 140 } else { 40 };
            let started = self.reveal_since.get().unwrap_or(now);
            self.reveal_since.set(Some(started));
            if now.duration_since(started) >= Duration::from_millis(dwell) {
                self.show();
            } else { self.poll_pointer(20); }
        } else { self.poll_pointer(60); }
    }

    pub(super) fn deactivate(&self) {
        if self.config.borrow().hide_inactive && self.visible.get() && self.can_restore()
            && !self.recovery.menu_open.get() && !self.moving.get() && self.settings.capture.get().is_none() {
            self.hide();
        }
    }
}
