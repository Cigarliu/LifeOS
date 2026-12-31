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
                if self.error == crate::privacy::BLOCKED || crate::privacy::check().is_err() {
                    return Err(crate::privacy::BLOCKED.into());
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
            Action::StorageEstimate if self.life.shown && !self.life.locked => {
                let text = storage::estimate(&self.db, now())
                    .unwrap_or_else(|_| "暂时无法估算视频用量".into());
                post(json!({"type":"storageEstimate","text":text}));
            }
            Action::Retention => {
                let r = Retention::new(
                    v["days"].as_i64().unwrap_or(0),
                    v["gib"].as_i64().unwrap_or(0),
                )?;
                if (storage::preview(&self.db)?
                    || r.days < self.retention.days
                    || r.gib < self.retention.gib)
                    && v["confirm"] != true
                {
                    return Err("请确认缩小历史保留范围".into());
                }
                r.save(&self.db)?;
                self.retention = r;
                self.replay = None;
                self.db
                    .prune(now(), r.days, r.gib)
                    .map_err(|e| format!("已保存保留范围，清理未完成 · {e}"))?;
                self.finish_archive("已更新历史保留范围", post)
            }
            Action::Folder
                if self.life.shown
                    && !self.life.locked
                    && self.path.to_str() != Some(":memory:") =>
            {
                let dir = PathBuf::from(v["dir"].as_str().ok_or("无效目录")?);
                let backup = v["backup"] == true;
                post(
                    json!({"type":"target","path":dir.join("history.db").to_string_lossy(),"backup":backup}),
                );
                self.pending_dir = Some((dir, backup));
            }
            Action::MoveCancel => self.pending_dir = None,
            Action::MoveApproved if self.life.shown && !self.life.locked => {
                // Only the native picker supplies a target. A UI action can confirm
                // that choice once, never provide its own filesystem path.
                let (dir, backup) = self.pending_dir.take().ok_or("请重新选择存储目录")?;
                if backup != (v["backup"] == true) {
                    return Err("请选择并确认正确的目录".into());
                }
                self.replay = None;
                self.idx.collect(&self.db)?;
                self.idx.reset();
                post(json!({"type":"move","busy":true}));
                if backup {
                    let copy = crate::ask::with_archive(|| storage::backup(&self.db, &dir));
                    let note = match copy {
                        Ok(()) => "已验证备份，原库继续使用".to_owned(),
                        Err(e) => format!("备份未完成，原库未切换 · {e}"),
                    };
                    self.finish_archive(&note, post);
                    return Ok(());
                }
                let result = crate::ask::with_archive(|| {
                    storage::relocate(&self.root, &mut self.path, &mut self.db, &dir)
                });
                let note = match result {
                    Ok(true) => "已迁移并验证本地历史".to_owned(),
                    Ok(false) => "已切换至新库，原文件未能移除，请检查旧目录".to_owned(),
                    Err(e) => format!("迁移未完成，继续使用原库 · {e}"),
                };
                self.finish_archive(&note, post);
            }
            // Only the native welcome callback can grant the first capture.
            // A preferences change is valid only after a backend was approved.
            Action::Backend if self.backend == 0 => {
                return Err("请先从托盘选择恢复记录，在欢迎页确认记录方式。".into());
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
            Action::Continuity => {
                let on = v["enabled"].as_bool().ok_or("请确认是否开启操作线索")?;
                if on {
                    if v["confirm"] != true
                        || self.path.to_str() == Some(":memory:")
                        || self.record.is_some()
                        || self.backend == 0
                        || self.life.paused
                        || self.life.locked
                        || !self.life.shown
                        || !self.life.started
                    {
                        return Err("请恢复记录后重新确认操作线索".into());
                    }
                    if !crate::privacy::rules()?.is_empty() {
                        return Err("已设置排除应用，操作线索保持关闭".into());
                    }
                    if !crate::continuity::enable_if(v["generation"].as_u64().ok_or("请重新确认")?)
                    {
                        return Err("授权已变化，请重新确认".into());
                    }
                } else {
                    crate::continuity::configure(false);
                }
                self.opening = None;
                post(
                    json!({"type":"continuity","enabled":on,"message":if on{"已开启本次操作线索，退出回溯后生效"}else{"操作线索已关闭，缓存已清除"}}),
                );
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
                let preview = self.history_tools.preview.take();
                if v.get("until").is_some() || v.get("ticket").is_some() {
                    let (ticket, plan) = preview.ok_or("请重新预览删除范围")?;
                    if all
                        || v["from"] != plan.from
                        || v["until"] != plan.until
                        || v["ticket"] != ticket
                        || self.record.is_some()
                    {
                        return Err("删除范围与预览不一致".into());
                    }
                    crate::ask::with_archive(|| self.watch.erase_interval(&mut self.db, plan))?;
                    self.finish_archive("已清理指定时段及其依赖画面", post);
                    return Ok(());
                }
                let cut = match (all, v.get("from")) {
                    (true, None) => 0,
                    (false, None) => now() - 900000,
                    (false, Some(t)) if self.life.shown && !self.life.locked => t
                        .as_i64()
                        .filter(|t| *t > 0 && *t <= now())
                        .ok_or("删除起点无效")?,
                    _ => return Err("无法确认删除范围".into()),
                };
                let cleared = self.watch.forget(&self.db, cut);
                let erased = crate::ask::with_archive(|| self.db.erase(cut));
                match (erased, cleared) {
                    (Err(e), Err(w)) => return Err(format!("历史清理异常 · {e} · {w}")),
                    (Err(e), Ok(())) => return Err(format!("历史清理异常 · {e}")),
                    (Ok(()), Err(w)) => return Err(format!("历史已删除，关联关注清理失败 · {w}")),
                    (Ok(()), Ok(())) => self.finish_archive("已删除指定范围内的历史", post),
                }
            }
            _ => (),
        }
        Ok(())
    }
}
