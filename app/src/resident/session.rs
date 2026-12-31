//! Handle session actions on the serial owner.
use super::*;
impl State {
    pub(super) fn session_action(&mut self, cmd: Action, v: &Value) -> Res<()> {
        match cmd {
            Action::OcrReady if self.record.is_none() => {
                let result = self.idx.collect(&self.db);
                self.advance_backfill();
                result?;
            }
            Action::Start => {
                self.life.started = true;
                self.refresh_notices(None);
                self.check_disk();
                self.check_ocr();
                self.waiting();
                if !self.life.paused && !self.life.locked && !self.life.shown {
                    self.request(false);
                }
                if !self.picking && !self.border.awaiting() {
                    border_notice(0);
                }
                self.tray()
            }
            Action::Consent => {
                let serial = v["serial"].as_u64().ok_or("授权序号无效")? as u32;
                let status = v["status"].as_i64().ok_or("授权状态无效")? as i32;
                if self.picking && serial == 0 {
                    self.picking = false;
                    border_notice(0);
                    self.life.paused = true;
                    if !self.life.locked && matches!(status, 2 | 3) {
                        self.switch(status)?;
                        self.life.paused = false;
                    }
                    self.notices.pause = crate::notice::Pause(self.life.paused as i64);
                    self.refresh_notices(None);
                    self.db.set_option(1, self.life.paused as _)?;
                    self.waiting();
                    self.tray();
                    return self.timeline();
                }
                if self.border.finish(serial, status) {
                    self.retry = Instant::now();
                    {
                        border_notice(match status {
                            ALLOWED if self.announce_grant => 1,
                            ALLOWED => 0,
                            KEEP => 2,
                            _ => 3,
                        })
                    }
                    self.save_border()?;
                    self.timeline()?;
                }
            }
            Action::Show if !self.life.locked => {
                PAGE.store(v["page"].as_u64().unwrap_or_default(), Ordering::Relaxed);
                self.life.shown = true;
                if !self.life.paused {
                    self.interrupt(1)
                }
                // Overlap the indexed timeline read with composition startup.
                // Release the prepared data on hide, lock or any timeline mutation.
                self.opening = self.read_timeline().ok();
            }
            Action::DisplayChanged if self.life.ready() => {
                // Windows broadcasts several events for one dock/undock.
                // Drop stale adapters once and wait for the final layout.
                if self.record.is_some() {
                    self.interrupt(10);
                }
                self.retry = Instant::now() + Duration::from_millis(350);
            }
            Action::Lock => {
                self.opening = None;
                self.pending_dir = None;
                self.armed = false;
                self.life.locked = true;
                self.interrupt(3);
                self.replay = None
            }
            Action::Unlock => {
                self.life.locked = false;
                self.waiting();
                self.retry = Instant::now()
            }
            Action::Hide => {
                self.opening = None;
                self.idx.reset();
                self.pending_dir = None;
                self.life.shown = false;
                self.replay = None;
                if std::mem::take(&mut self.armed)
                    && self.life.started
                    && !self.life.paused
                    && !self.life.locked
                    && !cancelled()
                {
                    self.laboratory();
                }
                self.waiting();
                self.retry = Instant::now()
            }
            Action::Pause if v.get("minutes").is_some() => {
                let pause = v["minutes"]
                    .as_i64()
                    .and_then(|m| crate::notice::Pause::timed(now(), m))
                    .ok_or("请选择暂停时长")?;
                if self.backend == 0
                    || self.picking
                    || self.life.locked
                    || (self.life.paused && self.notices.pause.deadline().is_none())
                {
                    return Err("请先确认记录方式并恢复记录".into());
                }
                self.set_pause(pause)?;
            }
            Action::Pause if self.backend == 0 => {
                // Resume opens the welcome page. Stay paused until its native
                // callback arrives, including if the picker fails or is closed.
                self.armed = false;
                self.life.paused = true;
                self.notices.pause = crate::notice::Pause(1);
                self.refresh_notices(None);
                self.tray();
                self.db.set_option(1, 1)?;
                if self.life.started && !self.life.locked && !self.picking {
                    self.request(false);
                }
            }
            Action::Pause => {
                // A menu can stay open across the deadline. An explicit resume
                // must remain a resume even if the timer already fired.
                let paused = v["paused"].as_bool().unwrap_or(!self.life.paused);
                self.set_pause(crate::notice::Pause(i64::from(paused)))?;
            }
            Action::Privacy
                if !self.life.locked
                    && (!self.life.started || self.life.shown || self.picking)
                    && self.record.is_none()
                    && self.path.to_str() != Some(":memory:") =>
            {
                if crate::privacy::edit(&self.root)? {
                    self.idx.reset();
                    self.opening = None;
                    let page = v["page"]
                        .as_u64()
                        .unwrap_or_else(|| PAGE.load(Ordering::Acquire));
                    post_to(
                        json!({"type":"privacy","excluded":crate::privacy::rules()?}),
                        page as u32,
                    );
                }
            }
            Action::ChatStore if !self.life.locked && (self.life.shown || v["op"] == "draft") => {
                if self.path.to_str() != Some(":memory:") {
                    let page = PAGE.load(Ordering::Acquire) as u32;
                    let ticket = ask_epoch().load(Ordering::Acquire);
                    crate::ask::store(&self.path, v.clone(), ticket, move |r| {
                        if r.get("active").is_some() {
                            post_event(
                                AppEvent::Restore {
                                    epoch: ask_epoch().clone(),
                                    ticket,
                                    value: r,
                                },
                                page,
                            );
                        } else {
                            post_to(r, page)
                        }
                    });
                }
            }
            _ => (),
        }
        Ok(())
    }
}
