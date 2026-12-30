//! Handle assistant actions on the serial owner.
use super::*;
impl State {
    // No model traffic on the recorder or native window threads.
    pub(super) fn test_decision(&self, v: &Value) {
        static PROBE: std::sync::Mutex<Option<tokio_util::sync::CancellationToken>> =
            std::sync::Mutex::new(None);
        let page = PAGE.load(Ordering::Acquire) as u32;
        let Some(id) = v["probeId"].as_u64().filter(|v| *v != 0) else {
            return;
        };
        let report = move |res: Res<String>| {
            let error = res.is_err();
            let message = res.unwrap_or_else(|e| e);
            post_to(
                json!({"type":"watch","probeId":id,"error":error,"message":message}),
                page,
            );
        };
        if self.path.to_str() == Some(":memory:") {
            return report(Err("体验数据不连接外部服务".into()));
        }
        let client = match self.watch.probe_client(v) {
            Ok(c) => c,
            Err(e) => return report(Err(e)),
        };
        let images = v["images"] == true;
        let cancel = tokio_util::sync::CancellationToken::new();
        if let Some(prior) = PROBE
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .replace(cancel.clone())
        {
            prior.cancel()
        }
        if std::thread::Builder::new()
            .name("decision-test".into())
            .spawn(move || {
                let start = std::time::Instant::now();
                let checked = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|_| String::from("无法启动测试，请稍后重试"))
                    .and_then(|rt| {
                        let out = rt.block_on(client.probe(images, &cancel));
                        rt.shutdown_timeout(std::time::Duration::from_millis(100));
                        out
                    });
                if !cancel.is_cancelled() {
                    report(checked.map(|s| format!("{} · {} ms", s, start.elapsed().as_millis())));
                }
            })
            .is_err()
        {
            report(Err("无法启动测试，请稍后重试".into()))
        }
    }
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
                let mut request = v.clone();
                request["decisionAllowed"] = json!(self.watch.ask_allowed());
                request["decisionAccess"] = self.watch.ask_access(v);
                request["memoryService"] = json!(self.watch.memory_id());
                if let Err(e) = crate::ask::launch(
                    self.root.clone(),
                    self.path.clone(),
                    request,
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
