//! Read-only assistant connections. The resident process owns grants, config
//! writes and clipboard. Never keep credentials or history contents in this UI.
use super::*;
mod panel;
#[cfg(feature = "acceptance")]
mod samples;
#[cfg(test)]
mod tests;

const CLIENTS: [(&str, &str); 5] = [
    ("codex", "Codex"),
    ("workbuddy", "WorkBuddy"),
    ("claude", "Claude Code"),
    ("cursor", "Cursor"),
    ("other", "其他 AI 助手"),
];
const RANGES: [(i64, &str); 7] = [
    (15, "15 分钟"),
    (60, "1 小时"),
    (120, "2 小时"),
    (480, "8 小时"),
    (1440, "24 小时"),
    (10080, "7 天"),
    (43200, "30 天"),
];
const SCREENS: [&str; 3] = ["双屏", "主屏", "副屏"];
const PER_PAGE: usize = 7;
pub(super) const APP_WIDTH: f32 = 368.;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Page {
    #[default]
    List,
    Scope,
    Audit,
    Revoke(bool),
}
#[derive(Clone)]
struct Scope {
    range: usize,
    screen: usize,
    app: String,
    invalid: bool,
    ocr: bool,
    bookmarks: bool,
}
impl Default for Scope {
    fn default() -> Self {
        Self {
            range: 2,
            screen: 0,
            app: String::new(),
            invalid: false,
            ocr: false,
            bookmarks: false,
        }
    }
}
impl Scope {
    fn load(grant: &Value) -> Option<Self> {
        Some(Self {
            range: RANGES.iter().position(|&(n, _)| grant["minutes"] == n)?,
            screen: grant["screen"].as_u64().filter(|n| *n < 3)? as usize,
            app: grant["app"].as_str()?.into(),
            invalid: false,
            ocr: grant["ocr"].as_bool()?,
            bookmarks: grant["bookmarks"].as_bool()?,
        })
    }
}

