//! Handle assistant actions on the serial owner.
use super::*;
use crate::events::background::{ModelRequest, Proposals, Reply};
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
            post_event(AppEvent::Background(Reply::DecisionProbe(id, res)), page);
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
                    let route = match cmd {
                        Action::ModelConfig => ModelRequest::Read,
                        Action::ModelSave => ModelRequest::Save,
                        _ => ModelRequest::Probe(v["id"].as_u64().unwrap_or_default()),
                    };
                    crate::model_config::handle(&self.root, v, move |value| {
                        if let Some(reply) = route.answer(value) {
                            post_event(AppEvent::Background(reply), page);
                        }
                    });
                }
            }
            Action::Ask => {
                if self.path.to_str() == Some(":memory:") {
                    return Ok(());
                }
                let ticket = v["askRevision"].as_u64().unwrap_or_default();
                let proposals = Proposals::default();
                let mut request = v.clone();
                request["decisionAllowed"] = json!(self.watch.ask_allowed());
                request["decisionAccess"] = self.watch.ask_access(v);
                request["memoryService"] = json!(self.watch.memory_id());
                if let Err(e) = crate::ask::launch_events(
                    self.root.clone(),
                    self.path.clone(),
                    request,
                    now(),
                    ask_epoch().clone(),
                    move |mut out| {
                        proposals.extract(ticket, &mut out, |draft| {
                            if let Some(tx) = TX.get() {
                                let _ = tx.send(AppCommand::Propose(draft));
                            }
                        });
                        post(out)
                    },
                    |subscription| {
                        post_event(
                            AppEvent::AskSignals(subscription),
                            PAGE.load(Ordering::Acquire) as u32,
                        )
                    },
                    None,
                ) {
                    post(json!({"type":"ask","state":"error","id":id,"text":e}));
                }
            }
            _ => (),
        }
        Ok(())
    }
}
