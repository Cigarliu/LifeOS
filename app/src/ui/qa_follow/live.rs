//! Film an unanswered request from the real worker. Only the provider and
//! desktop source are fixtures. No replay command or synthetic focus is sent.
use super::*;
use crate::ask::field::live_follow::{self, Event};
use std::time::Duration;

impl Ui {
    pub(super) fn captureLiveFollow(&mut self, center: i64) {
        let baseline = self.model.clone();
        let displays = self.presenter.displays.clone();
        let saved = COMMANDS.with_borrow_mut(std::mem::take);
        self.model.ask.nav.sample = Some(0.);
        self.model.act("ask/send", 0);
        let Some(Effect::Send(command)) = COMMANDS.with_borrow_mut(VecDeque::pop_back) else {
            panic!("missing Ask command")
        };
        let payload: Value = serde_json::from_str(&command).unwrap();
        assert_eq!(payload["cmd"], "ask");
        assert_eq!(payload["lane"], 2);
        let mut journal = Vec::new();
        let mut film = |ui: &mut Ui, from, to, blocked| {
            for frame in from..to {
                let now = f64::from(frame) * 1000. / 12.;
                ui.model.ask.nav.sample = Some(now);
                ui.model.advanceFollow();
                if let Some(t) = ui.model.turnMut() {
                    t.started = ms() - now;
                }
                for (lane, d) in ui.presenter.displays.iter_mut().enumerate() {
                    d.frontAt = ui.model.frameAt(lane as i32, ui.model.player.pos);
                }
                ui.snap(&format!("live-{frame:03}"), false);
                let nav = &ui.model.ask.nav;
                assert!(!nav.replay);
                let step = ui.model.followStep();
                if blocked != 0 {
                    assert!(ui.model.asking() && nav.enabled && !nav.paused);
                    if frame == to - 1 {
                        assert_eq!(
                            step.unwrap().focus,
                            *ui.model.turn().unwrap().trail.last().unwrap()
                        );
                    }
                }
                journal.push(json!({
                    "frame":frame, "state":ui.model.ask.chatState, "waiting":blocked,
                    "at":ui.model.player.pos,"lane":ui.model.player.lane,
                    "enabled":nav.enabled, "paused":nav.paused,"replay":nav.replay,
                    "bounds":step.map(|s|s.focus.bounds),"rail":ui.model.followRail()
                }));
            }
        };
        film(self, 0, 6, 0);
        live_follow::exercise(center, payload, |events| {
            let next = || {
                events
                    .recv_timeout(Duration::from_secs(18))
                    .expect("no live tool result before the provider deadline")
            };
            for (stage, lane, at, zoom) in [
                (1, 0, center, false),
                (2, 0, center, true),
                (3, 1, center + 120000, false),
            ] {
                let from = 6 + (stage - 1) * 12;
                self.model.ask.nav.sample = Some(f64::from(from) * 1000. / 12.);
                let mut release = None;
                // Network and framework events can arrive in either order.
                // A missed intermediate event must fail, not be filled by done.
                while release.is_none()
                    || !self
                        .model
                        .turn()
                        .unwrap()
                        .trail
                        .last()
                        .is_some_and(|f| (f.lane, f.at, f.cropped()) == (lane, at, zoom))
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
                    }
                }
                film(self, from, from + 12, stage);
                release.unwrap().send(()).unwrap();
            }
            loop {
                let Event::Worker(out) = next() else {
                    panic!("unexpected extra model request")
                };
                assert!(matches!(out["state"].as_str(), Some("working" | "done")));
                self.model.update(&out);
                if out["state"] == "done" {
                    assert_eq!(self.model.ask.chatState, "done");
                    assert_eq!(self.model.turn().unwrap().trail.len(), 3);
                    break;
                }
            }
            film(self, 42, 48, 0);
        });
        std::fs::write("target/evidence/live-timing.json",serde_json::to_vec_pretty(&json!({
            "source":"loopback SSE, production Ask worker and tools, synthetic AVC archive, Direct2D sampled clock",
            "fps":12,"frames":journal
        })).unwrap()).unwrap();
        self.model = baseline;
        self.presenter.displays = displays;
        COMMANDS.with_borrow_mut(|q| *q = saved);
    }
}
