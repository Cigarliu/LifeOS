//! Handle history actions on the serial owner.
use super::*;
impl State {
    pub(super) fn history_action(&mut self, cmd: Action, v: &Value) -> Res<()> {
        let m = v["m"].as_i64().unwrap_or(-1);
        let t = v["t"].as_i64().unwrap_or_default();
        let id = v["id"].as_i64().unwrap_or_default();
        match cmd {
            Action::Window => {
                let valid = || v["windowRevision"].as_u64() == Some(WINDOW.load(Ordering::Acquire));
                if valid() {
                    let mut reply = self.read_window(Some(v["at"].as_i64().ok_or("时间无效")?))?;
                    reply["windowId"] = json!(id);
                    if valid() {
                        post(reply);
                    }
                }
            }
            Action::Ready if self.life.shown && !self.life.locked => {
                if let Some(v) = self.opening.take() {
                    post(v)
                } else {
                    self.timeline()?
                }
                self.updates.on_open();
            }
            Action::Clip => {
                if unsafe { copy_text(v["text"].as_str().unwrap_or("")) } != 1 {
                    return Err("剪贴板暂时不可用，请重试".into());
                }
                if v["return"] == true {
                    post(json!({"type":"copied","return":true}))
                } else {
                    post(json!({"message":"已复制到剪贴板"}))
                }
            }
            Action::Star => {
                self.db.star(m, t, v["add"].as_bool().unwrap_or(false))?;
                post(json!({"type":"stars","stars":self.db.stars()?}))
            }
            Action::Text if (0..=1).contains(&m) && id != i64::MIN => {
                if self.replay.is_none() {
                    self.replay = Some(Replay::new()?)
                }
                self.replay
                    .as_mut()
                    .unwrap()
                    .text(&self.db, m, t, id, &mut self.idx)?
            }
            _ => (),
        }
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct Tools {
    pub(super) preview: Option<(u64, crate::archive::Cut)>,
    sequence: u64,
    backfill: Option<Batch>,
}
struct Batch {
    id: i64,
    waiting: Vec<(i64, i64)>,
    total: usize,
    written: usize,
}

impl State {
    pub(super) fn history_tools_action(&mut self, v: &Value) -> Res<()> {
        let id = v["id"].as_i64().ok_or("操作编号无效")?;
        let (m, t) = (v["m"].as_i64().unwrap_or(-1), v["t"].as_i64().unwrap_or(-1));
        let result = (|| -> Res<Value> {
            match v["op"].as_str() {
                Some("cancel") => {
                    self.stop_backfill();
                    self.history_tools.preview = None;
                    Ok(json!({"status":"已停止补建"}))
                }
                Some("load") => Ok(json!({"note":self.db.note(m,t)?})),
                Some("save") => {
                    self.db
                        .save_note(m, t, v["note"].as_str().ok_or("请输入备注")?)?;
                    Ok(json!({"status":"已更新收藏备注","saved":true}))
                }
                Some(op @ ("preview" | "ocr")) if self.record.is_none() => {
                    let from = v["from"].as_i64().ok_or("起点无效")?;
                    let until = v["until"].as_i64().ok_or("终点无效")?;
                    if from <= 0 || until <= from || until > now() + 1000 {
                        return Err("请选择已过去的有效时段".into());
                    }
                    self.history_tools.preview = None;
                    if op == "preview" {
                        let cut = self.db.preview_cut(from, until)?;
                        if cut.frames + cut.shortened + cut.stars == 0 {
                            return Err("该时段没有可删除的记录".into());
                        }
                        self.history_tools.sequence += 1;
                        let ticket = self.history_tools.sequence;
                        self.history_tools.preview = Some((ticket, cut));
                        Ok(
                            json!({"ticket":ticket,"from":from,"until":until,"end":cut.end,"frames":cut.frames,"shortened":cut.shortened,"stars":cut.stars}),
                        )
                    } else {
                        if !self.idx.enabled {
                            return Err("请先在设置中开启本地文字识别".into());
                        }
                        let waiting = self.db.missing_ocr(from, until)?;
                        if waiting.is_empty() {
                            return Ok(json!({"status":"范围内没有缺失文字索引的采样帧"}));
                        }
                        self.idx.reset();
                        self.history_tools.backfill = Some(Batch {
                            id,
                            total: waiting.len(),
                            waiting,
                            written: 0,
                        });
                        self.queue_backfill()
                    }
                }
                _ => Err("当前无法处理历史记录".into()),
            }
        })();
        let mut response = result.unwrap_or_else(|e| json!({"status":e}));
        response["type"] = json!("historyTools");
        response["id"] = json!(id);
        post(response);
        Ok(())
    }
    pub(super) fn stop_backfill(&mut self) {
        if let Some(batch) = self.history_tools.backfill.take() {
            self.idx.reset();
            if self.life.shown && !self.life.locked {
                post(
                    json!({"type":"historyProgress","id":batch.id,"running":false,"status":"已停止补建"}),
                )
            }
        }
    }
    fn queue_backfill(&mut self) -> Res<Value> {
        let mut batch = self.history_tools.backfill.take().ok_or("补建已停止")?;
        let done = batch.total - batch.waiting.len();
        let summary = format!(
            "已处理 {done}/{} 帧，新增 {} 条文字索引",
            batch.total, batch.written
        );
        let Some((lane, t)) = batch.waiting.pop() else {
            return Ok(json!({"status":summary,"running":false}));
        };
        if self.replay.is_none() {
            self.replay = Some(Replay::new()?)
        }
        self.replay
            .as_mut()
            .unwrap()
            .text(&self.db, lane, t, i64::MIN, &mut self.idx)?;
        self.history_tools.backfill = Some(batch);
        Ok(json!({"status":summary,"running":true}))
    }
    pub(super) fn advance_backfill(&mut self) {
        let Some(result) = self.idx.backfill_result.take() else {
            return;
        };
        let Some(batch) = self.history_tools.backfill.as_mut() else {
            return;
        };
        let id = batch.id;
        let reply = match result {
            Ok(wrote) => {
                batch.written += usize::from(wrote);
                self.queue_backfill()
            }
            Err(e) => Err(e),
        };
        let mut reply = reply.unwrap_or_else(|e| {
            self.stop_backfill();
            json!({"status":format!("补建中断 · {e}"),"running":false})
        });
        reply["id"] = json!(id);
        reply["type"] = json!("historyProgress");
        post(reply);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn signed_off_interval_is_bound_to_this_preview_and_page() {
        let mut s = State::new(":memory:".into()).unwrap();
        s.life.shown = true;
        let app = s.db.label("示例应用".into(), String::new).unwrap();
        for t in [1000, 3000] {
            s.db.store(
                &crate::archive::Sample {
                    m: 0,
                    t,
                    until: t + 2000,
                    app,
                    size: (128, 96),
                    hevc: false,
                },
                t,
                None,
                &[0, 0, 1, 101, 1],
            )
            .unwrap();
        }
        let preview = json!({"cmd":"historyTools","op":"preview","id":1,"from":1000,"until":2000});
        let erase = |ticket: u64| json!({"cmd":"erase","ticket":ticket,"all":false,"from":1000,"until":2000});
        s.control(&preview).unwrap();
        let (id, _) = s.history_tools.preview.unwrap();
        let mut wrong = erase(id);
        wrong["until"] = json!(4000);
        assert!(s.control(&wrong).is_err());
        assert!(s.control(&erase(id)).is_err());
        s.control(&preview).unwrap();
        let (id, _) = s.history_tools.preview.unwrap();
        s.control(&json!({"cmd":"historyTools","op":"cancel","id":2}))
            .unwrap();
        assert!(s.control(&erase(id)).is_err());
        s.control(&preview).unwrap();
        let (id, _) = s.history_tools.preview.unwrap();
        s.control(&json!({"cmd":"hide"})).unwrap();
        s.life.shown = true;
        assert!(s.control(&erase(id)).is_err());
        assert!(s.db.clip(0, 1700).is_ok());
        s.control(&preview).unwrap();
        let (id, _) = s.history_tools.preview.unwrap();
        s.control(&erase(id)).unwrap();
        assert!(s.control(&erase(id)).is_err());
        assert!(s.db.clip(0, 1700).is_err());
        assert!(s.db.clip(0, 3000).is_ok());
    }
}
