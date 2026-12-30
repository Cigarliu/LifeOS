//! Native samples of two turns from one Ask worker session. The provider and
//! desktop source are fixtures. No replay command or synthetic focus is sent.
use super::*;
use crate::ask::field::live_follow::{self, Event};
use std::time::Duration;

impl Ui {
    fn liveQuestion(&mut self) -> Value {
        self.model.act("ask/send", 0);
        let Some(Effect::Send(command)) = COMMANDS.with_borrow_mut(VecDeque::pop_back) else {
            panic!("missing Ask command")
        };
        let payload: Value = serde_json::from_str(&command).unwrap();
        assert_eq!(payload["cmd"], "ask");
        assert_eq!(payload["scope"], "all");
        assert_eq!(payload["lane"], 2);
        payload
    }

    pub(super) fn captureLiveFollow(&mut self, center: i64) {
        let baseline = self.model.clone();
        let displays = self.presenter.displays.clone();
        let saved = COMMANDS.with_borrow_mut(std::mem::take);
        self.model.ask.nav.sample = Some(0.);
        let second = center + 120_000;
        let mut journal = Vec::new();
        let mut film = |ui: &mut Ui, from, to, blocked| {
            for frame in from..to {
                let round = if frame < 48 { 1 } else { 2 };
                ui.model.ask.nav.sample = Some(f64::from(frame) * 1000. / 12.);
                ui.model.advanceFollow();
                let t = ui.model.turnMut().unwrap();
                t.started = ms() - f64::from(frame % 48) * 1000. / 12.;
                for (lane, d) in ui.presenter.displays.iter_mut().enumerate() {
                    d.frontAt = ui.model.frameAt(lane as i32, ui.model.player.pos);
                }
                ui.snap(&format!("live-{frame:03}"), false);
                let nav = &ui.model.ask.nav;
                assert!(!nav.replay);
                let step = ui.model.followStep();
                let t = ui.model.turn().unwrap();
                if blocked != 0 {
                    assert!(ui.model.asking() && nav.enabled);
                    assert_eq!(nav.paused, (66..74).contains(&frame));
                    if nav.paused {
                        assert!(step.is_none());
                        assert_eq!(ui.model.player.pos, second + 1000);
                    } else if frame == to - 1 {
                        assert_eq!(step.unwrap().focus, t.visibleStep().unwrap().focus);
                    }
                }
                journal.push(json!({
                    "frame":frame, "turn":round, "issued":t.issued,
                    "state":ui.model.ask.chatState, "waiting":blocked,
                    "outputTokens":t.outputTokens, "estimated":t.outputEstimated,
                    "tokensPerSecond":t.tokensPerSecond, "receipts":t.trail.len(),
                    "pending":t.pendingView.is_some(),
                    "at":ui.model.player.pos,"lane":ui.model.player.lane,
                    "enabled":nav.enabled, "paused":nav.paused,"replay":nav.replay,
                    "bounds":step.map(|s|s.focus.bounds),"rail":ui.model.followRail()
                }));
            }
        };
        live_follow::exercise(center, |events, submit| {
            let next = || {
                events
                    .recv_timeout(Duration::from_secs(18))
                    .expect("no live tool result before the provider deadline")
            };
            let mut delayed_preview = None;
            let mut delayed_done = None;
            let stages = [
                (1, 0, center, false, 6),
                (2, 0, center, true, 18),
                (3, 1, second, false, 30),
                (5, 1, second, true, 54),
            ];
            let mut cid = 0;
            for round in 1..=2 {
                let first = round == 1;
                if !first {
                    self.model.setDraft("放大副屏绿色的消息，看看原话是什么？");
                }
                let mut payload = self.liveQuestion();
                // Seed the synthetic wall clock once, leaving request IDs untouched.
                let issued = live_follow::issued(center, round);
                payload["issued"] = json!(issued);
                self.model.turnMut().unwrap().issued = issued;
                if first {
                    cid = self.model.ask.chatCid;
                } else {
                    assert_eq!(payload["cid"], cid);
                    assert_eq!(payload["cursorLane"], 1);
                    assert_eq!(payload["at"], second);
                    // Deliberately deliver old state before submit advances the
                    // epoch, so the UI's own request checks are exercised.
                    self.model.consumeSignals(delayed_preview.take().unwrap());
                    self.model.update(&delayed_done.take().unwrap());
                    let t = self.model.turn().unwrap();
                    assert!(self.model.asking() && t.pendingView.is_none());
                    assert!(t.trail.is_empty() && self.model.followStep().is_none());
                    assert_eq!(t.outputTokens, 0);
                    assert_eq!(t.tokensPerSecond, None);
                }
                let start = if first { 0 } else { 48 };
                film(self, start, start + 6, 0);
                submit(payload);
                let steps = if first { &stages[..3] } else { &stages[3..] };
                for &(stage, lane, at, zoom, from) in steps {
                    self.model.ask.nav.sample = Some(f64::from(from) * 1000. / 12.);
                    let mut release = None;
                    // Network and framework events can arrive in either order.
                    // A missed intermediate event must fail, not be filled by done.
                    while release.is_none()
                        || !self
                            .model
                            .turn()
                            .unwrap()
                            .tokensPerSecond
                            .is_some_and(|n| n.is_finite() && n > 0.)
                        || !self.model.turn().unwrap().visibleStep().is_some_and(|s| {
                            (s.focus.lane, s.focus.at, s.focus.cropped()) == (lane, at, zoom)
                        })
                    {
                        match next() {
                            Event::ProviderWaiting(index, ack) => {
                                assert_eq!(index, stage as usize);
                                assert!(release.replace(ack).is_none());
                            }
                            Event::Worker(out) => {
                                assert_eq!(out["state"], "working", "unexpected early state");
                                assert_eq!(out["id"], self.model.ask.chatId);
                                self.model.update(&out);
                            }
                            Event::Signal(signal) => {
                                if zoom {
                                    delayed_preview = Some(signal.fork());
                                }
                                self.model.consumeSignals(signal);
                            }
                        }
                    }
                    let t = self.model.turn().unwrap();
                    assert!(t.outputTokens > 0 && t.outputEstimated);
                    assert!(t.tokensPerSecond.is_some_and(|n| n.is_finite() && n > 0.));
                    if zoom {
                        assert!(t.pendingView.is_some_and(|f| f.cropped()));
                        assert_eq!(
                            t.trail.len(),
                            usize::from(first),
                            "an in-flight picture is not yet a receipt"
                        );
                    }
                    film(self, from, from + 12, stage);
                    if !first {
                        let t = self.model.turn().unwrap();
                        let before = (t.pendingView, t.outputTokens, t.tokensPerSecond);
                        self.model.act("seek", second + 1000);
                        // A duplicate from this same request must not steal
                        // control or roll the readout back while paused.
                        self.model.consumeSignals(delayed_preview.take().unwrap());
                        let t = self.model.turn().unwrap();
                        assert_eq!(before, (t.pendingView, t.outputTokens, t.tokensPerSecond));
                        film(self, 66, 74, stage);
                        self.fixtureClick("ask/trackResume");
                        film(self, 74, 88, stage);
                    }
                    release.unwrap().send(()).unwrap();
                }
                loop {
                    match next() {
                        Event::Signal(signal) => {
                            self.model.consumeSignals(signal);
                        }
                        Event::Worker(out) => {
                            assert!(matches!(out["state"].as_str(), Some("working" | "done")));
                            self.model.update(&out);
                            if out["state"] == "done" {
                                assert_eq!(self.model.ask.chatState, "done");
                                let t = self.model.turn().unwrap();
                                assert!(!t.unsaved && t.pendingView.is_none());
                                assert_eq!(t.trail.len(), if first { 3 } else { 1 });
                                if first {
                                    delayed_done = Some(out);
                                }
                                break;
                            }
                        }
                        Event::ProviderWaiting(..) => panic!("unexpected extra model request"),
                    }
                }
                film(self, if first { 42 } else { 88 }, start + 48, 0);
            }
        });
        std::fs::write("target/evidence/live-timing.json",serde_json::to_vec_pretty(&json!({
            "source":"loopback SSE, production Ask worker and tools, synthetic AVC archive, predecoded fronts, Direct2D sampled clock",
            "fps":12,"frames":journal
        })).unwrap()).unwrap();
        self.model = baseline;
        self.presenter.displays = displays;
        COMMANDS.with_borrow_mut(|q| *q = saved);
    }
}
