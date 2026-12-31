//! CI-only RenderLab inputs. All data originates in raw synthetic video
//! frames. No reference UI pixels or real history enter the renderer.
use super::*;
use std::{
    mem::take,
    panic::{catch_unwind, resume_unwind, AssertUnwindSafe},
};

const WIDTH: usize = 1920;
const HEIGHT: usize = 1080;
const THUMB_W: usize = 384;
const THUMB_H: usize = 216;

// Match native::resample exactly. A second linear scaling operation shifts
// the sample phase and masks errors in rendering small thumbnail details.
fn thumbnail(pixels: &[u8]) -> Vec<u8> {
    let mut reduced = vec![0; THUMB_W * THUMB_H * 4];
    for dy in 0..THUMB_H {
        let sy = dy * HEIGHT / THUMB_H;
        for dx in 0..THUMB_W {
            let sx = dx * WIDTH / THUMB_W;
            let src = (sy * WIDTH + sx) * 4;
            let dst = (dy * THUMB_W + dx) * 4;
            reduced[dst..dst + 4].copy_from_slice(&pixels[src..src + 4]);
        }
    }
    reduced
}

impl Ui {
    pub fn parity(&mut self) {
        assert!(
            self.testDir == "bridge" && !self.presenter.parityRendering && self.complete(),
            "isolated parity fixture"
        );
        assert_eq!(
            (self.surface.width, self.surface.height),
            (1440, 900),
            "parity canvas"
        );
        let model = take(&mut self.model);
        let displays = self.presenter.displays.clone();
        let s = &mut self.surface;
        let hits = take(&mut s.hits);
        let badges = take(&mut s.badges);
        let layouts = take(&mut s.layouts);
        let formats = take(&mut s.formats);
        let rich = take(&mut s.rich);
        let hover = take(&mut s.hover);
        let tip = take(&mut s.tipId);
        let due = s.tipDue;
        self.presenter.parityRendering = true;
        let result = catch_unwind(AssertUnwindSafe(|| self.parityScenes()));
        self.presenter.parityRendering = false;
        self.model = model;
        self.presenter.displays = displays;
        let s = &mut self.surface;
        s.hits = hits;
        s.badges = badges;
        s.layouts = layouts;
        s.formats = formats;
        s.rich = rich;
        s.hover = hover;
        s.tipId = tip;
        s.tipDue = due;
        if let Err(payload) = result {
            resume_unwind(payload);
        }
    }

    fn paritySample(&mut self, file: &str, thumb_lane: Option<usize>) -> Picture {
        let pixels = std::fs::read(std::path::Path::new("qa/samples").join(file))
            .unwrap_or_else(|e| panic!("expected 1920x1080 BGRA: {file} ({e})"));
        assert_eq!(
            pixels.len(),
            WIDTH * HEIGHT * 4,
            "expected 1920x1080 BGRA: {file}"
        );
        let texture = self.uploadFixture(WIDTH as u32, HEIGHT as u32, &pixels);
        if let Some(lane) = thumb_lane {
            let thumb = self.uploadFixture(THUMB_W as u32, THUMB_H as u32, &thumbnail(&pixels));
            self.presenter.displays[lane].next = Some(thumb);
        }
        texture
    }

