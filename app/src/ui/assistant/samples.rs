//! Exercise the production layout, pointer routing, keyboard and command
//! envelopes. No client config or clipboard is read in the isolated fixture.
use super::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

impl Ui {
    pub(in crate::ui) fn assistantScreens(&mut self) {
        assert!(self.isolated && self.testDir == "bridge" && self.model.sheet == "settings");
        let original = self.model.clone();
        let commands = COMMANDS.with_borrow_mut(std::mem::take);
        let hover = std::mem::take(&mut self.surface.hover);
        self.model.prefs.paused = false;
        self.model.prefs.privacyBlocked = false;
        let snapshot = |ui: &mut Ui, op: &str, on: bool, active: bool, error: &str| {
            assert_eq!(ui.model.cfg.links.pending, op);
            let mut grants = vec![];
            if active {
                grants.push(json!({"id":"codex","configured":true,"app":"code.exe","last":1798605652000i64,"minutes":60,"screen":1,"ocr":true,"bookmarks":false}));
                grants.push(json!({"id":"workbuddy","configured":true,"app":"","last":0,"minutes":120,"screen":0,"ocr":false,"bookmarks":false}));
            }
            let events:Vec<_>=["get_status","search_history","read_moment","get_screenshot","open_moment","list_bookmarks","get_timeline","list_apps"]
                .iter().enumerate().map(|(i,t)|json!({"tool":t,"client":"codex","at":1798605652000i64-6000*(i as i64),"ok":i!=3})).collect();
            ui.model
                .update(&json!({"type":"mcp","ticket":ui.model.cfg.links.ticket,
                "ok":error.is_empty(),"message":error,"enabled":on,"clients":grants,
                "recent":if active{events}else{vec![]}}));
            ui.drain();
        };
        let key = |ui: &mut Ui, k: VIRTUAL_KEY| {
            assert!(ui.input(ui.host, WM_KEYDOWN, WPARAM(k.0 as usize), LPARAM(0)))
        };
        self.native(1.);
        self.fixtureClick("mcp/open");
        snapshot(self, "status", false, false, "");
        self.snap("mcp-off", false);
        assert!(
            self.hasHit("mcp/power") && !self.hasHit("mcp/client/0") && !self.hasHit("ask/send")
        );
        self.fixtureClick("mcp/power");
        snapshot(self, "enable", true, false, "");
        self.snap("mcp-clients", false);
        for i in 0..5 {
            assert!(self.hasHit(&format!("mcp/client/{i}")));
        }
        self.fixtureClick("mcp/client/0");
        self.snap("mcp-consent", false);
        assert!(
            self.hasHit("mcp/save") && !self.hasHit("mcp/disconnect") && !self.hasHit("mcp/power")
        );
        self.fixtureClick("mcp/range/1");
        self.fixtureClick("mcp/screen/1");
        self.fixtureClick("mcp/app");
        assert!(self.model.editingAssistant());
        self.replaceQuery("code.exe");
        key(self, VK_TAB);
        assert_eq!(self.model.focus, "mcp/ocr");
        key(self, VK_SPACE);
        assert_eq!(self.model.focus, "mcp/ocr");
        key(self, VK_TAB);
        assert_eq!(self.model.focus, "mcp/stars");
        key(self, VK_RETURN);
        assert!(self.model.cfg.links.draft.bookmarks);
        key(self, VK_SPACE);
        assert!(self.model.cfg.links.draft.ocr && !self.model.cfg.links.draft.bookmarks);
        self.snap("mcp-scope", false);
        self.resizeFixture(1024, 768);
        self.native(1.);
        let r = self
            .surface
            .hits
            .iter()
            .find(|h| h.id == "mcp/app")
            .unwrap()
            .r;
        assert!(((r.right - r.left) * self.surface.scale - APP_WIDTH).abs() < 1.);
        self.fixtureClick("mcp/app");
        assert!(self.model.editingAssistant());
        key(self, VK_HOME);
        assert_eq!(self.model.caret, 0);
        key(self, VK_END);
        assert_eq!(self.model.caret, 8);
        key(self, VK_TAB);
        self.resizeFixture(1366, 768);
        self.snap("mcp-scope-768", false);
        self.fixtureClick("mcp/save");
        assert_eq!(self.model.cfg.links.draft.app, "code.exe");
        snapshot(
            self,
            "connect",
            true,
            false,
            "已有同名服务或自定义设置，未覆盖。请先在助手中核对 lifeos。",
        );
        self.resizeFixture(1440, 900);
        self.snap("mcp-error", false);
        assert!(self.model.cfg.links.failed && self.hasHit("mcp/save"));
        self.fixtureClick("mcp/save");
        snapshot(self, "connect", true, true, "");
        self.snap("mcp-ready", false);
        self.fixtureClick("mcp/client/4");
        self.snap("mcp-copy", false);
        self.fixtureClick("mcp/save");
        snapshot(self, "copy", true, true, "");
        self.native(1.);
        self.fixtureClick("mcp/audit");
        snapshot(self, "status", true, true, "");
        self.snap("mcp-log", false);
        assert!(self.hasHit("mcp/next") && !self.hasHit("mcp/prev"));
        self.fixtureClick("mcp/next");
        self.native(1.);
        assert!(!self.hasHit("mcp/next") && self.hasHit("mcp/prev"));
        key(self, VK_ESCAPE);
        self.native(1.);
        self.fixtureClick("mcp/client/1");
        self.native(1.);
        self.fixtureClick("mcp/disconnect");
        self.snap("mcp-disconnect", false);
        assert_eq!(self.model.focus, "mcp/back");
        assert!(!self.hasHit("mcp/save") && self.hasHit("mcp/confirm"));
        key(self, VK_RETURN);
        assert!(self.model.cfg.links.pending.is_empty());
        key(self, VK_ESCAPE);
        self.native(1.);
        self.fixtureClick("mcp/all");
        self.native(1.);
        self.fixtureClick("mcp/confirm");
        snapshot(self, "disconnect_all", false, false, "");
        self.native(1.);
        assert!(!self.hasHit("mcp/all"));
        self.fixtureClick("mcp/back");
        assert_eq!(self.model.sheet, "settings");
        self.model = original;
        self.surface.hover = hover;
        COMMANDS.with_borrow_mut(|q| *q = commands);
        self.native(1.);
    }
}
