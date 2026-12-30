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
            Action::Text if (0..=1).contains(&m) => {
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
