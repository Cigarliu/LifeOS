//! Consent, encoder lifetime, late packets and maintenance deadlines.
use super::*;
use crate::notice::{Alert, Fault};
impl State {
    pub(super) fn tray(&self) {
        update_tray(self.life.paused, self.tray_issue());
    }
    fn tray_issue(&self) -> &str {
        // Manual pause may suppress a transient encoder fault. It must not
        // reveal previously hidden unread counts while privacy is blocking.
        if self.life.paused && self.error != crate::privacy::BLOCKED {
            ""
        } else {
            &self.error
        }
    }
    pub(super) fn interrupt(&mut self, reason: i64) {
        // Opening Rewind stops the source. Retain prior approved ticks for Ask.
        if reason != 1 {
            crate::continuity::clear();
        }
        memory::revoke();
        self.watch.interrupt();
        if reason != 1 {
            self.idx.reset();
        }
        if reason != 4 {
            self.health.interrupted();
        }
        let at = now();
        let mut gap_at = at;
        let mut recorded = self.record.as_ref().is_some_and(Recorder::any_committed);
        if let Some(session) = self.record.as_ref() {
            gap_at = session.gap_start(at);
        }
        if reason == 8 {
            if let Some(session) = self.record.take() {
                // No drain, new picture or OCR commit on a blocked pair.
                if let Err(e) = session.privacy_cut(&self.db, gap_at) {
                    self.diag["隐私截断异常"] = json!(e);
                }
            }
        }
        if let Some(mut session) = self.record.take() {
            if let Err(e) = session.finish(&self.db, &mut self.diag) {
                // A partial round also fails the final count check. Preserve
                // the device or storage failure that interrupted that round.
                if reason == 4 && !self.error.is_empty() {
                    self.error.push_str(" · ");
                    self.error.push_str(&e);
                } else {
                    self.error = e;
                }
            }
            recorded |= session.any_committed();
        }
        if self.life.started {
            if let Err(e) = self.db.mark_stop(gap_at, reason, recorded) {
                self.error = e;
            }
        }
        self.tray()
    }
    pub(super) fn waiting(&mut self) {
        if self.life.started && self.record.is_none() {
            let reason = self.life.wait_reason();
            if let Err(e) = self.db.mark_stop(now(), reason, false) {
                self.error = e;
            }
        }
    }
    pub(super) fn switch(&mut self, path: i32) -> Res<()> {
        if !(1..=3).contains(&path) || self.border.awaiting() {
            return Err("请选择可用的采集方式".into());
        }
        self.db.set_option(7, path as i64)?;
        if path != 3 && (self.backend == 0 || self.border.saved() == 0) {
            self.border.keep();
            self.save_border()?;
        }
        self.border.screens = [0; 2];
        self.backend = path;
        if self.error != crate::privacy::BLOCKED {
            self.error.clear();
        }
        self.retry = Instant::now();
        for k in [
            "采集",
            "采集统计 1",
            "采集统计 2",
            "采集内存",
            "采集核对",
            "资源复用",
            "后台 CPU",
            "采集线程累计 CPU",
            "屏幕 1",
            "屏幕 2",
            "编码格式",
            "WGC 最小间隔",
            "本段平均 CPU",
            "采样提交 P95",
            "本段时长",
            "提交 / 复用",
            "本段视频净量",
            "工作集 / 显存峰值",
            "编码引擎采样峰值",
        ] {
            self.diag.as_object_mut().unwrap().remove(k);
        }
        Ok(())
    }
    pub(super) fn save_border(&self) -> Res<()> {
        self.db
            .set_option(Border::key(self.border.packaged), self.border.saved())
    }
    pub(super) fn request(&mut self, manual: bool) {
        if self.backend == 0 {
            if !self.picking {
                self.picking = true;
                if request_border(0, 2) == 0 {
                    report_consent(0, 0)
                }
            }
            return;
        }
        if self.backend == 3 {
            return;
        }
        // A different package identity can have no saved decision. Keep the
        // system border until the user explicitly asks in this installation.
        if !manual && self.border.needs_choice() {
            self.border.keep();
            return;
        }
        if let Some((serial, ask)) = self.border.begin(manual) {
            self.announce_grant = ask;
            if request_border(serial, i32::from(ask)) == 0 {
                report_consent(serial, 0x80004005u32 as i32);
            }
        }
    }
    pub(super) fn work(&mut self) -> Res<()> {
        if let Some(session) = &mut self.record {
            session.cycle(&mut self.db, &mut self.idx, &mut self.diag, false)?;
            if self.health.observe(Instant::now(), session.has_video()) && !self.error.is_empty() {
                self.error.clear();
                self.tray();
            }
            Ok(())
        } else {
            INTERRUPT.store(false, Ordering::Release);
            crate::privacy::check().map_err(|_| crate::privacy::BLOCKED.to_string())?;
            // On clock rollback refuse to write overlapping time ranges.
            if self.db.recording_floor()? > now() {
                return Err("系统时间早于已有记录，等待时钟恢复".into());
            }
            let granted = self.border.granted();
            let result = Recorder::open(&mut self.diag, &mut self.border, self.backend);
            if granted && !self.border.granted() {
                self.save_border()?;
                border_notice(3);
            }
            let recorder = result?;
            self.watch.started(now(), recorder.displays());
            self.record = Some(recorder);
            Ok(())
        }
    }
    pub(super) fn maintain_history(&mut self) {
        if Instant::now() >= self.prune {
            self.check_disk();
            let labels = self
                .record
                .as_ref()
                .map(Recorder::pending_labels)
                .unwrap_or_default();
            let wait = match self.db.prune_recording(
                now(),
                self.retention.days,
                self.retention.gib,
                &labels,
            ) {
                Ok(more) => {
                    self.diag.as_object_mut().unwrap().remove("历史维护异常");
                    if more {
                        2
                    } else {
                        120
                    }
                }
                Err(e) => {
                    self.diag["历史维护异常"] = json!(e);
                    self.refresh_notices(Some(Alert::Health(Fault::History)));
                    30
                }
            };
            self.prune = Instant::now() + Duration::from_secs(wait);
        }
    }
    pub(super) fn maintain(&mut self, next_index: &mut Instant) {
        if cancelled()
            || !self
                .record
                .as_ref()
                .is_some_and(Recorder::maintenance_ready)
        {
            return;
        }
        if self.idx.enabled && self.life.ready() {
            self.check_ocr();
            let prior = self.watch.head();
            let failures = self.watch.failures();
            self.watch.tick(&self.db, &self.path, now());
            let head = self.watch.head();
            if head != prior || self.watch.failures() != failures {
                let alert = if head.0 > prior.0 {
                    Some(Alert::Hit(head.0))
                } else if self.watch.failures() != failures {
                    Some(Alert::Health(Fault::Watch))
                } else {
                    None
                };
                self.refresh_notices(alert);
            }
        }
        if self.life.ready() && self.path.to_str() != Some(":memory:") {
            self.memory.tick(&self.root, &self.path, &self.watch);
        }
        if Instant::now() >= self.prune {
            self.maintain_history();
        } else if self.idx.enabled && Instant::now() >= *next_index {
            let wait = match self.db.try_idle(|db| db.backfill(8)) {
                Ok(0) => 30000,
                Ok(_) => 500,
                Err(e) => {
                    self.diag["上次历史索引异常"] = json!(e);
                    self.refresh_notices(Some(Alert::Health(Fault::History)));
                    60000
                }
            };
            *next_index = Instant::now() + Duration::from_millis(wait);
        }
    }
}

#[test]
fn manual_pause_cannot_expose_the_badge_under_a_privacy_block() {
    let mut state = State::new(":memory:".into()).unwrap();
    state.life.paused = true;
    state.error = crate::privacy::BLOCKED.into();
    assert_eq!(state.tray_issue(), crate::privacy::BLOCKED);
    state.error = "encoder failure".into();
    assert!(state.tray_issue().is_empty());
}