#[derive(Clone, Default)]
pub(super) struct Connections {
    page: Page,
    locating: Option<Seek>,
    ready: bool,
    enabled: bool,
    index: usize,
    clients: Vec<Value>,
    recent: Vec<Value>,
    page_index: usize,
    draft: Scope,
    pending: &'static str,
    ticket: i64,
    pub(super) issue: String,
    failed: bool,
    pub(super) welcome: Welcome,
}
#[derive(Clone, Copy, PartialEq, Default)]
pub(super) enum Welcome {
    #[default]
    Local,
    Assistant,
    Ask,
}
impl Connections {
    fn grant(&self, index: usize) -> Option<&Value> {
        self.clients
            .iter()
            .find(|v| v["id"] == CLIENTS[index].0 && v["configured"] == true)
    }
    fn any(&self) -> bool {
        (0..CLIENTS.len()).any(|n| self.grant(n).is_some())
    }
    fn busy(&self) -> bool {
        !self.pending.is_empty()
    }
    fn pages(&self) -> usize {
        self.recent.len().div_ceil(PER_PAGE).max(1)
    }
    fn request(&mut self, action: &'static str) {
        thread_local! { static TICKET:Cell<i64>=const{Cell::new(0)}; }
        self.ticket = TICKET.get() + 1;
        TICKET.set(self.ticket);
        self.pending = action;
        self.issue.clear();
        self.failed = false;
        let mut op = json!({"cmd":"mcp","action":action,"ticket":self.ticket});
        if matches!(action, "connect" | "grant" | "copy" | "disconnect") {
            op["client"] = CLIENTS[self.index].0.into();
        }
        if matches!(action, "connect" | "grant" | "copy") {
            let scope = &self.draft;
            op["minutes"] = RANGES[scope.range].0.into();
            op["screen"] = scope.screen.into();
            op["app"] = scope.app.trim().into();
            op["ocr"] = scope.ocr.into();
            op["bookmarks"] = scope.bookmarks.into();
        }
        send(op.to_string());
    }
    fn reply(&mut self, j: &Value) {
        if !self.busy() || j["ticket"] != self.ticket {
            return;
        }
        let action = std::mem::take(&mut self.pending);
        self.failed = j["ok"] != true;
        self.issue = j["message"].str();
        if let (Some(enabled), Some(clients)) = (j["enabled"].as_bool(), j["clients"].as_array()) {
            self.ready = true;
            self.enabled = enabled;
            self.clients = clients.clone();
            self.recent = j["recent"].as_array().cloned().unwrap_or_default();
            self.page_index = self.page_index.min(self.pages() - 1);
        } else {
            self.ready = false;
            self.failed = true;
            self.page = Page::List;
        }
        if self.failed {
            if self.issue.is_empty() {
                self.issue = "未完成操作，请刷新后重试。".into();
            }
            if let Page::Revoke(_) = self.page {
                self.page = Page::List;
            }
        } else if action != "status" {
            self.page = Page::List;
            self.draft = Scope::default();
            if self.issue.is_empty() {
                self.issue = match action {
                    "connect" => "已配置。请在助手中重新加载工具，或重启助手。",
                    "grant" => "已更新访问权限。",
                    "copy" => "已复制指令。发给你的 AI 助手，请它完成配置。",
                    "disconnect" | "disconnect_all" => "已断开访问。",
                    _ => "",
                }
                .into();
            }
        }
        repaint();
    }
    fn back(&mut self) {
        self.page = match self.page {
            Page::Revoke(false) => Page::Scope,
            _ => Page::List,
        };
        if self.page == Page::List {
            self.draft = Scope::default();
        }
        self.issue.clear();
    }
    fn act(&mut self, op: &str) {
        if self.busy() {
            return;
        }
        self.issue.clear();
        self.failed = false;
        match self.page {
            Page::List if op == "mcp/refresh" => self.request("status"),
            Page::List if self.ready => match op {
                "mcp/power" => self.request(if self.enabled { "disable" } else { "enable" }),
                "mcp/audit" => {
                    self.page = Page::Audit;
                    self.page_index = 0;
                    self.request("status");
                }
                "mcp/all" if self.any() => self.page = Page::Revoke(true),
                _ => {
                    if let Some(index) = number(op, "mcp/client/", CLIENTS.len()) {
                        let grant = self.grant(index);
                        if !self.enabled && grant.is_none() {
                            return;
                        }
                        let draft = if let Some(old) = grant {
                            let Some(scope) = Scope::load(old) else {
                                self.issue = "无法读取权限，请刷新后重试。".into();
                                self.failed = true;
                                return;
                            };
                            scope
                        } else {
                            Scope::default()
                        };
                        self.index = index;
                        self.draft = draft;
                        self.page = Page::Scope;
                    }
                }
            },
            Page::Audit => match op {
                "mcp/refresh" => self.request("status"),
                "mcp/prev" => self.page_index = self.page_index.saturating_sub(1),
                "mcp/next" => self.page_index = (self.page_index + 1).min(self.pages() - 1),
                _ => (),
            },
            Page::Scope => {
                let configured = self.grant(self.index).is_some();
                if op == "mcp/disconnect" && configured {
                    self.page = Page::Revoke(false);
                    return;
                }
                if !self.enabled {
                    return;
                }
                let d = &mut self.draft;
                if let Some(i) = number(op, "mcp/range/", RANGES.len()) {
                    d.range = i;
                } else if let Some(i) = number(op, "mcp/screen/", SCREENS.len()) {
                    d.screen = i;
                } else {
                    match op {
                        "mcp/ocr" => d.ocr = !d.ocr,
                        "mcp/stars" => d.bookmarks = !d.bookmarks,
                        "mcp/save" => {
                            if d.invalid || (!d.app.is_empty() && d.app.trim().is_empty()) {
                                self.failed = true;
                                self.issue = "应用名未生效，请重新输入或返回后重试。".into();
                                return;
                            }
                            self.request(if CLIENTS[self.index].0 == "other" {
                                "copy"
                            } else if configured {
                                "grant"
                            } else {
                                "connect"
                            });
                        }
                        _ => (),
                    }
                }
            }
            Page::Revoke(all) if op == "mcp/confirm" => {
                self.request(if all { "disconnect_all" } else { "disconnect" })
            }
            _ => (),
        }
    }
}

