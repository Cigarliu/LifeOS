//! Watch rules are proposed by Ask. The only path to activation goes through
//! a native review of a persisted rule. The host owns every durable change.
use super::*;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum WatchPage {
    #[default]
    Rules,
    Hits,
    Service,
    Review(u64),
    Delete(u64),
}

#[derive(Default, Clone)]
pub(super) struct WatchState {
    pub page: WatchPage,
    returnEditor: Option<Box<ProviderEdit>>,
    pub index: usize,
    pub data: Value,
    pub pending: bool,
    pub locating: Option<u64>,
    opening: Option<u64>,
    question: bool,
    pendingQuestion: Option<(i32, i64)>,
    pub fromHits: bool,
    pub returnAt: Option<(i32, i64)>,
    pub probe_result: String,
    pub probe_id: u64,
    pub probe_failed: bool,
    pub chat_tab: bool,
    pub allowAsk: bool,
    pub allowAskImages: bool,
    pub allowMemory: bool,
    pub allowText: bool,
    pub allowImages: bool,
    pub allowDirect: bool,
    pub images: bool,
    pub direct: bool,
    pub scroll: i32,
    pub limit: i32,
    pub message: String,
    pub failed: bool,
}

impl WatchState {
    pub const ROWS: usize = 4;
    pub fn rows(&self) -> &[Value] {
        let key = if self.page == WatchPage::Hits {
            "hits"
        } else {
            "policies"
        };
        self.data[key]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
    }
    pub fn pages(&self) -> usize {
        self.rows().len().div_ceil(Self::ROWS).max(1)
    }
    pub fn entry(&self, id: u64) -> Option<&Value> {
        self.rows().iter().find(|r| r["id"].as_u64() == Some(id))
    }
    pub fn ready(&self) -> bool {
        self.data["allowText"].as_bool() == Some(true)
            && ["base", "model"]
                .iter()
                .all(|k| self.data[k].as_str().is_some_and(|s| !s.is_empty()))
    }
    pub(super) fn clearGrants(&mut self) {
        self.probe_id = 0;
        self.probe_result.clear();
        self.probe_failed = false;
        self.allowAsk = false;
        self.allowAskImages = false;
        self.allowMemory = false;
        self.allowText = false;
        self.allowImages = false;
        self.allowDirect = false;
        self.images = false;
        self.direct = false;
    }
    fn submit(&mut self, mut op: Value) {
        op["cmd"] = "watch".into();
        self.pending = true;
        self.failed = false;
        self.message.clear();
        send(op.to_string());
    }
}

impl Model {
    pub(super) fn navigateNotice(&mut self, target: crate::notice::Alert) {
        if self.sheet != "-"
            || self.asking()
            || self.restoringChat()
            || !self.composition.is_empty()
        {
            self.tell("请先完成当前操作，再从托盘进入");
            return;
        }
        if self.ask.chatOpen {
            self.askAction("toggle");
        }
        self.player.large = false;
        self.player.playing = false;
        match target {
            crate::notice::Alert::Health(_) => self.act("diag", 0),
            crate::notice::Alert::Hit(id) => {
                self.watch = WatchState {
                    page: WatchPage::Hits,
                    opening: (id != 0).then_some(id),
                    ..Default::default()
                };
                self.sheet = "watch".into();
                self.watch.submit(json!({"action":"list"}));
            }
        }
        repaint();
    }

    // Opening Ask may first restore a saved draft and provider settings.
    // Only pin to a clean composer after both have arrived. No hit content
    // or screenshot is forwarded and the generated draft requires review.
    pub(super) fn finishWatchQuestion(&mut self) {
        let Some((lane, at)) = self.watch.pendingQuestion.take() else {
            return;
        };
        if self.sheet != "-"
            || !self.ask.chatOpen
            || (self.player.lane, self.player.pos) != (lane, at)
        {
            return;
        }
        if self.ask.chatLoad != 0 || !self.cfg.providerLoaded {
            self.watch.pendingQuestion = Some((lane, at));
            return;
        }
        if self.asking()
            || self.restoringChat()
            || self.ask.chatEdit != 0
            || !self.ask.chatDraft.is_empty()
            || !self.composition.is_empty()
            || self.ask.chatAttached
            || self.ask.chatImage
            || !self.ask.chatPop.is_empty()
        {
            self.tell("已保留当前对话。请先处理草稿或正在进行的操作");
            return;
        }
        if !self.cfg.historyTools || self.needsModel() {
            self.tell("询问前请配置模型并开启历史检索");
            return;
        }
        if self.referenceKnownMissing(lane, at, at) {
            self.tell("原画面已不可用，未添加到提问");
            return;
        }
        self.askAction("new");
        self.askAction("attach");
        self.askAction("pin");
        if self.ask.chatAttached {
            self.setDraft("请核对这个时刻附近的文字，说明能确认的情况和仍需核实的地方。");
            self.ask.chatReviewDraft = true;
            self.tell("已定位原画面，仅准备文字问题，尚未发送");
        }
    }

