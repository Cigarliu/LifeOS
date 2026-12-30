//! Handle settings actions on the serial owner.
use super::*;
impl State {
    pub(super) fn settings_action(&mut self, cmd: Action, v: &Value) -> Res<()> {
        match cmd {
            Action::LabRun => {
                if !self.life.started
                    || self.life.paused
                    || self.backend == 0
                    || self.picking
                    || self.border.awaiting()
                {
                    return Err("请先确认记录方式并恢复记录".into());
                }
                INTERRUPT.store(false, Ordering::Release);
                self.armed = true;
                post(json!({"type":"beginLab"}));
            }
            Action::LabOpen => {
                if let Some(path) = &self.report {
                    lab::view(path)?;
                    post(json!({"type":"beginLab"}))
                }
            }
            Action::Startup => {
                let op = match v.get("enable") {
                    Some(Value::Bool(on)) => i32::from(*on),
                    None => -1,
                    _ => return Err("无效的启动选项".into()),
                };
                let code = if self.path.to_str() == Some(":memory:") {
                    0
                } else {
                    unsafe { startup_setting(op) }
                };
                post(json!({"type":"startup","code":code}))
            }
            Action::Transparency if self.life.shown && !self.life.locked => {
                let level = v["value"]
                    .as_i64()
                    .filter(|v| (0..=35).contains(v))
                    .ok_or("无效的桌面透出比例")?;
                self.db.set_option(8, level)?;
                post(json!({"type":"transparency","value":level}));
            }
            Action::Retention => {
                let r = Retention::new(
                    v["days"].as_i64().unwrap_or(0),
                    v["gib"].as_i64().unwrap_or(0),
                )?;
                if (r.days < self.retention.days || r.gib < self.retention.gib)
                    && v["confirm"] != true
                {
                    return Err("请确认缩小历史保留范围".into());
                }
                r.save(&self.db)?;
                self.retention = r;
                self.replay = None;
                self.db.prune(now(), r.days, r.gib)?;
                self.timeline()?;
                post(json!({"message":"已更新历史保留范围"}))
            }
            Action::Folder
                if self.life.shown
                    && !self.life.locked
                    && self.path.to_str() != Some(":memory:") =>
            {
                let dir = PathBuf::from(v["dir"].as_str().ok_or("无效目录")?);
                post(json!({"type":"target","path":dir.join("history.db").to_string_lossy()}));
                self.pending_dir = Some(dir);
            }
            Action::MoveCancel => self.pending_dir = None,
            Action::MoveApproved if self.life.shown && !self.life.locked => {
                // Only the native picker supplies a target. A UI action can confirm
                // that choice once, never provide its own filesystem path.
                let dir = self.pending_dir.take().ok_or("请重新选择存储目录")?;
                self.replay = None;
                self.idx.collect(&self.db)?;
                self.idx.reset();
                post(json!({"type":"move","busy":true}));
                let result = crate::ask::with_archive(|| {
                    storage::relocate(&self.root, &mut self.path, &mut self.db, &dir)
                });
                let note = match result {
                    Ok(true) => "已迁移并验证本地历史".to_owned(),
                    Ok(false) => "已切换至新库，原文件未能移除，请检查旧目录".to_owned(),
                    Err(e) => format!("迁移未完成，继续使用原库 · {e}"),
                };
                post(json!({"type":"move","busy":false,"message":note}));
                self.timeline()?;
            }
            Action::Backend if !self.picking => {
                let chosen = v["path"]
                    .as_i64()
                    .and_then(|x| i32::try_from(x).ok())
                    .unwrap_or(0);
                self.switch(chosen)?;
                self.timeline()?;
                post(json!({"message":"采集方式已保存，恢复记录时生效"}))
            }
            Action::RequestBorder if self.backend != 3 => self.request(true),
            Action::KeepBorder if !self.border.awaiting() => {
                self.border.keep();
                self.save_border()?;
                self.timeline()?;
                post(json!({"message":"下次采集将保留系统黄边"}))
            }
            Action::Ocr => {
                self.db.set_option(2, self.idx.enabled as _)?;
                self.idx.reset();
                self.idx.enabled = !self.idx.enabled;
                self.timeline()?;
                post(
                    json!({"message":if self.idx.enabled{"已开启离线增量识别"}else{"已关闭后台识别"}}),
                )
            }
            Action::Erase => {
                let all = v["all"].as_bool().ok_or("缺少删除范围")?;
                self.replay = None;
                self.idx.reset();
                let cut = if all { 0 } else { now() - 900000 };
                let cleared = self.watch.forget(&self.db, cut);
                crate::ask::with_archive(|| self.db.erase(cut))?;
                cleared?;
                self.timeline()?;
                post(json!({"message":"已删除指定范围内的历史"}))
            }
            _ => (),
        }
        Ok(())
    }
}
