//! Timers share the existing serial worker's wait deadline. Only this owner
//! changes persisted capture consent and unread state.
use super::*;
use crate::notice::{Alert, Fault, Pause, DISK_WARNING, HIT_ALERTS, QUIET};

impl State {
    pub(super) fn check_disk(&mut self) {
        use std::os::windows::ffi::OsStrExt;
        use windows::{core::PCWSTR, Win32::Storage::FileSystem::GetDiskFreeSpaceExW};
        let Some(parent) = self.path.parent().filter(|p| !p.as_os_str().is_empty()) else {
            return;
        };
        let wide: Vec<_> = parent.as_os_str().encode_wide().chain([0]).collect();
        let mut available = 0;
        if unsafe { GetDiskFreeSpaceExW(PCWSTR(wide.as_ptr()), Some(&mut available), None, None) }
            .is_ok()
        {
            self.disk_status(available);
        }
    }

    fn disk_status(&mut self, available: u64) {
        const KEY: &str = "历史库可用空间";

        let low = available < DISK_WARNING;
        self.diag[KEY] = json!(format!(
            "{}{} MiB",
            if low { "不足 1 GiB · " } else { "" },
            available >> 20
        ));
        let was_low = std::mem::replace(&mut self.low_disk, low);
        if low && !was_low {
            self.refresh_notices(Some(Alert::Health(Fault::Storage)));
        }
    }

    pub(super) fn check_ocr(&mut self) {
        if self.idx.enabled {
            if let Some(reason) = self.idx.take_fault() {
                self.diag["上次文字识别异常"] = json!(reason);
                self.refresh_notices(Some(Alert::Health(Fault::Ocr)));
            }
        }
    }

    pub(super) fn refresh_notices(&mut self, alert: Option<Alert>) {
        self.notices.unread = self.watch.unread();
        let alert = alert.filter(|_| {
            self.backend != 0 && !self.life.locked && !self.life.shown && !self.picking
        });
        post_event(AppEvent::Notice(self.notices, alert), 0);
    }
    pub(super) fn notice_settings(&mut self, v: &Value) -> Res<()> {
        let on = v["on"].as_bool().ok_or("无效的通知开关")?;
        let (key, setting) = match v["setting"].as_str() {
            Some("quiet") => (QUIET, &mut self.notices.quiet),
            Some("hits") => (HIT_ALERTS, &mut self.notices.alerts),
            _ => return Err("无效的通知设置".into()),
        };
        self.db.set_option(key, i64::from(on))?;
        *setting = on;
        self.refresh_notices(None);
        Ok(())
    }

    pub(super) fn set_pause(&mut self, pause: Pause) -> Res<()> {
        self.persist_pause(pause)?;
        let pausing = pause.0 != 0;
        self.timeline()?;
        if self.life.shown && !self.life.locked {
            post(
                json!({"message":if pause.deadline().is_some() {"已定时暂停，可从托盘提前恢复"} else if pausing {"已暂停记录"}else{"返回桌面后继续记录"}}),
            );
        }
        Ok(())
    }

    fn persist_pause(&mut self, pause: Pause) -> Res<()> {
        self.armed = false;
        // Stop on a failed write in either direction. Publish the warning
        // after the tray update so a pause can't dismiss its own warning.
        let saved = self.db.set_option(1, pause.0);
        let current = if saved.is_ok() { pause } else { Pause(1) };
        self.life.paused = current.0 != 0;
        self.notices.pause = current;
        if self.life.paused {
            self.interrupt(2);
        } else {
            self.waiting();
            self.tray();
        }
        if let Err(reason) = &saved {
            self.diag["暂停设置异常"] = json!(reason);
        } else if let Some(d) = self.diag.as_object_mut() {
            d.remove("暂停设置异常");
        }
        self.refresh_notices(saved.is_err().then_some(Alert::Health(Fault::Pause)));
        self.retry = Instant::now();
        saved
    }