    fn parityScenes(&mut self) {
        let left = self.paritySample("left.bgra", Some(0));
        let right = self.paritySample("right.bgra", Some(1));
        self.presenter.displays[0].front = Some(left.clone());
        self.presenter.displays[1].front = Some(right.clone());
        let origin = asLocal(2026, 12, 28, 15, 0, 0);
        let center = origin + 600000;
        let v = &mut self.model;
        v.timeline.first = origin;
        v.timeline.last = origin + 1199999;
        v.player.pos = center;
        v.timeline.timelineReady = true;
        v.prefs.folder = "D:/LifeOS/History".into();
        v.prefs.history = "12.8 MiB · 314 帧".into();
        let names = ["msedge", "Code", "WeChat", "explorer", "Notepad", "Photos"];
        v.timeline.apps = ["Code", "Photos", "msedge", "Notepad", "explorer", "WeChat"]
            .into_iter()
            .map(String::from)
            .collect();
        for m in 0..2 {
            for i in 0..12 {
                let t = origin + i as i64 * 100000;
                v.timeline.runs[m].push(Segment {
                    a: t,
                    b: t + 100000,
                    app: names[(i + 2 * m) % 6].into(),
                });
            }
            v.timeline.times[m] = (0..600).map(|i| origin + i * 2000).collect();
        }
        self.snap("single", true);
        let saved = self.model.clone();
        self.followScreens(center);
        self.exerciseHistoryTools();
        self.exportScreens(center);
        self.paritySidebar(center);
        self.model = saved;
        self.model.player.lane = 1;
        self.snap("secondary", true);
        self.model.player.lane = 2;
        self.snap("dual", true);
        self.model.timeline.stars = vec![(2, center)];
        self.snap("star", true);
        self.model.timeline.stars.clear();
        self.model.player.rate = 60;
        self.model.player.zoom = 0;
        self.snap("zoom", true);
        self.model.player.zoom = 1;
        self.model.player.pos = center + 20000;
        self.presenter.displays[0].front = Some(self.paritySample("left10.bgra", None));
        self.presenter.displays[1].front = Some(self.paritySample("right10.bgra", None));
        self.snap("drag", true);
        self.presenter.displays[0].front = Some(left.clone());
        self.presenter.displays[1].front = Some(right);
        self.model.player.pos = center;
        self.model.player.lane = 0;
        self.model.player.large = true;
        self.snap("enlarged", true);
        self.model.player.large = false;
        self.model.sheet = "time".into();
        self.model.calendarView.year = 2026;
        self.model.calendarView.month = 12;
        self.model.calendarView.day = 28;
        self.model.calendarView.entered[0] = 15;
        self.model.calendarView.entered[1] = 10;
        self.snap("calendar", true);
        self.model.sheet = "main".into();
        self.snap("menu", true);
        self.model.sheet = "help".into();
        self.snap("keys", true);
        self.model.sheet = "settings".into();
        self.snap("settings", true);
        self.model.picker = "backend".into();
        self.model.option = 0;
        self.snap("picker", true);
        self.model.picker = "-".into();
        self.model.prefs.watch = true;
        self.snap("hotkey", true);
        self.model.prefs.watch = false;
        self.model.picker = "days".into();
        self.model.option = 2;
        self.snap("days", true);
        self.model.picker = "-".into();
        self.model.prefs.days = 3;
        self.snap("warning", true);
        self.parityResults("search", "", "");
        self.parityResults("filter", "msedge", "");
        self.model.player.pos = origin + 2000;
        self.presenter.displays[0].front = Some(self.paritySample("left1.bgra", None));
        self.snap("result", true);
        self.model.player.pos = center;
        self.presenter.displays[0].front = Some(left.clone());
        self.model.prefs.days = 7;
        self.model.player.lane = 2;
        self.model.sheet = "text".into();
        self.model.ocrText = "山脊之上 · 航拍影像志".into();
        self.snap("text", true);
        self.model.sheet = "screens".into();
        self.snap("screens", true);
        self.model.sheet = "-".into();
        self.model.player.lane = 0;
        self.model.player.pos = origin + 504000;
        self.presenter.displays[0].front = Some(self.paritySample("left12.bgra", None));
        self.snap("jump", true);
        self.model.player.pos = center;
        self.presenter.displays[0].front = Some(left);
        self.parityResults("code", "Code", "");
        self.model.sheet = "settings".into();
        self.model.picker = "gib".into();
        self.model.option = 1;
        self.snap("gib", true);
        self.model.picker = "-".into();
        self.model.prefs.gib = 4;
        self.model.prefs.keys[0] = 0x378;
        self.model.prefs.hot = 1;
        self.model.notice("duplicate");
        self.snap("conflict", true);
        self.model.toast.clear();
        self.model.prefs.keys[0] = 0x320;
        self.model.prefs.hot = 0;
        self.parityResults("typed", "", "code");
        self.model.sheet = "welcome".into();
        self.model.player.lane = 2;
        self.snap("welcome", true);
        self.model.prefs.wgc = true;
        self.snap("compatible", true);
    }

