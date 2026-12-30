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
                let ticket = v["askRevision"].as_u64().unwrap_or_default();
                let seen = std::sync::Mutex::new(Vec::<Value>::new());
                if let Err(e) = crate::ask::launch(
                    self.root.clone(),
                    self.path.clone(),
                    v.clone(),
                    now(),
                    ask_epoch().clone(),
                    move |mut out| {
                        // Only the runtime can emit a proposed draft. Duplicate
                        // progress snapshots of a completed turn are not new work.
                        let forward = |turn: &mut Value| {
                            if turn["state"] != "done" {
                                return;
                            }
                            if let Some(draft) =
                                turn.as_object_mut().and_then(|o| o.remove("watchDraft"))
                            {
                                let mut sent = seen.lock().unwrap_or_else(|e| e.into_inner());
                                if sent.len() >= 32 || sent.contains(&draft) {
                                    return;
                                }
                                sent.push(draft.clone());
                                if let Some(tx) = TX.get() {
                                    let _ = tx.send(AppCommand::Control(
                                        Action::Proposed,
                                        json!({"ticket":ticket,"draft":draft}),
                                    ));
                                }
                            }
                        };
                        if let Some(turns) = out.get_mut("priorTurns").and_then(Value::as_array_mut)
                        {
                            for turn in turns {
                                forward(turn)
                            }
                        }
                        forward(&mut out);
                        post(out)
                    },
                ) {
                    post(json!({"type":"ask","state":"error","id":id,"text":e}));
                }
            }
            _ => (),
        }
        Ok(())
    }
}