    pub(super) fn expire_pause(&mut self, at: i64) {
        if !self.notices.pause.deadline().is_some_and(|t| t <= at) {
            return;
        }
        if self.backend == 0 || self.picking {
            self.notices.pause = Pause(1);
            self.refresh_notices(None);
            return;
        }
        // Expiry never changes lock, display, privacy, or picker state. The
        // regular work path must still pass every gate before opening capture.
        // A full timeline invalidates search results, playback and active
        // windows. Only update the status and the not-yet-presented snapshot.
        if self.persist_pause(Pause(0)).is_ok() {
            if let Some(opening) = self.opening.as_mut() {
                opening["paused"] = false.into();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pause_deadline_is_replaceable_and_never_undoes_manual_pause_or_lock() {
        let mut s = State::new(":memory:".into()).unwrap();
        assert!(s.control(&json!({"cmd":"pause","minutes":3})).is_err());
        s.backend = 3;
        s.control(&json!({"cmd":"pause","minutes":5})).unwrap();
        let first = s.db.option(1, 0).unwrap();
        s.control(&json!({"cmd":"pause","minutes":15})).unwrap();
        s.expire_pause(first);
        assert!(s.life.paused);
        let next = s.db.option(1, 0).unwrap();
        s.control(&json!({"cmd":"pause","paused":false})).unwrap();
        assert!(!s.life.paused);
        s.control(&json!({"cmd":"pause"})).unwrap();
        s.expire_pause(next);
        assert!(s.life.paused);
        assert_eq!(s.db.option(1, 0).unwrap(), 1);
        assert!(s.control(&json!({"cmd":"pause","minutes":5})).is_err());
        s.control(&json!({"cmd":"pause"})).unwrap();
        s.control(&json!({"cmd":"pause","minutes":30})).unwrap();
        s.life.locked = true;
        s.expire_pause(s.db.option(1, 0).unwrap());
        assert!(s.life.locked && !s.life.paused && !s.life.ready());
        assert_eq!(s.db.option(1, 1).unwrap(), 0);
    }

    #[test]
    fn disk_check_and_preferences_use_real_storage_and_respect_locks() {
        let mut s = State::new(":memory:".into()).unwrap();
        s.disk_status(DISK_WARNING - 1);
        assert!(s.low_disk);
        s.disk_status(DISK_WARNING);
        assert!(!s.low_disk);
        assert!(!s.notices.quiet && !s.notices.alerts);
        s.control(&json!({"cmd":"notice","setting":"hits","on":true}))
            .unwrap();
        s.control(&json!({"cmd":"notice","setting":"quiet","on":true}))
            .unwrap();
        assert_eq!(s.db.option(HIT_ALERTS, 0).unwrap(), 1);
        s.life.locked = true;
        s.control(&json!({"cmd":"notice","setting":"quiet","on":false}))
            .unwrap();
        assert_eq!(s.db.option(QUIET, 0).unwrap(), 1);
        assert!(s.notices.quiet && s.notices.alerts);
    }

    #[test]
    fn expiry_preserves_the_opening_window_and_failed_resume_stays_paused() {
        let mut s = State::new(":memory:".into()).unwrap();
        s.backend = 3;
        s.control(&json!({"cmd":"pause","minutes":5})).unwrap();
        s.life.shown = true;
        s.opening = Some(json!({"paused":true,"windowId":32}));
        s.expire_pause(s.notices.pause.0);
        assert_eq!(s.opening, Some(json!({"paused":false,"windowId":32})));
        assert!(!s.life.ready());
        s.life.shown = false;
        s.control(&json!({"cmd":"pause","minutes":5})).unwrap();
        s.db.db.exec("PRAGMA query_only=ON", &[]).unwrap();
        s.expire_pause(s.notices.pause.0);
        assert!(s.life.paused && s.notices.pause == Pause(1));
        assert!(s.diag["暂停设置异常"].is_string());
        assert!(s.control(&json!({"cmd":"pause","paused":false})).is_err());
        assert!(s.life.paused);
        s.db.db.exec("PRAGMA query_only=OFF", &[]).unwrap();
        s.control(&json!({"cmd":"pause","paused":false})).unwrap();
        assert!(!s.life.paused && s.diag["暂停设置异常"].is_null());
    }
}