    pub(super) fn watchService(&self) -> bool {
        self.sheet == "watch" && self.watch.page == WatchPage::Service
    }
    fn resetWatchEditor(&mut self) {
        // The two services share just the transient keyboard/IME buffer.
        // Never seed it with credentials or grants from the Ask provider.
        self.cfg.provider = ProviderEdit::default();
        self.composition.clear();
        self.selecting = false;
        self.pendingHigh = 0;
        self.caret = utf16_len(&self.ask.chatDraft);
        self.watch.clearGrants();
        self.watch.scroll = 0;
        self.watch.limit = 0;
    }

    pub(super) fn watchMessage(&mut self, j: &Value) {
        if self.sheet != "watch" || self.watch.locating.is_some() {
            return;
        }
        if let Some(id) = j["probeId"].as_u64() {
            if id != 0 && self.watchService() && self.watch.probe_id == id {
                self.watch.probe_id = 0;
                self.watch.probe_failed = j["error"].boolean();
                self.watch.probe_result = j["message"].str();
            }
            return;
        }
        let saving = self.cfg.provider.saving;
        let w = &mut self.watch;
        w.pending = false;
        w.failed = j["error"].boolean() || !j["watch"].is_object();
        w.message = j["message"].str();
        if w.failed {
            w.opening = None;
            if w.message.is_empty() {
                w.message = "操作未完成，请重试。".into();
            }
            if w.page == WatchPage::Service {
                self.cfg.provider.saving = false;
                self.cfg.provider.note(&w.message, true);
            }
            return;
        }
        w.data = j["watch"].clone();
        if w.returnEditor.is_some() {
            if saving {
                let status = if w.message.is_empty() {
                    "已保存决策模型设置".to_string()
                } else {
                    w.message.clone()
                };
                self.watchAction("esc");
                self.cfg.provider.note(&status, false);
            } else {
                self.watchAction("watch/service");
            }
            return;
        }
        if w.page == WatchPage::Service && !saving {
            return;
        }
        // A replaced snapshot cancels a pending review. A click must never
        // confirm different content, even when its row index is unchanged.
        if w.page != WatchPage::Hits {
            w.page = WatchPage::Rules;
        }
        w.index = w.index.min(w.pages() - 1);
        self.resetWatchEditor();
        if let Some(id) = self.watch.opening.take() {
            if let Some(index) = self.watch.rows().iter().position(|h| h["id"] == id) {
                self.watch.index = index / WatchState::ROWS;
                self.watchAction(&format!("watch/seek/{id}"));
            } else {
                self.watch.failed = true;
                self.watch.message = "命中记录已失效，未跳转。".into();
            }
        }
    }

    // A hit can outlive its source. Request a fresh timeline window before
    // moving the cursor, even for a timestamp that was already in memory.
    pub(super) fn finishWatchSeek(&mut self, received: bool) {
        let Some(id) = self.watch.locating.take() else {
            return;
        };
        self.timeline.waitingWindow = false;
        if self.sheet != "watch" {
            return;
        }
        if let Some(row) = self.watch.entry(id).filter(|_| received) {
            let lane = row["lane"].num(-1) as i32;
            let at = row["at"].num(-1);
            if (0..=1).contains(&lane)
                && at >= 0
                && (self.timeline.first..=self.timeline.last).contains(&at)
                && self.frameAt(lane, at) == at
                && self
                    .segment(lane, at)
                    .is_some_and(|s| row["app"] == s.app.trim())
            {
                let unread = row["unread"] == true;
                let question = self.watch.question;
                self.watch = WatchState {
                    page: WatchPage::Hits,
                    index: self.watch.index,
                    returnAt: Some((lane, at)),
                    ..Default::default()
                };
                self.sheet = "-".into();
                if self.ask.chatOpen {
                    self.askAction("toggle");
                }
                forgetFrames();
                self.player.lane = lane;
                self.moveTo(at);
                if unread {
                    send(json!({"cmd":"watch","action":"read","id":id}).to_string());
                }
                if question {
                    self.watch.pendingQuestion = Some((lane, at));
                    self.askAction("toggle");
                    self.finishWatchQuestion();
                } else {
                    self.tell("按 Esc 返回命中记录");
                }
                return;
            }
        }
        self.watch.failed = true;
        self.watch.message = if received {
            "原画面已不可用，未跳转。"
        } else {
            "定位未完成，请重试。"
        }
        .into();
    }

