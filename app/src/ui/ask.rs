use super::*;

pub const SCOPE_LABELS: [&str; 4] = ["今天", "前后 15 分钟", "近 7 天", "所有记录"];
pub const SCOPES: [&str; 4] = ["today", "here", "week", "all"];

#[derive(Clone, Copy, Debug, Default)]
pub struct ViewedFrame {
    pub lane: i32,
    pub at: i64,
    pub crop: bool,
    pub area: Mark,
}
#[derive(Clone, Debug, Default)]
pub struct AskInput {
    pub inputId: i64,
    pub q: String,
    pub mode: String,
}
// The host resolves this against a persisted, still readable source.
// Never use the thumbnail cache (evictable) or the current playhead as identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ReferencePin {
    mid: i64,
    start: i64,
    pub scope: i32,
}

#[derive(Clone, Debug)]
pub struct AskTurn {
    pub visualToken: i64,
    pub mid: i64,
    pub mode: String,
    pub supplements: Vec<AskInput>,
    pub views: Vec<ViewedFrame>,
    pub(super) trail: Vec<follow::Focus>,
    pub(super) focusSeq: u64,
    pub(super) previewSeq: u64,
    pub(super) events: crate::events::Cursor,
    pub(super) pendingView: Option<follow::Focus>,
    pub(super) stages: Vec<String>,
    pub(super) memoryUsed: usize,
    pub(super) memoryHints: Vec<String>,
    pub(super) selection: Option<follow::Focus>,
    pub textOnly: bool,
    pub awaitingConsent: bool,
    pub(super) liveInput: bool,
    pub replayOfSaved: bool,
    pub q: String,
    pub answer: String,
    pub provider: String,
    pub keyword: String,
    pub status: String,
    pub proposal: String,
    pub activity: Vec<String>,
    pub(super) traceSummary: String,
    pub(super) retryUntil: Option<f64>,
    pub(super) reference: Option<ReferencePin>,
    pub(super) refStarts: Vec<i64>,
    pub anchors: Vec<(usize, i32)>,
    pub started: f64,
    pub scope: i32,
    pub lane: i32,
    pub pick: i32,
    pub searches: i32,
    pub reveal: i32,
    pub startLane: i32,
    pub startPosition: i64,
    pub at: i64,
    pub issued: i64,
    pub revision: i64,
    pub(super) resumedViewRevision: Option<i64>,
    pub used: i64,
    pub budget: i64,
    pub contextTurns: i64,
    pub contextQuestions: i64,
    pub outputTokens: u64,
    pub outputEstimated: bool,
    pub tokensPerSecond: Option<f64>,
    pub(super) lastOutputAt: f64,
    pub contextReported: bool,
    pub contextNotice: String,
    pub refs: Vec<SearchResult>,
    pub follow: bool,
    pub done: bool,
    pub image: bool,
    pub searched: bool,
    pub canRemember: bool,
    pub privateTurn: bool,
    pub unsaved: bool,
    pub compacted: bool,
    pub expanded: bool,
    pub remeasure: bool,
    pub height: f32,
}
impl Default for AskTurn {
    fn default() -> Self {
        Self {
            visualToken: 0,
            mid: 0,
            mode: String::new(),
            supplements: Vec::new(),
            views: Vec::new(),
            trail: Vec::new(),
            focusSeq: 0,
            previewSeq: 0,
            events: Default::default(),
            pendingView: None,
            stages: Vec::new(),
            memoryUsed: 0,
            memoryHints: Vec::new(),
            selection: None,
            textOnly: false,
            awaitingConsent: false,
            liveInput: false,
            replayOfSaved: false,
            q: String::new(),
            answer: String::new(),
            provider: String::new(),
            keyword: String::new(),
            status: String::new(),
            proposal: String::new(),
            activity: Vec::new(),
            traceSummary: String::new(),
            retryUntil: None,
            reference: None,
            refStarts: Vec::new(),
            anchors: Vec::new(),
            started: 0.,
            scope: 0,
            lane: 2,
            pick: -1,
            searches: 0,
            reveal: -1,
            startLane: 0,
            startPosition: 0,
            at: 0,
            issued: 0,
            revision: 0,
            resumedViewRevision: None,
            used: 0,
            budget: 0,
            contextTurns: -1,
            contextQuestions: 0,
            outputTokens: 0,
            outputEstimated: false,
            tokensPerSecond: None,
            lastOutputAt: 0.,
            contextReported: false,
            contextNotice: String::new(),
            refs: Vec::new(),
            follow: false,
            done: false,
            image: false,
            searched: false,
            canRemember: false,
            privateTurn: false,
            unsaved: false,
            compacted: false,
            expanded: false,
            remeasure: true,
            height: 0.,
        }
    }
}
impl AskTurn {
    pub(super) fn retrySeconds(&self, now: f64) -> u64 {
        self.retryUntil
            .map_or(0, |until| ((until - now).max(0.) / 1000.).ceil() as u64)
    }

    pub(super) fn referenceAvailable(&self, i: usize) -> bool {
        self.committed()
            && self.mid > 0
            && self.refs.get(i).is_some_and(|r| {
                self.refStarts
                    .get(i)
                    .is_some_and(|start| (1..=r.t).contains(start))
            })
    }

    fn updateTrace(&mut self, j: &Value) {
        let lines = activity(j);
        if lines != self.activity {
            self.traceSummary = traceSummary(&lines);
            self.activity = lines;
        }
    }

