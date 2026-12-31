//! Run only in the isolated Direct2D acceptance scene. Inspect the exact
//! effects from pointer input without modifying the desktop clipboard.
use super::*;
impl Ui {
    pub(in crate::ui) fn exportScreens(&mut self, center: i64) {
        assert!(self.presenter.parityRendering && self.testDir == "bridge");
        let initial = self.model.clone();
        let displays = self.presenter.displays.clone();
        let saved = COMMANDS.with_borrow_mut(std::mem::take);
        let isolated = std::mem::replace(&mut self.isolated, true);
        self.model.sheet = "welcome".into();
        self.native(1.);
        self.fixtureClick("tour");
        for (i, name) in ["guide-search", "guide-playback", "guide-ask"]
            .into_iter()
            .enumerate()
        {
            assert_eq!(self.model.tools.tour, i as u8 + 1);
            self.snap(name, false);
            assert!(!self.hasHit("start") && !self.hasHit("cancel"));
            if i == 2 {
                assert!(
                    self.hasHit("tour/local")
                        && self.hasHit("tour/assistant")
                        && self.hasHit("tour/ask")
                );
                self.fixtureClick("tour/assistant");
                self.snap("guide-assistant", false);
                assert!(!self.hasHit("mcp/power") && !self.hasHit("start"));
            }
            self.fixtureClick("tour/next");
        }
        assert_eq!(self.model.sheet, "welcome");
        assert_eq!(self.model.tools.tour, 0);
        assert!(COMMANDS.with_borrow(VecDeque::is_empty));
        self.model = initial.clone();
        self.model.player.lane = 2;
        self.model.player.pos = center;
        for d in &mut self.presenter.displays {
            d.frontAt = center;
            d.target = center;
            d.failure.clear();
            d.pending = 0;
        }
        self.native(1.);
        self.fixtureClick("frames");
        self.snap("frame-export", false);
        self.fixtureClick("copyFrame/1");
        let Some(Effect::Export(Job::Copy(full))) = COMMANDS.with_borrow_mut(VecDeque::pop_back)
        else {
            panic!("missing single-frame copy")
        };
        assert_eq!(full.lane, 1);
        let full_frame = self.exportPixels(full).unwrap();
        assert_eq!((full_frame.width, full_frame.height), (1920, 1080));
        self.presenter.displays[1].pending = 9;
        assert!(self.exportPixels(full).is_err());
        self.presenter.displays[1].pending = 0;
        self.native(1.);
        self.fixtureClick("frames");
        self.native(1.);
        self.fixtureClick("saveFrame/0");
        assert!(
            matches!(COMMANDS.with_borrow_mut(VecDeque::pop_back),Some(Effect::Export(Job::Png(f))) if f.lane==0)
        );
        self.native(1.);
        self.fixtureClick("frames");
        self.native(1.);
        self.fixtureClick("cropFrame/1");
        self.native(1.);
        assert!(self.model.ask.region.armed);
        assert!(self.input(
            self.host,
            WM_KEYDOWN,
            WPARAM(windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE.0 as usize),
            LPARAM(0)
        ));
        assert!(!self.model.ask.region.armed && self.model.ask.region.export.is_none());
        assert!(COMMANDS.with_borrow(VecDeque::is_empty));
        self.native(1.);
        self.fixtureClick("frames");
        self.native(1.);
        self.fixtureClick("cropFrame/1");
        self.native(1.);
        let r = self
            .surface
            .hits
            .iter()
            .find(|h| h.id == "video1")
            .unwrap()
            .r;
        let point = |x: f32, y: f32| {
            let px = (r.left + (r.right - r.left) * x).round() as isize;
            let py = (r.top + (r.bottom - r.top) * y).round() as isize;
            LPARAM(px | (py << 16))
        };
        let a = point(0.15, 0.25);
        let b = point(0.76, 0.56);
        assert!(self.input(self.host, WM_LBUTTONDOWN, WPARAM(1), a));
        assert!(self.input(self.host, WM_MOUSEMOVE, WPARAM(1), b));
        self.snap("frame-region", false);
        assert!(self.input(self.host, WM_LBUTTONUP, WPARAM(0), b));
        let Some(Effect::Export(Job::Copy(crop))) = COMMANDS.with_borrow_mut(VecDeque::pop_back)
        else {
            panic!("missing crop effect")
        };
        assert_eq!(crop.lane, 1);
        assert!(crop.cropped() && !self.model.ask.chatImage && self.model.ask.chatDraft.is_empty());
        let image = self.exportPixels(crop).unwrap();
        assert!((1150..1200).contains(&image.width) && (320..350).contains(&image.height));
        let x = (crop.bounds[0] as usize * 1920).div_ceil(10000);
        let y = (crop.bounds[1] as usize * 1080).div_ceil(10000);
        for (i, row) in image
            .data
            .chunks_exact(image.width as usize * 4)
            .enumerate()
        {
            let idx = ((y + i) * 1920 + x) * 4;
            assert!(
                row == &full_frame.data[idx..idx + row.len()],
                "ROI differs on row {i}"
            );
        }
        let png = files::encode_in_apartment(&image).unwrap();
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert_eq!(&png[16..20], &image.width.to_be_bytes());
        assert_eq!(&png[20..24], &image.height.to_be_bytes());
        self.model = initial.clone();
        let m = &mut self.model;
        m.ask.chatOpen = true;
        m.ask.chatStart = -999.;
        m.ask.chatLoaded = true;
        m.cfg.providerLoaded = true;
        m.cfg.configuredModel = "验收示例".into();
        m.cfg.historyTools = true;
        m.cfg.directTextEnabled = true;
        m.setDraft("根据今天的记录，帮我整理工作回顾。");
        m.act("ask/send", 0);
        assert!(m.asking());
        COMMANDS.with_borrow_mut(VecDeque::clear);
        m.turnMut().unwrap().issued = center;
        self.reply(json!({"state":"done","text":"**今日进展**\n\n- 已核对主屏资料。\n- 已对照副屏的讨论记录。\n\n**待确认**\n\n明天的复核时间尚未确定。"}));
        self.snap("export-review", false);
        self.fixtureClick("ask/export");
        let Some(Effect::Export(Job::Markdown(cid, mid))) =
            COMMANDS.with_borrow_mut(VecDeque::pop_back)
        else {
            panic!("missing Markdown export")
        };
        assert_eq!(cid, self.model.ask.chatCid);
        let text = self
            .model
            .chatTurn(mid)
            .and_then(AskTurn::markdown)
            .unwrap();
        assert!(text.contains("今日进展") && text.contains("工作回顾"));
        self.model = initial;
        self.presenter.displays = displays;
        self.isolated = isolated;
        COMMANDS.with_borrow_mut(|q| *q = saved);
    }
}