    pub(super) fn returnToHits(&mut self) -> bool {
        if self.watch.returnAt.take() != Some((self.player.lane, self.player.pos)) {
            return false;
        }
        self.sheet = "watch".into();
        self.toast.clear();
        self.watch.submit(json!({"action":"list"}));
        true
    }

    fn watchConfigAction(&mut self, op: &str) {
        if matches!(op, "cfg/field0" | "cfg/field1" | "cfg/field2") {
            self.providerFocus(itemIndex(op, 9));
            return;
        }
        let c = &mut self.cfg.provider;
        let w = &mut self.watch;
        c.field = -1;
        self.composition.clear();
        self.selecting = false;
        self.pendingHigh = 0;
        match op {
            "watch/official" | "watch/self" => {
                use crate::watch::{DEFAULT_ENDPOINT, DEFAULT_MODEL, SELF_HOSTED_MODEL};
                let official = op == "watch/official";
                let was_official = c.input[0].trim() == DEFAULT_ENDPOINT;
                if official == was_official {
                    return;
                }
                // Do not guess a private server address. The preset only
                // updates the draft. Cancel leaves the saved profile intact.
                c.eraseKey();
                c.clearKey = true;
                c.hasKey = false;
                c.input[0] = if official {
                    DEFAULT_ENDPOINT.into()
                } else {
                    String::new()
                };
                c.input[2] = if official {
                    DEFAULT_MODEL
                } else {
                    SELF_HOSTED_MODEL
                }
                .into();
                c.note("切换服务后请重新授权，保存后生效。", false);
                self.focus.clear();
                self.caret = 0;
                w.clearGrants();
            }
            "watch/probe" | "watch/probeImage" if w.probe_id == 0 && !c.saving => {
                static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
                w.probe_id = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                w.probe_failed = false;
                w.probe_result = if op == "watch/probeImage" {
                    "正在核对测试文字和合成图片…"
                } else {
                    "正在核对两道文字判断题…"
                }
                .into();
                send(json!({"cmd":"watch","action":"probe","probeId":w.probe_id,"base":c.input[0].trim(),"model":c.input[2].trim(),"key":c.input[1].trim(),"clearKey":c.clearKey,"images":op=="watch/probeImage"}).to_string());
            }
            "watch/ruleAccess" => w.chat_tab = false,
            "watch/chatAccess" => w.chat_tab = true,
            "watch/ask" => {
                w.allowAsk = !w.allowAsk;
                w.allowAskImages = false;
            }
            "watch/askImage" if w.allowAsk => w.allowAskImages = !w.allowAskImages,
            "watch/memory" => w.allowMemory = !w.allowMemory,
            "watch/text" => {
                w.allowText = !w.allowText;
                w.allowImages = false;
                w.allowDirect = false;
            }
            "watch/images" if w.allowText => {
                w.allowImages = !w.allowImages;
                w.allowDirect = false;
            }
            "watch/direct" if w.allowText && w.allowImages => w.allowDirect = !w.allowDirect,
            "watch/remove" => {
                c.eraseKey();
                c.hasKey = false;
                c.clearKey = true;
                w.clearGrants();
            }
            "cfg/save" => {
                if (w.allowText || w.allowAsk || w.allowMemory)
                    && (c.input[0].trim().is_empty() || c.input[2].trim().is_empty())
                {
                    c.note("请先填写接口地址和模型名称。", true);
                    return;
                }
                c.saving = true;
                w.submit(json!({"action":"save","base":c.input[0].trim(),
                    "key":c.input[1].trim(),"clearKey":c.clearKey,"model":c.input[2].trim(),
                    "allowAsk":w.allowAsk,"allowAskImages":w.allowAsk && w.allowAskImages,"allowMemory":w.allowMemory,
                    "allowText":w.allowText,"allowImages":w.allowText && w.allowImages,
                    "allowDirect":w.allowText && w.allowImages && w.allowDirect}));
            }
            _ => (),
        }
    }

