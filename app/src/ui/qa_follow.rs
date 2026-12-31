//! Deterministic samples of the production Direct2D presentation path. Both
//! fronts are predecoded synthetic AVC fixtures. Live regression uses an
//! isolated synthetic archive and a loopback-only model endpoint.
use super::*;
#[cfg(test)]
mod live;

impl Ui {
    pub(super) fn followScreens(&mut self, center: i64) {
        assert!(self.presenter.parityRendering && self.testDir == "bridge");
        let model = self.model.clone();
        let displays = self.presenter.displays.clone();
        let commands = COMMANDS.with_borrow_mut(std::mem::take);
        let isolated = std::mem::replace(&mut self.isolated, true);
        let v = &mut self.model;
        v.ask.chatOpen = true;
        v.ask.chatStart = -999.;
        v.ask.chatLoaded = true;
        // The dated archive must never be labelled as the runner's "today".
        v.ask.chatScope = 3;
        v.cfg.providerLoaded = true;
        v.cfg.configuredModel = "验收示例".into();
        v.cfg.historyTools = true;
        v.cfg.visionEnabled = true;
        v.cfg.directTextEnabled = true;
        v.player.zoom = 0;
        v.player.pos = center - 116000;
        let start = v.player.pos;
        // The start and return points show the same predecoded browser frame.
        v.timeline.runs[0][4].app = "msedge".into();
        v.timeline.runs[0][6].app = "msedge".into();
        v.timeline.runs[1][7].app = "WeChat".into();
        v.setDraft("主屏的航拍文章拍的是哪里？副屏讨论了什么？");
        let capture = std::env::var("LIFEOS_FOLLOW_CAPTURE").as_deref() == Ok("1");
        #[cfg(test)]
        if capture {
            self.captureLiveFollow(center);
        }
        self.model.act("ask/send", 0);
        assert!(self.model.asking() && self.model.ask.nav.enabled);
        let second = center + 120000;
        let event = |lane: i32, at: i64, kind: &str, bounds: [i32; 4]| {
            json!({
                "lane":lane,"at":at,"start":at,"kind":kind,"bounds":bounds,"crop":bounds!=[0,0,10000,10000]
            })
        };
        let main = event(0, center, "text", [0, 0, 10000, 10000]);
        let title = event(0, center, "inspect", [1700, 6200, 3840, 8020]);
        let chat = event(1, second, "compare", [0, 0, 10000, 10000]);
        let discussion = event(1, second, "text", [0, 0, 10000, 10000]);
        let note = event(1, second, "inspect", [3900, 2600, 8730, 5150]);
        let first = "我先核对文章标题下方的地点。";
        let next = "再看副屏项目讨论里的两条消息。";
        let mut journal = Vec::new();
        for i in 0..180 {
            let now = i as f64 * 1000. / 12.;
            self.model.ask.nav.sample = Some(now);
            self.model.advanceFollow();
            match i {
                0 => self.reply(json!({"state":"working","liveInput":true,"text":"正在查找相关时刻","partial":first})),
                4 => assert_eq!(self.model.player.pos,start),
                9 => {
                    self.reply(json!({"state":"working","liveInput":true,"text":"正在核对标题","partial":"","stages":[first],"focus":main,"activity":["查看时刻文字  ·  主屏  ·  15:10:00"]}));
                    assert_eq!(self.model.player.pos,center);
                }
                21 => self.reply(json!({"state":"working","text":"正在放大地点标注","focus":title,"activity":["查看时刻文字  ·  主屏  ·  15:10:00","放大画面细节  ·  主屏"]})),
                30 => self.reply(json!({"state":"working","text":"正在核对副屏","partial":next})),
                35 => self.reply(json!({"state":"working","text":"正在对比双屏画面","partial":"","stages":[first,next],"focus":chat})),
                37 => self.reply(json!({"state":"working","text":"正在核对项目讨论","focus":discussion})),
                38 => self.reply(json!({"state":"working","text":"正在核对两条消息","focus":note})),
                49 => {
                    assert!(self.model.ask.nav.merged>0);
                    assert_eq!(self.model.player.lane,1);
                    self.fixtureClick("ask/trackZoom");
                }
                55 => {
                    self.model.act("seek",second+2000);
                    assert!(self.model.ask.nav.paused);
                }
                59 => {
                    self.reply(json!({"state":"working","text":"正在整理核对结果","partial":"文章里标注的地点是"}));
                    assert_eq!(self.model.player.pos,second+2000);
                }
                62 => self.fixtureClick("ask/trackResume"),
                68 => self.reply(json!({"state":"working","text":"正在回答","partial":"文章里标注的地点是 **意大利多洛米蒂山脉**。"})),
                72 => self.reply(json!({"state":"done","text":"主屏文章《山脊之上》标注的地点是 **意大利多洛米蒂山脉**。\n\n副屏提到双屏时间轴的交互已对齐，接下来要验证拖动和回放的效果。","searched":true,"stages":[first,next],"trail":[main,title,chat,discussion,note],"views":[title,chat,note],"refs":[{"lane":0,"at":center,"start":center,"app":"msedge","text":"山脊之上  ·  Dolomites, Italy"},{"lane":1,"at":second,"start":second,"app":"WeChat","text":"项目讨论  ·  拖动和回放"}]})),
                76 => {
                    assert_eq!(self.model.turn().unwrap().trail.len(), 5);
                    assert_eq!(self.model.ask.nav.current.unwrap().i,4);
                }
                79 => {
                    if !self.hasHit("ask/replay") {
                        self.model.ask.chatTail=false;
                        self.model.ask.chatScroll=0;
                        self.native(1.);
                    }
                    self.fixtureClick("ask/replay");
                    assert!(self.model.ask.nav.replay && self.model.player.lane==0);
                }
                84 | 105 | 126 | 147 | 168 => {
                    let n=&self.model.ask.nav;
                    assert!(n.replay);
                    let index=(i-84)/21;
                    assert_eq!(n.current.unwrap().i, index);
                    assert_eq!(self.model.player.lane, i32::from(index>=2));
                }
                173 => {
                    self.fixtureClick("ask/trackReturn");
                    assert_eq!(self.model.player.pos,start);
                }
                _=>()
            }
            if let Some(t) = self.model.turnMut() {
                t.started = ms() - now;
                t.issued = center;
            }
            for (lane, d) in self.presenter.displays.iter_mut().enumerate() {
                d.frontAt = self.model.frameAt(lane as i32, self.model.player.pos);
            }
            if capture
                || matches!(
                    i,
                    4 | 15 | 28 | 40 | 48 | 57 | 69 | 76 | 84 | 105 | 126 | 147 | 168 | 179
                )
            {
                self.snap(&format!("follow-{i:03}"), false);
            } else if matches!(
                i,
                0 | 8
                    | 9
                    | 20
                    | 21
                    | 35
                    | 43
                    | 49
                    | 54
                    | 61
                    | 62
                    | 78
                    | 79
                    | 100
                    | 121
                    | 142
                    | 163
                    | 172
            ) {
                self.native(1.);
            }
            let n = &self.model.ask.nav;
            journal.push(json!({"frame":i,"milliseconds":now.round() as i32,"lane":self.model.player.lane,
                "at":self.model.player.pos,"enabled":n.enabled,"paused":n.paused,"merged":n.merged,"replay":n.replay,
                "total":self.model.turn().unwrap().trail.len(),"step":n.current.map(|s|s.i+1),"bounds":n.current.map(|s|s.focus.bounds)}));
        }
        assert_eq!(self.model.turn().unwrap().stages, [first, next]);
        std::fs::write("target/evidence/follow-timing.json",serde_json::to_vec_pretty(&json!({
            "fps":12,"source":"isolated dual AVC fixture, production Direct2D, sampled navigation clock",
            "complete":capture,"frames":journal
        })).unwrap()).unwrap();
        self.fixtureClick("ask/region");
        self.native(1.);
        self.dragSampleRegion(true);
        assert!(self.model.ask.chatImage && self.model.ask.region.crop.is_some());
        self.snap("ask-region-draft", false);
        self.fixtureClick("ask/detach");
        self.model.setDraft("请帮我核对主屏标题。");
        self.model.act("ask/send", 0);
        self.reply(json!({"state":"working","liveInput":true,"text":"正在核对主屏内容"}));
        self.native(1.);
        self.fixtureClick("ask/region");
        self.native(1.);
        self.dragSampleRegion(false);
        assert!(!self.model.ask.chatImage && self.model.ask.chatDraft.contains("框选区域"));
        self.snap("ask-region-correction", false);
        assert!(self.hasHit("ask/steer"));
        self.model.setDraft("");
        self.model.toast.clear();
        self.reply(json!({"state":"done","text":"文章标题是《山脊之上》，标注的地点是意大利多洛米蒂山脉。","memoryUsed":2,"memoryHints":[
            {"kind":"preference","text":"回答先给结论，再列出处。","at":center-86400000},
            {"kind":"project","text":"整理航拍资料时保留原文标题和拍摄地点。","at":center-172800000}
        ]}));
        self.snap("ask-memory-sources", false);
        // Region steering paused following, but this turn has no target.
        // The header must not advertise a resume action the controller rejects.
        assert!(self.model.ask.nav.paused && !self.model.canResumeFollow());
        assert!(self.hasHit("ask/track") && !self.hasHit("ask/trackResume"));
        self.fixtureClick("ask/usedMemory");
        assert_eq!(self.model.ask.chatPop, "memory");
        self.snap("ask-memory-review", false);
        self.model = model;
        self.presenter.displays = displays;
        self.isolated = isolated;
        COMMANDS.with_borrow_mut(|q| *q = commands);
    }

    fn dragSampleRegion(&mut self, capture: bool) {
        let r = self
            .surface
            .hits
            .iter()
            .find(|h| h.id == "video0")
            .unwrap()
            .r;
        let point = |x: f32, y: f32| {
            LPARAM(
                (r.left + x * (r.right - r.left)).round() as isize
                    | (((r.top + y * (r.bottom - r.top)).round() as isize) << 16),
            )
        };
        let from = point(0.17, 0.62);
        let to = point(0.395, 0.80);
        assert!(self.input(self.host, WM_LBUTTONDOWN, WPARAM(1), from));
        assert!(self.input(self.host, WM_MOUSEMOVE, WPARAM(1), to));
        if capture {
            self.snap("ask-region", false);
        }
        assert!(self.input(self.host, WM_LBUTTONUP, WPARAM(0), to));
    }
}