fn number(id: &str, prefix: &str, len: usize) -> Option<usize> {
    id.strip_prefix(prefix)?
        .parse::<usize>()
        .ok()
        .filter(|&i| i < len)
}

impl Model {
    pub(super) fn assistantMessage(&mut self, j: &Value) {
        if self.sheet == "mcp" {
            self.cfg.links.reply(j);
        }
    }
    pub(super) fn assistantAction(&mut self, op: &str) {
        if self.sheet == "settings" && op == "mcp/open" && !self.prefs.watch && self.picker == "-" {
            self.sheet = "mcp".into();
            self.player.playing = false;
            self.composition.clear();
            self.pendingHigh = 0;
            self.selecting = false;
            self.cfg.links = Default::default();
            self.cfg.links.request("status");
            return;
        }
        if self.sheet != "mcp" {
            return;
        }
        self.selecting = false;
        self.pendingHigh = 0;
        self.composition.clear();
        let links = &mut self.cfg.links;
        if matches!(op, "esc" | "mcp/back") {
            if links.page == Page::List || links.busy() {
                self.sheet = "settings".into();
                self.focus = "mcp/open".into();
                self.caret = utf16_len(&self.ask.chatDraft);
                *links = Default::default();
            } else {
                links.back();
            }
            return;
        }
        if op == "mcp/app" && links.page == Page::Scope && links.enabled && !links.busy() {
            self.focus = op.into();
            self.caret = utf16_len(&links.draft.app);
            return;
        }
        links.act(op);
        if matches!(links.page, Page::Revoke(_)) && !links.busy() {
            self.focus = "mcp/back".into();
        }
    }
    pub(super) fn editingAssistant(&self) -> bool {
        self.sheet == "mcp"
            && self.cfg.links.page == Page::Scope
            && self.focus == "mcp/app"
            && self.cfg.links.enabled
            && !self.cfg.links.busy()
    }
    pub(super) fn assistantInput(&self) -> &str {
        &self.cfg.links.draft.app
    }
    pub(super) fn assistantInputMut(&mut self) -> &mut String {
        &mut self.cfg.links.draft.app
    }
    pub(super) fn assistantInputChanged(&mut self) {
        self.cfg.links.issue.clear();
        self.cfg.links.draft.invalid = false;
    }
    pub(super) fn assistantInputAllowed(&mut self, text: &str) -> bool {
        let n = if self.selecting {
            0
        } else {
            self.assistantInput().chars().count()
        };
        if n + text.chars().count() > 96
            || text.chars().any(|c| {
                c.is_control() || matches!(c,'\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            })
            || text.contains(['/', '\\', ':', '*', '?'])
        {
            // A rejected paste into the empty field must never become an
            // implicit grant for every application on the next Save.
            self.cfg.links.draft.invalid = true;
            self.cfg.links.issue = "请填写单个进程名，最多 96 个字符。".into();
            self.cfg.links.failed = true;
            return false;
        }
        true
    }
    pub(super) fn firstSettings(&mut self, destination: Welcome) {
        if destination != Welcome::Local && self.sheet == "-" && !self.ask.chatOpen {
            self.act("prefs", 0);
            self.act(
                if destination == Welcome::Assistant {
                    "mcp/open"
                } else {
                    "cfg/open"
                },
                0,
            );
        }
    }
}

#[derive(Clone, Copy)]
struct Seek {
    start: i64,
    ticket: u64,
    lane: i32,
    at: i64,
    window: i64,
    origin: (i32, i64),
}
impl Ui {
    pub(super) fn assistantSeek(&mut self, lane: i64, at: i64, start: i64, ticket: u64) {
        if !(0..=1).contains(&lane)
            || !(1..32_503_680_000_000).contains(&at)
            || !(1..=at).contains(&start)
            || !self.testDir.is_empty()
            || self.isolated
            || self.locked
            || self.paused
            || !self.sessionReady
            || self.dialogOpen
            || self.welcoming
            || self.changingArchive
            || self.authorizing
            || self.lab != 0
            || self.recordingIssue == shell::RecordingIssue::Privacy
            || !crate::mcp::current(ticket)
            || crate::privacy::check().is_err()
        {
            return;
        }
        if !self.open {
            self.assistantOpening = Some((lane, at, start, ticket));
            self.launch();
        } else if self.entered && self.model.canSeekFromAssistant() {
            // A confirmed request may have come from another foreground app.
            // A newly opened player is already activated by intro::enter.
            if unsafe { GetForegroundWindow() } != self.host {
                let _ = unsafe { SetForegroundWindow(self.host) };
            }
            self.model.requestWindow(at);
            self.model.cfg.links.locating = Some(Seek {
                start,
                ticket,
                lane: lane as i32,
                at,
                window: self.model.timeline.windowId,
                origin: (self.model.player.lane, self.model.player.pos),
            });
            repaint();
        } else if self.entered {
            self.model.tell("请先完成当前操作，再从 AI 助手定位。");
            repaint();
        }
    }
}
impl Model {
    fn canSeekFromAssistant(&self) -> bool {
        self.sheet == "-"
            && self.timeline.timelineReady
            && !self.asking()
            && !self.restoringChat()
            && !self.ask.chatOpen
            && !self.probe.measuring
            && !self.player.playing
            && !self.player.gliding
            && self.composition.is_empty()
            && !self.pointer.dragging
            && self.pointer.pressed.is_empty()
            && !self.prefs.paused
            && !self.prefs.privacyBlocked
    }
    pub(super) fn assistantDelay(&self) -> Option<u32> {
        self.cfg.links.locating?;
        Some(
            (10_000. - (ms() - self.timeline.windowRequested))
                .ceil()
                .max(0.) as u32,
        )
    }
    // Discard the incoming window itself when the user has moved on. Replacing
    // the visible timeline would still disturb their position without a seek.
    pub(super) fn checkAssistantWindow(&mut self, received: bool) -> bool {
        let Some(target) = self.cfg.links.locating else {
            return false;
        };
        if self.timeline.windowId != target.window || !self.timeline.waitingWindow {
            self.cfg.links.locating = None;
            return false;
        }
        let expired = self.assistantDelay() == Some(0);
        if !expired
            && self.canSeekFromAssistant()
            && target.origin == (self.player.lane, self.player.pos)
            && crate::mcp::current(target.ticket)
            && (!received || crate::privacy::check().is_ok())
        {
            return true;
        }
        self.timeline.waitingWindow = false;
        self.timeline.requestedAt = -1;
        self.cfg.links.locating = None;
        if expired {
            self.tell("定位超时，请重新选择原画面。");
            repaint();
        }
        false
    }
    pub(super) fn finishAssistantSeek(&mut self, window: i64) {
        if let Some(target) = self.cfg.links.locating.take() {
            let allowed = crate::privacy::check().is_ok() && crate::mcp::current(target.ticket);
            self.applyAssistantSeek(window, target, allowed);
        }
    }
    fn applyAssistantSeek(&mut self, window: i64, target: Seek, allowed: bool) {
        if !allowed
            || !self.canSeekFromAssistant()
            || window != target.window
            || target.origin != (self.player.lane, self.player.pos)
        {
            return;
        }
        let Seek { lane, at, .. } = target;
        if !(self.timeline.first..=self.timeline.last).contains(&at)
            || self.frameAt(lane, at) != target.start
            || self.outside(at)
        {
            self.tell("原画面已不可用，未跳转。");
            return;
        }
        forgetFrames();
        self.player.large = false;
        self.player.lane = lane;
        self.moveTo(at);
        self.tell("已定位 AI 助手引用的画面");
    }
}