    pub(super) fn watchAction(&mut self, op: &str) {
        use WatchPage::*;
        if op == "watch/fromModel" && self.sheet == "model" {
            let c = &mut self.cfg.provider;
            if !c.loaded
                || c.saving
                || !c.pending.is_empty()
                || !c.popup.is_empty()
                || c.memoryPage
                || c.soulPage
                || !self.composition.is_empty()
            {
                return;
            }
            c.showKey = false;
            c.field = -1;
            self.watch = WatchState {
                returnEditor: Some(Box::new(std::mem::take(c))),
                ..Default::default()
            };
            self.sheet = "watch".into();
            self.resetWatchEditor();
            self.watch.submit(json!({"action":"list"}));
            return;
        }
        if op == "watch/open" && self.sheet == "settings" && !self.prefs.watch {
            self.cancelAsk();
            self.sheet = "watch".into();
            self.watch = WatchState::default();
            self.resetWatchEditor();
            self.watch.submit(json!({"action":"list"}));
            return;
        }
        if self.sheet != "watch" {
            return;
        }
        if op == "esc" && self.watch.returnEditor.is_some() {
            let prior = self.watch.returnEditor.take().unwrap();
            self.resetWatchEditor();
            self.watch = WatchState::default();
            self.sheet = "model".into();
            self.cfg.provider = *prior;
            self.focus = "watch/fromModel".into();
            return;
        }
        if op == "esc" {
            if self.watch.locating.is_some() {
                self.finishWatchSeek(false);
                self.watch.message.clear();
                return;
            }
            if matches!(self.watch.page, Rules | Hits) || self.watch.pending {
                self.sheet = "settings".into();
                self.watch = WatchState::default();
            } else {
                self.watch.page = if self.watch.page == Service && self.watch.fromHits {
                    Hits
                } else {
                    Rules
                };
                self.watch.index = self.watch.index.min(self.watch.pages() - 1);
                self.watch.message.clear();
            }
            self.resetWatchEditor();
            return;
        }
        if self.watch.pending || self.watch.locating.is_some() {
            return;
        }
        if self.watchService() {
            if matches!(op, "watch/prev" | "watch/next") {
                return;
            }
            return self.watchConfigAction(op);
        }
        let w = &mut self.watch;
        if op == "watch/refresh" {
            w.submit(json!({"action":"list"}));
            return;
        }
        if !w.data.is_object() {
            return;
        }
        if matches!(w.page, Review(_) | Delete(_)) && matches!(op, "watch/prev" | "watch/next") {
            if w.limit > 0 {
                w.scroll =
                    (w.scroll + if op == "watch/next" { 180 } else { -180 }).clamp(0, w.limit);
            }
            return;
        }
        if op == "watch/service" && matches!(w.page, Rules | Hits | Review(_)) {
            let rule = matches!(w.page, Review(_));
            w.fromHits = w.page == Hits;
            w.page = Service;
            w.clearGrants();
            w.chat_tab = !rule;
            w.allowAsk = w.data["allowAsk"] == true;
            w.allowAskImages = w.allowAsk && w.data["allowAskImages"] == true;
            w.allowMemory = w.data["allowMemory"] == true;
            w.allowText = w.data["allowText"].as_bool() == Some(true);
            w.allowImages = w.allowText && w.data["allowImages"].as_bool() == Some(true);
            w.allowDirect = w.allowImages && w.data["allowDirect"].as_bool() == Some(true);
            let c = &mut self.cfg.provider;
            c.loaded = true;
            c.input[0] = w.data["base"].str();
            c.input[2] = w.data["model"].str();
            c.hasKey = w.data["hasKey"].boolean();
            return;
        }
        match w.page {
            Review(id) => {
                if w.entry(id).is_some_and(|r| r["state"] == "enabled") {
                    if op == "watch/pause" {
                        w.submit(json!({"action":"pause","id":id}));
                    }
                    return;
                }
                if !w.ready() {
                    return;
                }
                let permit = w.data["allowImages"].as_bool() == Some(true);
                let direct = permit && w.data["allowDirect"].as_bool() == Some(true);
                match op {
                    "watch/text" => (w.images, w.direct) = (false, false),
                    "watch/images" if permit => (w.images, w.direct) = (true, false),
                    "watch/direct" if direct => (w.images, w.direct) = (true, true),
                    "watch/enable" if w.scroll == w.limit => {
                        w.submit(
                            json!({"action":"enable","id":id,"images":permit && w.images,
                            "direct":direct && w.images && w.direct}),
                        );
                    }
                    _ => (),
                }
                return;
            }
            Delete(id) => {
                if op == "watch/delete" && w.scroll == w.limit {
                    w.submit(json!({"action":"delete","id":id}));
                }
                return;
            }
            _ => (),
        }
        w.message.clear();
        match op {
            "watch/readAll" if w.page == Hits => {
                if let Some(id) = w.rows().iter().filter_map(|r| r["id"].as_u64()).max() {
                    w.submit(json!({"action":"readAll","id":id}));
                }
            }
            "watch/rules" | "watch/hits" => {
                w.page = if op == "watch/rules" { Rules } else { Hits };
                w.index = 0;
            }
            "watch/next" => w.index = (w.index + 1).min(w.pages() - 1),
            "watch/prev" => w.index = w.index.saturating_sub(1),
            _ => {
                let Some((action, key)) = op.rsplit_once('/') else {
                    return;
                };
                let Ok(id) = key.parse::<u64>() else { return };
                let Some(row) = w.entry(id) else { return };
                let state = row["state"].as_str().unwrap_or_default();
                match (w.page, action) {
                    (Rules, "watch/review")
                        if matches!(state, "draft" | "paused" | "expired" | "enabled") =>
                    {
                        // Wait for the first layout of the full scope.
                        w.limit = -1;
                        // Recommendations and previous approvals are never defaults.
                        w.images = false;
                        w.direct = false;
                        w.page = Review(id);
                    }
                    (Rules, "watch/pause") if state == "enabled" => {
                        w.submit(json!({"action":"pause","id":id}));
                    }
                    (Rules, "watch/drop") => {
                        w.limit = -1;
                        w.page = Delete(id);
                    }
                    (Hits, "watch/seek" | "watch/question") => {
                        let at = row["at"].num(-1);
                        if at < 0 || !(0..=1).contains(&row["lane"].num(-1)) {
                            w.failed = true;
                            w.message = "原画面已不可用，未跳转。".into();
                            return;
                        }
                        w.question = action == "watch/question";
                        w.locating = Some(id);
                        self.requestWindow(at);
                    }
                    (Hits, "watch/correct" | "watch/incorrect") => {
                        w.submit(json!({"action":"feedback","id":id,"feedback":&action[6..]}));
                    }
                    _ => (),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command() -> Option<Value> {
        COMMANDS.with_borrow_mut(|queue| {
            let item = queue.pop_front()?;
            assert!(
                queue.is_empty(),
                "one click submitted more than one command"
            );
            let Effect::Send(body) = item else {
                panic!("unexpected effect")
            };
            let value: Value = serde_json::from_str(&body).unwrap();
            assert_eq!(value["cmd"], "watch");
            Some(value)
        })
    }

    fn reply(text: bool, images: bool) -> Value {
        json!({"type":"watch","watch":{
            "allowText":text,"allowImages":images,"hasKey":true,
            "base":"https://example.invalid/decide","model":"fixture",
            "policies":[{"id":2,"state":"draft","question":"Q?"},{"id":5,"state":"enabled"}],
            "hits":[{"id":7,"policy_id":5}]}})
    }

    fn open(text: bool, images: bool) -> Model {
        COMMANDS.with_borrow_mut(VecDeque::clear);
        let mut m = Model {
            sheet: "settings".into(),
            ..Default::default()
        };
        m.cfg.configuredModel = "ask-only".into();
        m.act("watch/open", 0);
        assert_eq!(command().unwrap(), json!({"cmd":"watch","action":"list"}));
        m.update(&reply(text, images));
        m
    }

    #[test]
    fn model_shortcut_preserves_draft_and_invalidates_old_probe() {
        COMMANDS.with_borrow_mut(VecDeque::clear);
        let mut m = Model {
            sheet: "model".into(),
            ..Default::default()
        };
        m.cfg.provider.loaded = true;
        m.cfg.provider.input[1] = "model-only".into();
        m.act("watch/fromModel", 0);
        assert_eq!(command().unwrap()["action"], "list");
        m.update(&reply(false, false));
        assert!(m.watchService() && m.watch.chat_tab);
        assert!(m.cfg.provider.input[1].is_empty());
        m.act("watch/probeImage", 0);
        let req = command().unwrap();
        assert_eq!(req["images"], true);
        assert_eq!(req["key"], "");
        assert!(!m.watch.allowAsk && !m.watch.allowAskImages);
        m.act("watch/probe", 0);
        assert!(command().is_none());
        m.act("watch/ask", 0);
        m.act("watch/askImage", 0);
        assert!(m.watch.allowAskImages);
        m.act("cfg/field0", 0);
        m.providerChanged();
        m.update(&json!({"type":"watch","probeId":req["probeId"],"message":"过期"}));
        assert!(m.watch.probe_result.is_empty() && !m.watch.allowAskImages);
        m.act("esc", 0);
        assert_eq!(m.sheet, "model");
        assert_eq!(m.cfg.provider.input[1], "model-only");
    }

    #[test]
    fn watch_requires_native_review_and_independent_grants() {
        for (text, images, choose) in [
            (false, false, true),
            (true, false, true),
            (true, true, false),
            (true, true, true),
        ] {
            let mut m = open(text, images);
            m.act("watch/enable", 0);
            m.act("watch/review/2", 0);
            m.act("watch/enable", 0);
            assert!(command().is_none(), "unreviewed grant");
            m.watch.limit = 0; // simulate a complete visible review
            if choose {
                m.act("watch/images", 0);
            }
            m.act("watch/enable", 0);
            m.act("watch/enable", 0);
            if text {
                assert_eq!(
                    command().unwrap(),
                    json!({"cmd":"watch","action":"enable","id":2,"images":images && choose,"direct":false})
                );
            } else {
                assert!(command().is_none());
            }
        }
    }

    #[test]
    fn direct_requires_both_grants_and_a_fresh_choice_per_rule() {
        for (images, direct) in [
            (true, None),
            (true, Some(false)),
            (false, Some(true)),
            (true, Some(true)),
        ] {
            let mut m = open(true, images);
            let mut state = reply(true, images);
            if let Some(value) = direct {
                state["watch"]["allowDirect"] = value.into();
            }
            state["watch"]["policies"][0]["evidence"] = "visual".into();
            state["watch"]["policies"][0]["state"] = "paused".into();
            state["watch"]["policies"][0]["images"] = true.into();
            state["watch"]["policies"][0]["direct"] = true.into();
            m.update(&state);
            m.act("watch/review/2", 0);
            assert!(!m.watch.images && !m.watch.direct);
            m.act("watch/direct", 0);
            let granted = images && direct == Some(true);
            assert_eq!((m.watch.images, m.watch.direct), (granted, granted));
            m.act("watch/enable", 0);
            assert!(command().is_none());
            m.watch.limit = 0;
            m.act("watch/enable", 0);
            assert_eq!(
                command().unwrap(),
                json!({"cmd":"watch","action":"enable","id":2,
                "images":granted,"direct":granted})
            );
            m.update(&state);
            m.act("watch/review/2", 0);
            assert!(!m.watch.images && !m.watch.direct);
        }
    }

    #[test]
    fn service_direct_never_survives_revocation_of_a_prerequisite() {
        for revoke in ["watch/text", "watch/images", "watch/remove"] {
            let mut m = open(true, true);
            m.act("watch/service", 0);
            assert!(!m.watch.allowDirect);
            m.act("watch/direct", 0);
            assert!(m.watch.allowDirect);
            m.act(revoke, 0);
            m.act("watch/direct", 0);
            assert!(!m.watch.allowDirect);
            m.act("cfg/save", 0);
            assert_eq!(command().unwrap()["allowDirect"], false);
        }
        let mut m = open(true, true);
        m.act("watch/service", 0);
        m.act("watch/direct", 0);
        m.act("cfg/save", 0);
        assert_eq!(command().unwrap()["allowDirect"], true);
    }

    #[test]
    fn watch_cancels_pending_approval_on_snapshot_change_or_escape() {
        let mut m = open(true, true);
        m.watch.data["allowDirect"] = true.into();
        for refresh in [false, true] {
            m.act("watch/review/2", 0);
            m.act("watch/direct", 0);
            assert!(m.watch.images && m.watch.direct);
            if refresh {
                m.update(&reply(true, true))
            } else {
                m.act("esc", 0)
            }
            m.act("watch/enable", 0);
            assert!(command().is_none() && !m.watch.images && !m.watch.direct);
        }
        m.act("watch/drop/2", 0);
        assert!(command().is_none());
        m.act("esc", 0);
        m.act("watch/delete", 0);
        assert!(command().is_none());
        m.act("watch/drop/2", 0);
        m.watch.limit = 0;
        m.act("watch/delete", 0);
        assert_eq!(
            command().unwrap(),
            json!({"cmd":"watch","action":"delete","id":2})
        );
    }

    #[test]
    fn changing_judgment_preset_disarms_text_and_images_and_isolates_credentials() {
        let mut m = open(true, true);
        m.act("watch/service", 0);
        m.cfg.provider.input[1] = "fixture".into();
        m.act("watch/official", 0);
        assert_eq!(m.cfg.provider.input[0], crate::watch::DEFAULT_ENDPOINT);
        assert_eq!(m.cfg.provider.input[2], crate::watch::DEFAULT_MODEL);
        assert!(
            m.cfg.provider.input[1].is_empty() && !m.cfg.provider.hasKey && m.cfg.provider.clearKey
        );
        assert!(!m.watch.allowText && !m.watch.allowImages);
        m.act("cfg/field1", 0);
        m.cfg.provider.input[1] = "fixture-two".into();
        m.providerChanged();
        assert!(!m.cfg.provider.clearKey);
        m.act("watch/text", 0);
        m.act("watch/images", 0);
        m.act("watch/self", 0);
        assert!(m.cfg.provider.input[0].is_empty() && m.cfg.provider.input[1].is_empty());
        assert_eq!(m.cfg.provider.input[2], "d1-2b");
        assert!(!m.watch.allowText && !m.watch.allowImages && m.cfg.provider.clearKey);
        assert!(command().is_none());
        m.act("esc", 0);
        assert_eq!(m.watch.data["model"], "fixture");
        assert_eq!(m.cfg.configuredModel, "ask-only");
    }

    #[test]
    fn watch_changes_clear_permissions_and_never_reuse_a_key_at_another_target() {
        let mut m = open(true, true);
        m.act("watch/service", 0);
        assert!(m.watchService() && m.cfg.provider.input[1].is_empty());
        m.act("cfg/field1", 0);
        assert!(m.editingProvider());
        m.cfg.provider.input[1] = "fixture".into();
        m.providerChanged();
        assert!(!m.watch.allowText && !m.watch.allowImages);
        m.act("watch/text", 0);
        m.act("watch/images", 0);
        m.act("watch/direct", 0);
        assert!(m.watch.allowDirect);
        m.act("cfg/field0", 0);
        m.cfg.provider.input[0] = "https://different.invalid/decide".into();
        m.providerChanged();
        m.act("watch/images", 0);
        m.act("cfg/save", 0);
        let cmd = command().unwrap();
        assert_eq!(
            cmd,
            json!({"cmd":"watch","action":"save",
            "base":"https://different.invalid/decide","model":"fixture","key":"",
            "clearKey":true,"allowText":false,"allowImages":false,"allowDirect":false,"allowAsk":false,"allowAskImages":false,"allowMemory":false})
        );
        m.update(&json!({"type":"watch","error":true,"message":"fixture"}));
        assert!(m.watchService() && !m.cfg.provider.saving && m.cfg.provider.error);
        m.act("esc", 0);
        m.act("esc", 0);
        m.update(&reply(true, true));
        assert_eq!(m.sheet, "settings");
        assert!(m.watch.data.is_null() && m.cfg.provider.input[1].is_empty());
        assert_eq!(m.cfg.configuredModel, "ask-only");
    }

    #[test]
    fn watch_pause_and_feedback_use_persisted_ids_and_clamp_pages() {
        let mut m = open(true, true);
        m.act("watch/pause/2", 0);
        m.act("watch/pause/5", 0);
        assert_eq!(
            command().unwrap(),
            json!({"cmd":"watch","action":"pause","id":5})
        );
        let mut state = reply(true, true);
        state["watch"]["hits"] = json!([{"id":1},{"id":2},{"id":3},{"id":4},{"id":7}]);
        m.update(&state);
        m.act("watch/hits", 0);
        m.act("watch/next", 0);
        assert_eq!(m.watch.index, 1);
        for feedback in ["correct", "incorrect"] {
            m.act(&format!("watch/{feedback}/7"), 0);
            assert_eq!(
                command().unwrap(),
                json!({"cmd":"watch","action":"feedback","id":7,"feedback":feedback})
            );
            m.update(&reply(true, true));
            assert!(m.watch.page == WatchPage::Hits && m.watch.index == 0);
        }
    }

    #[test]
    fn watch_hit_checks_exact_lane_time_and_app_before_leaving_the_list() {
        let mut m = open(true, false);
        m.update(&json!({"type":"timeline","runs":[[100,200,0,"original"]],"times":[[100],[]]}));
        let original = (m.player.lane, m.player.pos);
        m.watch.data["hits"][0] = json!({"id":7,"at":30,"lane":1,"app":"editor"});
        m.act("watch/hits", 0);
        for (times, app, found) in [
            (json!([[30], [29]]), "editor", false),
            (json!([[30], []]), "editor", false),
            (json!([[30], [30]]), "other", false),
            (json!([[30], [30]]), "editor", true),
        ] {
            m.act("watch/seek/7", 0);
            let ticket = m.timeline.windowId;
            let Some(Effect::Send(request)) = COMMANDS.with_borrow_mut(VecDeque::pop_front) else {
                panic!("missing window request")
            };
            assert_eq!(
                serde_json::from_str::<Value>(&request).unwrap(),
                json!({"cmd":"window","id":ticket,"at":30})
            );
            let mut response = json!({"type":"timeline","windowId":ticket+1,"times":times,
                "runs":[[20,100,0,"editor"],[20,100,1,app],[100,200,0,"original"]]});
            m.update(&response);
            assert_eq!(m.watch.locating, Some(7), "ignore stale window");
            response["windowId"] = ticket.into();
            m.update(&response);
            assert!(m.watch.locating.is_none());
            if !found {
                assert_eq!((m.player.lane, m.player.pos), original);
                assert!(m.watch.failed && m.sheet == "watch");
            }
        }
        assert_eq!((m.player.lane, m.player.pos), (1, 30));
        assert_eq!(m.sheet, "-");
        assert!(matches!(
            COMMANDS.with_borrow_mut(VecDeque::pop_front),
            Some(Effect::Forget)
        ));
        m.act("esc", 0);
        assert_eq!(command().unwrap(), json!({"cmd":"watch","action":"list"}));
        assert!(m.sheet == "watch" && m.watch.page == WatchPage::Hits);
    }

    #[test]
    fn notice_refreshes_by_id_and_never_redirects_to_a_different_hit() {
        COMMANDS.with_borrow_mut(VecDeque::clear);
        let mut m = Model {
            sheet: "-".into(),
            ..Default::default()
        };
        m.navigateNotice(crate::notice::Alert::Health(crate::notice::Fault::Capture));
        assert_eq!(m.sheet, "diag");
        m.sheet = "-".into();
        m.navigateNotice(crate::notice::Alert::Hit(8));
        assert_eq!(command().unwrap()["action"], "list");
        m.update(&reply(true, false));
        assert!(m.watch.failed && m.watch.locating.is_none());
        assert!(command().is_none());
        m.act("watch/readAll", 0);
        assert_eq!(
            command().unwrap(),
            json!({"cmd":"watch","action":"readAll","id":7})
        );
    }

    #[test]
    fn question_from_hit_rechecks_source_and_only_prepares_a_reviewable_draft() {
        for existing in ["", "保留草稿"] {
            let mut m = open(true, false);
            m.update(
                &json!({"type":"timeline","runs":[[100,200,0,"original"]],"times":[[100],[]]}),
            );
            m.cfg.historyTools = true;
            m.cfg.providerLoaded = true;
            m.ask.chatLoaded = true;
            m.setDraft(existing);
            m.watch.data["hits"][0] =
                json!({"id":7,"at":30,"lane":1,"app":"editor","title":"sensitive","unread":true});
            m.act("watch/hits", 0);
            m.act("watch/question/7", 0);
            let ticket = m.timeline.windowId;
            let Some(Effect::Send(request)) = COMMANDS.with_borrow_mut(VecDeque::pop_front) else {
                panic!("missing window request")
            };
            assert_eq!(
                serde_json::from_str::<Value>(&request).unwrap(),
                json!({"cmd":"window","id":ticket,"at":30})
            );
            m.update(&json!({"type":"timeline","windowId":ticket,"times":[[30],[30]],"runs":[[20,100,0,"editor"],[20,100,1,"editor"],[100,200,0,"original"]]}));
            assert!(m.ask.chatOpen && !m.ask.chatImage && !m.asking());
            assert!(matches!(
                COMMANDS.with_borrow_mut(VecDeque::pop_front),
                Some(Effect::Forget)
            ));
            assert_eq!(
                command().unwrap(),
                json!({"cmd":"watch","action":"read","id":7})
            );
            if existing.is_empty() {
                assert!(m.ask.chatAttached && m.ask.chatNearbyText && m.ask.chatReviewDraft);
                assert_eq!((m.ask.imageLane, m.ask.imageAt), (1, 30));
                assert!(!m.ask.chatDraft.contains("sensitive"));
            } else {
                assert!(!m.ask.chatAttached);
                assert_eq!(m.ask.chatDraft, existing);
            }
        }
    }
}