    fn inlineSourceRow(&self, id: &str) -> f32 {
        self.surface
            .hits
            .iter()
            .find(|h| h.id == id && h.r.right - h.r.left < 110.)
            .map_or(-1., |h| h.r.top)
    }

    fn paritySidebar(&mut self, center: i64) {
        let v = &mut self.model;
        v.ask.chatOpen = true;
        v.ask.chatState = "done".into();
        v.ask.chatStart = -999.;
        v.cfg.providerLoaded = true;
        v.cfg.historyTools = true;
        v.cfg.configuredModel = "验收示例".into();
        v.ask.chatIndex = 0;
        let turn=AskTurn {
            done:true,searched:true,searches:2,at:center,keyword:"航拍".into(),pick:0,
            q:"刚才我看了哪些航拍资料？".into(),
            answer:"你在浏览器看过《山脊之上》，取景地是意大利多洛米蒂山脉。随后又在副屏查看了影像小组发来的素材预览。".into(),
            refs:vec![
                SearchResult {lane:0,t:center,text:"山脊之上  ·  AERIA".into(),thumbLane:0,app:"msedge".into(),..Default::default()},
                SearchResult {lane:1,t:center+2000,text:"影像小组  ·  素材预览".into(),thumbLane:1,app:"WeChat".into(),..Default::default()},
            ],
            ..Default::default()
        };
        v.ask.chats.push(vec![turn]);
        self.snap("ask-desktop", false);
        let t = self.model.turnMut().unwrap();
        t.answer="你看过两组**航拍资料**。\n\n- **《山脊之上》**拍摄于多洛米蒂山脉。\n- 林川在群里发了**川西素材预览**。\n\n> 仅凭预览，无法确定原片保存在哪里。".into();
        let end = |s: &str| utf16_len(&t.answer[..t.answer.find(s).unwrap() + s.len()]);
        t.anchors = vec![(end("山脉。"), 0), (end("素材预览**。"), 1)];
        self.snap("ask-rich", false);
        let first = self.inlineSourceRow("ask/ref0");
        assert!(
            first > 0. && self.inlineSourceRow("ask/ref1") > first,
            "both inline sources resolved on distinct lines"
        );
        let original = self.model.turn().unwrap().clone();
        let t = self.model.turnMut().unwrap();
        t.mid = center;
        t.refStarts = vec![center, center];
        t.refs[1].t = center;
        t.q = "两块屏幕同时打开，能确认什么？".into();
        t.answer="两个窗口都在显示航拍资料。\n\n## 可以确认\n- **主屏**打开了《山脊之上》，画面是多洛米蒂山脉。\n- **副屏**显示影像小组发来的素材预览。\n\n## 还不能确认\n两个窗口同时可见，无法据此判断你是否下载了原片。".into();
        let end = |s: &str| utf16_len(&t.answer[..t.answer.find(s).unwrap() + s.len()]);
        t.anchors = vec![
            (end("航拍资料。"), 0),
            (end("航拍资料。"), 1),
            (end("山脉。"), 0),
            (end("素材预览。"), 1),
        ];
        t.remeasure = true;
        self.snap("ask-citations", false);
        for i in 0..2 {
            let id = format!("ask/ref{i}");
            let numbers: Vec<_> = self
                .surface
                .hits
                .iter()
                .filter(|h| h.id == id && h.r.right - h.r.left < 32.)
                .collect();
            assert_eq!(
                numbers.len(),
                2,
                "both references to the same moment must be clickable"
            );
            assert!(self.hasHit(&format!("ask/continue/{i}")));
        }
        let t = self.model.turnMut().unwrap();
        *t = original;
        t.remeasure = true;
        t.activity = [
            "沿时间轴查找  ·  3 个时刻  ·  8 ms",
            "查看历史画面  ·  2 张  ·  54 ms",
            "放大画面细节  ·  1 张  ·  19 ms",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        let frame = |lane, at, crop, x, y, right, bottom| ViewedFrame {
            lane,
            at,
            crop,
            area: Mark {
                lane,
                at,
                x,
                y,
                right,
                bottom,
            },
        };
        t.views = vec![
            frame(0, center, false, 0., 0., 1., 1.),
            frame(1, center + 2000, false, 0., 0., 1., 1.),
            frame(0, center, true, 0.24, 0.58, 0.52, 0.79),
        ];
        t.expanded = true;
        self.snap("ask-visual-trace", false);
        assert!(
            self.inlineSourceRow("ask/ref0") > 0. && self.hasHit("ask/seen/2"),
            "verified visual trace links"
        );
        self.presenter.displays[0].frontAt = center;
        let t = self.model.turnMut().unwrap();
        t.views.clear();
        t.activity.clear();
        t.expanded = false;
        t.q = "把刚才浏览器的画面调出来".into();
        t.reveal = 0;
        t.answer = "已提交《**山脊之上**》的定位请求。".into();
        t.anchors.clear();
        self.snap("ask-reveal", false);
        let t = self.model.turnMut().unwrap();
        t.reveal = -1;
        t.q = "刚才看到的代码做了什么？".into();
        t.answer="这段 `capture.rs` 在**避免重复回读**。\n\n```rust\nif !needs_readback {\n    return Ok(None);\n}\n```\n\n| 条件 | 本帧处理 |\n| --- | --- |\n| 无变化 | 跳过 |\n| 有变化 | 继续处理 |".into();
        t.refs.clear();
        t.searched = false;
        let title = t.q.clone();
        self.snap("ask-code", false);
        assert!(
            self.surface
                .hits
                .iter()
                .any(|h| h.id.starts_with("ask/code/")),
            "copyable code block"
        );
        self.chatScrollScreens();
        for i in 0..15 {
            self.model.ask.chatTitles.push(ChatTitle {
                cid: 100 + i,
                mid: center,
                issued: center - i * 60000,
                title: title.clone(),
                follow: false,
            });
        }
        self.model.ask.chatPop = "history".into();
        self.model.ask.chatMenuScroll = 0;
        self.native(1.);
        self.model.ask.chatMenuScroll = self.model.ask.chatMenuLimit;
        self.snap("ask-long-history", false);
        assert!(
            self.hasHit("ask/history/14"),
            "earliest conversation reachable"
        );
    }

    fn parityResults(&mut self, name: &str, application: &str, query: &str) {
        let v = &mut self.model;
        v.resultsView.app = application.into();
        v.resultsView.query = query.into();
        v.caret = utf16_len(query);
        v.sheet = if application.is_empty() {
            "search"
        } else {
            "filter"
        }
        .into();
        v.resultsView.results.clear();
        let term = folded(query);
        for (m, runs) in v.timeline.runs.iter().enumerate() {
            for run in runs {
                if v.resultsView.results.len() >= 6 {
                    break;
                }
                if !application.is_empty() && run.app != application {
                    continue;
                }
                if !query.is_empty() && !folded(&run.app).contains(&term) {
                    continue;
                }
                let t = run.a + 2000 * (1 + v.resultsView.results.len() as i64);
                v.resultsView.results.push(SearchResult {
                    lane: m as i32,
                    t,
                    text: run.app.clone(),
                    thumbLane: m as i32,
                    ..Default::default()
                });
            }
        }
        assert_eq!(
            v.resultsView.results.len(),
            if application.is_empty() && query.is_empty() {
                6
            } else {
                4
            },
            "parity search"
        );
        self.snap(name, true);
        let v = &mut self.model;
        v.sheet = "-".into();
        v.resultsView.app.clear();
        v.resultsView.query.clear();
        v.caret = 0;
        v.resultsView.results.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn thumbnails_sample_the_exact_input_pixel_in_each_cell() {
        let mut pixels = vec![0u8; WIDTH * HEIGHT * 4];
        for (i, pixel) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            *pixel = (i as u32).to_le_bytes();
        }
        let thumb = thumbnail(&pixels);
        for (i, &pixel) in thumb.as_chunks::<4>().0.iter().enumerate() {
            assert_eq!(
                u32::from_le_bytes(pixel) as usize,
                5 * ((i / THUMB_W) * WIDTH + i % THUMB_W)
            );
        }
    }
}
