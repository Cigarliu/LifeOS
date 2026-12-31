//! Synthetic AVC fixture and opt-in, read-only playback measurements.
//! Only the synthetic fixture can write images.
use super::*;
use lifeos_win::measure::{benchmark_issued, benchmark_step, MeasurementUi};
use windows::Win32::{
    Graphics::Imaging::*,
    System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER},
};

#[derive(Default)]
pub struct Scenario {
    index: i32,
    logged: Option<i32>,
}
impl Ui {
    pub fn measureStep(&mut self) {
        let m = &self.model;
        let d = &self.presenter.displays;
        let o = &self.opening;
        let t = &self.presenter.playbackTrace;
        let snapshot = MeasurementUi {
            now: ms,
            frame_at: &|lane, time| m.frameAt(lane, time),
            segment: &|lane, i| {
                let run = &m.timeline.runs[lane as usize][i];
                (run.a, run.b)
            },
            times: [&m.timeline.times[0], &m.timeline.times[1]],
            runs: m.timeline.runs.each_ref().map(Vec::len),
            pos: m.player.pos,
            front_at: d.each_ref().map(|v| v.frontAt),
            reveal: intro::reveal(),
            present: self.presentCount,
            trace: [t.issued, t.published, t.late, t.skipped],
            last_draw: self.lastDraw,
            pair_ready: self.lastPairReady,
            ready: intro::ready_ms(),
            feedback: intro::feedback_ms(),
            milestones: [
                o.graphics,
                o.timeline,
                o.requested,
                o.canvas,
                o.decoded,
                o.presented,
            ],
            width: self.surface.width,
            height: self.surface.height,
            lane: m.player.lane,
            open: self.open,
            locked: self.locked,
            entered: self.entered,
            timeline: m.timeline.timelineReady,
            cover: intro::cover(),
            have: m.haveFrames(),
            painted: intro::painted(),
            reused: o.reused,
            playing: m.player.playing,
            complete: self.complete(),
            dirty: DIRTY.get(),
            front: d.each_ref().map(|v| v.front.is_some()),
            failure: d.each_ref().map(|v| !v.failure.is_empty()),
        };
        let mut target = 0;
        match benchmark_step(&snapshot, &mut target) {
            1 => {
                self.dismiss(0, true);
                self.launch()
            }
            mode @ (6 | 2 | 3) => {
                if mode == 6 {
                    self.model.player.lane = 2;
                    self.model.player.zoom = 1;
                    self.model.sheet = "-".into();
                    self.model.player.large = false
                }
                if mode != 3 {
                    self.forgetFrames()
                }
                benchmark_issued(ms());
                self.model.moveTo(target);
                repaint()
            }
            4 => {
                self.model.player.rate = 60;
                self.model.act("space", 0);
                repaint()
            }
            5 => {
                self.model.moveTo(target);
                self.model.act("space", 0);
                repaint()
            }
            code @ (-1 | -2) => {
                self.model.player.playing = false;
                unsafe { PostQuitMessage(if code == -1 { 0 } else { 14 }) }
            }
            _ => (),
        }
    }
    pub fn snap(&mut self, name: &str, reference: bool) {
        assert_eq!(self.testDir, "bridge", "no capture of real history");
        self.native(1.);
        let pixels = self.read(true);
        let dir = if reference {
            "target/parity"
        } else {
            "target/evidence"
        };
        std::fs::create_dir_all(dir).unwrap();
        let path = wide(&format!("{dir}/{name}.png"));
        let (w, h) = (self.surface.width as u32, self.surface.height as u32);
        assert_eq!(pixels.len(), (w * h * 4) as usize);
        unsafe {
            let f: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).unwrap();
            let file = f.CreateStream().unwrap();
            file.InitializeFromFilename(PCWSTR(path.as_ptr()), GENERIC_WRITE.0)
                .unwrap();
            let enc = f
                .CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())
                .unwrap();
            enc.Initialize(&file, WICBitmapEncoderNoCache).unwrap();
            let mut frame = None;
            enc.CreateNewFrame(&mut frame, std::ptr::null_mut())
                .unwrap();
            let frame = frame.unwrap();
            frame.Initialize(None).unwrap();
            frame.SetSize(w, h).unwrap();
            let mut fmt = GUID_WICPixelFormat32bppBGRA;
            frame.SetPixelFormat(&mut fmt).unwrap();
            assert_eq!(fmt, GUID_WICPixelFormat32bppBGRA);
            frame.WritePixels(h, w * 4, &pixels).unwrap();
            frame.Commit().unwrap();
            enc.Commit().unwrap();
        }
        eprintln!("Snapshot {name} {w}x{h}");
    }
    pub fn uploadFixture(&self, w: u32, h: u32, pixels: &[u8]) -> Picture {
        assert_eq!(pixels.len(), (w * h * 4) as usize);
        let tex = self.surface.texture(w, h, false).unwrap();
        unsafe {
            self.surface.ctx.as_ref().unwrap().UpdateSubresource(
                &tex,
                0,
                None,
                pixels.as_ptr().cast(),
                w * 4,
                0,
            )
        }
        std::sync::Arc::new(tex)
    }
    fn exercisePrefetch(&mut self) {
        let t = self.model.timeline.first;
        let right = self.presenter.displays[1].front.clone().unwrap();
        let saved = self.model.clone();
        let start = |ui: &mut Self| {
            ui.model.player.rate = 60;
            ui.model.moveTo(t);
            ui.model.act("space", 0);
            ui.queueAhead();
            let a = &ui.presenter.ahead;
            assert!(
                a.active() && a.ready() && a.due == t + 2000,
                "warm next pair"
            );
        };
        start(self);
        self.model.player.pos = t + 1999;
        self.scheduleFrames();
        assert!(
            self.presenter.displays[0].frontAt == t && self.presenter.ahead.active(),
            "no future frame"
        );
        self.model.act("space", 0);
        self.scheduleFrames();
        assert!(
            !self.presenter.ahead.active() && self.presenter.displays[0].frontAt == t,
            "pause discards prefetch"
        );
        start(self);
        self.model.player.playRun += 1;
        assert!(
            !self.useAhead() && !self.presenter.ahead.active(),
            "new play cancels previous run"
        );
        start(self);
        self.model.player.lane = 1;
        assert!(
            !self.useAhead() && !self.presenter.ahead.active(),
            "screen switch cancels pair"
        );
        self.model.player.lane = 2;
        start(self);
        self.model.player.pos = t + 2000;
        self.scheduleFrames();
        let d = &self.presenter.displays;
        assert!(
            !self.presenter.ahead.active()
                && d[0].frontAt == t + 2000
                && d[1].frontAt == t
                && d[1].front.as_deref() == Some(&*right),
            "pair due with one still display"
        );
        self.model = saved;
        self.scheduleFrames();
        assert!(
            self.complete() && self.presenter.displays.iter().all(|d| d.frontAt == t),
            "restore pair after prefetch"
        );
        eprintln!("Fast presenter: due, pause, run change, screen switch, static peer OK");
    }
    pub(super) fn resizeFixture(&mut self, w: i32, h: i32) {
        unsafe { SetWindowPos(self.host, None, 0, 0, w, h, SWP_NOACTIVATE | SWP_NOZORDER).unwrap() }
        self.openSurface();
        assert_eq!(
            (self.surface.width, self.surface.height),
            (w, h),
            "resize failed"
        );
        let p = self.surface.point(w / 2, h / 2);
        assert!(
            (p.X - 720.).abs() < 1.1 && (p.Y - 450.).abs() < 1.1,
            "pointer transform"
        );
    }
    fn fixtureAct(&mut self, op: &str, n: i64) {
        self.model.act(op, n);
        self.drain();
        repaint()
    }
    pub fn hasHit(&self, id: &str) -> bool {
        self.surface.hits.iter().any(|h| h.id == id)
    }
    fn bounds(&self, id: &str) -> Rect {
        self.surface
            .hits
            .iter()
            .find(|h| h.id == id)
            .unwrap_or_else(|| panic!("missing context control {id}"))
            .r
    }
    fn configuration(&mut self, j: Value) {
        self.model.update(&j)
    }
    pub(super) fn fixtureClick(&mut self, id: &str) {
        let r = self.bounds(id);
        let s = &self.surface;
        let x = (((r.left + r.right) / 2. - s.left) * s.scale).round() as isize;
        let y = (((r.top + r.bottom) / 2. - s.top) * s.scale).round() as isize;
        let p = LPARAM(x | (y << 16));
        assert!(self.input(self.host, WM_LBUTTONDOWN, WPARAM(0), p));
        assert_eq!(self.model.pointer.pressed, id);
        assert!(self.input(self.host, WM_LBUTTONUP, WPARAM(0), p));
    }

    // Use the same hit map, DirectWrite layouts and Win32 messages as production.
    // Synthetic content only. Capture source navigation and the long transcript
    // separately so transient drag state cannot alter the frozen parity scenes.
    pub(super) fn chatScrollScreens(&mut self) {
        let saved = self.model.clone();
        let hover = std::mem::take(&mut self.surface.hover);
        let mouse = |ui: &mut Self, msg: u32, x: f32, y: f32| {
            let s = &ui.surface;
            let px = ((x - s.left) * s.scale).round() as i16;
            let py = ((y - s.top) * s.scale).round() as i16;
            let lp = LPARAM((px as u16 as isize) | ((py as u16 as isize) << 16));
            assert!(ui.input(ui.host, msg, WPARAM(0), lp));
        };
        let a = &mut self.model.ask;
        a.chatPop.clear();
        a.chatTail = false;
        a.chatScroll = 0;
        a.chatGlide = -999.;
        let turn = self.model.turnMut().unwrap();
        turn.q = "今天在沟通哪些项目？".into();
        turn.answer=concat!(
            "## 会话记录\n",
            "| 序号 | 会话 | 时间 | 屏幕线索 |\n",
            "| --- | --- | --- | --- |\n",
            "| 1 | **测试小组** | 09:36:39（屏 1）| 在会话列表中看到群名，无法确认是否打开对话。 |\n",
            "| 2 | **界面设计讨论** | 10:20:10（屏 2）| 正在核对新版的界面细节。 |\n",
            "| 3 | **桌面工具交流组** | 11:41:23（屏 1）| 在搜索结果中出现了群名。 |\n",
            "| 4 | **跨平台应用开发小组** | 14:32:43（屏 1）| 讨论多屏环境下的窗口位置和滚动体验。 |\n\n",
            "## 使用概况\n- 今天有四段相关记录。\n- **集中时段** 为上午和午后。\n\n",
            "## 说明\n1. **采样间隔** 可能影响短暂事件的识别。\n2. **屏幕文字** 只能说明内容曾经可见。\n").into();
        turn.answer
            .push_str(&"\n- 部分记录来自会话列表。请核对原画面后再判断。".repeat(12));
        turn.remeasure = true;
        turn.height = 0.;
        self.clearAskMarkdown();
        self.snap("ask-table", false);
        let track = self.bounds(ASK_SCROLLBAR);
        assert!(track.right - track.left >= 17.);
        let latest = self.bounds("ask/latest");
        let follow = self.bounds("ask/track");
        assert!(follow.right < latest.left && latest.right < self.bounds("ask/help").left);
        for (r, key) in [(latest, "ask/latest"), (follow, "ask/track")] {
            assert_eq!(
                self.controlAt((r.left + r.right) * 0.5, (r.top + r.bottom) * 0.5),
                key
            );
        }
        assert!(
            latest.bottom < track.top,
            "jump action must not hide a single line"
        );
        let thumb = self.askScrollbar().unwrap().thumb();
        let (x, y) = (thumb.left - 6., (thumb.top + thumb.bottom) / 2.);
        mouse(self, WM_MOUSEMOVE, x, y);
        assert_eq!(self.surface.hover, ASK_SCROLLBAR);
        self.snap("ask-scroll-hover", false);
        mouse(self, WM_LBUTTONDOWN, x, y);
        assert!(self.model.ask.chatGrab.is_some());
        let next = (track.top + track.bottom) * 0.5;
        mouse(self, WM_MOUSEMOVE, x - 140., next);
        self.snap("ask-scroll-drag", false);
        let scrolled = self.model.ask.chatScroll;
        assert!(scrolled > 0 && scrolled < self.model.ask.chatLimit);
        mouse(self, WM_LBUTTONUP, x - 140., next);
        assert!(self.model.ask.chatGrab.is_none());
        assert_ne!(self.surface.hover, ASK_SCROLLBAR);
        self.native(1.);
        self.fixtureClick("ask/latest");
        self.native(1.);
        assert!(self.model.ask.chatTail && !self.hasHit("ask/latest"));
        assert_eq!(self.model.ask.chatScroll, self.model.ask.chatLimit);

        let turn = self.model.turnMut().unwrap();
        turn.answer = (1..=320)
            .map(|i| format!("- 第 {i} 条　**测试记录**　核对本次代码变更和测试结果。\n"))
            .collect();
        turn.remeasure = true;
        self.native(1.);
        let a = self.surface.rich.stats();
        assert!(a.blocks >= 320 && a.cached <= 128);
        // Scroll back and forth over the same small range at the tail.
        // A cache tied to the first 128 items would relayout these on re-entry.
        let loop_frames = |ui: &mut Self| {
            let mut times = Vec::new();
            for i in 0..32 {
                ui.scrollAsk(if i % 16 < 8 { -36 } else { 36 });
                ui.model.ask.advanceChatScroll(ms() + 150., false);
                let start = Instant::now();
                ui.native(1.);
                times.push(start.elapsed().as_micros() as u64);
            }
            times.sort_unstable();
            times
        };
        loop_frames(self);
        let before = self.surface.rich.stats();
        let samples = loop_frames(self);
        let after = self.surface.rich.stats();
        assert_eq!(before.parses, after.parses);
        assert_eq!(before.layouts, after.layouts);
        assert!(before.panelBuilds > 0);
        assert_eq!(before.panelBuilds, after.panelBuilds);
        assert!(after.cached <= 128);
        assert!((1..32 * 40).contains(&(after.visited - before.visited)));
        let mut report = json!({"frames":32,"blocks":after.blocks,"cachedLayouts":after.cached,
            "visited":after.visited-before.visited,"newLayouts":after.layouts-before.layouts,
            "newPanelBrushes":after.panelBuilds-before.panelBuilds,
            "reparses":after.parses-before.parses,"nativeDrawP50us":samples[15],"nativeDrawP95us":samples[30],
            "unit":"wall time around native draw submission, excluding display presentation","sortedUs":samples});
        self.scrollAsk(-420);
        self.model.ask.advanceChatScroll(ms() + 150., false);
        self.snap("ask-long-scroll", false);
        mouse(self, WM_LBUTTONDOWN, x, track.top + 4.);
        assert!(self.model.ask.chatGrab.is_some());
        mouse(self, WM_MOUSEMOVE, x - 200., track.bottom + 30.);
        mouse(self, WM_LBUTTONUP, x - 200., track.bottom + 30.);
        self.native(1.);
        assert!(self.model.ask.chatTail && self.model.ask.chatGrab.is_none());
        // Cross turn boundaries as well. The history window should be bounded
        // and the composer must survive both a wheel burst and reverse motion.
        let a = &mut self.model.ask;
        a.chatDraft = "这段对话的结论是什么？".into();
        a.chats[a.chatIndex as usize]=(1..=48).map(|i|AskTurn {
            mid:i,done:true,q:format!("第 {i} 次检查的结果是什么？"),
            answer:format!("已记录第 {i} 次检查。\n\n- **记录状态**　已保存\n- **测试结果**　滚动时保留输入草稿"),
            ..Default::default()
        }).collect();
        self.clearAskMarkdown();
        self.native(1.);
        let init = self.model.ask.chatScroll;
        let start = ms();
        for i in 0..10 {
            self.model.ask.queueChatScroll(-60, start + i as f64, true);
        }
        self.model.ask.advanceChatScroll(start + 16., true);
        assert!(self.model.ask.chatScroll < init && !self.model.ask.chatTail);
        self.model.ask.advanceChatScroll(start + 200., true);
        self.native(1.);
        assert!(self.model.ask.chatScroll < self.model.ask.chatLimit);
        let before = self.surface.rich.stats();
        let times = loop_frames(self);
        let after = self.surface.rich.stats();
        assert_eq!(before.panelBuilds, after.panelBuilds);
        assert!(self.surface.rich.visibleMarkdown.len() < 10);
        assert_eq!(self.model.ask.chatDraft, "这段对话的结论是什么？");
        report["conversation"] = json!({"turns":48,"frames":32,"nativeDrawP50us":times[15],"nativeDrawP95us":times[30],
                "newPanelBrushes":after.panelBuilds-before.panelBuilds,
                "newLayouts":after.layouts-before.layouts,"reparses":after.parses-before.parses});
        std::fs::write(
            "target/evidence/ask-scroll.json",
            serde_json::to_vec_pretty(&report).unwrap(),
        )
        .unwrap();
        eprintln!("Ask scroll {report}");

        self.model = saved;
        self.surface.hover = hover;
        self.clearAskMarkdown();
    }

    // Exercise the production hit map and key dispatch with synthetic host
    // replies only. Isolated mode drops every external update command.
    fn aboutScreens(&mut self) {
        use windows::Win32::UI::Input::KeyboardAndMouse::*;
        assert!(self.isolated && self.hasHit("about/open"));
        let saved = self.model.clone();
        let key = |ui: &mut Self, code: VIRTUAL_KEY| {
            assert!(ui.input(ui.host, WM_KEYDOWN, WPARAM(code.0 as usize), LPARAM(0)));
        };
        let reply = |ui: &mut Self, info: &Value| {
            ui.configuration(json!({"type":"update","update":info}));
        };
        self.fixtureClick("about/open");
        assert_eq!(self.model.sheet, "about");
        let mut info = json!({"status":"idle","installed":false,"auto":true,"autoDownload":true,
            "idle":false,"route":"auto","mirror":"","routes":["fastgit.cc","gh.gh-proxy.cn","wget.la"]});
        reply(self, &info);
        self.snap("about", false);
        for id in [
            "about/project",
            "about/check",
            "about/release",
            "about/routes",
            "about/auto",
            "about/autoDownload",
            "about/idle",
        ] {
            assert!(self.hasHit(id), "missing {id}");
        }
        assert!(!self.hasHit("about/install") && !self.hasHit("about/download"));
        self.fixtureClick("about/auto");
        self.native(1.);
        assert!(
            !self.hasHit("about/idle")
                && !self.hasHit("about/autoDownload")
                && !self.hasHit("about/check")
        );
        self.fixtureClick("about/auto");
        self.native(1.);
        self.fixtureClick("about/idle");
        self.native(1.);
        self.fixtureClick("about/routes");
        self.snap("update-routes", false);
        for id in ["auto", "direct", "wget.la", "custom"] {
            assert!(self.hasHit(&format!("about/route/{id}")));
        }
        self.fixtureClick("about/route/custom");
        self.native(1.);
        key(self, VK_TAB);
        assert!(self.model.editingMirror());
        self.replaceQuery("https://mirror.example.com/");
        self.snap("update-custom", false);
        assert!(self.hasHit("about/save") && !self.hasHit("about/check"));
        key(self, VK_RETURN);
        info["autoDownload"] = json!(false);
        info["idle"] = json!(true);
        info["route"] = json!("custom");
        info["mirror"] = json!("https://mirror.example.com/");
        reply(self, &info);
        self.native(1.);
        self.fixtureClick("about/routes");
        self.native(1.);
        self.fixtureClick("about/route/auto");
        self.native(1.);
        self.fixtureClick("about/save");
        info["route"] = json!("auto");
        reply(self, &info);
        self.native(1.);
        self.fixtureClick("about/check");
        self.snap("update-checking", false);
        assert!(!self.hasHit("about/check"));
        info["status"] = json!("error");
        info["message"] = json!("连接超时。请检查网络后重试，或切换下载来源。");
        reply(self, &info);
        self.snap("about-error", false);
        self.fixtureClick("about/check");
        info["status"] = json!("available");
        // Keep the synthetic release ahead of the actual binary on every build.
        info["version"] = json!(format!(
            "{}.{}.{}",
            env!("CARGO_PKG_VERSION_MAJOR"),
            env!("CARGO_PKG_VERSION_MINOR"),
            env!("CARGO_PKG_VERSION_PATCH").parse::<u64>().unwrap() + 1
        ));
        info["message"] = json!("");
        info["bytes"] = json!(8388608);
        info["notes"] = json!(concat!(
            "•  回溯时可以用方向键逐帧定位，支持跨天查找。\n",
            "•  修复切换双屏预览时偶尔出现的短暂闪烁。\n",
            "•  降低长时间录制时的内存占用。\n\n",
            "安装说明\n",
            "已有记录、搜索索引和设置都会保留。\n",
            "请先保存正在进行的工作，更新期间将暂停采集。\n",
            "更多说明请查看 GitHub 发布页。"
        ));
        reply(self, &info);
        self.snap("about-update", false);
        assert!(self.hasHit("about/download") && self.model.scrollMax > 0);
        key(self, VK_NEXT);
        assert!(self.model.scroll > 0);
        key(self, VK_PRIOR);
        self.fixtureClick("about/download");
        info["status"] = json!("downloading");
        info["source"] = json!("wget.la");
        info["progress"] = json!(42);
        reply(self, &info);
        self.snap("about-download", false);
        assert!(!self.hasHit("about/download") && !self.hasHit("about/install"));
        self.resizeFixture(1366, 768);
        self.snap("update-progress-768", false);
        assert!(!self.hasHit("about/routes") && !self.hasHit("about/auto"));
        self.fixtureClick("about/back");
        assert_eq!(self.model.sheet, "settings");
        key(self, VK_ESCAPE);
        assert_eq!(self.model.sheet, "-");
        self.model.ask.chatOpen = false;
        self.model.resultsView.saved.valid = false;
        self.resizeFixture(1440, 900);
        self.snap("update-badge", false);
        self.fixtureClick("about/badge");
        self.native(1.);
        assert!(self.hasHit("about/later") && !self.hasHit("about/confirm"));
        info["status"] = json!("error");
        info["message"] = json!("更新包下载中断。请重试或选择其他下载来源。");
        reply(self, &info);
        self.snap("update-retry", false);
        self.fixtureClick("about/download");
        self.native(1.);
        assert!(!self.hasHit("about/download") && !self.hasHit("about/install"));
        key(self, VK_ESCAPE);
        assert_eq!(self.model.sheet, "-");
        info["status"] = json!("ready");
        info["message"] = json!("");
        info["progress"] = json!(100);
        reply(self, &info);
        self.snap("update-badge-ready", false);
        self.fixtureClick("about/badge");
        self.snap("update-confirm-portable", false);
        assert!(self.hasHit("about/confirm") && !self.hasHit("about/install"));
        self.fixtureClick("about/details");
        self.native(1.);
        assert!(self.hasHit("about/install") && self.hasHit("about/folder"));
        self.fixtureClick("about/install");
        self.native(1.);
        self.fixtureClick("about/later");
        assert_eq!(self.model.sheet, "-");
        info["idleBlocked"] = json!(true);
        reply(self, &info);
        self.native(1.);
        self.fixtureClick("about/badge");
        key(self, VK_ESCAPE);
        self.native(1.);
        key(self, VK_NEXT);
        self.snap("update-later", false);
        assert_eq!((self.model.scroll, self.model.scrollMax), (2, 2));
        assert!(self.hasHit("about/back") && !self.hasHit("about/later"));
        // A second session illustrates the installer variant.
        key(self, VK_ESCAPE);
        self.model = saved.clone();
        self.native(1.);
        self.fixtureClick("about/open");
        info["installed"] = json!(true);
        info["idleBlocked"] = json!(false);
        reply(self, &info);
        self.snap("about-ready", false);
        self.resizeFixture(1024, 768);
        self.snap("update-ready-narrow", false);
        let install = self.bounds("about/install");
        assert!((install.right - install.left) * self.surface.scale > 132.);
        self.fixtureClick("about/install");
        self.resizeFixture(1440, 900);
        self.snap("update-confirm", false);
        assert_eq!(self.model.focus, "about/later");
        self.fixtureClick("about/confirm");
        self.native(1.);
        assert!(!self.hasHit("about/install") && !self.hasHit("about/confirm"));
        self.model = saved;
        self.native(1.);
    }

    fn modelScreens(&mut self) {
        use windows::Win32::UI::Input::KeyboardAndMouse::*;
        assert!(self.isolated && self.model.sheet == "settings");
        let saved = self.model.clone();
        self.native(1.);
        self.fixtureClick("cfg/open");
        let config = json!({"type":"modelConfig","enabled":true,"base":"https://example.invalid/v1",
            "model":"example-vision","hasKey":true,"tools":true,"vision":true,"thinking":true,
            "effort":"high","context":262144,"output":65536});
        self.configuration(config.clone());
        assert!(
            self.model.cfg.provider.input[1].is_empty(),
            "no saved key in screenshot"
        );
        let checkPage = |ui: &Self, page: ProviderPage| {
            assert_eq!(ui.model.cfg.provider.page, page);
            for (_, id, _) in ProviderPage::TABS {
                let tab = ui.bounds(id);
                assert!(tab.top >= 120. && tab.bottom < 175.);
            }
            for (id, left, right) in [("cfg/cancel", 784., 889.), ("cfg/save", 900., 1017.)] {
                let r = ui.bounds(id);
                assert_eq!(
                    (r.left, r.top, r.right, r.bottom),
                    (left, 776., right, 817.)
                );
            }
            for id in [
                "cfg/field0",
                "cfg/field1",
                "cfg/field2",
                "cfg/test",
                "cfg/list",
            ] {
                assert_eq!(ui.hasHit(id), page == ProviderPage::Connection, "{id}");
            }
            for id in [
                "cfg/field3",
                "cfg/field4",
                "cfg/size7",
                "cfg/tools",
                "cfg/vision",
                "cfg/thinking",
            ] {
                assert_eq!(ui.hasHit(id), page == ProviderPage::Capabilities, "{id}");
            }
            for id in ["cfg/confirmText", "cfg/memory", "cfg/soul"] {
                assert_eq!(ui.hasHit(id), page == ProviderPage::Privacy, "{id}");
            }
        };
        self.resizeFixture(1366, 768);
        self.snap("model-editor-768", false);
        checkPage(self, ProviderPage::Connection);
        self.resizeFixture(1440, 900);
        self.snap("model-editor", false);
        checkPage(self, ProviderPage::Connection);
        let before_center = self.model.clone();
        self.fixtureClick("cfg/center");
        self.configuration(json!({"type":"chatStore","op":"memories","memories":[
        {"id":13,"text":"项目最近一次集成使用双屏工作站。"},
        {"id":9,"text":"每周复盘先列出待确认项。","automatic":true},
        {"id":8,"text":"尺寸统一用毫米。","automatic":true}]}));
        self.native(1.);
        self.fixtureClick("cfg/memoAutoOnly");
        self.snap("memory-filter", false);
        assert!(!self.hasHit("cfg/memoDrop0") && self.hasHit("cfg/memoDrop1"));
        self.fixtureClick("cfg/memoItem1");
        assert_eq!(self.model.cfg.provider.memoEdit, 9);
        self.model.cfg.provider.input[6] = "请先列出日期。".into();
        self.native(1.);
        self.fixtureClick("cfg/memoDrop2");
        assert_eq!(self.model.cfg.provider.memoConfirm, 0);
        self.native(1.);
        self.fixtureClick("cfg/memoBack");
        self.snap("memory-unsaved", false);
        assert!(self.model.cfg.provider.memoryPage);
        self.fixtureClick("cfg/memoReset");
        self.native(1.);
        self.fixtureClick("cfg/memoBack");
        assert!(!self.model.cfg.provider.memoryPage && self.model.cfg.provider.input[6].is_empty());
        self.model = before_center;
        self.native(1.);
        self.fixtureClick("cfg/field2");
        assert_eq!(self.model.cfg.provider.field, 2);
        self.fixtureClick("cfg/tabCapabilities");
        self.resizeFixture(1366, 768);
        self.snap("model-capabilities-768", false);
        checkPage(self, ProviderPage::Capabilities);
        self.resizeFixture(1440, 900);
        self.snap("model-capabilities", false);
        checkPage(self, ProviderPage::Capabilities);
        assert!(!self.model.editingProvider());
        self.fixtureClick("cfg/field3");
        assert!(self.input(
            self.host,
            WM_KEYDOWN,
            WPARAM(VK_RETURN.0 as usize),
            LPARAM(0)
        ));
        assert_eq!(self.model.focus, "cfg/field4");
        self.fixtureClick("cfg/effort");
        self.snap("model-effort", false);
        assert!(self.hasHit("cfg/choice5") && !self.hasHit("cfg/save"));
        self.fixtureClick("cfg/choice3");
        assert_eq!(self.model.cfg.provider.effort, 3);
        self.native(1.);
        self.fixtureClick("cfg/tabPrivacy");
        self.resizeFixture(1366, 768);
        self.snap("model-privacy-768", false);
        checkPage(self, ProviderPage::Privacy);
        self.resizeFixture(1440, 900);
        self.snap("model-privacy", false);
        checkPage(self, ProviderPage::Privacy);
        self.fixtureClick("cfg/memory");
        self.configuration(json!({"type":"chatStore","op":"memories","memories":[{"id":1,"text":"默认使用简体中文，先给结论。"},{"id":2,"text":"时间统一使用 24 小时制。"}]}));
        self.snap("model-memory", false);
        assert!(
            self.hasHit("cfg/field6")
                && self.hasHit("cfg/memoItem0")
                && self.hasHit("cfg/memoDrop1")
                && !self.hasHit("cfg/test"),
            "preferences editor and independently removable notes"
        );
        let mem_original = self.model.clone();
        self.configuration(json!({"type":"chatStore","op":"memories","memories":[{"id":1,"text":"默认使用简体中文，先给结论。"}],"candidates":[{"id":22,"cid":6,"mid":66,"kind":"preference","text":"每周报告优先列出风险和待决事项。","at":self.model.player.pos,"count":2}]}));
        self.snap("memory-candidates", false);
        assert!(self.hasHit("cfg/memoSkip0") && self.hasHit("cfg/memoKeep0"));
        self.fixtureClick("cfg/memoKeep0");
        self.snap("memory-confirm", false);
        assert!(self.hasHit("cfg/memoAccept") && !self.hasHit("cfg/memoClear"));
        self.fixtureClick("cfg/memoReviewBack");
        self.model = mem_original;
        self.native(1.);
        self.fixtureClick("cfg/memoItem0");
        assert!(
            self.model.cfg.provider.field == 6 && self.model.caret > 0,
            "preference editor focus"
        );
        self.fixtureClick("cfg/memoBack");
        assert!(
            !self.model.cfg.provider.memoryPage && self.model.cfg.provider.notes.is_empty(),
            "close releases personal notes"
        );
        self.native(1.);
        self.fixtureClick("cfg/visual");
        self.snap("model-visual", false);
        self.fixtureClick("cfg/choice2");
        self.native(1.);
        self.fixtureClick("cfg/quality");
        self.snap("model-quality", false);
        self.fixtureClick("cfg/choice3");
        assert!(
            self.model.cfg.provider.visual == 2
                && self.model.cfg.provider.alwaysChosen
                && self.model.cfg.provider.quality == 3,
            "explicit visual grant"
        );
        self.model.act("cfg/visual", 0);
        self.model.act("cfg/choice1", 0);
        self.model.act("cfg/quality", 0);
        self.model.act("cfg/choice0", 0);
        self.native(1.);
        assert!(self.hasHit("cfg/soul"), "personal style in model settings");
        self.fixtureClick("cfg/soul");
        self.replaceQuery("用中文回答，先给结论和可信时间。\r\n\r\n我提出技术判断时，请直接指出问题。\n信息不足时，说明还缺哪些证据。");
        assert!(
            self.model.cfg.provider.soulPage && !self.model.cfg.provider.input[5].contains('\r'),
            "multiline prompt normalization"
        );
        self.snap("model-soul", false);
        assert!(
            self.hasHit("cfg/soulReset") && self.hasHit("cfg/field5") && !self.hasHit("cfg/test"),
            "no covered controls"
        );
        self.fixtureClick("cfg/soulDone");
        self.model.act("cfg/soul", 0);
        self.model.act("cfg/soulReset", 0);
        assert!(
            self.model.cfg.provider.input[5].is_empty(),
            "reset to empty"
        );
        self.model.act("esc", 0);
        assert!(
            !self.model.cfg.provider.input[5].is_empty() && !self.model.cfg.provider.soulPage,
            "cancel keeps prior style"
        );
        self.native(1.);
        assert!(
            self.hasHit("cfg/enabled") && self.hasHit("cfg/confirmText"),
            "independent model and confirmation switches"
        );
        self.fixtureClick("cfg/confirmText");
        self.snap("model-direct", false);
        assert!(
            self.model.cfg.provider.enabled
                && !self.model.cfg.provider.confirmText
                && self.model.cfg.provider.directTextChosen,
            "text direct mode keeps Ask enabled"
        );
        self.fixtureClick("cfg/tabConnection");
        self.native(1.);
        self.fixtureClick("cfg/list");
        self.configuration(
            json!({"type":"modelResult","id":self.model.cfg.providerId,"ok":true,
            "models":["example-local","example-vision","example-tools"]}),
        );
        self.snap("model-list", false);
        assert_eq!(self.model.cfg.provider.index, 1);
        assert!(self.hasHit("cfg/choice0") && !self.hasHit("cfg/save"));
        self.fixtureClick("cfg/choice0");
        let c = &self.model.cfg.provider;
        assert_eq!(c.input[2], "example-local");
        assert!(c.input[5].is_empty() && c.confirmText && !c.directTextChosen);
        assert_eq!(self.model.focus, "cfg/field2");
        self.native(1.);
        self.fixtureClick("cfg/models");
        self.native(1.);
        self.fixtureClick("cfg/choice1");
        self.native(1.);
        self.fixtureClick("cfg/tabCapabilities");
        self.native(1.);
        self.fixtureClick("cfg/size0");
        self.fixtureClick("cfg/tabPrivacy");
        self.native(1.);
        self.fixtureClick("cfg/save");
        assert!(self.model.cfg.provider.error && !self.model.cfg.provider.saving);
        assert_eq!(self.model.focus, "cfg/field4");
        self.native(1.);
        checkPage(self, ProviderPage::Capabilities);
        self.fixtureClick("cfg/size3");
        self.fixtureClick("cfg/vision");
        self.fixtureClick("cfg/tabPrivacy");
        self.native(1.);
        assert!(!self.hasHit("cfg/visual") && !self.hasHit("cfg/quality"));
        self.fixtureClick("cfg/save");
        assert!(self.model.cfg.provider.saving);
        // Inspect the synthetic command before the isolated host drops it.
        COMMANDS.with_borrow(|queue| {
            let Some(Effect::Send(raw)) = queue.back() else {
                panic!("missing model save");
            };
            let request: Value = serde_json::from_str(raw).unwrap();
            assert_eq!(request["cmd"], "modelSave");
            assert_eq!(request["model"], "example-vision");
            assert_eq!(request["context"], 262144);
            assert_eq!(request["output"], 65536);
            assert_eq!(request["effort"], "medium");
            assert_eq!(request["vision"], false);
            assert_eq!(request["confirmText"], true);
            assert_eq!(request["soul"], "");
        });
        self.native(1.);
        assert!(!self.hasHit("cfg/save") && !self.hasHit("cfg/tabConnection"));
        self.configuration(
            json!({"type":"modelSaved","enabled":true,"model":"example-vision",
            "vision":false,"tools":true,"context":262144,"output":65536,"effort":"medium"}),
        );
        assert_eq!(self.model.sheet, "settings");
        self.native(1.);
        self.fixtureClick("cfg/open");
        self.configuration(config);
        self.native(1.);
        self.fixtureClick("cfg/tabPrivacy");
        self.native(1.);
        self.fixtureClick("cfg/cancel");
        assert_eq!(self.model.sheet, "settings");
        self.model = saved;
    }

    fn watchScreens(&mut self) {
        assert!(self.isolated && self.hasHit("watch/open"));
        let saved = self.model.clone();
        self.fixtureClick("watch/open");
        self.configuration(json!({"type":"watch","watch":{
            "base":"https://example.invalid/v1/systemone","model":"example","hasKey":true,
            "allowText":true,"allowImages":true,"allowDirect":true,"status":"已启用 1 条","checks":18,"unknown":2,
            "policies":[
                {"id":3,"state":"draft","evidence":"visual","app":"editor","title":"文档导出","question":"前台编辑器是否显示了文档导出完成的结果？","cooldown_minutes":30},
                {"id":2,"state":"enabled","app":"","title":"文件同步","question":"是否有文件同步完成？","cooldown_minutes":10,"expires":1721012034000i64},
                {"id":1,"state":"paused","app":"viewer","title":"查看预览","question":"是否打开了文档预览？","cooldown_minutes":5}
            ],
            "hits":[
                {"id":5,"policy_id":2,"title":"文件同步","at":1720013034000i64,"lane":1,"app":"editor","reason":"文字与应用命中","feedback":""},
                {"id":4,"policy_id":2,"title":"文件同步","at":1720012034000i64,"lane":0,"app":"viewer","reason":"文字与应用命中","feedback":"correct"}
            ]
        }}));
        self.snap("watch-rules", false);
        assert!(
            self.hasHit("watch/review/3")
                && self.hasHit("watch/pause/2")
                && self.hasHit("watch/drop/1")
                && !self.hasHit("watch/enable")
        );
        self.fixtureClick("watch/review/3");
        self.snap("watch-review", false);
        assert!(
            self.hasHit("watch/enable")
                && self.hasHit("watch/images")
                && self.hasHit("watch/direct")
                && !self.model.watch.images
                && !self.model.watch.direct
                && !self.hasHit("watch/pause/2")
        );
        self.fixtureClick("watch/images");
        self.snap("watch-review-auto", false);
        assert!(self.model.watch.images && !self.model.watch.direct);
        self.fixtureClick("watch/direct");
        self.snap("watch-review-direct", false);
        assert!(self.model.watch.images && self.model.watch.direct);
        self.fixtureClick("watch/images");
        self.native(1.);
        assert!(self.model.watch.images && !self.model.watch.direct);
        self.fixtureClick("watch/text");
        self.native(1.);
        assert!(!self.model.watch.images && !self.model.watch.direct);
        // Stress long CJK questions and URLs. The confirmation is withheld
        // until the last line is visible, also on the portrait surface.
        self.model.watch.data["policies"][0]["question"] = "证".repeat(240).into();
        self.model.watch.data["base"] =
            format!("https://example.invalid/{}", "x".repeat(750)).into();
        for (width, height) in [(1920, 1080), (1080, 1920), (1440, 900)] {
            self.resizeFixture(width, height);
            self.model.watch.scroll = 0;
            self.native(1.);
            assert!(self.hasHit("watch/next") && !self.hasHit("watch/enable"));
            for _ in 0..20 {
                if !self.hasHit("watch/next") {
                    break;
                }
                self.fixtureClick("watch/next");
                self.native(1.);
            }
            let r = self.bounds("watch/enable");
            assert_eq!(
                self.controlAt((r.left + r.right) / 2., (r.top + r.bottom) / 2.),
                "watch/enable"
            );
        }
        self.model.act("esc", 0);
        self.model.watch.data["base"] = "https://example.invalid/v1/systemone".into();
        self.model.act("watch/hits", 0);
        self.model.watch.data["hits"][0]["unread"] = true.into();
        self.snap("watch-hits", false);
        assert!(self.hasHit("watch/question/5") && self.hasHit("watch/readAll"));
        assert!(self.hasHit("watch/seek/5") && self.hasHit("watch/incorrect/4"));
        self.fixtureClick("watch/correct/5");
        assert!(self.model.watch.pending && self.model.watch.locating.is_none());
        self.configuration(json!({"type":"watch","watch":self.model.watch.data}));
        self.native(1.);
        self.fixtureClick("watch/service");
        self.snap("watch-chat-access", false);
        assert!(
            self.hasHit("watch/ask")
                && self.hasHit("watch/memory")
                && self.hasHit("watch/probeImage")
        );
        self.fixtureClick("watch/ruleAccess");
        self.snap("watch-service", false);
        self.model.watch.probe_result = "已识别测试图中的红色 · 427 ms".into();
        self.snap("watch-test-image", false);
        self.model.watch.probe_result.clear();
        self.native(1.);
        assert!(
            self.hasHit("cfg/field1")
                && self.hasHit("watch/text")
                && self.hasHit("watch/direct")
                && self.model.watch.allowDirect
                && !self.hasHit("cfg/eye")
                && !self.hasHit("cfg/models")
                && self.model.cfg.provider.input[1].is_empty()
        );
        self.fixtureClick("watch/images");
        self.native(1.);
        assert!(!self.model.watch.allowDirect && !self.hasHit("watch/direct"));
        self.fixtureClick("watch/images");
        self.native(1.);
        assert!(!self.model.watch.allowDirect && self.hasHit("watch/direct"));
        self.fixtureClick("watch/direct");
        self.native(1.);
        assert!(self.model.watch.allowDirect);
        self.fixtureClick("watch/official");
        self.snap("watch-official", false);
        assert!(
            !self.model.watch.allowText
                && !self.model.watch.allowImages
                && !self.model.watch.allowDirect
                && !self.hasHit("watch/direct")
                && !self.model.cfg.provider.hasKey
        );
        assert_eq!(
            self.model.cfg.provider.input[0],
            crate::watch::DEFAULT_ENDPOINT
        );
        self.fixtureClick("watch/self");
        self.snap("watch-d1", false);
        assert_eq!(self.model.cfg.provider.input[2], "d1-2b");
        assert!(
            self.model.cfg.provider.input[0].is_empty()
                && self.model.cfg.provider.input[1].is_empty()
        );
        // Equal-length dummy values must produce identical key-field pixels.
        // Neither image is written to disk.
        self.fixtureClick("cfg/field1");
        let mut prior: Option<Vec<u8>> = None;
        for dummy in ["widthiii", "widthWWW"] {
            self.model.selecting = true;
            self.replaceQuery(dummy);
            self.native(1.);
            assert!(self
                .surface
                .layouts
                .borrow()
                .keys()
                .all(|key| !key.0.contains(dummy)));
            let image = self.read(true);
            if let Some(previous) = prior.as_ref() {
                for y in 332..369 {
                    let span = (y * 1440 + 414) * 4..(y * 1440 + 1024) * 4;
                    assert!(
                        previous[span.clone()] == image[span],
                        "unmasked service key"
                    );
                }
            }
            prior = Some(image);
        }
        self.model.act("esc", 0);
        assert!(self.model.cfg.provider.input[1].is_empty());
        self.model.act("esc", 0);
        assert_eq!(self.model.sheet, "settings");
        self.model = saved;
    }
    pub(super) fn reply(&mut self, mut j: Value) {
        j["type"] = "ask".into();
        j["id"] = self.model.ask.chatId.into();
        self.configuration(j)
    }
    fn respond(&mut self, question: &str, answer: &str) {
        self.model.setDraft(question);
        self.model.act("ask/send", 0);
        self.reply(json!({"state":"done","text":answer,"contextUsed":3850,"contextMax":16384,"contextReported":true,"contextTurns":self.model.ask.chats[0].len()-1}));
    }
    pub fn qaStep(&mut self) {
        let index = self.qa.index;
        if self.qa.logged != Some(index) {
            self.qa.logged = Some(index);
            eprintln!("UI exercise step {index}");
        }
        if !self.entered
            || intro::cover()
            || !self.complete()
            || self.presenter.thumbId != 0
            || DIRTY.get()
        {
            return;
        }
        if self.testDir == "welcome" {
            if index != 0 {
                return;
            }
            self.qa.index += 1;
            send(r#"{"cmd":"ready"}"#);
            send(r#"{"cmd":"backend","path":3}"#);
            assert_eq!(self.model.tools.tour, 1, "first launch must show the tour");
            assert!(!self.hasHit("start") && !self.hasHit("cancel"));
            let mode = std::env::var("LIFEOS_TEST_WELCOME").unwrap_or_default();
            if mode == "dda" {
                for next in [2, 3, 0] {
                    self.model.act("tour/next", 0);
                    assert_eq!(self.model.tools.tour, next);
                }
            } else if mode == "escape" {
                unsafe {
                    self.handle(self.host, WM_KEYDOWN, WPARAM(27), LPARAM(0));
                }
            } else {
                self.model.act("tour/close", 0);
            }
            assert_eq!(self.model.tools.tour, 0);
            assert_eq!(self.model.sheet, "welcome");
            assert!(self.welcoming && self.welcomeChoice.is_none());
            match mode.as_str() {
                mode @ ("dda" | "wgc") => {
                    self.model
                        .act(if mode == "dda" { "mode3" } else { "mode2" }, 0);
                    self.model.act("start", 0);
                    self.model.act("start", 0)
                }
                "escape" => unsafe {
                    self.handle(self.host, WM_KEYDOWN, WPARAM(27), LPARAM(0));
                },
                "close" => self.model.act("closeView", 0),
                _ => {
                    self.model.act("mode2", 0);
                    self.model.act("cancel", 0)
                }
            }
            return;
        }
        if self.testDir != "bridge" {
            return;
        }
        match index {
            0 => {
                assert!(intro::painted() && self.gate.ignored >= 64, "entry burst");
                self.exerciseControls();
                self.parity();
                assert!(
                    self.presenter.displays[0].front.is_some() && self.model.player.lane == 0,
                    "first AVC decode: {}",
                    self.model.player.frameError[0]
                );
                self.snap("single", false);
                self.surface.hover = "more".into();
                self.snap("hover", false);
                self.surface.hover.clear();
                self.fixtureAct("tab", 0)
            }
            1 => {
                assert!(
                    self.presenter.displays[1].front.is_some() && self.model.player.lane == 1,
                    "second AVC track"
                );
                self.snap("secondary", false);
                self.fixtureAct("tab", 0)
            }
            2 => {
                assert!(
                    self.presenter.displays.iter().all(|d| d.front.is_some())
                        && self.model.player.lane == 2,
                    "synchronized tracks"
                );
                self.snap("dual", false);
                self.resizeFixture(1920, 1080);
                self.snap("wide", false);
                self.resizeFixture(1080, 1920);
                self.snap("portrait", false);
                self.resizeFixture(W as i32, H as i32);
                self.fixtureAct("fav", 0)
            }
            3 => {
                if !self.model.starred() {
                    return;
                }
                self.snap("star", false);
                self.fixtureAct("out", 0);
                self.snap("zoom", false);
                for j in 0..24 {
                    self.fixtureAct(if j % 2 == 1 { "oldest" } else { "latest" }, 0);
                    self.scheduleFrames();
                    self.drain()
                }
            }
            4 => {
                assert!(
                    self.presenter
                        .displays
                        .iter()
                        .all(|d| d.frontAt == self.model.timeline.first),
                    "stale pair"
                );
                self.exercisePrefetch();
                self.snap("drag", false);
                self.fixtureAct("view", 0);
                self.fixtureAct("dbl", 0);
                self.snap("enlarged", false);
                self.fixtureAct("esc", 0);
                self.fixtureAct("when", 0);
                self.snap("calendar", false);
                self.fixtureAct("t1", 0);
                self.snap("jump", false);
                self.fixtureAct("esc", 0);
                self.fixtureAct("more", 0);
                self.snap("menu", false);
                self.fixtureAct("keys", 0);
                self.snap("keys", false);
                self.fixtureAct("esc", 0);
                self.fixtureAct("screens", 0);
                self.snap("screens", false);
                self.fixtureAct("esc", 0);
                self.fixtureAct("diag", 0);
                {
                    let base = self.model.prefs.diagnostics.clone();
                    let backend = self.model.prefs.backend;
                    self.model.prefs.backend = 3;
                    self.model.prefs.diagnostics=concat!("本段平均 CPU    2.125%\n后台 CPU    近 10 / 60 秒 1.25% / 2.03% · 秒样本 P95 4.80% · 本段峰值 8.10% · OCR 延后 3 次\n","工作集 / 显存峰值    125.8 MiB / 64.0 MiB\n本地识别    屏 2 · 全屏 640 ms · 线程 CPU 540 ms · 全屏 142 / 增量 201 / 复用 21\n","采集    C · DXGI Desktop Duplication · 2 屏 · 2 秒\n屏幕 1    1920 × 1080 · HW MFT / HEVC Encoder / D3D11 NV12 / Q82 / GOP30\n","屏幕 2    1920 × 1080 · HW MFT / HEVC Encoder / D3D11 NV12 / Q82 / GOP30\n编码格式    HEVC · CQ 82\n提交 / 复用    36 / 34 帧\n","回溯呼出    首绘 35 ms · 就绪 302 ms\n历史库    1.2 GiB · 3481 帧\n数据    本地 DPAPI · 7 天 / 2 GiB\n系统    Windows 26100 · x64\n版本    界面测试数据\n").into();
                    self.snap("diag", false);
                    let old_len = self.model.prefs.diagnostics.len();
                    self.model.prefs.diagnostics.push_str("历史库可用空间    不足 1 GiB · 624 MiB\n后台关注    已停用，请检查关注设置和本地存储\n");
                    self.snap("diag-alerts", false);
                    self.model.prefs.diagnostics.truncate(old_len);
                    self.native(1.);
                    assert!(self.model.scrollMax > 0, "scrollable diagnostics");
                    self.model.scroll = self.model.scrollMax;
                    self.snap("diag-bottom", false);
                    self.model.prefs.diagnostics = base;
                    self.model.prefs.backend = backend;
                }
                self.fixtureAct("esc", 0);
                self.fixtureAct("privacy", 0);
                self.model.update(
                    &json!({"type":"storageEstimate","text":"视频 0.1 MiB · 记录不足一天，暂不预测"}),
                );
                self.snap("privacy", false);
                assert!(self.hasHit("continuity"));
                let prefs = self.model.prefs.clone();
                self.model.prefs.paused = false;
                self.model.prefs.excludedCount = 0;
                self.model.prefs.privacyBlocked = false;
                self.model.prefs.backend = 3;
                self.fixtureAct("continuity", 0);
                assert_eq!(self.model.sheet, "confirm");
                self.snap("continuity-permission", false);
                self.fixtureAct("cancel", 0);
                assert_eq!(self.model.sheet, "privacy");
                self.model
                    .update(&json!({"type":"continuity","enabled":true}));
                self.snap("continuity-active", false);
                self.model.prefs = prefs;
                self.native(1.);
                assert!(self.hasHit("backup"));
                self.model.update(&json!({"type":"target","path":r"D:\LifeOS\备份\2026-12-30\history.db","backup":true}));
                self.snap("privacy-backup", false);
                assert_eq!(self.model.confirmAction, "backupApproved");
                self.fixtureAct("cancel", 0);
                assert_eq!(self.model.sheet, "privacy");
                self.native(1.);
                assert!(self.hasHit("eraseCursor"));
                self.fixtureAct("eraseCursor", 0);
                self.snap("privacy-range", false);
                self.fixtureAct("esc", 0);
                self.fixtureAct("esc", 0);
                self.fixtureAct("prefs", 0);
                let folder =
                    std::mem::replace(&mut self.model.prefs.folder, r"D:\LifeOS\History".into());
                self.snap("settings", false);
                let saved = (self.model.prefs.startup, self.model.prefs.login);
                for (code, scene) in [(4, "startup-moved"), (2, "startup-blocked")] {
                    self.model.update(&json!({"type":"startup","code":code}));
                    self.snap(scene, false);
                    assert!(!self.model.prefs.login && self.hasHit("loginAction"));
                }
                (self.model.prefs.startup, self.model.prefs.login) = saved;
                self.model.prefs.folder = folder;
                self.fixtureAct("backend", 0);
                self.snap("picker", false);
                self.fixtureAct("select", 0);
            }
            5 => {
                if self.model.prefs.backend != 3 {
                    return;
                }
                self.model.toast.clear();
                self.fixtureAct("hot0", 0);
                self.snap("hotkey", false);
                self.model.bindKey(0x378);
                self.drain();
                assert!(self.model.prefs.keys[0] == 0x378, "rebind");
                self.fixtureAct("hot1", 0);
                self.model.bindKey(0x378);
                self.drain();
                assert!(self.model.toast == "duplicate", "binding conflict");
                self.snap("conflict", false);
                self.fixtureAct("resetKey0", 0);
                assert!(self.model.prefs.keys[0] == 0x320, "restore");
                self.model.toast.clear();
                self.fixtureAct("gib", 0);
                self.snap("gib", false);
                self.fixtureAct("esc", 0);
                self.fixtureAct("days", 0);
                self.snap("days", false);
                self.fixtureAct("select", 1);
                let folder =
                    std::mem::replace(&mut self.model.prefs.folder, r"D:\LifeOS\History".into());
                self.snap("warning", false);
                self.model.prefs.folder = folder;
                self.fixtureAct("esc", 0);
                self.fixtureAct("search", 0);
            }
            6 => {
                if self.model.resultsView.searching || self.model.resultsView.results.is_empty() {
                    return;
                }
                self.snap("search", false);
                self.fixtureAct("app/0", 0);
            }
            7 => {
                if self.model.resultsView.searching || self.model.resultsView.results.is_empty() {
                    return;
                }
                self.snap("filter", false);
                self.fixtureAct("appSelect", 0);
                self.snap("code", false);
                self.fixtureAct("appSelect", 0);
                self.fixtureAct("all", 0);
                self.model.resultsView.query = "needle".into();
                self.model.caret = 6;
                self.model.find(true);
                repaint();
            }
            8 => {
                if self.model.resultsView.searching {
                    return;
                }
                assert!(
                    self.model.resultsView.results.len() == 1
                        && self.model.resultsView.results[0].text.contains("needle"),
                    "real OCR index query"
                );
                self.snap("typed", false);
                self.fixtureAct("hit0", 0);
            }
            9 => {
                assert!(
                    self.model.player.lane == 0
                        && self.presenter.displays[0].frontAt == self.model.timeline.first + 2000,
                    "result seek"
                );
                self.snap("result", false);
                // The overlay reads only the isolated synthetic seek fixture here.
                // No provider is contacted, even if one is configured on the host.
                {
                    let restore = self.model.clone();
                    let restoreDisplay = self.presenter.displays[0].clone();
                    self.isolated = true;
                    self.presenter.parityRendering = true;
                    self.presenter.displays[0].next = self.presenter.displays[0].front.clone();
                    self.model.act("ask/toggle", 0);
                    self.model.ask.chatStart = -999.;
                    self.native(1.);
                    assert!(
                        self.model.restoringChat() && !self.hasHit("ask/send"),
                        "restoration blocks submission into an empty session"
                    );
                    self.configuration(json!({"type":"chatStore","op":"load","request":self.model.ask.chatLoad,"cid":0,"turns":[]}));
                    self.configuration(json!({"type":"modelConfig","enabled":false}));
                    self.snap("ask-setup", false);
                    assert!(
                        self.hasHit("prefs")
                            && self.hasHit("ask/local")
                            && !self.hasHit("cfg/open")
                            && !self.hasHit("ask/send"),
                        "setup links only to general settings and local search"
                    );
                    self.configuration(json!({"type":"modelConfig","enabled":true,"base":"https://example.invalid/v1","model":"验收样例","tools":true}));
                    self.snap("ask-empty", false);
                    assert!(
                        !self.hasHit("cfg/open") && self.hasHit("ask/send"),
                        "configured conversation without editor shortcut"
                    );
                    assert!(
                        self.hasHit("ask/attach")
                            && self.hasHit("ask/scope")
                            && !self.hasHit("ask/image"),
                        "single entry for attachments"
                    );
                    self.model.act("ask/attach", 0);
                    self.native(1.);
                    assert!(
                        self.hasHit("ask/pin")
                            && !self.hasHit("ask/image0")
                            && !self.hasHit("ask/image1"),
                        "text profile has no image actions"
                    );
                    assert!(self.hasHit("ask/review"));
                    self.snap("ask-review-menu", false);
                    let scope = self.model.ask.chatScope;
                    self.model.act("ask/review", 0);
                    assert_eq!(scope, self.model.ask.chatScope);
                    assert!(self.model.ask.chatDraft.contains("多屏时长去重"));
                    assert!(!self.model.asking() && !self.model.ask.chatImage);
                    self.snap("ask-review-draft", false);
                    self.model.setDraft("你好");
                    self.model.act("ask/review", 0);
                    assert_eq!(self.model.ask.chatDraft, "你好");
                    self.model.toast.clear();
                    self.model.act("ask/send", 0);
                    self.reply(json!({"state":"done","model":"验收样例","text":"你好！今天想聊点什么？","searched":false,"searches":0,"image":false}));
                    self.snap("ask-greeting", false);
                    assert!(
                        self.hasHit("ask/copy")
                            && !self.hasHit("ask/trace")
                            && !self.hasHit("ask/ref0")
                            && !self.hasHit("ask/suggest0"),
                        "plain answer without search traces or suggestions"
                    );
                    let before_error = self.model.clone();
                    let cid = self.model.ask.chatCid;
                    self.model.setDraft("请继续整理刚才的内容。");
                    self.model.act("ask/send", 0);
                    for attempt in 0..4 {
                        if attempt > 0 {
                            self.model.act("ask/retry", 0);
                        }
                        assert!(self.model.asking());
                        assert_eq!(self.model.ask.chatCid, cid);
                        let mut err =
                            json!({"state":"error","text":"模型服务限流或暂时繁忙，请稍后重试。"});
                        if attempt == 3 {
                            err["retryAfterMs"] = json!(12_000);
                        }
                        self.reply(err);
                    }
                    self.snap("ask-rate-limit", false);
                    assert!(!self.hasHit("ask/retry") && self.hasHit("ask/edit"));
                    self.model.act("ask/retry", 0);
                    assert!(!self.model.asking() && self.model.ask.chatEdit == 0);
                    self.model.toast.clear();
                    self.model.turnMut().unwrap().retryUntil = Some(ms() - 1.);
                    self.snap("ask-retry-ready", false);
                    assert!(self.hasHit("ask/retry") && self.hasHit("ask/edit"));
                    self.model.act("ask/retry", 0);
                    assert!(self.model.asking());
                    self.reply(json!({"state":"done","text":"已继续。"}));
                    assert_eq!(self.model.ask.chatCid, cid);
                    self.model = before_error.clone();
                    self.model.setDraft("请继续整理刚才的内容。");
                    self.model.ask.chatReviewDraft = true;
                    self.model.act("ask/send", 0);
                    assert!(self.model.turn().unwrap().awaitingConsent);
                    self.reply(json!({"state":"confirm","model":"验收样例","canRemember":false,"text":"已恢复草稿文字，请核对当前范围和附件。将问题和最多 1 轮问答摘录发往 https://example.invalid。可发送范围内的光标时间、前台应用名、屏幕文字摘录、收藏线索、可见时长、记录缺口和索引变化。最多 60 次检索与复核、96 个活动片段、12 个不同画面。同帧可重复核实。不发送截图。"}));
                    self.snap("ask-restored-draft", false);
                    assert!(
                        self.hasHit("ask/allow")
                            && self.hasHit("ask/stop")
                            && !self.hasHit("ask/remember")
                    );
                    self.model = before_error.clone();
                    self.model.cfg.directTextEnabled = true;
                    self.model
                        .setDraft("请回顾后台关注命中，哪些被标成了误报？");
                    self.model.act("ask/send", 0);
                    self.reply(json!({"state":"confirm","canRemember":false,"text":"本次允许查关注命中的时间、屏幕和反馈。标题仅在本地筛选。"}));
                    self.model.act("ask/allow", 0);
                    self.reply(
                        json!({"state":"working","liveInput":false,"text":"正在核对关注记录"}),
                    );
                    self.model.setDraft("只看副屏的记录");
                    self.snap("ask-one-shot", false);
                    assert!(
                        !self.hasHit("ask/steer")
                            && !self.hasHit("ask/queue")
                            && self.hasHit("ask/stop")
                    );
                    self.model = before_error;
                    self.model.act("ask/new", 0);
                    self.model.setDraft("刚才在哪看到 needle？");
                    self.model.act("ask/send", 0);
                    self.reply(json!({"state":"confirm","model":"验收样例","canRemember":true,"text":"将问题发往 https://example.invalid。可发送范围内的光标时间、前台应用名、屏幕文字摘录、收藏线索、可见时长、记录缺口和索引变化。最多 60 次检索与复核、96 个活动片段、12 个不同画面。同帧可重复核实。不发送截图。"}));
                    assert!(
                        self.model.ask.chatState == "confirm",
                        "Ask explicit permission"
                    );
                    self.snap("ask-permission", false);
                    assert!(
                        self.hasHit("ask/remember")
                            && self.hasHit("ask/allow")
                            && self.hasHit("ask/stop"),
                        "distinct choices for text"
                    );
                    assert!(self.bounds("ask/remember").right < self.bounds("ask/allow").left);
                    {
                        let turn = self.model.turnMut().unwrap();
                        let full = turn.height;
                        let name = std::mem::take(&mut turn.provider);
                        turn.remeasure = true;
                        self.native(1.);
                        let turn = self.model.turnMut().unwrap();
                        assert!(
                            name == "验收样例" && full >= turn.height + 23.,
                            "confirmation reserves a line for the receiving model"
                        );
                        turn.provider = name;
                        turn.remeasure = true;
                    }
                    self.model.act("ask/remember", 0);
                    self.reply(json!({"state":"working","text":"正在查找历史","partial":"","activity":["检索文字   needle"] }));
                    self.snap("ask-wait", false);
                    assert!(
                        self.model.askPulsing() == intro::motion()
                            && self.hasHit("ask/trace")
                            && self.hasHit("ask/stop"),
                        "visible stream indicator follows motion preferences"
                    );
                    // Replay the production event formatter, not manually composed
                    // labels. Expanding must reveal the individual times and costs.
                    let trail = crate::ask::qa_moment_trace(self.model.player.pos);
                    self.reply(json!({"state":"working","text":"正在核对时间线","partial":"","activity":trail}));
                    self.snap("ask-long-trace", false);
                    let progress = self.model.turn().unwrap();
                    assert!(progress.activity.len() == 12 && !progress.expanded);
                    assert!(
                        progress.traceSummary.contains("12 次")
                            && progress.traceSummary.contains("复用 9")
                            && progress.traceSummary.contains(':')
                    );
                    self.fixtureClick("ask/trace");
                    self.snap("ask-trace-detail", false);
                    assert!(self.model.turn().unwrap().expanded);
                    self.reply(json!({"state":"working","text":"正在回答","partial":"**找到了**一条记录。","activity":["检索文字   needle  ·  1 个结果  ·  36 ms",trail[0]]}));
                    self.snap("ask-stream", false);
                    assert!(
                        self.model.turn().unwrap().expanded
                            && self.model.turn().unwrap().answer == "**找到了**一条记录。",
                        "stream preserves disclosure"
                    );
                    self.model.act("ask/trace", 0);
                    let at = self.model.player.pos;
                    let start = self.model.frameAt(0, at);
                    assert!(start >= 0);
                    self.reply(json!({"state":"done","model":"验收样例","text":"在记事本里找到了 needle。点击下方时刻可以回到原画面。","searched":true,"searches":2,"keyword":"needle","refs":[{"lane":0,"at":at,"start":start,"app":"notepad","text":"验收记录 · needle"}]}));
                    assert!(
                        self.model.turn().is_some() && self.model.turn().unwrap().refs.len() == 1,
                        "Ask source"
                    );
                    self.snap("ask-answer", false);
                    assert!(
                        self.hasHit("ask/ref0")
                            && self.hasHit("ask/trace")
                            && !self.hasHit("cfg/open"),
                        "clickable source after tool use"
                    );
                    {
                        let prior = self.model.clone();
                        assert!(self.hasHit("ask/continue/0"));
                        self.fixtureClick("ask/continue/0");
                        assert!(!self.model.asking() && !self.model.ask.chatImage);
                        assert!(
                            self.model.ask.chatNearbyText && self.model.ask.chatReference.is_some()
                        );
                        assert_eq!(self.model.ask.imageAt, at);
                        assert_eq!(self.model.ask.imageLane, 0);
                        assert_eq!(
                            self.model.ask.chatDraft,
                            "请从这条引用核实，当时能确认什么，哪些还不能确定？"
                        );
                        self.snap("ask-reference-question", false);
                        assert!(self.hasHit("ask/detach") && self.hasHit("ask/send"));
                        self.model = prior;
                    }
                    {
                        let prior = self.model.clone();
                        self.model.act("ask/new", 0);
                        self.respond("把记录整理成一句话", "已从今天的讨论中找到**两项决定**。");
                        let firstKey = self.model.turn().unwrap().mid;
                        self.respond("第一项是什么？", "第一项是保留原始资料，方便之后核对。");
                        self.snap("ask-thread", false);
                        assert!(
                            self.hasHit(&format!("ask/at/{firstKey}/copy"))
                                && self.hasHit("ask/copy")
                                && self.hasHit("ask/context")
                                && !self.hasHit("ask/prev")
                                && !self.hasHit("ask/next"),
                            "two complete turns share one scrollable view"
                        );
                        self.model.act("ask/context", 0);
                        self.native(1.);
                        assert!(
                            self.model.ask.chatPop == "context"
                                && self.hasHit("ask/dismiss")
                                && self.model.chatMeter().unwrap().contextTurns == 1
                                && self.model.chatMeter().unwrap().usageLabel() == "23.5%",
                            "read the context receipt on a completed answer"
                        );
                        self.model.act("ask/dismiss", 0);
                        {
                            let thread = self.model.clone();
                            self.model.setDraft("第二项呢？");
                            self.model.act("ask/send", 0);
                            self.reply(json!({"state":"done","text":"还需要核对原始记录。","contextUsed":3120,"contextMax":262144,"contextTurns":1,"contextQuestions":1,"contextNotice":"范围或权限收窄，部分轮次仅含提问"}));
                            self.model.act("ask/attach", 0);
                            self.model.act("ask/pin", 0);
                            self.model.setDraft("请结合附近文字，\n按时间列出相关决定。\n标注各自的出处，\n找不到的请注明。");
                            self.model.act("ask/context", 0);
                            self.snap("ask-context", false);
                            assert!(
                                self.askEdit().extra == 63.
                                    && self.bounds("ask/inert").bottom
                                        < self.bounds("ask/detach").top
                                    && self.bounds("ask/context").right
                                        < self.bounds("ask/send").left,
                                "context clears multiline input and attachment"
                            );
                            self.model.act("ask/dismiss", 0);
                            self.model.act("ask/send", 0);
                            self.model.toast.clear();
                            self.reply(
                                json!({"state":"done","cid":999,"text":"其他对话","unsaved":true}),
                            );
                            assert!(
                                self.model.asking() && self.model.toast.is_empty(),
                                "foreign save failure leaves the active conversation alone"
                            );
                            self.reply(json!({"state":"done","text":"有一项待核对。","unsaved":true,"contextTurns":1,"contextNotice":"部分来源已过期，已省略对应答复"}));
                            assert!(
                                self.model.turn().unwrap().unsaved
                                    && self.model.turn().unwrap().contextNotice
                                        == "部分来源已过期，已省略对应答复",
                                "save failure preserves the scope notice"
                            );
                            self.model.act("ask/edit", 0);
                            self.model.act("ask/attach", 0);
                            self.model.act("ask/pin", 0);
                            self.model.act("ask/context", 0);
                            self.native(1.);
                            assert!(
                                self.bounds("ask/inert").bottom < self.bounds("ask/editCancel").top,
                                "context clears the branch banner"
                            );
                            self.model = thread;
                        }
                        self.model.act(&format!("ask/at/{firstKey}/edit"), 0);
                        self.snap("ask-branch", false);
                        assert!(
                            self.hasHit("ask/editCancel")
                                && self.model.ask.chatDraft == "把记录整理成一句话",
                            "inline branch composer"
                        );
                        self.model.act("ask/editCancel", 0);
                        for _ in 0..12 {
                            self.respond("然后呢？", "后续内容仍可在同一对话中查看。");
                        }
                        self.native(1.);
                        assert!(
                            self.model.ask.chatScroll == self.model.ask.chatLimit
                                && self.model.ask.chatLimit > 0
                                && self.surface.rich.visibleMarkdown.len() < 7,
                            "long conversation retains only visible DirectWrite answers"
                        );
                        self.scrollAsk(-360);
                        self.model.ask.chatGlide = ms() - 200.;
                        self.snap("ask-scrolled", false);
                        assert!(
                            !self.model.ask.chatTail
                                && self.hasHit("ask/latest")
                                && self.model.ask.chatScroll < self.model.ask.chatLimit,
                            "wheel detaches and offers jump to latest"
                        );
                        self.model.act("ask/latest", 0);
                        self.native(1.);
                        assert!(
                            self.model.ask.chatTail
                                && self.model.ask.chatScroll == self.model.ask.chatLimit
                                && !self.hasHit("ask/latest"),
                            "resume tail"
                        );
                        self.model.cfg.directTextEnabled = true;
                        self.model.setDraft("再整理一下这两项决定");
                        self.model.act("ask/send", 0);
                        self.reply(json!({"state":"working","liveInput":true,"text":"准备回答"}));
                        self.model.setDraft("按时间倒序排列");
                        self.model.act("ask/steer", 0);
                        assert!(
                            self.model.ask.chatPending.len() == 1,
                            "input visible immediately"
                        );
                        let correction = self.model.ask.chatPending[0].inputId;
                        self.reply(json!({"state":"working","contextUsed":3120,"contextMax":262144,"contextTurns":14,"text":"正在整理回答","accepted":[correction],"supplements":[{"inputId":correction,"mode":"steer","q":"按时间倒序排列"}],"partial":"稍晚的一项是保留原始资料。"}));
                        self.model.setDraft("哪些内容还要确认？");
                        self.model.act("ask/queue", 0);
                        assert!(
                            self.model.turn().unwrap().supplements.len() == 1
                                && self.model.ask.chatPending.len() == 1
                                && self.model.ask.chatPending[0].mode == "follow",
                            "correction and queued follow-up remain distinct"
                        );
                        self.model.setDraft("请列出对应的时间");
                        self.snap("ask-steer", false);
                        assert!(
                            self.hasHit("ask/stop")
                                && self.hasHit("ask/steer")
                                && self.hasHit("ask/queue")
                                && self.hasHit("ask/context"),
                            "generation controls and current context coexist"
                        );
                        self.model = prior;
                    }
                    self.model.act("ask/history", 0);
                    self.configuration(json!({"type":"chatStore","op":"list","request":self.model.ask.chatList,"threads":[{"cid":3,"mid":5,"issued":1720013034000i64,"title":"刚才在哪看到 needle？"},{"cid":1,"mid":2,"issued":1720012034000i64,"title":"你好"}]}));
                    self.snap("ask-history", false);
                    self.model.act("ask/dismiss", 0);
                    self.model.act("prefs", 0);
                    self.snap("ask-settings", false);
                    assert!(self.hasHit("cfg/open"), "provider accessible in settings");
                    self.assistantScreens();
                    self.aboutScreens();
                    self.watchScreens();
                    self.modelScreens();
                    self.model.act("esc", 0);
                    // The editor fixture restores the original text-only model.
                    // Load a separate image-capable configuration for attachment tests.
                    assert!(!self.model.cfg.visionEnabled);
                    self.configuration(json!({"type":"modelConfig","enabled":true,
                        "base":"https://example.invalid/v1","model":"example-vision",
                        "tools":true,"vision":true,"confirmText":true}));
                    assert!(self.model.cfg.visionEnabled && self.model.cfg.historyTools);
                    self.model.act("ask/attach", 0);
                    self.snap("ask-attachments", false);
                    assert!(
                        self.hasHit("ask/image0")
                            && self.hasHit("ask/pin")
                            && !self.model.ask.chatImage,
                        "chooser requires explicit screen"
                    );
                    self.model.act("ask/image0", 0);
                    assert!(self.model.ask.chatImage, "explicit attachment");
                    self.snap("ask-image", false);
                    assert!(
                        self.hasHit("ask/detach")
                            && !self.hasHit("ask/scope")
                            && !self.hasHit("ask/image"),
                        "pinned scope with inline removal"
                    );
                    self.model.setDraft("帮我核对截图中的报错。\n先确认出错的模块，再列出建议的排查顺序。\n保留日志原文。\n如果无法确认，请指出还需要什么信息。\n请用中文回答。");
                    self.snap("ask-multiline", false);
                    let lines = self.askEdit();
                    assert!(
                        lines.extra == 63. && lines.offset >= 20.,
                        "multiline input scrolls beyond four lines"
                    );
                    self.model.setDraft("帮我看一下这张图");
                    self.model.act("ask/send", 0);
                    let shot = self.model.turn().unwrap().at;
                    self.reply(json!({"state":"confirm","model":"example-vision","canRemember":false,"text":format!("将问题发往 https://example.invalid。可发送所选范围内的应用和屏幕文字摘录。将发送屏幕 1 在 {} {} 的一张完整画面。多轮工具调用可能重发这张图。",dayLabel(shot),clockLabel(shot,true))}));
                    self.snap("ask-image-permission", false);
                    assert!(
                        !self.hasHit("ask/remember")
                            && self.hasHit("ask/allow")
                            && self.hasHit("ask/stop"),
                        "image has no persistent approval"
                    );
                    self.model.act("ask/stop", 0);
                    assert!(
                        self.model.chatEditing() && self.model.ask.chatDraft == "帮我看一下这张图",
                        "decline returns to editable draft"
                    );
                    self.model.setDraft("这里是什么？");
                    self.model.act("ask/send", 0);
                    let shot = self.model.turn().unwrap().at;
                    self.reply(json!({"state":"confirm","model":"example-vision","visualToken":44,"text":format!("模型想查看主屏 {} {} 的画面。允许后，本轮可向 https://example.invalid 发送双屏范围内最多 24 张历史画面或局部。",dayLabel(shot),clockLabel(shot,true))}));
                    self.snap("ask-visual-permission", false);
                    assert!(
                        self.hasHit("ask/see")
                            && self.hasHit("ask/skipVision")
                            && !self.hasHit("ask/allow")
                            && !self.hasHit("ask/remember"),
                        "only this turn or text only"
                    );
                    self.model.act("ask/skipVision", 0);
                    assert!(
                        self.model.ask.chatState == "working"
                            && self.model.turn().unwrap().visualToken == 0,
                        "continue without pixels"
                    );
                    self.model.act("ask/stop", 0);
                    self.model = restore;
                    self.presenter.displays[0] = restoreDisplay;
                    self.presenter.parityRendering = false;
                    self.drain();
                    self.isolated = false;
                }
                let original = self.model.clone();
                self.model.sheet = "text".into();
                self.model.ocrText = "needle".into();
                self.snap("text", false);
                self.model.sheet = "welcome".into();
                self.snap("welcome", false);
                self.model.act("mode2", 0);
                self.snap("compatible", false);
                self.model.prefs.keys[0] = 0x34a;
                self.model.player.failed[0] = false;
                self.model.player.failed[1] = true;
                assert!(
                    self.customWelcomeKeys()
                        && self.registeredChord(0) == "Ctrl + Alt + J"
                        && self.registeredChord(1) == "未注册",
                    "custom and unavailable chords on welcome"
                );
                self.native(1.);
                self.model = original.clone();
                self.model.player.pos = self.model.timeline.last + 5000;
                self.snap("gap", false);
                self.model = original;
                self.fixtureAct("search", 0);
                self.model.resultsView.query = "验收报告".into();
                self.model.caret = 4;
                self.model.find(true);
                repaint();
            }
            10 => {
                if self.model.resultsView.searching {
                    return;
                }
                assert!(
                    self.model.resultsView.results.len() == 1
                        && !self.model.resultsView.results[0].marks.is_empty(),
                    "model character coordinates"
                );
                let m = self.model.resultsView.results[0].marks[0];
                assert!(
                    m.lane == 0 && m.x > 0.39 && m.x < 0.49 && m.right > 0.50 && m.right < 0.62,
                    "keyword within recognized line"
                );
                let gray = std::fs::read("qa/samples/desk.gray").unwrap();
                assert_eq!(gray.len(), 512 * 384);
                let px = gray
                    .into_iter()
                    .flat_map(|c| [c, c, c, 255])
                    .collect::<Vec<_>>();
                let fixture = self.uploadFixture(512, 384, &px);
                let saved = self.model.clone();
                let original = self.presenter.displays[0].clone();
                self.presenter.parityRendering = true;
                self.presenter.displays[0].next = Some(fixture.clone());
                self.surface.hover = "query".into();
                self.snap("highlight", false);
                self.surface.hover.clear();
                self.model.resultsView.results =
                    vec![self.model.resultsView.results[0].clone(); 60];
                self.model.scrollBy(111., false);
                assert!(
                    self.model.resultsView.scrollY > 0.
                        && self.model.resultsView.scrollY < Model::rowPitch,
                    "continuous scroll"
                );
                self.snap("scroll", false);
                for h in &self.surface.hits {
                    if h.id.starts_with("hit") {
                        assert!(
                            h.r.top >= Model::clipTop
                                && h.r.bottom <= self.model.resultsView.clipBottom,
                            "clip scrolling hits"
                        )
                    }
                }
                self.model = saved.clone();
                self.model.act("hit0", 0);
                self.presenter.displays[0].frontAt = self.model.timeline.first;
                self.presenter.displays[0].front = Some(fixture);
                assert!(!self.model.player.pinned.is_empty(), "highlight pin");
                self.snap("highlight-open", false);
                self.model.act("next2", 0);
                assert!(self.model.player.pinned.is_empty(), "no stale highlight");
                self.presenter.parityRendering = false;
                self.presenter.displays[0] = original;
                self.model = saved;
                self.model.act("esc", 0);
                self.fixtureAct("pause", 0)
            }
            11 => {
                if !self.model.prefs.paused {
                    return;
                }
                self.fixtureAct("privacy", 0);
                self.fixtureAct("eraseAll", 0);
                assert_eq!(self.model.sheet, "confirm", "erase confirmation");
                self.fixtureAct("confirm", 0)
            }
            12 => {
                if !self.model.timeline.timelineReady || self.model.haveFrames() {
                    return;
                }
                let mut stats = playback::Stats::default();
                unsafe {
                    playback::pb_stats(&mut stats);
                }
                assert!(
                    self.presenter.displays.iter().all(|d| d.front.is_none()) && stats.bytes == 0,
                    "cache after erase"
                );
                unsafe { PostQuitMessage(0) }
            }
            _ => (),
        }
        self.qa.index += 1;
    }
}