    fn committed(&self) -> bool {
        self.done && !self.unsaved
    }
    // Only editing, retrying and recovering a draft combine separate inputs.
    pub fn questionText(&self) -> String {
        let mut q = self.q.clone();
        for input in &self.supplements {
            q.push('\n');
            q.push_str(&input.q);
        }
        q
    }
    pub(super) fn readOutput(&mut self, tokens: u64, estimated: bool, rate: Option<f64>) {
        if self.outputTokens != tokens {
            self.lastOutputAt = ms();
        }
        self.outputTokens = tokens;
        self.outputEstimated = estimated;
        self.tokensPerSecond = rate.filter(|v| v.is_finite() && *v > 0.);
    }
    pub fn readContext(&mut self, j: &Value) {
        // Generation counters are scoped to the current question. Retain
        // them across tool status updates, never borrow the prior turn's.
        if let Some(tokens) = j["outputTokens"].as_u64() {
            self.readOutput(
                tokens,
                j["outputEstimated"].as_bool().unwrap_or(true),
                j["tokensPerSecond"].as_f64(),
            );
        }
        let (window, tokens) = (j["contextMax"].num(0), j["contextUsed"].num(0));
        if window > 0 && tokens > 0 {
            self.used = tokens;
            self.budget = window;
            self.contextReported = j["contextReported"].boolean();
        }
        let n = j["contextTurns"].num(-1);
        if n >= 0 {
            self.contextTurns = n;
            self.contextQuestions = j["contextQuestions"].num(0).max(0);
            self.contextNotice = j["contextNotice"].str();
        }
        self.compacted = j["compacted"].as_bool().unwrap_or(self.compacted);
    }
    pub fn percent(&self) -> f64 {
        if self.budget > 0 {
            (100. * self.used as f64 / self.budget as f64).min(100.)
        } else {
            0.
        }
    }
    pub fn usageLabel(&self) -> String {
        let p = self.percent();
        if p < 0.1 {
            return "<0.1%".into();
        }
        let tenth = (p * 10.).round() as i32;
        let approx = if self.contextReported { "" } else { "≈" };
        if tenth % 10 == 0 {
            format!("{approx}{}%", tenth / 10)
        } else {
            format!("{approx}{}.{}%", tenth / 10, tenth % 10)
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct ChatTitle {
    pub cid: i64,
    pub mid: i64,
    pub issued: i64,
    pub title: String,
    pub follow: bool,
}
pub type Conversation = Vec<AskTurn>;

// Until a child has a committed answer its visible prefix can belong to a
// different chat_path. Keep that database identity separate from the UI id.
#[derive(Clone, Copy)]
pub(super) struct ChatParent {
    cid: i64,
    mid: i64,
}

impl ChatParent {
    fn fields(self) -> String {
        format!(r#","parentCid":{},"parentMid":{}"#, self.cid, self.mid)
    }
}

// Only one transcript window and a page of titles live in the foreground.
// Durable text, tool permissions and provider history stay on the host.
#[derive(Clone)]
pub struct AskState {
    pub(super) nav: follow::Navigation,
    pub(super) region: ask_region::Region,
    pub chats: Vec<Conversation>,
    pub chatPending: Vec<AskInput>,
    pub chatTitles: Vec<ChatTitle>,
    pub chatThumbs: Vec<(i32, i64)>,
    pub chatIndex: i32,
    pub chatScroll: i32,
    pub(super) chatGrab: Option<AskScrollGrab>,
    pub chatLimit: i32,
    pub chatScope: i32,
    pub chatId: i64,
    pub chatCid: i64,
    pub chatSerial: i64,
    pub chatLoad: i64,
    pub chatList: i64,
    pub chatSeek: i64,
    pub chatRemove: i64,
    pub chatEdit: i64,
    pub chatProposal: i64,
    pub(super) memoryMid: i64,
    pub imageLane: i32,
    pub imageAt: i64,
    pub chatNearbyText: bool,
    pub chatImage: bool,
    pub chatOpen: bool,
    pub chatAttached: bool,
    pub(super) chatReference: Option<ReferencePin>,
    pub chatVisualPolicy: String,
    pub chatMenuScroll: i32,
    pub chatMenuLimit: i32,
    pub chatDebounce: bool,
    pub chatTail: bool,
    pub chatMore: bool,
    pub chatListedMore: bool,
    pub chatLoaded: bool,
    pub chatNewer: bool,
    // Resolve the inherited scope at the actual tail of a search result.
    // An explicit user choice always wins over a late page.
    pub restoreScopeAtTail: bool,
    pub chatBefore: i64,
    pub chatResume: i64,
    pub chatEditCid: i64,
    // A failed retry awaiting a new grant stays in this conversation.
    pub(super) chatRetryMid: i64,
    pub chatLoadCid: i64,
    pub chatRestoreRequest: i64,
    pub(super) chatParent: Option<ChatParent>,
    pub chatPop: String,
    pub chatState: String,
    pub chatPayload: String,
    pub chatDraft: String,
    pub chatFind: String,
    pub chatLoadedDraft: String,
    pub(super) chatReviewDraft: bool,
    pub chatLeft: f32,
    pub chatTop: f32,
    pub chatBottom: f32,
    pub chatStart: f64,
    pub chatGlide: f64,
    pub chatOrigin: i32,
    pub chatTarget: i32,
}
impl Default for AskState {
    fn default() -> Self {
        Self {
            nav: follow::Navigation::new(),
            region: ask_region::Region::default(),
            chats: Vec::new(),
            chatPending: Vec::new(),
            chatTitles: Vec::new(),
            chatThumbs: Vec::new(),
            chatIndex: -1,
            chatScroll: 0,
            chatGrab: None,
            chatLimit: 0,
            chatScope: 0,
            chatId: 0,
            chatCid: 0,
            chatSerial: 0,
            chatLoad: 0,
            chatList: 0,
            chatSeek: 0,
            chatRemove: 0,
            chatEdit: 0,
            chatProposal: 0,
            memoryMid: 0,
            imageLane: 0,
            imageAt: 0,
            chatNearbyText: false,
            chatImage: false,
            chatOpen: false,
            chatAttached: false,
            chatReference: None,
            chatVisualPolicy: String::new(),
            chatMenuScroll: 0,
            chatMenuLimit: 0,
            chatDebounce: false,
            chatTail: false,
            chatMore: false,
            chatListedMore: false,
            chatLoaded: false,
            chatNewer: false,
            restoreScopeAtTail: false,
            chatBefore: 0,
            chatResume: 0,
            chatEditCid: 0,
            chatRetryMid: 0,
            chatLoadCid: 0,
            chatRestoreRequest: 0,
            chatParent: None,
            chatPop: String::new(),
            chatState: String::new(),
            chatPayload: String::new(),
            chatDraft: String::new(),
            chatFind: String::new(),
            chatLoadedDraft: String::new(),
            chatReviewDraft: false,
            chatLeft: 0.,
            chatTop: 0.,
            chatBottom: 0.,
            chatStart: -999.,
            chatGlide: -999.,
            chatOrigin: 0,
            chatTarget: 0,
        }
    }
}
// The rightmost gutter is outside message actions (which stop at x + 438).
// Its entire width accepts input even when only the narrow thumb is drawn.
pub(super) const ASK_SCROLLBAR: &str = "ask/scrollbar";

#[derive(Clone, Copy)]
pub(super) struct AskScrollGrab {
    cid: i64,
    fraction: f32,
    y: f32,
}

#[derive(Clone, Copy)]
pub(super) struct AskScrollbar {
    track: Rect,
    top: f32,
    height: f32,
    travel: f32,
    limit: i32,
}

impl AskScrollbar {
    pub(super) fn new(track: Rect, scroll: i32, limit: i32) -> Option<Self> {
        let span = track.bottom - track.top;
        if limit <= 0 || span < 24. {
            return None;
        }
        let height = (span * span / (span + limit as f32)).clamp(22., span - 1.);
        let travel = span - height;
        let top = track.top + travel * (scroll.clamp(0, limit) as f32 / limit as f32);
        Some(Self {
            track,
            top,
            height,
            travel,
            limit,
        })
    }

    pub(super) fn thumb(self) -> Rect {
        rect(self.track.right - 8., self.top, 3., self.height)
    }

    fn grip(self, y: f32) -> f32 {
        if (self.top..=self.top + self.height).contains(&y) {
            (y - self.top) / self.height
        } else {
            // A track press centers the thumb and immediately starts a drag.
            0.5
        }
    }

    fn scroll(self, grab: AskScrollGrab) -> i32 {
        let y = grab.y - self.track.top - grab.fraction * self.height;
        ((y / self.travel).clamp(0., 1.) * self.limit as f32).round() as i32
    }
}

impl AskState {
    fn parentFields(&self) -> String {
        self.chatParent.map_or_else(String::new, ChatParent::fields)
    }
    fn branchSource(&self) -> i64 {
        self.chatParent.map_or(self.chatCid, |p| p.cid)
    }

    pub(super) fn startScrollDrag(&mut self, bar: AskScrollbar, y: f32) {
        self.chatGrab = Some(AskScrollGrab {
            cid: self.chatCid,
            fraction: bar.grip(y),
            y,
        });
        self.chatGlide = -999.;
        self.chatSeek = 0;
        self.moveScrollDrag(bar, y);
    }

    pub(super) fn moveScrollDrag(&mut self, bar: AskScrollbar, y: f32) {
        let Some(grab) = &mut self.chatGrab else {
            return;
        };
        grab.y = y;
        self.chatScroll = bar.scroll(*grab);
        self.chatOrigin = self.chatScroll;
        self.chatTarget = self.chatScroll;
        self.chatTail = self.chatScroll == self.chatLimit && !self.chatNewer;
    }

    // Recompute the grip after measuring a new page or a growing answer.
    // The thumb stays under the cursor even when its height changes.
    pub(super) fn alignScrollDrag(&mut self, track: Rect) {
        if let Some(grab) = self.chatGrab {
            if let Some(bar) = AskScrollbar::new(track, self.chatScroll, self.chatLimit) {
                self.moveScrollDrag(bar, grab.y);
            }
        }
    }

    pub(super) fn advanceChatScroll(&mut self, now: f64, motion: bool) {
        if self.chatGlide < 0. {
            return;
        }
        let u = if motion {
            ((now - self.chatGlide) as f32 / 125.).clamp(0., 1.)
        } else {
            1.
        };
        let remain = 1. - u;
        self.chatScroll = self.chatTarget
            - ((self.chatTarget - self.chatOrigin) as f32 * remain * remain * remain) as i32;
        if self.chatScroll == self.chatTarget {
            self.chatGlide = -999.;
            self.chatTail = self.chatTarget >= self.chatLimit && !self.chatNewer;
        }
    }

    pub(super) fn queueChatScroll(&mut self, delta: i32, now: f64, motion: bool) {
        if self.chatGrab.is_some() || delta == 0 {
            return;
        }
        // Several touchpad events may arrive between frames. Accumulate
        // their destination without postponing the first visible motion.
        let coalesce = self.chatGlide >= 0. && now - self.chatGlide < 8.;
        if !coalesce {
            self.advanceChatScroll(now, motion);
        }
        let continuing =
            self.chatGlide >= 0. && (self.chatTarget - self.chatScroll).signum() == delta.signum();
        let base = if continuing {
            self.chatTarget
        } else {
            self.chatScroll
        };
        if !coalesce || !continuing {
            self.chatOrigin = self.chatScroll;
            self.chatGlide = now;
        }
        self.chatTarget = base.saturating_add(delta).clamp(0, self.chatLimit.max(0));
        self.chatTail = false;
        self.chatSeek = 0;
        if !motion || self.chatScroll == self.chatTarget {
            self.advanceChatScroll(now, false);
        }
    }
}

impl Ui {
    pub(super) fn askScrollbar(&self) -> Option<AskScrollbar> {
        let m = &self.model;
        let ask = &m.ask;
        if m.sheet != "-"
            || m.player.large
            || !ask.chatOpen
            || !ask.chatPop.is_empty()
            || m.restoringChat()
            || ask.chatGrab.is_some_and(|g| g.cid != ask.chatCid)
        {
            return None;
        }
        let track = self
            .surface
            .hits
            .iter()
            .rev()
            .find(|h| h.id == ASK_SCROLLBAR)?
            .r;
        AskScrollbar::new(track, ask.chatScroll, ask.chatLimit)
    }
}

impl Model {
    pub fn askRevealing(&self) -> bool {
        self.ask.chatOpen && intro::motion() && ms() - self.ask.chatStart < 185.
    }
    pub fn askAnimating(&self) -> bool {
        self.askRevealing()
            || self.followAnimating()
            || (self.ask.chatOpen
                && self.ask.chatGlide >= 0.
                && self.sheet == "-"
                && !self.player.large)
    }
    pub fn askPulsing(&self) -> bool {
        let a = &self.ask;
        intro::motion()
            && a.chatOpen
            && a.chatState == "working"
            && !self.player.large
            && self.sheet == "-"
            && a.chatPop.is_empty()
            && !self.onSearch()
            && a.chatLimit - a.chatScroll < 184
    }
    pub fn chatFinding(&self) -> bool {
        self.ask.chatOpen
            && !self.player.large
            && self.sheet == "-"
            && matches!(self.ask.chatPop.as_str(), "history" | "tasks")
    }
    pub fn chatEditing(&self) -> bool {
        self.ask.chatOpen
            && !self.player.large
            && self.sheet == "-"
            && self.ask.chatPop.is_empty()
            && self.ask.chatState != "confirm"
    }
    pub fn asking(&self) -> bool {
        matches!(self.ask.chatState.as_str(), "working" | "confirm")
    }
    // Only repaint at visible second boundaries. A pending cooldown must not
    // turn an otherwise idle or closed overlay into a continuous animation.
    pub(super) fn askRetryWake(&self, last_draw: f64, now: f64) -> Option<u32> {
        if !self.chatEditing() || self.ask.chatState != "error" || self.ask.chatNewer {
            return None;
        }
        let t = self.turn()?;
        let left = t.retrySeconds(last_draw);
        if left == 0 {
            return None;
        }
        let next = t.retryUntil? - ((left - 1) as f64 * 1000.);
        Some((next - now).max(0.).ceil() as u32)
    }
    pub fn needsModel(&self) -> bool {
        self.cfg.providerLoaded && self.cfg.configuredModel.is_empty()
    }
    pub fn conversation(&self) -> Option<&Conversation> {
        self.ask.chats.get(self.ask.chatIndex as usize)
    }
    pub fn conversationMut(&mut self) -> Option<&mut Conversation> {
        self.ask.chats.get_mut(self.ask.chatIndex as usize)
    }
    pub fn turn(&self) -> Option<&AskTurn> {
        self.conversation()?.last()
    }
    pub fn turnMut(&mut self) -> Option<&mut AskTurn> {
        self.conversationMut()?.last_mut()
    }
    pub fn restoringChat(&self) -> bool {
        self.ask.chatState == "loadError" || (self.ask.chatLoad != 0 && self.turn().is_none())
    }
    pub(super) fn canSupplement(&self) -> bool {
        self.ask.chatState == "working"
            && self.cfg.directTextEnabled
            && self
                .turn()
                .is_some_and(|t| t.liveInput && !t.image && !t.awaitingConsent)
    }
    pub fn canChangePinMode(&self) -> bool {
        self.chatEditing()
            && !self.asking()
            && !self.restoringChat()
            && self.ask.chatAttached
            && !self.ask.chatImage
            && self.cfg.historyTools
            && self.cfg.visionEnabled
            && matches!(self.ask.chatVisualPolicy.as_str(), "ask" | "always")
    }
    // Only a finished answer changes the composer percentage. During an edit
    // or a pending fork, the inherited prefix ends at a saved answer.
    pub fn completedMeter(&self) -> Option<&AskTurn> {
        let a = &self.ask;
        if a.chatNewer && a.chatEdit == 0 {
            return None;
        }
        let rows = self.conversation()?;
        let end = if a.chatEdit == 0 {
            rows.len()
        } else {
            rows.iter().position(|r| r.mid == a.chatEdit)?
        };
        let last = rows[..end].iter().rev().find(|t| {
            t.committed()
                || (t.done && a.chatEdit == 0 && (a.chatParent.is_none() || t.mid == a.chatId))
        })?;
        // A legacy answer without usage must not inherit an older receipt.
        (last.budget > 0).then_some(last)
    }
    // The details also expose intermediate samples and failed requests.
    pub fn chatMeter(&self) -> Option<&AskTurn> {
        if !self.ask.chatNewer && self.ask.chatEdit == 0 {
            if let Some(t) = self.turn().filter(|t| !t.done && t.budget > 0) {
                return Some(t);
            }
        }
        self.completedMeter()
    }
    pub fn chatTurn(&self, mid: i64) -> Option<&AskTurn> {
        self.conversation()?.iter().find(|row| row.mid == mid)
    }
    pub fn chatTurnMut(&mut self, mid: i64) -> Option<&mut AskTurn> {
        self.conversationMut()?
            .iter_mut()
            .find(|row| row.mid == mid)
    }
    pub fn setDraft(&mut self, value: impl Into<String>) {
        self.ask.chatDraft = value.into();
        self.caret = utf16_len(&self.ask.chatDraft);
        self.selecting = false;
        self.composition.clear();
    }
}

pub fn chatStore(op: &str, fields: &str) {
    let mut args = format!("\"op\":{}", quote(op));
    if !fields.is_empty() {
        args.push(',');
        args.push_str(fields);
    }
    send(modelCommand("chatStore", &args));
}
fn readAskInputs(values: &Value) -> Vec<AskInput> {
    let mut inputs = Vec::new();
    for item in values.as_array().into_iter().flatten() {
        let id = item["inputId"].num(0);
        let q = item["q"].str();
        if id <= 0 || q.is_empty() || inputs.iter().any(|v: &AskInput| v.inputId == id) {
            continue;
        }
        inputs.push(AskInput {
            inputId: id,
            q,
            mode: item["mode"].str(),
        });
        if inputs.len() >= 4 {
            break;
        }
    }
    inputs
}
fn activity(j: &Value) -> Vec<String> {
    j["activity"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|s| !s.is_empty())
        .take(40)
        .map(str::to_owned)
        .collect()
}

// Only summarize the canonical, display-safe task log. It may be a tail
// window, so never advertise its item count as exhaustive or as frame count.
fn traceSummary(steps: &[String]) -> String {
    if steps.len() < 3 {
        return String::new();
    }
    let mut reads = 0;
    let mut reused = 0;
    let mut last_time = None;
    for line in steps {
        let mut fields = line.split('·').map(str::trim);
        if fields.next() != Some("查看时刻文字") {
            continue;
        }
        reads += 1;
        for value in fields {
            if value.len() == 8
                && value.as_bytes()[2] == b':'
                && value.as_bytes()[5] == b':'
                && value
                    .bytes()
                    .enumerate()
                    .all(|(i, b)| i == 2 || i == 5 || b.is_ascii_digit())
            {
                last_time = Some(value);
            }
            if let Some(n) = value
                .strip_prefix("复用 ")
                .and_then(|n| n.parse::<usize>().ok())
            {
                reused = usize::saturating_add(reused, n);
            }
        }
    }
    if reads < 3 {
        return String::new();
    }
    let mut label = if steps.len() >= 32 {
        format!("最近读取 {reads} 次")
    } else {
        format!("读取文字 {reads} 次")
    };
    if reused > 0 {
        label += &format!("  ·  复用 {reused} 条");
    }
    if let Some(time) = last_time {
        label += &format!("  ·  最近 {time}");
    }
    label
}
// Only committed rows have a position in chat_path. Failure bubbles and
// unsaved answers must never become parents of a persisted draft or retry.
fn branchParent(before: &[AskTurn]) -> i64 {
    before
        .iter()
        .rev()
        .find(|r| r.committed())
        .map_or(0, |t| t.mid)
}
fn nonempty(s: &str) -> bool {
    !s.trim_matches([' ', '\t', '\r', '\n']).is_empty()
}

impl Model {
    pub fn nextChatKey(&mut self) -> i64 {
        self.ask.chatSerial = now_ms().max(self.ask.chatSerial.saturating_add(1));
        self.ask.chatSerial
    }
    pub fn saveDraft(&mut self, leaving: bool) {
        if crate::chat_store::learning::opt_out(&self.ask.chatDraft) {
            return;
        }
        if self.ask.chatDraft == self.ask.chatLoadedDraft {
            return;
        }
        if self.restoringChat() {
            // Before teardown the archive worker can resolve this exact
            // request, even when the first turn is not yet persisted.
            if leaving && self.ask.chatRestoreRequest != 0 && nonempty(&self.ask.chatDraft) {
                let issued = self.nextChatKey();
                chatStore(
                    "draft",
                    &format!(
                        r#""restoreRequest":{},"issued":{issued},"draft":{}"#,
                        self.ask.chatRestoreRequest,
                        quote(&self.ask.chatDraft)
                    ),
                );
            }
            return;
        }
        if self.ask.chatCid == 0 {
            self.ask.chatCid = self.nextChatKey();
        }
        let mut cid = self.ask.chatCid;
        let mut parent = self.ask.parentFields();
        if self.ask.chatEdit != 0 {
            let Some(rows) = self.conversation() else {
                return;
            };
            let Some(i) = rows.iter().position(|r| r.mid == self.ask.chatEdit) else {
                return;
            };
            let mid = branchParent(&rows[..i]);
            let unresolved = mid == 0 && self.ask.chatMore;
            if unresolved && !leaving {
                if self.ask.chatLoad == 0 {
                    self.chatFetch(self.ask.chatCid, 0, -1);
                }
                return;
            }
            // On teardown the previous page cannot be fetched. The archive
            // can locate the predecessor of a persisted edit atomically.
            let before = if unresolved && rows[i].committed() {
                rows[i].mid
            } else {
                0
            };
            if self.ask.chatEditCid == 0 {
                self.ask.chatEditCid = self.nextChatKey();
            }
            cid = self.ask.chatEditCid;
            parent = ChatParent {
                cid: self.ask.branchSource(),
                mid,
            }
            .fields();
            if before != 0 {
                parent += &format!(r#","beforeMid":{before}"#);
            }
        }
        let issued = self.nextChatKey();
        chatStore(
            "draft",
            &format!(
                r#""cid":{cid},"issued":{issued},"draft":{}{parent}"#,
                quote(&self.ask.chatDraft)
            ),
        );
        self.ask.chatLoadedDraft.clone_from(&self.ask.chatDraft);
    }
    pub fn resetChat(&mut self) {
        let a = &mut self.ask;
        a.nav.reset();
        a.region = Default::default();
        a.chats.clear();
        a.chatPending.clear();
        a.chatIndex = -1;
        a.chatThumbs.clear();
        a.chatEdit = 0;
        a.chatEditCid = 0;
        a.chatRetryMid = 0;
        a.chatCid = 0;
        a.chatSeek = 0;
        a.chatLoad = 0;
        a.chatLoadCid = 0;
        a.chatRestoreRequest = 0;
        a.chatProposal = 0;
        a.memoryMid = 0;
        a.chatParent = None;
        a.chatState.clear();
        a.chatPayload.clear();
        a.chatPop.clear();
        a.chatDebounce = false;
        a.chatImage = false;
        a.chatAttached = false;
        a.chatReference = None;
        a.chatNewer = false;
        a.restoreScopeAtTail = false;
        a.chatMore = false;
        a.chatScope = 0;
        a.chatScroll = 0;
        a.chatLimit = 0;
        a.chatGrab = None;
        a.chatTail = true;
        a.chatGlide = -999.;
        a.chatLoadedDraft.clear();
        a.chatReviewDraft = false;
        self.setDraft("");
        self.focus.clear();
    }
    pub fn suspendAsk(&mut self) {
        // A pending text consent is a draft. Reopening cannot grant it.
        if self.asking()
            && self.turn().is_some_and(|t| {
                t.visualToken == 0 && (self.ask.chatState == "confirm" || t.awaitingConsent)
            })
        {
            self.cancelAsk();
        }
        self.saveDraft(true);
        self.resetChat();
        self.ask.chatFind.clear();
        self.ask.chatTitles.clear();
        self.ask.chatList = 0;
        self.ask.chatRemove = 0;
        self.ask.chatOpen = false;
        self.ask.chatLoaded = false;
        self.cfg.provider.eraseKey();
    }
    pub fn chatFetch(&mut self, cid: i64, seek: i64, direction: i32) {
        let cursor = if direction == 0 {
            seek
        } else {
            if self.ask.chatLoad != 0 {
                return;
            }
            let Some(rows) = self.conversation() else {
                return;
            };
            // Local failures and unsaved answers have no database position.
            let Some(boundary) = (if direction < 0 {
                rows.iter().find(|row| row.committed())
            } else {
                rows.iter().rfind(|row| row.committed())
            }) else {
                return;
            };
            boundary.mid
        };
        self.ask.chatLoad = self.nextChatKey();
        self.ask.chatSeek = seek;
        self.ask.chatLoadCid = cid;
        if direction == 0 && self.turn().is_none() {
            self.ask.chatRestoreRequest = self.ask.chatLoad;
        }
        if self.ask.chatState == "loadError" {
            self.ask.chatState.clear();
        }
        let mut fields = format!(r#""request":{},"cid":{cid}"#, self.ask.chatLoad);
        // A direct jump to latest can also target an uncommitted child.
        if cid == self.ask.chatCid {
            fields += &self.ask.parentFields();
        }
        if cursor > 0 {
            let key = match direction {
                ..0 => "before",
                0 => "findMid",
                _ => "after",
            };
            fields += &format!(r#","{key}":{cursor}"#);
        }
        chatStore("load", &fields);
    }
    pub fn chatBrowse(&mut self, more: bool) {
        if !self.chatFinding() {
            return;
        }
        let a = &mut self.ask;
        a.chatDebounce = false;
        if more && (a.chatList != 0 || !a.chatListedMore) {
            return;
        }
        if !more {
            a.chatMenuScroll = 0;
            a.chatListedMore = false;
            a.chatTitles.clear();
            a.chatRemove = 0;
        }
        self.ask.chatList = self.nextChatKey();
        let a = &self.ask;
        let mut fields = format!(
            r#""request":{},"keyword":{},"follow":{}"#,
            a.chatList,
            quote(&a.chatFind),
            a.chatPop == "tasks"
        );
        if more {
            fields += &format!(r#","before":{},"resume":{}"#, a.chatBefore, a.chatResume);
        }
        chatStore("list", &fields);
    }
    pub fn readChatRow(
        &mut self,
        row: &Value,
        complete: bool,
        initial: Option<&AskTurn>,
    ) -> AskTurn {
        let mid = row["mid"].num(row["id"].num(0));
        let scope = SCOPES
            .iter()
            .position(|&s| row["scope"].as_str() == Some(s))
            .map_or_else(|| initial.map_or(0, |t| t.scope), |i| i as i32);
        let mut t = AskTurn {
            mid,
            issued: row["issued"].num(mid),
            q: row["q"].str(),
            at: row["at"].num(initial.map_or(0, |r| r.at)),
            lane: row["lane"]
                .num(initial.map_or(2, |r| r.lane as i64))
                .clamp(0, 2) as i32,
            textOnly: row["textOnly"]
                .as_bool()
                .unwrap_or_else(|| initial.is_some_and(|r| r.textOnly)),
            mode: row["mode"].str(),
            supplements: readAskInputs(&row["supplements"]),
            scope,
            startPosition: initial.map_or(0, |r| r.startPosition),
            startLane: initial.map_or(0, |r| r.startLane),
            // Never automatically retry a restored answer with new grants.
            revision: initial.map_or(-1, |r| r.revision),
            resumedViewRevision: initial.and_then(|r| r.resumedViewRevision),
            follow: row["follow"].boolean(),
            image: row["image"].boolean(),
            ..AskTurn::default()
        };
        self.ask.chatSerial = self.ask.chatSerial.max(t.mid);
        for input in &t.supplements {
            self.ask.chatSerial = self.ask.chatSerial.max(input.inputId);
        }
        if complete {
            t.done = true;
            t.answer = row["text"].str();
            t.provider = row["model"].str();
            t.updateTrace(row);
            t.readStages(row);
            t.readTrail(row);
            self.readEvidence(&mut t, row);
        }
        t
    }
    pub fn appendPriorTurns(&mut self, j: &Value, initial: Option<&AskTurn>) {
        for row in j["priorTurns"].as_array().into_iter().flatten() {
            let mid = row["mid"].num(0);
            if mid <= 0 || mid == j["mid"].num(0) || self.chatTurn(mid).is_some() {
                continue;
            }
            let mut t = self.readChatRow(row, true, initial);
            if let Some(old) = initial.filter(|old| mid == old.mid) {
                t.expanded = old.expanded;
            }
            if let Some(rows) = self.conversationMut() {
                rows.push(t);
            }
        }
    }
    pub fn trimChat(&mut self) {
        self.trimChatTo(64);
    }
    fn trimChatTo(&mut self, limit: usize) {
        let a = &mut self.ask;
        let Some(rows) = a.chats.get_mut(a.chatIndex as usize) else {
            return;
        };
        if rows.len() <= limit {
            return;
        }
        for row in rows.drain(..rows.len() - limit) {
            a.chatScroll -= if row.height != 0. {
                row.height as i32
            } else {
                200
            };
        }
        a.chatScroll = a.chatScroll.max(0);
        a.chatGlide = -999.;
        a.chatMore = true;
    }
    fn restoreChatWindow(&mut self, cid: i64, j: &Value) {
        // Do not steal a caret, selection or pending composition from
        // history search or another editor while a restore is in flight.
        let outside = self.chatFinding() || self.editingProvider() || self.editingSearch();
        let initial = self.ask.chatRestoreRequest != 0;
        let menu = std::mem::take(&mut self.ask.chatPop);
        let focus = std::mem::take(&mut self.focus);
        let debounce = self.ask.chatDebounce;
        let typed = std::mem::take(&mut self.ask.chatDraft);
        let preedit = std::mem::take(&mut self.composition);
        let mut cursor = self.caret;
        let selected = self.selecting;
        self.resetChat();
        let a = &mut self.ask;
        a.chatLoaded = true;
        a.chatCid = cid;
        if let (Some(parent), Some(mid)) = (j["parentCid"].as_i64(), j["parentMid"].as_i64()) {
            if parent > 0 && mid > 0 && parent != cid {
                a.chatParent = Some(ChatParent { cid: parent, mid });
            }
        }
        a.chatLoadedDraft = j["draft"].str();
        // The protected draft contains text only. Never treat the previous
        // successful turn's scope or the current direct-send setting as
        // authorization for a restored question.
        a.chatReviewDraft = !a.chatLoadedDraft.is_empty();
        a.chatDraft.clone_from(&a.chatLoadedDraft);
        if !typed.is_empty() || (!outside && !preedit.is_empty()) {
            if initial && !a.chatLoadedDraft.is_empty() {
                a.chatDraft.push('\n');
                if !outside {
                    cursor += utf16_len(&a.chatDraft);
                }
                a.chatDraft += &typed;
            } else {
                a.chatDraft = typed;
            }
        } else if !outside {
            cursor = utf16_len(&a.chatDraft);
        }
        if outside {
            a.chatPop = menu;
            self.focus = focus;
            a.chatDebounce = debounce;
        }
        self.composition = preedit;
        self.selecting = selected;
        self.caret = if outside {
            cursor
        } else {
            cursor.min(utf16_len(&a.chatDraft))
        };
        if !a.chatOpen {
            self.saveDraft(false);
        }
        if cid > 0 {
            self.ask.chats.push(Vec::new());
            self.ask.chatIndex = 0;
        }
    }
    fn restoreChatPin(&mut self) {
        if let Some(t) = self.turn() {
            let (scope, at, lane, text_only) = (t.scope, t.at, t.lane, t.textOnly);
            let a = &mut self.ask;
            a.chatScope = scope;
            a.chatAttached = false;
            a.chatReference = None;
            a.chatNearbyText = false;
            if !a.chatNewer
                && scope == 1
                && (self.timeline.first..=self.timeline.last).contains(&at)
            {
                a.imageLane = lane;
                a.imageAt = at;
                a.chatNearbyText = text_only;
                a.chatAttached = true;
            }
        }
    }
    pub fn readChatStore(&mut self, j: &Value) {
        let op = j["op"].as_str().unwrap_or_default();
        let ticket = j["request"].num(0);
        if op == "load" && (self.ask.chatLoad == 0 || ticket != self.ask.chatLoad) {
            return;
        }
        if op == "list"
            && (self.ask.chatList == 0 || ticket != self.ask.chatList || !self.chatFinding())
        {
            return;
        }
        if op == "load" {
            self.ask.chatLoad = 0;
        }
        if op == "list" {
            self.ask.chatList = 0;
        }
        let cid = j["cid"].num(0);
        let err = j["error"].as_str().unwrap_or_default();
        if op == "load"
            && (!err.is_empty() || self.ask.chatLoadCid != 0 && cid != self.ask.chatLoadCid)
        {
            if self.turn().is_none() {
                if self.ask.chatLoadCid == 0 && cid > 0 {
                    self.ask.chatLoadCid = cid;
                }
                self.ask.chatState = "loadError".into();
            }
            self.tell("对话读取失败，请重试");
            repaint();
            return;
        }
        if !err.is_empty() {
            self.tell(err);
            repaint();
            return;
        }
        if matches!(op, "delete" | "clear") {
            if op == "clear" || cid == self.ask.chatCid {
                self.resetChat();
                self.ask.chatLoaded = true;
                self.ask.chatFind.clear();
                self.ask.chatList = 0;
                self.ask.chatRemove = 0;
            }
            if self.chatFinding() {
                self.chatBrowse(false);
            } else {
                self.ask.chatTitles.clear();
            }
            repaint();
            return;
        }
        if op == "list" {
            for item in j["threads"].as_array().into_iter().flatten() {
                let cid = item["cid"].num(0);
                if cid <= 0 {
                    continue;
                }
                self.ask.chatTitles.push(ChatTitle {
                    cid,
                    mid: item["mid"].num(0),
                    issued: item["issued"].num(0),
                    title: item["title"].str(),
                    follow: item["follow"].boolean(),
                });
            }
            self.ask.chatBefore = j["before"].num(0);
            self.ask.chatResume = j["resume"].num(0);
            self.ask.chatListedMore = j["more"].boolean();
            repaint();
            return;
        }
        if op != "load" {
            return;
        }
        let older = j["before"].num(0) > 0;
        let newer = j["after"].num(0) > 0;
        let seek = self.ask.chatSeek;
        // Returning straight to the latest page reloads the UI window. Keep
        // an explicit choice local to this conversation across that reload.
        let a = &self.ask;
        let choice = (!older
            && !newer
            && seek == 0
            && a.chatNewer
            && a.chatCid == cid
            && (!a.restoreScopeAtTail || a.chatAttached || a.chatImage))
            .then_some((
                a.chatScope,
                a.chatAttached,
                a.chatReference,
                a.chatImage,
                a.region.crop,
                a.imageLane,
                a.imageAt,
                a.chatNearbyText,
            ));
        if older || newer {
            if cid != self.ask.chatCid || self.turn().is_none() {
                return;
            }
        } else {
            self.restoreChatWindow(cid, j);
            if cid <= 0 {
                repaint();
                return;
            }
        }
        let mut rows = Vec::new();
        // Keep database order. A steered message can run before an older
        // queued follow-up, so input identifiers are not sort keys.
        for row in j["turns"].as_array().into_iter().flatten() {
            let mid = row["mid"].num(0);
            if mid <= 0
                || self.chatTurn(mid).is_some()
                || rows.iter().any(|r: &AskTurn| r.mid == mid)
            {
                continue;
            }
            rows.push(self.readChatRow(row, true, None));
        }
        let count = rows.len();
        let asking = self.asking();
        let a = &mut self.ask;
        let current = &mut a.chats[a.chatIndex as usize];
        if older {
            a.chatMore = count > 0 && j["more"].boolean();
            rows.append(current);
            *current = rows;
            a.chatScroll += count as i32 * 200;
            a.chatGlide = -999.;
        } else {
            if !newer {
                a.chatMore = j["more"].boolean();
            }
            a.chatNewer = count > 0 && j["hasNewer"].boolean();
            current.append(&mut rows);
        }
        if current.len() > 64 && !asking {
            if older {
                current.truncate(64);
                a.chatNewer = true;
            } else {
                self.trimChat();
            }
        }
        self.ask.chatSeek = seek;
        if seek != 0 && self.chatTurn(seek).is_none() && self.ask.chatMore && count > 0 {
            self.chatFetch(cid, seek, -1);
        }
        if newer
            && !self.ask.chatNewer
            && std::mem::take(&mut self.ask.restoreScopeAtTail)
            && !asking
            && self.ask.chatEdit == 0
            && !self.ask.chatAttached
            && !self.ask.chatImage
        {
            self.restoreChatPin();
        }
        if !older && !newer {
            if self.turn().is_some() {
                self.ask.chatState = "done".into();
                self.ask.restoreScopeAtTail = self.ask.chatNewer;
                if let Some(saved) = choice {
                    let a = &mut self.ask;
                    (
                        a.chatScope,
                        a.chatAttached,
                        a.chatReference,
                        a.chatImage,
                        a.region.crop,
                        a.imageLane,
                        a.imageAt,
                        a.chatNearbyText,
                    ) = saved;
                    a.restoreScopeAtTail = false;
                } else {
                    self.restoreChatPin();
                }
            }
            let active = &j["active"];
            let id = active["id"].num(0);
            if active["cid"].num(cid) == cid
                && id > 0
                && self.chatTurn(active["mid"].num(id)).is_none()
            {
                let mut t = self.readChatRow(active, false, None);
                // Only session::resume can attach a live, epoch-checked request.
                // Restore local navigation, never the grant to resend the turn.
                t.resumedViewRevision = Some(self.cfg.configRevision);
                t.started = ms();
                if active["state"] == "confirm" && active["visualToken"].num(0) == 0 {
                    if self.ask.chatDraft != t.q {
                        self.restoreAskInput(&t.q);
                    }
                    repaint();
                    return;
                }
                self.ask.chatId = id;
                self.ask.chatSerial = self.ask.chatSerial.max(id);
                self.appendPriorTurns(active, None);
                let a = &mut self.ask;
                a.chatPending = readAskInputs(&active["pending"]);
                for item in &a.chatPending {
                    a.chatSerial = a.chatSerial.max(item.inputId);
                }
                a.chatState = "working".into();
                a.chatScope = t.scope;
                a.chatAttached = false;
                a.chatReference = None;
                a.chatImage = false;
                a.chatNearbyText = false;
                if t.scope == 1 && (self.timeline.first..=self.timeline.last).contains(&t.at) {
                    a.imageLane = t.lane;
                    a.imageAt = t.at;
                    a.chatNearbyText = t.textOnly;
                    a.chatAttached = true;
                }
                a.chats[a.chatIndex as usize].push(t);
                self.trimChat();
                self.readAsk(active);
            }
        }
        repaint();
    }
}

impl Model {
    pub fn suggestions(&self) -> Vec<String> {
        if self.turn().is_some()
            || self.restoringChat()
            || !self.cfg.providerLoaded
            || self.needsModel()
            || !self.cfg.historyTools
        {
            return Vec::new();
        }
        let mut items = vec![
            "帮我找一下刚才看到的报错".into(),
            "我在哪看到过会议安排？".into(),
        ];
        if let Some(app) = self.timeline.apps.first() {
            items.push(format!("我在 {app} 看过什么？"));
        }
        items.push("回顾这段时间的工作".into());
        items
    }
    // Preparing a review never changes the chosen scope, enables vision,
    // overwrites a draft or generates a network call.
    fn prepareReview(&mut self) {
        if !self.cfg.historyTools || self.needsModel() || self.restoringChat() || self.asking() {
            return;
        }
        if !self.ask.chatDraft.is_empty() || !self.composition.is_empty() || self.ask.chatEdit != 0
        {
            self.tell("请先处理当前草稿，再开始回顾");
            return;
        }
        // Search may show an older page whose scope is replaced on return
        // to the newest turn. Only prepare a review against the final scope.
        if self.ask.chatNewer {
            self.tell("请先回到最新消息，确认范围后再开始回顾");
            return;
        }
        self.setDraft("回顾所选时段的工作。按时间梳理主要进展，附上可核对的出处。多屏时长去重，标明记录缺口和待确认事项。");
    }

    pub(super) fn referenceKnownMissing(&self, lane: i32, at: i64, start: i64) -> bool {
        !(self.timeline.first..=self.timeline.last).contains(&at)
            || (self.timeline.timelineReady && !self.outside(at) && self.frameAt(lane, at) != start)
    }

    fn askFromReference(&mut self, mid: i64, index: usize) {
        if self.asking() || self.restoringChat() || !self.cfg.historyTools || self.needsModel() {
            self.tell("请先结束当前操作，并确保已启用历史检索");
            return;
        }
        if self.ask.chatNewer {
            self.tell("请先返回最新消息，核对查询范围后再追问");
            return;
        }
        if self.ask.chatEdit != 0
            || !self.ask.chatDraft.is_empty()
            || !self.composition.is_empty()
            || self.ask.chatImage
        {
            self.tell("请先处理当前草稿或附图");
            return;
        }
        let Some(t) = self.chatTurn(mid).filter(|t| t.referenceAvailable(index)) else {
            self.tell("原引用不可用，请重新检索");
            return;
        };
        let item = &t.refs[index];
        let (lane, at, start) = (item.lane, item.t, t.refStarts[index]);
        if self.referenceKnownMissing(lane, at, start) {
            self.tell("原引用已失效，请重新检索");
            return;
        }
        // Never copy the old answer or OCR into the question. At send time
        // the host will revalidate this source under the selected scope.
        let a = &mut self.ask;
        let scope = a
            .chatReference
            .map_or(if a.chatAttached { 1 } else { a.chatScope }, |r| r.scope);
        a.chatReference = Some(ReferencePin { mid, start, scope });
        a.imageAt = at;
        a.imageLane = lane;
        a.chatAttached = true;
        a.chatNearbyText = true;
        a.chatImage = false;
        a.chatTail = true;
        a.chatSeek = 0;
        a.chatGlide = -999.;
        a.chatRetryMid = 0;
        a.restoreScopeAtTail = false;
        self.setDraft("请从这条引用核实，当时能确认什么，哪些还不能确定？");
        if scope == 1 {
            self.tell("发送前请确认以这条引用为中心的前后 15 分钟");
        }
    }
    pub fn restoreAskInput(&mut self, value: &str) {
        if value.is_empty() {
            return;
        }
        let empty = self.ask.chatDraft.is_empty();
        if !empty {
            self.ask.chatDraft.push('\n');
        }
        self.ask.chatDraft += value;
        if self.chatEditing() && self.composition.is_empty() && empty {
            self.caret = utf16_len(&self.ask.chatDraft);
        }
    }
    pub fn rejectAskInput(&mut self, j: &Value) {
        let a = &mut self.ask;
        if a.chatId != j["id"].num(0) || j["cid"].num(a.chatCid) != a.chatCid {
            return;
        }
        let key = j["inputId"].num(0);
        let q = j["q"].as_str().unwrap_or_default();
        let Some(index) = a.chatPending.iter().position(|input| {
            if key > 0 {
                key == input.inputId
            } else {
                input.q == q
            }
        }) else {
            return;
        };
        let input = a.chatPending.remove(index);
        self.restoreAskInput(&input.q);
        if let Some(t) = self.turnMut() {
            t.remeasure = true;
        }
        if j["privacyStop"] == true {
            self.cancelAsk();
            self.tell("已停止此前请求。请核对草稿后单独发送临时问题。");
        } else {
            self.tell("消息未送达，已放回输入框");
        }
        repaint();
    }
    pub fn cancelAsk(&mut self) {
        if !self.asking() {
            return;
        }
        self.ask.chatTail = true;
        self.ask.chatGlide = -999.;
        if self.ask.chatDraft.is_empty() {
            if let Some(t) = self.turn() {
                self.setDraft(t.questionText());
            }
        } else if let Some(t) = self
            .turn()
            .filter(|t| !t.replayOfSaved || !t.supplements.is_empty())
        {
            // Newer typing must survive Stop, but the in-flight question
            // disappears with its bubble. Keep both in chronological order.
            let question = t.questionText();
            if !question.is_empty() && self.ask.chatDraft != question {
                let prefix = format!("{question}\n");
                self.ask.chatDraft.insert_str(0, &prefix);
                self.caret += utf16_len(&prefix);
                self.ask.chatReviewDraft = true;
                self.tell("已将未完成的问题和新草稿一起保留");
            }
        }
        for input in std::mem::take(&mut self.ask.chatPending) {
            self.restoreAskInput(&input.q);
        }
        send(modelCommand(
            "cancelAsk",
            &format!("\"id\":{}", self.ask.chatId),
        ));
        self.ask.nav.pause();
        self.ask.chatId = self.nextChatKey();
        self.ask.chatState.clear();
        self.ask.chatPayload.clear();
        self.ask.chatScroll = 0;
        if self.ask.chatPop == "context" {
            self.ask.chatPop.clear();
        }
        if let Some(rows) = self.conversationMut() {
            rows.pop();
        }
    }
    pub fn forgetAsk(&mut self) {
        self.cancelAsk();
        self.setDraft("");
        self.ask.chatLoadedDraft.clear();
        self.suspendAsk();
    }
    pub fn sendAsk(&mut self, retry: bool) {
        if self.asking() {
            return;
        }
        // Creating a new id here would silently fork the in-flight restore.
        if self.restoringChat() {
            self.tell(if self.ask.chatLoad != 0 {
                "正在恢复对话，输入已保留"
            } else {
                "请先重试读取对话或新建对话"
            });
            return;
        }
        if self.ask.chatNewer && self.ask.chatEdit == 0 {
            self.tell("请先返回最新消息，再继续对话");
            return;
        }
        if !self.composition.is_empty() {
            self.tell("请先完成输入法选字");
            return;
        }
        if self.needsModel() {
            self.tell("请先在设置中启用模型");
            return;
        }
        let mut entry = AskTurn {
            scope: self.ask.chatScope,
            at: self.player.pos,
            startPosition: self.player.pos,
            startLane: self.player.lane,
            revision: self.cfg.configRevision,
            issued: self.nextChatKey(),
            ..AskTurn::default()
        };
        let a = &self.ask;
        if let Some(pin) = a.chatReference {
            if !a.chatAttached
                || a.chatImage
                || !self.cfg.historyTools
                || self.referenceKnownMissing(a.imageLane, a.imageAt, pin.start)
            {
                self.tell("原引用已失效或检索已关闭，请移除引用后重试");
                return;
            }
        }
        if a.chatAttached && self.cfg.historyTools {
            entry.lane = a.imageLane;
            entry.at = a.imageAt;
            entry.reference = a.chatReference;
            entry.scope = a.chatReference.map_or(1, |r| r.scope);
            entry.textOnly = a.chatNearbyText;
        }
        if a.chatImage && a.region.crop.is_some() && !self.cfg.visionEnabled {
            self.tell("图片输入已关闭，请移除圈选附件");
            return;
        }
        if a.chatImage && self.cfg.visionEnabled {
            if let Some(crop) = a.region.crop {
                if crop.lane != a.imageLane
                    || crop.at != a.imageAt
                    || self.referenceKnownMissing(crop.lane, crop.at, crop.start)
                {
                    self.tell("圈选的原画面已不可用，请重新选择");
                    return;
                }
                entry.selection = Some(crop);
            }
            entry.image = true;
            entry.lane = a.imageLane;
            entry.at = a.imageAt;
            entry.scope = 1;
        }
        let cursor = if a.chatAttached || entry.image {
            entry.lane
        } else {
            self.player.lane
        };
        if retry {
            let prior = if a.chatEdit != 0 {
                self.chatTurn(a.chatEdit)
            } else {
                self.turn()
            };
            let Some(prior) = prior else { return };
            if prior.retrySeconds(ms()) > 0 {
                self.tell("模型服务仍在限流，请等倒计时结束");
                return;
            }
            if !a.chatDraft.is_empty() {
                self.tell("已保留正在编辑的问题，请先处理草稿。");
                return;
            }
            let text = prior.questionText();
            // A wide grant still has a single operation target. Pinned
            // requests use their own lane, not the playback camera. A queued
            // follow-up only has a navigation origin, never a shortcut grant.
            let prior_cursor = if prior.lane == 2 {
                prior.startLane
            } else {
                prior.lane
            };
            let review_target = crate::continuity::operation_request(&text).is_some()
                && (matches!(prior.mode.as_str(), "follow" | "steer")
                    || prior_cursor != cursor
                    || prior.at != entry.at);
            let same = self.cfg.providerLoaded
                && !review_target
                && prior.revision == entry.revision
                && prior.scope == entry.scope
                && prior.lane == entry.lane
                && prior.reference == entry.reference
                && prior.textOnly == entry.textOnly
                && ((entry.scope != 1 && entry.reference.is_none()) || prior.at == entry.at)
                && (!matches!(entry.scope, 0 | 2)
                    || dateLabel(prior.issued) == dateLabel(entry.issued))
                && prior.image == entry.image
                && prior.selection == entry.selection;
            entry.replayOfSaved =
                prior.committed() || (prior.replayOfSaved && prior.supplements.is_empty());
            let mid = prior.mid;
            // If the grant changed, let the user review the question first.
            // A retry of a local failure remains a plain draft on this path.
            let local_tail = !prior.committed()
                && !a.chatNewer
                && self.turn().is_some_and(|last| last.mid == mid);
            if !same && local_tail {
                self.ask.chatRetryMid = mid;
                self.ask.chatEdit = 0;
            } else {
                self.ask.chatEdit = mid;
            }
            if !same {
                self.setDraft(text);
                self.tell(if review_target {
                    "已放回原问题。请核对当前屏幕和时刻后发送。"
                } else {
                    "已放回原问题。请核对当前设置与附图后发送。"
                });
                return;
            }
            entry.q = text;
        } else {
            let q = a.chatDraft.trim_matches([' ', '\r', '\n', '\t']);
            if q.is_empty() {
                return;
            }
            entry.q = q.into();
            if a.chatRetryMid != 0
                && a.chatEdit == 0
                && !a.chatNewer
                && self.turn().is_some_and(|last| {
                    last.mid == a.chatRetryMid
                        && !last.committed()
                        && last.questionText() == entry.q
                })
            {
                self.ask.chatEdit = a.chatRetryMid;
            }
        }
        // The host resolves the branch. Never send reconstructed history,
        // OCR, tool output or pixels from the UI's transcript.
        if self.ask.chatEdit != 0 {
            let a = &mut self.ask;
            let source = a.branchSource();
            let current = a.chats.get_mut(a.chatIndex as usize);
            let Some((rows, index)) = current.and_then(|rows| {
                let i = rows
                    .iter()
                    .position(|t| t.mid == a.chatEdit && a.chatCid != 0)?;
                Some((rows, i))
            }) else {
                self.tell("请重新选择要编辑的问题");
                return;
            };
            // A failed tail never reached chat_path. Replace only the local
            // bubble, keeping this thread, its pending prefix and follow flags.
            // The new request still gets a fresh id to reject late events.
            let replace = (retry || a.chatRetryMid == a.chatEdit)
                && !a.chatNewer
                && a.chatEditCid == 0
                && index + 1 == rows.len()
                && !rows[index].committed();
            if !replace {
                let mid = branchParent(&rows[..index]);
                if mid == 0 && a.chatMore {
                    let cid = a.chatCid;
                    if a.chatLoad == 0 {
                        self.chatFetch(cid, 0, -1);
                    }
                    self.tell("正在读取前文，请稍后重试");
                    return;
                }
                a.chatParent = Some(ChatParent { cid: source, mid });
                a.chatCid = std::mem::take(&mut a.chatEditCid);
                for row in &mut rows[..index] {
                    row.follow = false;
                }
            }
            rows.truncate(index);
            a.chatEdit = 0;
            a.chatNewer = false;
            a.restoreScopeAtTail = false;
        }
        if self.ask.chatCid == 0 {
            self.ask.chatCid = self.nextChatKey();
        }
        self.ask.chatId = self.nextChatKey();
        let a = &mut self.ask;
        if a.chatIndex < 0 {
            a.chatIndex = 0;
            a.chats.push(Vec::new());
        }
        a.nav.reset();
        a.chatPending.clear();
        a.chatRetryMid = 0;
        a.chatLoad = 0;
        a.chatSeek = 0;
        a.chatLoaded = true;
        entry.awaitingConsent = !self.cfg.directTextEnabled
            || entry.image
            || a.chatReviewDraft
            || (entry.reference.is_some() && entry.scope == 1);
        entry.mid = a.chatId;
        entry.issued = a.chatId;
        a.chatPayload = format!(
            r#""id":{},"q":{},"cid":{},"mid":{},"issued":{}{},"scope":{},"at":{},"cursorLane":{cursor},"textOnly":{},"image":{},"lane":{}"#,
            a.chatId,
            quote(&entry.q),
            a.chatCid,
            entry.mid,
            entry.issued,
            a.parentFields(),
            quote(SCOPES[entry.scope as usize]),
            entry.at,
            entry.textOnly,
            entry.image,
            entry.lane
        );
        if a.chatReviewDraft {
            a.chatPayload.push_str(r#","reviewDraft":true"#);
        }
        if let Some(region) = entry.selection {
            a.chatPayload += &format!(r#","selection":{}"#, region.selection());
        }
        if let Some(pin) = entry.reference {
            a.chatPayload += &format!(
                r#","referenceMid":{},"referenceStart":{}"#,
                pin.mid, pin.start
            );
        }
        a.chats[a.chatIndex as usize].push(entry);
        self.trimChat();
        self.ask.chatImage = false;
        self.ask.region = Default::default();
        self.setDraft("");
        self.ask.chatLoadedDraft.clear();
        self.ask.chatPop.clear();
        self.ask.chatState = "working".into();
        self.ask.chatScroll = 0;
        self.ask.chatTail = true;
        self.ask.chatGlide = -999.;
        if let Some(t) = self.turnMut() {
            t.started = ms();
        }
        self.player.playing = false;
        self.player.gliding = false;
        send(modelCommand(
            "ask",
            &format!("{},\"consent\":false", self.ask.chatPayload),
        ));
    }

    // A stream snapshot can finish a previous subturn and start a new one.
    // Keep the top row out of the transcript only while applying its update.
    pub fn readAsk(&mut self, j: &Value) {
        let a = &self.ask;
        if j["id"].num(-1) != a.chatId || j["cid"].num(a.chatCid) != a.chatCid {
            return;
        }
        let Some(current) = self.turn() else { return };
        let state = j["state"].as_str().unwrap_or_default();
        if a.chatState != "working"
            && !(a.chatState == "confirm" && current.visualToken != 0 && state == "error")
        {
            return;
        }
        if !matches!(state, "working" | "confirm" | "error" | "done" | "setup") {
            return;
        }
        let mid = j["mid"].num(current.mid);
        let replace = mid > 0 && mid != current.mid;
        if j["directText"].boolean() {
            self.cfg.directTextEnabled = true;
        }
        if replace && self.chatTurn(mid).is_some() {
            return;
        }
        let Some(mut t) = self.conversationMut().and_then(Vec::pop) else {
            return;
        };
        if replace {
            self.appendPriorTurns(j, Some(&t));
            if self.chatTurn(t.mid).is_none() {
                if let Some(rows) = self.conversationMut() {
                    rows.push(t);
                }
                return;
            }
            // advance() has persisted the previous answer to the child.
            // Cancel/retry must now use this path, never the old parent.
            self.ask.chatParent = None;
            t = self.readChatRow(j, false, Some(&t));
            self.ask.nav.nextTurn();
            t.startPosition = self.player.pos;
            t.startLane = self.player.lane;
            t.started = ms();
            // The active row is held locally until the snapshot is applied.
            // Reserve its slot now, even if setup removes it below.
            self.trimChatTo(63);
        }
        if j.get("supplements").is_some() {
            t.supplements = readAskInputs(&j["supplements"]);
        }
        if j.get("mode").is_some() {
            t.mode = j["mode"].str();
        }
        if !self.ask.chatPending.is_empty() {
            let accepted = j["accepted"].as_array();
            self.ask.chatPending.retain(|input| {
                let key = input.inputId;
                key != mid
                    && !accepted.is_some_and(|ids| ids.iter().any(|id| id.num(0) == key))
                    && !t.supplements.iter().any(|v| v.inputId == key)
            });
            if matches!(state, "done" | "error" | "setup") && !self.ask.chatPending.is_empty() {
                for input in std::mem::take(&mut self.ask.chatPending) {
                    self.restoreAskInput(&input.q);
                }
                self.tell("未送达的消息已放回输入框");
            }
        }
        t.awaitingConsent = state == "confirm" && j["visualToken"].num(0) == 0;
        if t.awaitingConsent {
            t.liveInput = false;
        } else if let Some(enabled) = j["liveInput"].as_bool() {
            t.liveInput = enabled;
        }
        t.remeasure = true;
        if let Some(q) = j["q"].as_str().filter(|s| !s.is_empty()) {
            t.q = q.into();
        }
        if j["recover"].boolean() {
            self.restoreAskInput(&t.q);
            for input in &t.supplements {
                self.restoreAskInput(&input.q);
            }
            self.tell("未完成的问题已放回输入框");
        }
        t.visualToken = if state == "confirm" {
            j["visualToken"].num(0).max(0)
        } else {
            0
        };
        if matches!(state, "confirm" | "setup") && self.chatFinding() {
            self.ask.chatList = 0;
            self.composition.clear();
            self.selecting = false;
            self.caret = utf16_len(&self.ask.chatDraft);
        }
        if state == "setup" {
            if self.ask.chatDraft.is_empty() {
                self.restoreAskInput(&t.q);
            }
            self.cfg.configRevision += 1;
            self.cfg.providerLoaded = true;
            self.cfg.configuredBase.clear();
            self.cfg.configuredModel.clear();
            self.cfg.visionEnabled = false;
            self.cfg.historyTools = false;
            self.ask.chatState = "setup".into();
            self.ask.chatPayload.clear();
            self.ask.chatPop.clear();
            self.ask.chatScroll = 0;
            repaint();
            return;
        }
        self.ask.chatState = state.into();
        t.readStages(j);
        if state != "working" {
            t.pendingView = None;
        }
        if state == "working" {
            self.liveSteps(&mut t, j);
        } else if state == "done" {
            let focus = t.readTrail(j);
            if t.canFollow(self.cfg.configRevision) {
                self.ask.nav.reconcile(&t);
                // Do not steal control from a verified show_moment destination.
                if let Some(step) = focus.filter(|_| j["reveal"].is_null()) {
                    self.offerFollow(step);
                }
            }
        } else if state == "error" {
            self.ask.nav.pause();
        }
        if j.get("activity").is_some() {
            t.updateTrace(j);
        }
        if state == "error" {
            t.outputTokens = 0;
            t.tokensPerSecond = None;
            t.retryUntil = j["retryAfterMs"]
                .as_u64()
                .or_else(|| (j["text"] == "模型服务限流或暂时繁忙，请稍后重试。").then_some(0))
                .map(|delay| ms() + delay as f64);
        }
        if matches!(state, "working" | "confirm") {
            t.readContext(j);
        }
        if state == "working" {
            t.status = j["text"].str();
            if j.get("partial").is_some() {
                t.answer = j["partial"].str();
            }
        } else {
            t.answer = j["text"].str();
            t.provider = j["model"].str();
            t.status.clear();
            t.canRemember =
                state == "confirm" && t.visualToken == 0 && !t.image && j["canRemember"].boolean();
            if state == "confirm" {
                self.ask.chatTail = true;
                self.ask.chatGlide = -999.;
                self.ask.chatPop.clear();
                t.expanded = false;
            } else {
                self.finishAsk(&mut t, j);
            }
        }
        if let Some(rows) = self.conversationMut() {
            rows.push(t);
        }
        repaint();
    }
    fn finishAsk(&mut self, t: &mut AskTurn, j: &Value) {
        self.ask.chatPayload.clear();
        t.done = j["state"] == "done";
        t.privateTurn = j["privateTurn"] == true;
        t.unsaved = j["unsaved"].boolean() || t.privateTurn;
        if j["privateTurn"] == true {
            self.tell(match j["withdrawn"].as_bool() {
                Some(true) => "已清理指定范围的衍生记忆，手动笔记仍保留",
                Some(false) => "清理未完成，请在记忆设置中检查",
                None => "临时问答，未读取或保存记忆，也未写入历史",
            });
        } else if t.unsaved {
            self.tell("部分内容未能保存到本机");
        } else if j["pendingUnsaved"].boolean() {
            // Saving an undelivered follow-up is independent of this reply.
            self.tell("待发消息未能保存到本机，关闭前请复制草稿");
        }
        if t.committed() {
            self.ask.chatParent = None;
        }
        // A reference belongs to a single question. Preserve it on errors
        // for retry, and never clear a replacement attachment or a new draft.
        if t.done
            && t.reference.is_some()
            && self.ask.chatReference == t.reference
            && self.ask.imageAt == t.at
            && self.ask.imageLane == t.lane
            && !self.ask.chatImage
            && self.ask.chatDraft.is_empty()
        {
            self.ask.chatReference = None;
            self.ask.chatAttached = false;
            self.ask.chatNearbyText = false;
        }
        if t.done
            && t.reference.is_none()
            && t.scope == 1
            && self.cfg.historyTools
            && !self.ask.chatAttached
            && !self.ask.chatImage
        {
            self.ask.imageLane = t.lane;
            self.ask.imageAt = t.at;
            self.ask.chatNearbyText = t.textOnly;
            self.ask.chatAttached = true;
        }
        // Failed replies need not carry an image receipt. Keep the request
        // marker so retry cannot silently downgrade a manual attachment.
        if t.done {
            t.image = t.image && j["image"].boolean();
        }
        self.readEvidence(t, j);
        // An explicit, verified show_moment may supersede our own navigation
        // but never a manual seek, a change of permissions or an opt-out.
        let owned = self.followStep().is_some_and(|s| s.mid == t.mid);
        if self.cfg.historyTools
            && self.ask.chatOpen
            && self.sheet == "-"
            && self.ask.chatPop.is_empty()
            && !self.player.large
            && !self.player.playing
            && !self.player.gliding
            && !self.ask.nav.paused
            && self.ask.nav.enabled
            && (owned
                || (self.ask.nav.current.is_none()
                    && self.player.pos == t.startPosition
                    && self.player.lane == t.startLane))
            && t.revision == self.cfg.configRevision
        {
            if let Some(target) = t.refs.get(t.reveal as usize) {
                let start = t.refStarts[t.reveal as usize];
                if start > 0 && self.referenceKnownMissing(target.lane, target.t, start) {
                    return;
                }
                self.commitReveal(t, target, start);
                self.player.pinned.clone_from(&target.marks);
                t.pick = t.reveal;
            }
        }
    }
    pub fn readEvidence(&mut self, t: &mut AskTurn, j: &Value) {
        t.readContext(j);
        if t.done {
            t.proposal = j["proposal"].str();
            t.memoryUsed = j["memoryUsed"].num(0).max(0) as usize;
            t.memoryHints = j["memoryHints"]
                .as_array()
                .into_iter()
                .flatten()
                .take(24)
                .filter_map(|entry| {
                    let text = entry["text"].as_str()?.trim();
                    if text.is_empty() {
                        return None;
                    }
                    let kind = match entry["kind"].as_str() {
                        Some("preference") => "偏好",
                        Some("confirmed") => "已保存的记忆",
                        Some("source") => "其他对话的原话",
                        Some("goal") => "目标",
                        Some("constraint") => "约束",
                        Some("correction") => "更正",
                        Some("pending") => "待确认事项",
                        Some("project") => "项目备忘",
                        Some("summary") => "对话摘要",
                        Some("question" | "quote") => "历史提问",
                        _ => "记忆",
                    };
                    let at = entry["at"].num(0);
                    let date = if at > 0 && at <= 253402300799999 {
                        format!("  ·  {}", dateLabel(at))
                    } else {
                        String::new()
                    };
                    let excerpt: String = text.chars().take(640).collect();
                    Some(format!("{kind}{date}\n{excerpt}"))
                })
                .collect();
            t.memoryUsed = t.memoryUsed.max(t.memoryHints.len());
        }
        t.searched = t.done && j["searched"].boolean();
        if !t.searched {
            return;
        }
        t.fallbackTrail(j);
        t.searches = j["searches"].num(0).clamp(0, i32::MAX as i64) as i32;
        t.keyword = j["keyword"].str();
        for image in j["views"].as_array().into_iter().flatten() {
            let m = image["lane"].num(-1);
            let at = image["at"].num(-1);
            if !(0..=1).contains(&m)
                || !(self.timeline.first..=self.timeline.last).contains(&at)
                || t.views.len() >= 24
            {
                continue;
            }
            let m = m as i32;
            let Some(bounds) = image["bounds"].as_array() else {
                continue;
            };
            let Some(mut area) = area(m, at, bounds) else {
                continue;
            };
            let start = image["start"].num(-1);
            if start > 0 && self.referenceKnownMissing(m, at, start) {
                continue;
            }
            self.resolveThumb(m, at, start);
            area.at = self.thumbAt(m, at);
            t.views.push(ViewedFrame {
                lane: m,
                at,
                crop: image["crop"].boolean(),
                area,
            });
        }
        let mut slots = Vec::new();
        for r in j["refs"].as_array().into_iter().flatten() {
            let m = r["lane"].num(-1);
            let at = r["at"].num(-1);
            if !(0..=1).contains(&m) || !(self.timeline.first..=self.timeline.last).contains(&at) {
                slots.push(-1);
                continue;
            }
            let m = m as i32;
            let start = r["start"].num(-1);
            // Different screens and different instants in one held frame are
            // both meaningful. Only merge identical targets in this turn.
            if let Some(i) = t.refs.iter().enumerate().position(|(i, old)| {
                start > 0
                    && old.lane == m
                    && old.t == at
                    && t.refStarts.get(i) == Some(&start)
                    && r["app"].as_str() == Some(old.app.as_str())
            }) {
                slots.push(i as i32);
                if t.refs[i].text.is_empty() {
                    t.refs[i].text = r["text"].str();
                }
                continue;
            }
            if t.refs.len() >= 8 {
                slots.push(-1);
                continue;
            }
            self.resolveThumb(m, at, start);
            let mut item = SearchResult {
                lane: m,
                t: at,
                text: r["text"].str(),
                thumbLane: m,
                app: r["app"].str(),
                ..Default::default()
            };
            for mark in r["marks"].as_array().into_iter().flatten() {
                let Some(parts) = mark.as_array() else {
                    continue;
                };
                if parts.len() != 5 || parts[0].num(-1) != m as i64 || item.marks.len() >= 32 {
                    continue;
                }
                if let Some(b) = area(m, self.thumbAt(m, at), &parts[1..]) {
                    item.marks.push(b);
                }
            }
            slots.push(t.refs.len() as i32);
            t.refStarts.push(start);
            t.refs.push(item);
        }
        let answer: Vec<u16> = t.answer.encode_utf16().collect();
        for link in j["anchors"].as_array().into_iter().flatten() {
            let pos = link["offset"].num(-1) as usize;
            let Some(&id) = slots.get(link["ref"].num(-1) as usize) else {
                continue;
            };
            if pos > answer.len()
                || id < 0
                || answer
                    .get(pos)
                    .is_some_and(|c| (0xdc00..=0xdfff).contains(c))
            {
                continue;
            }
            if t.anchors.contains(&(pos, id)) {
                continue;
            }
            t.anchors.push((pos, id));
            if t.anchors.len() >= 48 {
                break;
            }
        }
        if let Some(&id) = slots
            .get(j["reveal"].num(-1) as usize)
            .filter(|&&id| id >= 0)
        {
            t.reveal = id;
        }
    }
}
fn area(lane: i32, at: i64, parts: &[Value]) -> Option<Mark> {
    let [x, y, right, bottom] = parts else {
        return None;
    };
    let (x, y, right, bottom) = (x.num(-1), y.num(-1), right.num(-1), bottom.num(-1));
    if x < 0 || y < 0 || right > 10000 || bottom > 10000 || right <= x || bottom <= y {
        return None;
    }
    Some(Mark {
        lane,
        at,
        x: x as f32 / 10000.,
        y: y as f32 / 10000.,
        right: right as f32 / 10000.,
        bottom: bottom as f32 / 10000.,
    })
}
pub fn approvedAsk(payload: &str, remember: bool) -> String {
    modelCommand(
        "ask",
        &format!(
            "{payload}{}",
            if remember {
                ",\"consent\":true,\"rememberText\":true"
            } else {
                ",\"consent\":true"
            }
        ),
    )
}

impl Model {
    fn toggleAsk(&mut self) {
        if self.onSearch() {
            if !self.ask.chatOpen {
                self.setDraft(self.resultsView.query.clone());
            }
            self.clearSearch();
            self.caret = utf16_len(&self.ask.chatDraft);
            self.sheet = "-".into();
            self.ask.chatPop.clear();
            if self.ask.chatOpen {
                return;
            }
        }
        self.ask.chatOpen = !self.ask.chatOpen;
        self.ask.chatPop.clear();
        self.player.large = false;
        self.player.playing = false;
        self.composition.clear();
        if !self.ask.chatOpen {
            self.ask.region = Default::default();
            self.ask.nav.pause();
            self.saveDraft(false);
            self.ask.chatImage = false;
        } else {
            self.ask.chatStart = ms();
            self.caret = utf16_len(&self.ask.chatDraft);
            if !self.cfg.providerLoaded {
                self.loadProvider();
            }
            if self.ask.chatState == "loadError" {
                self.chatFetch(self.ask.chatLoadCid, self.ask.chatSeek, 0);
            } else if !self.ask.chatLoaded && self.ask.chatLoad == 0 && self.turn().is_none() {
                self.chatFetch(0, 0, 0);
            }
        }
    }
    fn sendSupplement(&mut self, mid: Option<i64>, op: &str) {
        if !nonempty(&self.ask.chatDraft) || !self.composition.is_empty() {
            return;
        }
        if !self.canSupplement() || self.turn().is_none_or(|t| Some(t.mid) != mid) {
            self.tell("暂不能中途补充。草稿已保留，可在回答后发送。");
            return;
        }
        if self.ask.chatPending.len() >= 4 {
            self.tell("正在等待处理，请稍后再发");
            return;
        }
        let inputId = self.nextChatKey();
        let mode = if op == "queue" { "follow" } else { "steer" };
        let q = std::mem::take(&mut self.ask.chatDraft);
        let payload = modelCommand(
            "askInput",
            &format!(
                r#""id":{},"cid":{},"expectedMid":{},"inputId":{inputId},"q":{},"mode":{}"#,
                self.ask.chatId,
                self.ask.chatCid,
                mid.unwrap_or_default(),
                quote(&q),
                quote(mode)
            ),
        );
        self.ask.chatPending.push(AskInput {
            inputId,
            q,
            mode: mode.into(),
        });
        if let Some(t) = mid.and_then(|id| self.chatTurnMut(id)) {
            t.remeasure = true;
        }
        self.setDraft("");
        self.ask.chatTail = true;
        self.ask.chatGlide = -999.;
        send(payload);
    }
    pub fn askAction(&mut self, op: &str) {
        if op == "toggle" {
            return self.toggleAsk();
        }
        if !self.ask.chatOpen || matches!(op, "inert" | "find") {
            return;
        }
        if op == "reload" {
            if self.ask.chatState == "loadError" && self.ask.chatLoad == 0 {
                self.chatFetch(self.ask.chatLoadCid, self.ask.chatSeek, 0);
            }
            return;
        }
        if matches!(op, "pinVision" | "pinText") {
            if self.canChangePinMode() {
                self.ask.chatNearbyText = op == "pinText";
            }
            return;
        }
        if self.restoringChat()
            && (matches!(op, "attach" | "scope" | "review")
                || op.starts_with("image")
                || op.starts_with("here")
                || op.starts_with("setScope"))
        {
            self.tell(if self.ask.chatLoad != 0 {
                "正在恢复对话"
            } else {
                "请先重试读取对话或新建对话"
            });
            return;
        }
        if op == "clear" && self.chatFinding() {
            if self.asking() {
                self.tell("请先停止当前回答");
                return;
            }
            if self.ask.chatRemove != -1 {
                self.ask.chatRemove = -1;
                return;
            }
            self.ask.chatRemove = 0;
            chatStore("clear", "");
            return;
        }
        if op == "more" {
            return self.chatBrowse(true);
        }
        if op == "findClear" {
            self.ask.chatFind.clear();
            self.caret = 0;
            self.composition.clear();
            self.selecting = false;
            self.chatBrowse(false);
            return;
        }
        if op.starts_with("remove/") && self.chatFinding() {
            let Some(item) = self.ask.chatTitles.get(itemIndex(op, 7) as usize) else {
                return;
            };
            let cid = item.cid;
            if self.asking() {
                self.tell("请先停止正在进行的回答");
                return;
            }
            if self.ask.chatRemove != cid {
                self.ask.chatRemove = cid;
                return;
            }
            self.ask.chatRemove = 0;
            chatStore("delete", &format!("\"cid\":{cid}"));
            return;
        }
        if self.chatFinding() {
            self.caret = utf16_len(&self.ask.chatDraft);
            self.selecting = false;
            self.composition.clear();
            self.ask.chatList = 0;
        }
        let previous = std::mem::take(&mut self.ask.chatPop);
        // Per-row actions use stable message IDs across pagination.
        let (op, mid) = if let Some(key) = op.strip_prefix("at/") {
            let Some((key, action)) = key.split_once('/') else {
                return;
            };
            let Some(t) = self
                .conversation()
                .and_then(|rows| rows.iter().find(|t| t.mid.to_string() == key))
            else {
                return;
            };
            (action, Some(t.mid))
        } else {
            (op, self.turn().map(|t| t.mid))
        };
        if self.followAction(op, mid) {
            return;
        }
        match op {
            "latest" => {
                if self.ask.chatNewer && !self.asking() {
                    self.saveDraft(false);
                    self.chatFetch(self.ask.chatCid, 0, 0);
                    return;
                }
                self.ask.chatTail = true;
                self.ask.chatGlide = -999.;
                self.ask.chatSeek = 0;
            }
            "steer" | "queue" | "send" if self.ask.chatState == "working" => {
                self.sendSupplement(mid, op)
            }
            "stop" => self.cancelAsk(),
            "local" => self.act("search", 0),
            "region" => self.toggleRegion(),
            "detach" => {
                self.ask.region = Default::default();
                self.ask.restoreScopeAtTail = false;
                self.ask.chatReference = None;
                if self.ask.chatAttached && self.ask.chatScope == 1 {
                    self.ask.chatScope = 0;
                }
                self.ask.chatImage = false;
                self.ask.chatAttached = false;
            }
            "attach" => {
                if self.asking() || !self.cfg.providerLoaded || self.needsModel() {
                    return;
                }
                self.player.playing = false;
                if previous != "attach" {
                    self.ask.chatPop = "attach".into();
                }
            }
            "pin" => {
                if previous != "attach" || self.asking() || !self.cfg.historyTools {
                    return;
                }
                let a = &mut self.ask;
                a.imageLane = self.player.lane;
                a.imageAt = self.player.pos;
                a.chatReference = None;
                a.chatImage = false;
                a.chatAttached = true;
                a.chatNearbyText = true;
                self.player.playing = false;
            }
            "image" | "image0" | "image1" => {
                if self.asking() {
                    return;
                }
                if !self.cfg.visionEnabled {
                    self.tell("请在模型配置中开启图片输入");
                    return;
                }
                if op != "image" && previous != "attach" {
                    return;
                }
                if op == "image" && self.ask.chatImage {
                    self.ask.chatImage = false;
                    return;
                }
                let m = match op {
                    "image0" => 0,
                    "image1" => 1,
                    _ => self.player.lane,
                };
                if m == 2 {
                    self.tell("请选择主屏或副屏再附图");
                    return;
                }
                if self.frameAt(m, self.player.pos) < 0 {
                    self.tell("此刻没有可附加的画面");
                    return;
                }
                self.ask.region = Default::default();
                self.ask.imageLane = m;
                self.ask.imageAt = self.player.pos;
                self.ask.chatReference = None;
                self.ask.chatImage = true;
                self.ask.chatAttached = false;
                self.player.playing = false;
            }
            _ if op.starts_with("here") || op.starts_with("ocr") => {
                let m = itemIndex(op, if op.starts_with("here") { 4 } else { 3 });
                if !(0..=1).contains(&m) {
                    return;
                }
                if op.starts_with("ocr") {
                    self.act("ocrtext", m as i64);
                    return;
                }
                if self.asking() {
                    self.tell("请等当前回答结束，或先停止生成");
                    return;
                }
                if !self.cfg.historyTools && !self.cfg.visionEnabled {
                    self.tell("请在模型配置中开启工具调用或图片输入");
                    return;
                }
                self.player.lane = m;
                self.player.playing = false;
                if !self.cfg.historyTools {
                    self.ask.chatPop = "attach".into();
                    return;
                }
                self.ask.imageAt = self.player.pos;
                self.ask.imageLane = m;
                self.ask.chatReference = None;
                self.ask.chatImage = false;
                self.ask.chatAttached = true;
                self.ask.chatNearbyText = false;
                if self.ask.chatDraft.is_empty() {
                    self.setDraft("这个画面里有什么？");
                }
            }
            "see" | "skipVision" if self.ask.chatState == "confirm" => {
                let Some(t) = mid.and_then(|id| self.chatTurnMut(id)) else {
                    return;
                };
                if t.visualToken <= 0 {
                    return;
                }
                let token = std::mem::take(&mut t.visualToken);
                t.answer.clear();
                t.remeasure = true;
                t.status = if op == "see" {
                    "正在读取画面"
                } else {
                    "继续使用文字"
                }
                .into();
                self.ask.chatScroll = 0;
                self.ask.chatTail = true;
                self.ask.chatState = "working".into();
                send(modelCommand(
                    "visualDecision",
                    &format!(r#""token":{token},"allow":{}"#, op == "see"),
                ));
            }
            "allow" | "remember" if self.ask.chatState == "confirm" => {
                let Some(t) = mid.and_then(|id| self.chatTurnMut(id)) else {
                    return;
                };
                if t.visualToken != 0 || op == "remember" && (!t.canRemember || t.image) {
                    return;
                }
                t.started = ms();
                t.awaitingConsent = false;
                t.canRemember = false;
                t.answer.clear();
                t.remeasure = true;
                self.ask.chatState = "working".into();
                self.ask.chatTail = true;
                self.ask.chatScroll = 0;
                self.ask.chatReviewDraft = false;
                send(approvedAsk(&self.ask.chatPayload, op == "remember"));
            }
            "new" => {
                if self.asking() {
                    self.tell("请先停止当前回答，或等回答结束");
                    return;
                }
                self.saveDraft(true);
                self.resetChat();
                self.ask.chatLoaded = true;
            }
            "scope"
                if self.ask.chatImage
                    || self.ask.chatAttached
                    || self.asking()
                    || !self.cfg.historyTools =>
            {
                ()
            }
            "history" | "scope" | "tasks" | "help" | "context" => {
                self.ask.chatMenuScroll = 0;
                self.ask.chatMenuLimit = 0;
                if previous != op {
                    self.ask.chatPop = op.into();
                }
                if self.chatFinding() {
                    self.saveDraft(false);
                    if !matches!(previous.as_str(), "history" | "tasks") {
                        self.ask.chatFind.clear();
                    }
                    self.caret = utf16_len(&self.ask.chatFind);
                    self.selecting = false;
                    self.composition.clear();
                    self.focus.clear();
                    self.chatBrowse(false);
                }
            }
            _ if op.starts_with("history/") || op.starts_with("task/") => {
                let i = itemIndex(op, if op.starts_with("history/") { 8 } else { 5 });
                let Some(item) = self.ask.chatTitles.get(i as usize) else {
                    return;
                };
                let (cid, mid) = (item.cid, item.mid);
                if self.asking() {
                    self.tell("请先等当前回答结束或停止生成");
                    return;
                }
                self.saveDraft(true);
                self.resetChat();
                self.chatFetch(
                    cid,
                    if op.starts_with("task/") || !self.ask.chatFind.is_empty() {
                        mid
                    } else {
                        0
                    },
                    0,
                );
            }
            "edit" if !self.asking() => {
                let Some(t) = mid.and_then(|id| self.chatTurn(id)) else {
                    return;
                };
                if !self.ask.chatDraft.is_empty() {
                    self.tell("请先处理正在编辑的草稿");
                    return;
                }
                let (mid, q) = (t.mid, t.questionText());
                self.saveDraft(false);
                self.ask.chatEdit = mid;
                self.ask.chatRetryMid = 0;
                self.setDraft(q);
                self.ask.chatImage = false;
                self.ask.chatAttached = false;
                self.ask.chatReference = None;
            }
            "editCancel" => {
                if self.ask.chatEditCid != 0 {
                    let issued = self.nextChatKey();
                    chatStore(
                        "draft",
                        &format!(
                            r#""cid":{},"draft":"","issued":{issued}"#,
                            self.ask.chatEditCid
                        ),
                    );
                }
                self.ask.chatEdit = 0;
                self.ask.chatEditCid = 0;
                self.ask.chatLoadedDraft.clear();
                self.setDraft("");
            }
            "usedMemory" => {
                let Some(t) = mid
                    .and_then(|id| self.chatTurn(id))
                    .filter(|t| t.done && t.memoryUsed > 0)
                else {
                    return;
                };
                self.ask.memoryMid = t.mid;
                self.ask.chatMenuScroll = 0;
                self.ask.chatMenuLimit = 0;
                self.ask.chatPop = "memory".into();
            }
            "proposal" => {
                let Some(t) = mid
                    .and_then(|id| self.chatTurn(id))
                    .filter(|t| t.done && !t.proposal.is_empty())
                else {
                    return;
                };
                self.ask.chatProposal = t.mid;
                self.ask.chatMenuScroll = 0;
                self.ask.chatMenuLimit = 0;
                self.ask.chatPop = "proposal".into();
            }
            "saveProposal" if previous == "proposal" => {
                let Some(source) = self
                    .chatTurnMut(self.ask.chatProposal)
                    .filter(|t| !t.proposal.is_empty())
                else {
                    return;
                };
                chatStore("remember", &format!("\"text\":{}", quote(&source.proposal)));
                source.proposal.clear();
                source.remeasure = true;
                self.ask.chatProposal = 0;
            }
            _ if op.starts_with("setScope") => {
                if self.asking() || self.ask.chatImage || self.ask.chatAttached {
                    return;
                }
                self.ask.chatScope = itemIndex(op, 8).clamp(0, 3);
                self.ask.restoreScopeAtTail = false;
            }
            "send" => self.sendAsk(false),
            "retry" if !self.asking() && mid.is_some() => {
                if mid
                    .and_then(|id| self.chatTurn(id))
                    .is_some_and(|t| t.retrySeconds(ms()) > 0)
                {
                    self.tell("模型服务仍在限流，请等倒计时结束");
                    return;
                }
                if !self.ask.chatDraft.is_empty() || self.ask.chatEditCid != 0 {
                    self.tell("请先处理正在编辑的草稿");
                    return;
                }
                if self.needsModel() {
                    self.tell("请先在设置中启用模型");
                    return;
                }
                if !self.composition.is_empty() {
                    return;
                }
                if self.ask.chatReference.is_some()
                    && mid
                        .and_then(|id| self.chatTurn(id))
                        .is_some_and(|t| t.reference != self.ask.chatReference)
                {
                    self.tell("请先移除当前引用，再重试其他问题");
                    return;
                }
                self.ask.chatEdit = mid.unwrap_or_default();
                self.sendAsk(true);
            }
            "review" => self.prepareReview(),
            _ if op.starts_with("suggest") => {
                if let Some(q) = self.suggestions().get(itemIndex(op, 7) as usize) {
                    if q == "回顾这段时间的工作" {
                        self.prepareReview();
                    } else if self.ask.chatDraft.is_empty() && self.composition.is_empty() {
                        self.setDraft(q.clone());
                    } else {
                        self.tell("请先处理当前草稿");
                    }
                }
            }
            _ => {
                if let Some(mid) = mid {
                    self.askRowAction(mid, op);
                }
            }
        }
    }
    fn askRowAction(&mut self, mid: i64, op: &str) {
        let Some(t) = self.chatTurn(mid) else { return };
        match op {
            "export" if t.exportable() => {
                export::request(export::Job::Markdown(self.ask.chatCid, mid));
            }
            _ if op.starts_with("continue/") => {
                if let Some(i) = op
                    .strip_prefix("continue/")
                    .and_then(|v| v.parse::<usize>().ok())
                {
                    self.askFromReference(mid, i);
                }
            }
            _ if op.starts_with("code/") => {
                let i = itemIndex(op, 5);
                if i >= 0 {
                    let value = renderedAskCode(t, i as usize);
                    if !value.is_empty() {
                        self.copy(&value);
                    }
                }
            }
            "copy" => {
                let mut value = String::new();
                for line in &t.stages {
                    if line.trim() != t.answer.trim() {
                        value += line;
                        value += "\r\n\r\n";
                    }
                }
                value += &t.answer;
                for r in &t.refs {
                    value += &format!(
                        "\r\n{} {}  {} · {}",
                        dateLabel(r.t),
                        clockLabel(r.t, true),
                        Self::title(&r.app),
                        if r.lane != 0 { "副屏" } else { "主屏" }
                    );
                }
                self.copy(&value);
            }
            "follow" => {
                let follow = !t.follow;
                if let Some(t) = self.chatTurnMut(mid) {
                    t.follow = follow;
                }
                chatStore(
                    "follow",
                    &format!(
                        r#""cid":{},"mid":{mid},"follow":{follow}"#,
                        self.ask.chatCid
                    ),
                );
                self.tell(if follow {
                    "已加入跟进事项"
                } else {
                    "已移除跟进"
                });
            }
            "trace" => {
                if let Some(t) = self.chatTurnMut(mid) {
                    t.expanded = !t.expanded;
                    t.remeasure = true;
                }
                self.ask.chatTail = false;
                self.ask.chatGlide = -999.;
            }
            _ if op.starts_with("seen/") && t.done => {
                let Some(frame) = t.views.get(itemIndex(op, 5) as usize).copied() else {
                    return;
                };
                // An explicit receipt click can inspect a verified crop without
                // enabling live navigation. Legacy receipts retain their mark.
                if frame.crop {
                    let b = frame.area;
                    let coords = [b.x, b.y, b.right, b.bottom].map(|x| (x * 10000.).round() as i64);
                    if let Some((i, &focus)) = t.trail.iter().enumerate().find(|(_, s)| {
                        s.lane == frame.lane && s.at == frame.at && s.bounds == coords
                    }) {
                        self.previewReceipt(follow::Step { mid, i, focus });
                        if let Some(t) = self.chatTurnMut(mid) {
                            t.pick = -1;
                        }
                        return;
                    }
                }
                self.player.lane = frame.lane;
                self.moveTo(frame.at);
                self.player.pinned.clear();
                if frame.crop {
                    self.player.pinned.push(frame.area);
                }
                if let Some(t) = self.chatTurnMut(mid) {
                    t.pick = -1;
                }
            }
            _ if op.starts_with("ref") => {
                let i = itemIndex(op, 3);
                let Some(r) = t.refs.get(i as usize) else {
                    return;
                };
                if let Some(&start) = t.refStarts.get(i as usize).filter(|&&start| start > 0) {
                    if self.referenceKnownMissing(r.lane, r.t, start) {
                        self.tell("原引用已失效，请重新检索");
                        return;
                    }
                }
                let (lane, at, marks) = (r.lane, r.t, r.marks.clone());
                self.player.lane = lane;
                self.moveTo(at);
                self.player.pinned = marks;
                if let Some(t) = self.chatTurnMut(mid) {
                    t.pick = i;
                }
            }
            "expand" => {
                let query = if t.keyword.is_empty() {
                    &t.q
                } else {
                    &t.keyword
                }
                .clone();
                self.act("search", 0);
                self.resultsView.query = query;
                self.caret = utf16_len(&self.resultsView.query);
                self.find(true);
            }
            _ => {}
        }
    }
}

#[test]
fn draft_and_retry_can_only_branch_from_persisted_answers() {
    let row = |mid, done, unsaved| AskTurn {
        mid,
        done,
        unsaved,
        ..Default::default()
    };
    let rows = [
        row(3, true, false),
        row(5, false, false),
        row(6, true, true),
    ];
    assert_eq!(branchParent(&rows), 3);
    assert_eq!(branchParent(&rows[1..]), 0);
}

#[cfg(test)]
mod scroll_tests {
    use super::*;

    #[test]
    fn scrollbar_grip_keeps_its_position_during_reflow_and_clamps_both_ends() {
        let track = rect(439., 200., 19., 400.);
        assert!(AskScrollbar::new(track, 0, 0).is_none());
        let mut a = AskState {
            chatScroll: 600,
            chatLimit: 1200,
            chatGlide: 20.,
            chatSeek: 7,
            ..Default::default()
        };
        let bar = AskScrollbar::new(track, a.chatScroll, a.chatLimit).unwrap();
        let thumb = bar.thumb();
        assert_eq!((thumb.top, thumb.bottom), (350., 450.));
        a.startScrollDrag(bar, 375.);
        assert_eq!(a.chatScroll, 600);
        assert!(a.chatGlide < 0. && a.chatSeek == 0 && !a.chatTail);
        a.chatLimit = 2800;
        a.alignScrollDrag(track);
        let changed = AskScrollbar::new(track, a.chatScroll, a.chatLimit).unwrap();
        let thumb = changed.thumb();
        assert!((thumb.top + (thumb.bottom - thumb.top) * 0.25 - 375.).abs() < 0.1);
        a.moveScrollDrag(changed, -250.);
        assert_eq!(a.chatScroll, 0);
        a.moveScrollDrag(changed, 900.);
        assert_eq!(a.chatScroll, a.chatLimit);
        assert!(a.chatTail);
        a.chatNewer = true;
        a.moveScrollDrag(changed, 900.);
        assert!(!a.chatTail, "there are later pages beyond this window");
        let very_long = AskScrollbar::new(track, 1, 50_000).unwrap().thumb();
        assert!((very_long.bottom - very_long.top - 22.).abs() < 0.01);
    }

    #[test]
    fn wheel_bursts_keep_their_first_timestamp_and_reverse_immediately() {
        let mut a = AskState {
            chatLimit: 1000,
            chatScroll: 100,
            ..Default::default()
        };
        for time in 10..18 {
            a.queueChatScroll(20, time as f64, true);
        }
        assert_eq!(a.chatTarget, 260);
        assert_eq!(a.chatGlide, 10.);
        a.queueChatScroll(20, 18., true);
        assert!(a.chatScroll > 100 && a.chatTarget == 280);
        let visible = a.chatScroll;
        a.queueChatScroll(-20, 19., true);
        assert_eq!(a.chatTarget, visible - 20);
        a.advanceChatScroll(145., true);
        assert_eq!(a.chatScroll, visible - 20);
        assert!(a.chatGlide < 0. && !a.chatTail);
        a.queueChatScroll(1500, 150., false);
        assert!(a.chatTail && a.chatScroll == a.chatLimit);
        a.queueChatScroll(-50, 160., false);
        assert!(!a.chatTail && a.chatScroll == 950);
    }
}
