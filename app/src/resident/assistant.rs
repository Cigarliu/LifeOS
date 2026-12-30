//! Handle assistant actions on the serial owner.
use super::*;
impl State {
    pub(super) fn assistant_action(&mut self, cmd: Action, v: &Value) -> Res<()> {
        let id = v["id"].as_i64().unwrap_or_default();
        match cmd {
            Action::ModelConfig | Action::ModelSave | Action::ModelList | Action::ModelTest => {
                let page = PAGE.load(Ordering::Acquire) as u32;
                if self.path.to_str() == Some(":memory:") {
                    // Acceptance must never use a runner's real profile.
                    post(
                        json!({"type":"modelConfig","enabled":false,"model":"","base":"","tools":true,"vision":false,"thinking":false,"effort":"auto","context":32768,"output":2048,"hasKey":false}),
                    );
                } else {
                    crate::model_config::handle(&self.root, v, move |r| post_to(r, page));
                }
            }
            Action::Ask => {
                if self.path.to_str() == Some(":memory:") {
                    return Ok(());
                }
                if let Err(e) = crate::ask::launch(
                    self.root.clone(),
                    self.path.clone(),
                    v.clone(),
                    now(),
                    ask_epoch().clone(),
                    post,
                ) {
                    post(json!({"type":"ask","state":"error","id":id,"text":e}));
                }
            }
            _ => (),
        }
        Ok(())
    }
}
