use super::*;

pub const EFFORTS: [&str; 6] = ["auto", "none", "low", "medium", "high", "xhigh"];
pub const EFFORT_NAMES: [&str; 6] = ["自动", "关闭", "低", "中", "高", "极高"];
pub const VISUAL_MODES: [&str; 3] = ["off", "ask", "always"];
pub const VISUAL_NAMES: [&str; 3] = ["禁止自主查看", "每轮询问", "始终允许此模型"];
pub const QUALITY_MODES: [&str; 4] = ["auto", "preview", "detail", "native"];
pub const QUALITY_NAMES: [&str; 4] = [
    "自动",
    "预览  ·  640 px",
    "清晰  ·  1280 px",
    "精细  ·  ≤ 2160 px",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProviderPage {
    Connection,
    Capabilities,
    Privacy,
}

impl ProviderPage {
    pub const TABS: [(Self, &'static str, &'static str); 3] = [
        (Self::Connection, "cfg/tabConnection", "连接"),
        (Self::Capabilities, "cfg/tabCapabilities", "能力与上下文"),
        (Self::Privacy, "cfg/tabPrivacy", "隐私与偏好"),
    ];
}

// The host reports whether a credential exists but never returns its contents.
#[derive(Clone)]
pub struct ProviderEdit {
    pub page: ProviderPage,
    pub input: [String; 7],
    pub candidates: Vec<Value>,
    pub memoReview: i64,
    pub memoPending: i64,
    pub memoSummaries: i64,
    pub automatic: Vec<i64>,
    pub autoPreferences: bool,
    pub autoChosen: bool,
    pub memories: bool,
    pub summarize: bool,
    pub memoryPage: bool,
    pub memoryChosen: bool,
    pub summaryChosen: bool,
    pub memoryBusy: bool,
    pub memoEdit: i64,
    pub memoConfirm: i64,
    pub memoPage: usize,
    pub memoFilter: usize,
    pub notes: Vec<(i64, String)>,
    pub soulPage: bool,
    pub soulEdited: bool,
    pub soulFollow: bool,
    pub soulScroll: i32,
    pub soulLimit: i32,
    pub originalSoul: String,
    pub enabled: bool,
    pub hasKey: bool,
    pub clearKey: bool,
    pub showKey: bool,
    pub confirmText: bool,
    pub directTextChosen: bool,
    pub alwaysChosen: bool,
    pub visual: i32,
    pub quality: i32,
    pub tools: bool,
    pub vision: bool,
    pub thinking: bool,
    pub env: bool,
    pub loaded: bool,
    pub error: bool,
    pub saving: bool,
    pub field: i32,
    pub effort: i32,
    pub offset: i32,
    pub index: i32,
    pub popup: String,
    pub pending: String,
    pub status: String,
    pub models: Vec<String>,
}
impl Default for ProviderEdit {
    fn default() -> Self {
        Self {
            page: ProviderPage::Connection,
            input: ["", "", "", "32768", "2048", "", ""].map(String::from),
            candidates: vec![],
            memoReview: 0,
            memoPending: 0,
            memoSummaries: 0,
            automatic: vec![],
            autoPreferences: false,
            autoChosen: false,
            memories: false,
            summarize: false,
            memoryPage: false,
            memoryChosen: false,
            summaryChosen: false,
            memoryBusy: false,
            memoEdit: 0,
            memoConfirm: 0,
            memoPage: 0,
            memoFilter: 0,
            notes: Vec::new(),
            soulPage: false,
            soulEdited: false,
            soulFollow: true,
            soulScroll: 0,
            soulLimit: 0,
            originalSoul: String::new(),
            enabled: false,
            hasKey: false,
            clearKey: false,
            showKey: false,
            confirmText: true,
            directTextChosen: false,
            alwaysChosen: false,
            visual: 1,
            quality: 0,
            tools: true,
            vision: false,
            thinking: false,
            env: false,
            loaded: false,
            error: false,
            saving: false,
            field: -1,
            effort: 0,
            offset: 0,
            index: 0,
            popup: String::new(),
            pending: String::new(),
            status: String::new(),
            models: Vec::new(),
        }
    }
}
impl Drop for ProviderEdit {
    fn drop(&mut self) {
        self.eraseKey();
    }
}
impl ProviderEdit {
    // Keep original indices in hit IDs even when a filter hides some rows.
    pub(super) fn memoryRows(&self) -> (usize, Vec<usize>) {
        let pending = if self.memoFilter <= 1 {
            self.candidates.len()
        } else {
            0
        };
        let saved = self
            .notes
            .iter()
            .enumerate()
            .filter_map(|(i, (id, _))| {
                match self.memoFilter {
                    0 => true,
                    2 => !self.automatic.contains(id),
                    3 => self.automatic.contains(id),
                    _ => false,
                }
                .then_some(i)
            })
            .collect();
        (pending, saved)
    }
    fn memoryPages(&self) -> usize {
        let (pending, notes) = self.memoryRows();
        (pending + notes.len()).saturating_sub(1) / 4
    }
    fn memoDirty(&self) -> bool {
        if self.memoEdit == 0 {
            return !self.input[6].is_empty();
        }
        self.notes
            .iter()
            .find(|(id, _)| *id == self.memoEdit)
            .is_none_or(|(_, text)| text != &self.input[6])
    }
    fn visibleField(&self, field: i32) -> bool {
        if self.soulPage {
            field == 5
        } else if self.memoryPage {
            !self.memoryBusy && self.memoReview == 0 && field == 6
        } else {
            match self.page {
                ProviderPage::Connection => (0..=2).contains(&field),
                ProviderPage::Capabilities => matches!(field, 3 | 4),
                ProviderPage::Privacy => false,
            }
        }
    }

    fn currentModelIndex(&self) -> i32 {
        self.models
            .iter()
            .position(|id| id == &self.input[2])
            .unwrap_or(0) as i32
    }

    pub fn resetSoul(&mut self) {
        if !self.input[5].is_empty() {
            self.note("目标已变更，原有灵魂设定不会发送给新模型。", false);
        }
        self.input[5].clear();
        self.originalSoul.clear();
        self.soulEdited = false;
        self.soulScroll = 0;
    }
    pub fn resetConfirmation(&mut self) {
        self.confirmText = true;
        self.directTextChosen = false;
        if self.visual == 2 {
            self.visual = 1;
        }
        self.alwaysChosen = false;
        self.autoPreferences = false;
        self.autoChosen = false;
        self.memories = false;
        self.summarize = false;
        self.memoryChosen = false;
        self.summaryChosen = false;
    }
    pub fn confirmationFields(&self, save: bool) -> String {
        let mut fields = format!(",\"confirmText\":{}", self.confirmText);
        if save && self.directTextChosen && !self.confirmText {
            fields.push_str(",\"directTextChosen\":true");
        }
        fields
    }
    pub fn plainHttp(&self) -> bool {
        self.input[0]
            .trim_start()
            .get(..5)
            .is_some_and(|s| s.eq_ignore_ascii_case("http:"))
    }
    pub fn eraseKey(&mut self) {
        // Clear the entire editable allocation, including bytes left after a
        // deletion. The empty String is valid UTF-8 after the overwrite.
        let key = &mut self.input[1];
        unsafe {
            let bytes = key.as_mut_vec();
            bytes.clear();
            for b in bytes.spare_capacity_mut() {
                b.as_mut_ptr().write_volatile(0);
            }
        }
        self.showKey = false;
    }
    pub fn limit(&self, index: usize) -> i32 {
        let mut value = 0;
        for c in self.input[index].bytes() {
            if !c.is_ascii_digit() || value > 2_000_000 {
                return -1;
            }
            value = value * 10 + i32::from(c - b'0');
        }
        value
    }
    pub fn menuCount(&self) -> i32 {
        match self.popup.as_str() {
            "visual" => 3,
            "quality" => 4,
            "models" => self.models.len() as i32,
            _ => 6,
        }
    }
    pub fn browse(&mut self, target: i32) {
        self.index = target.clamp(0, (self.menuCount() - 1).max(0));
        self.offset = self.offset.clamp(self.index - 5, self.index);
    }
    pub fn note(&mut self, message: impl Into<String>, failed: bool) {
        self.status = message.into();
        self.error = failed;
    }
}
#[derive(Clone)]
pub struct ConfigState {
    pub provider: ProviderEdit,
    pub(super) links: assistant::Connections,
    pub providerId: i64,
    pub directTextEnabled: bool,
    pub providerLoaded: bool,
    pub providerReadFailed: bool,
    pub visionEnabled: bool,
    pub(super) maintenance: diagnosis::Maintenance,
    pub historyTools: bool,
    pub configRevision: i64,
    pub configuredBase: String,
    pub configuredModel: String,
    pub configReturn: String,
}
impl Default for ConfigState {
    fn default() -> Self {
        Self {
            provider: ProviderEdit::default(),
            links: Default::default(),
            providerId: 0,
            directTextEnabled: false,
            providerLoaded: false,
            providerReadFailed: false,
            visionEnabled: false,
            maintenance: Default::default(),
            historyTools: false,
            configRevision: 0,
            configuredBase: String::new(),
            configuredModel: String::new(),
            configReturn: "-".into(),
        }
    }
}
impl Model {
    pub fn editingProvider(&self) -> bool {
        let c = &self.cfg.provider;
        (self.sheet == "model" || self.watchService())
            && c.visibleField(c.field)
            && c.popup.is_empty()
            && !c.saving
            && c.loaded
    }
    pub fn editingText(&self) -> bool {
        self.historyField().is_some()
            || self.editingAssistant()
            || self.editingMirror()
            || self.editingProvider()
            || self.editingSearch()
            || self.chatEditing()
            || self.chatFinding()
    }
    pub fn editBuffer(&self) -> &str {
        if let Some(i) = self.historyField() {
            return &self.cfg.maintenance.fields[i];
        }
        if self.editingAssistant() {
            self.assistantInput()
        } else if self.editingMirror() {
            &self.about.mirror
        } else if self.editingProvider() {
            &self.cfg.provider.input[self.cfg.provider.field as usize]
        } else if self.chatFinding() {
            &self.ask.chatFind
        } else if self.chatEditing() {
            &self.ask.chatDraft
        } else {
            &self.resultsView.query
        }
    }
    pub fn editBufferMut(&mut self) -> &mut String {
        if let Some(i) = self.historyField() {
            return &mut self.cfg.maintenance.fields[i];
        }
        if self.editingAssistant() {
            self.assistantInputMut()
        } else if self.editingMirror() {
            &mut self.about.mirror
        } else if self.editingProvider() {
            &mut self.cfg.provider.input[self.cfg.provider.field as usize]
        } else if self.chatFinding() {
            &mut self.ask.chatFind
        } else if self.chatEditing() {
            &mut self.ask.chatDraft
        } else {
            &mut self.resultsView.query
        }
    }
}

impl Model {
    pub fn loadProvider(&self) {
        send(modelCommand("modelConfig", ""));
    }
    pub fn providerFocus(&mut self, field: i32) {
        let c = &mut self.cfg.provider;
        if !c.visibleField(field) || !c.loaded || c.saving {
            return;
        }
        c.field = field;
        c.popup.clear();
        c.showKey = false;
        self.caret = utf16_len(&c.input[field as usize]);
        self.selecting = false;
        self.pendingHigh = 0;
        self.composition.clear();
        self.focus = format!("cfg/field{field}");
    }
    pub fn providerChanged(&mut self) {
        if self.watchService() {
            self.watch.clearGrants();
        }
        let c = &mut self.cfg.provider;
        if c.soulPage {
            c.soulFollow = true;
            return;
        }
        if c.field == 6 {
            c.memoConfirm = 0;
        }
        if (0..=2).contains(&c.field) {
            c.resetConfirmation();
        }
        if c.field == 0 {
            // A credential must never travel to a changed destination, even
            // when the user subsequently edits the address back.
            let removed = c.hasKey || !c.input[1].is_empty();
            c.eraseKey();
            c.hasKey = false;
            c.clearKey = true;
            c.models.clear();
            if removed {
                c.note("接口地址已更改，请重新输入密钥。", false);
            }
        } else if c.field == 1 {
            c.models.clear();
            if !c.input[1].is_empty() {
                c.clearKey = false;
            }
        }
        if c.field != 0 || !c.clearKey {
            c.note("", false);
        }
        if c.field == 0 || c.field == 2 {
            c.resetSoul();
        }
        if !c.pending.is_empty() {
            self.cfg.providerId += 1;
            c.pending.clear();
            c.note("", false);
        }
    }
    pub fn providerMessage(&mut self, j: &Value) {
        let kind = j["type"].as_str().unwrap_or_default();
        let cfg = &mut self.cfg;
        if kind == "modelError" && !cfg.providerLoaded {
            cfg.providerLoaded = true;
            cfg.providerReadFailed = true;
            cfg.configRevision += 1;
        }
        if matches!(kind, "modelConfig" | "modelSaved") {
            let enabled = j["enabled"].boolean();
            let tools = enabled && j["tools"].as_bool().unwrap_or(true);
            let vision = enabled && j["vision"].boolean();
            let base = if enabled {
                j["base"].str()
            } else {
                String::new()
            };
            let name = if enabled {
                j["model"].str()
            } else {
                String::new()
            };
            // Saving may rotate the key without changing any visible field.
            if kind == "modelSaved"
                || base != cfg.configuredBase
                || name != cfg.configuredModel
                || cfg.historyTools != tools
                || cfg.visionEnabled != vision
                || !cfg.providerLoaded
            {
                cfg.configRevision += 1;
            }
            cfg.providerLoaded = true;
            cfg.providerReadFailed = false;
            cfg.visionEnabled = vision;
            cfg.historyTools = tools;
            cfg.directTextEnabled = enabled && !j["confirmText"].as_bool().unwrap_or(true);
            self.ask.chatVisualPolicy = if vision && tools {
                j["visual"].str()
            } else {
                String::new()
            };
            cfg.configuredBase = base;
            cfg.configuredModel = name;
            if self.ask.chatState == "setup" && !cfg.configuredModel.is_empty() {
                self.ask.chatState.clear();
            }
            if !vision {
                self.ask.chatImage = false;
            }
            if self.sheet != "model" || (kind == "modelConfig" && cfg.provider.loaded) {
                return;
            }
            let c = &mut cfg.provider;
            *c = ProviderEdit::default();
            c.loaded = true;
            c.input[0] = j["base"].str();
            c.input[2] = j["model"].str();
            c.input[5] = j["soul"].str();
            c.input[3] = j["context"].num(32768).to_string();
            c.input[4] = j["output"].num(2048).to_string();
            c.hasKey = j["hasKey"].boolean();
            c.enabled = enabled;
            c.confirmText = j["confirmText"].as_bool().unwrap_or(true);
            c.memories = j["memories"].boolean();
            c.autoPreferences = c.memories && j["autoPreferences"].boolean();
            c.autoChosen = false;
            c.summarize = j["summarize"].boolean();
            c.env = j["env"].boolean();
            c.tools = j["tools"].as_bool().unwrap_or(true);
            c.vision = j["vision"].boolean();
            c.thinking = j["thinking"].boolean();
            let selected = |field: &str, names: &[&str], default: usize| {
                names
                    .iter()
                    .position(|&s| j[field].as_str() == Some(s))
                    .unwrap_or(default) as i32
            };
            c.effort = selected("effort", &EFFORTS, 0);
            c.visual = selected("visual", &VISUAL_MODES, 1);
            c.quality = selected("quality", &QUALITY_MODES, 0);
            if kind == "modelSaved" {
                self.providerAction("cancel");
                self.tell(if self.cfg.configuredModel.is_empty() {
                    "已关闭模型 · Ctrl + K 在本机搜索"
                } else {
                    "已保存模型配置"
                });
            } else if c.env {
                c.note("已读取环境变量。保存后优先使用这里的配置。", false);
            }
        } else if self.sheet == "model" && kind == "modelError" {
            cfg.providerId += 1;
            let c = &mut cfg.provider;
            c.pending.clear();
            c.saving = false;
            if !c.loaded {
                c.loaded = true;
                c.clearKey = true;
            }
            c.note(j["error"].str(), true);
        } else if self.sheet == "model"
            && kind == "modelResult"
            && j["id"].num(-1) == cfg.providerId
            && !cfg.provider.pending.is_empty()
        {
            let c = &mut cfg.provider;
            let op = std::mem::take(&mut c.pending);
            let ok = j["ok"].boolean();
            let mut msg = j["message"].str();
            if ok && op == "list" {
                c.index = 0;
                c.offset = 0;
                c.models = j["models"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .take(2048)
                    .map(str::to_owned)
                    .collect();
                if !c.models.is_empty() {
                    c.field = -1;
                    c.showKey = false;
                    self.composition.clear();
                    self.pendingHigh = 0;
                    self.selecting = false;
                    self.focus.clear();
                    c.popup = "models".into();
                    c.browse(c.currentModelIndex());
                    msg = format!("已获取 {} 个模型，可选择或手动填写。", c.models.len());
                } else {
                    msg = "接口未返回模型，可在上方手动填写。".into();
                }
            }
            if msg.is_empty() {
                msg = if ok { "连接成功" } else { "连接失败" }.into();
            }
            c.note(msg, !ok);
        }
    }
    pub fn memoryMessage(&mut self, j: &Value) -> bool {
        let op = j["op"].as_str().unwrap_or_default();
        if !matches!(
            op,
            "memories"
                | "forget"
                | "remember"
                | "clearMemories"
                | "acceptCandidate"
                | "dismissCandidate"
        ) {
            return false;
        }
        let err = j["error"].as_str().unwrap_or_default();
        let c = &mut self.cfg.provider;
        if self.sheet != "model" || !c.memoryPage {
            if op == "remember" {
                self.tell(if err.is_empty() {
                    "已保存到本机记忆"
                } else {
                    err
                });
            }
            return true;
        }
        c.memoryBusy = false;
        if !err.is_empty() {
            c.note(err, true);
            repaint();
            return true;
        }
        c.memoReview = 0;
        c.memoConfirm = 0;
        c.memoPending = j["pendingMemory"].num(0);
        c.memoSummaries = j["summaryCount"].num(0);
        c.automatic = j["memories"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|r| r["automatic"] == true)
            .map(|r| r["id"].num(0))
            .collect();
        c.candidates = j["candidates"].as_array().cloned().unwrap_or_default();
        c.notes = j["memories"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|r| (r["id"].num(0), r["text"].str()))
            .collect();
        if op != "memories" {
            c.input[6].clear();
            c.field = -1;
            c.memoEdit = 0;
            if matches!(op, "remember" | "acceptCandidate" | "clearMemories") {
                c.memoFilter = 0;
                c.memoPage = 0;
            }
            c.note(
                if matches!(op, "remember" | "acceptCandidate") {
                    "已保存到本机"
                } else {
                    "已从本机移除"
                },
                false,
            );
        }
        c.memoPage = c.memoPage.min(c.memoryPages());
        repaint();
        true
    }
    fn memoryAction(&mut self, action: &str) {
        let c = &mut self.cfg.provider;
        let confirm = std::mem::take(&mut c.memoConfirm);
        if c.memoReview > 0 {
            if matches!(action, "esc" | "cancel" | "memoBack" | "memoReviewBack") {
                c.memoReview = 0;
            } else if !c.memoryBusy
                && matches!(action, "memoAccept" | "memoDecline")
                && c.candidates.iter().any(|row| row["id"] == c.memoReview)
            {
                let id = c.memoReview;
                c.memoReview = 0;
                c.memoryBusy = true;
                chatStore(
                    if action == "memoAccept" {
                        "acceptCandidate"
                    } else {
                        "dismissCandidate"
                    },
                    &format!(r#""id":{id}"#),
                );
            }
            return;
        }
        if c.memoDirty()
            && (action.starts_with("memoItem")
                || action.starts_with("memoDrop")
                || action.starts_with("memoKeep")
                || action.starts_with("memoSkip")
                || action == "memoClear")
        {
            c.note("请先保存或取消当前编辑。", true);
            return;
        }
        match action {
            "esc" | "cancel" | "memoBack" => {
                if c.memoDirty() && confirm != -2 {
                    c.memoConfirm = -2;
                    c.note("编辑尚未保存，再次返回将放弃修改。", true);
                    return;
                }
                c.memoryPage = false;
                c.field = -1;
                self.composition.clear();
                self.selecting = false;
                self.pendingHigh = 0;
                c.notes.clear();
                c.candidates.clear();
                c.memoEdit = 0;
                c.input[6].clear();
                self.focus = if c.page == ProviderPage::Privacy {
                    "cfg/memory"
                } else {
                    "cfg/center"
                }
                .into();
                c.note("访问权限和摘要设置在保存模型后生效。", false);
                return;
            }
            "memoToggle" if c.tools => {
                c.memories = !c.memories;
                c.memoryChosen = c.memories;
                if !c.memories {
                    c.autoPreferences = false;
                    c.autoChosen = false;
                }
                return;
            }
            "memoAuto" if c.tools && c.memories => {
                c.autoPreferences = !c.autoPreferences;
                c.autoChosen = c.autoPreferences;
                return;
            }
            "memoSummary" => {
                c.summarize = !c.summarize;
                c.summaryChosen = c.summarize;
                return;
            }
            _ if c.memoryBusy => return,
            "field6" => {
                self.providerFocus(6);
                return;
            }
            "memoSave" => {
                if !self.composition.is_empty()
                    || c.input[6].trim_matches([' ', '\r', '\n', '\t']).is_empty()
                {
                    return;
                }
                if utf16_len(&c.input[6]) > 512 {
                    c.note("最多可输入 512 个字符", true);
                    return;
                }
                let mut body = json!({"id":c.memoEdit,"text":c.input[6]});
                if c.memoEdit != 0 {
                    let Some((_, prior)) = c.notes.iter().find(|(id, _)| *id == c.memoEdit) else {
                        c.note("记忆已移除，请取消编辑后重试。", true);
                        return;
                    };
                    body["prior"] = json!(prior);
                }
                c.memoryBusy = true;
                c.field = -1;
                self.focus.clear();
                self.selecting = false;
                self.pendingHigh = 0;
                let body = body.to_string();
                chatStore("remember", &body[1..body.len() - 1]);
                return;
            }
            _ => {}
        }
        c.field = -1;
        self.selecting = false;
        self.composition.clear();
        match action {
            "memoPrev" if c.memoPage > 0 => c.memoPage -= 1,
            a if matches!(a, "memoAll" | "memoPending" | "memoManual" | "memoAutoOnly") => {
                c.memoFilter = match a {
                    "memoPending" => 1,
                    "memoManual" => 2,
                    "memoAutoOnly" => 3,
                    _ => 0,
                };
                c.memoPage = 0;
            }
            "memoNext" if c.memoPage < c.memoryPages() => c.memoPage += 1,
            "memoReset" => {
                c.note("", false);
                c.input[6].clear();
                c.memoEdit = 0;
            }
            _ if action.starts_with("memoKeep") || action.starts_with("memoSkip") => {
                let Some(row) = c.candidates.get(itemIndex(action, 8) as usize) else {
                    return;
                };
                let id = row["id"].num(0);
                if id <= 0 {
                    return;
                }
                if action.starts_with("memoKeep") {
                    c.memoReview = id;
                    return;
                }
                c.memoryBusy = true;
                chatStore("dismissCandidate", &format!(r#""id":{id}"#));
            }
            "memoClear" => {
                if confirm != -1 {
                    c.memoConfirm = -1;
                    return;
                }
                c.memoryBusy = true;
                chatStore("clearMemories", "");
            }
            _ if action.starts_with("memoItem") || action.starts_with("memoDrop") => {
                let Some((id, body)) = c.notes.get(itemIndex(action, 8) as usize) else {
                    return;
                };
                if action.starts_with("memoItem") {
                    c.input[6].clone_from(body);
                    c.memoEdit = *id;
                    self.providerFocus(6);
                } else if confirm != *id {
                    c.memoConfirm = *id;
                } else {
                    c.memoryBusy = true;
                    chatStore("forget", &format!("\"id\":{id},\"prior\":{}", quote(body)));
                }
            }
            _ => {}
        }
    }
    fn soulAction(&mut self, action: &str) {
        let c = &mut self.cfg.provider;
        match action {
            "field5" => {
                self.providerFocus(5);
                return;
            }
            "soulReset" => {
                c.input[5].clear();
                c.soulScroll = 0;
                c.soulFollow = true;
                self.providerFocus(5);
                return;
            }
            "esc" | "cancel" | "soulBack" => c.input[5] = std::mem::take(&mut c.originalSoul),
            "soulDone" => {
                c.soulEdited |= c.input[5] != c.originalSoul;
                c.note("灵魂设定已更新。点击保存后生效。", false);
            }
            _ => return,
        }
        c.originalSoul.clear();
        c.soulPage = false;
        c.field = -1;
        self.composition.clear();
        self.selecting = false;
        self.focus = "cfg/soul".into();
        self.pendingHigh = 0;
    }
    fn providerRequest(&mut self, action: &str) {
        let c = &mut self.cfg.provider;
        if !c.pending.is_empty() {
            if action == "save" {
                c.note("请等待当前请求完成后再保存。", false);
            }
            return;
        }
        let (context, output) = (c.limit(3), c.limit(4));
        let invalid = if (c.enabled || action != "save") && c.input[0].trim().is_empty() {
            Some((0, "请填写 OpenAI 兼容接口地址。"))
        } else if (c.enabled || action == "test")
            && action != "list"
            && c.input[2].trim().is_empty()
        {
            Some((2, "请先选择或填写模型名称。"))
        } else if !(4096..=2_000_000).contains(&context) {
            Some((3, "上下文长度须在 4096 至 2000000 之间。"))
        } else if !(128..=131072).contains(&output) || output > context {
            Some((4, "输出长度须在 128 至 131072 之间，且不超过上下文长度。"))
        } else {
            None
        };
        if let Some((field, message)) = invalid {
            c.page = if field < 3 {
                ProviderPage::Connection
            } else {
                ProviderPage::Capabilities
            };
            self.providerFocus(field);
            self.cfg.provider.note(message, true);
            return;
        }
        self.cfg.providerId += 1;
        let save = action == "save";
        let mut args = format!(
            r#""id":{},"base":{},"model":{},"enabled":{}{},"clearKey":{},"tools":{},"vision":{},"thinking":{},"effort":{},"context":{context},"output":{output},"key":{}"#,
            self.cfg.providerId,
            quote(&c.input[0]),
            quote(&c.input[2]),
            c.enabled,
            c.confirmationFields(save),
            c.clearKey && c.input[1].is_empty(),
            c.tools,
            c.vision,
            c.thinking,
            quote(EFFORTS[c.effort as usize]),
            quote(&c.input[1])
        );
        if save {
            args += &format!(
                r#","memories":{},"memoryChosen":{},"autoPreferences":{},"autoChosen":{},"summarize":{},"summaryChosen":{},"visual":{},"quality":{}"#,
                c.memories,
                c.memoryChosen,
                c.autoPreferences,
                c.autoChosen,
                c.summarize,
                c.summaryChosen,
                quote(VISUAL_MODES[c.visual as usize]),
                quote(QUALITY_MODES[c.quality as usize])
            );
            if c.visual == 2 && c.alwaysChosen && c.tools && c.vision {
                args.push_str(",\"alwaysChosen\":true");
            }
            args += &format!(
                ",\"soul\":{},\"soulEdited\":{}",
                quote(&c.input[5]),
                c.soulEdited
            );
        }
        c.saving = save;
        if !save {
            c.pending = action.into();
        }
        let (cmd, status) = match action {
            "save" => ("modelSave", "正在保存…"),
            "list" => ("modelList", "正在获取模型列表…"),
            _ => ("modelTest", "正在测试连接…"),
        };
        c.note(status, false);
        send(modelCommand(cmd, &args));
    }
    pub fn providerAction(&mut self, action: &str) {
        if action == "open" && self.sheet == "settings" {
            self.cancelAsk();
            self.ask.chatImage = false;
            self.ask.chatPop.clear();
            self.player.playing = false;
            self.player.large = false;
            self.cfg.configReturn = std::mem::replace(&mut self.sheet, "model".into());
            self.cfg.provider = ProviderEdit::default();
            self.cfg.provider.note("正在读取本机配置…", false);
            self.composition.clear();
            self.selecting = false;
            self.pendingHigh = 0;
            self.loadProvider();
            return;
        }
        let c = &mut self.cfg.provider;
        if self.sheet != "model" || c.saving {
            return;
        }
        if matches!(action, "memory" | "center")
            && !c.memoryPage
            && !c.soulPage
            && c.loaded
            && c.pending.is_empty()
            && c.popup.is_empty()
        {
            c.memoryPage = true;
            c.memoFilter = 0;
            c.memoConfirm = 0;
            c.memoReview = 0;
            c.memoryBusy = true;
            c.field = -1;
            c.showKey = false;
            c.memoPage = 0;
            self.composition.clear();
            self.selecting = false;
            c.note("", false);
            chatStore("memories", "");
            return;
        }
        if c.memoryPage {
            return self.memoryAction(action);
        }
        if c.soulPage {
            return self.soulAction(action);
        }
        if action == "soul" && c.loaded && c.pending.is_empty() && c.popup.is_empty() {
            c.soulPage = true;
            c.originalSoul.clone_from(&c.input[5]);
            c.soulScroll = 0;
            c.soulFollow = true;
            self.providerFocus(5);
            return;
        }
        if action == "esc" && !c.popup.is_empty() {
            self.focus = format!("cfg/{}", c.popup);
            c.popup.clear();
            return;
        }
        if action == "cancel" || action == "esc" {
            self.cfg.providerId += 1;
            *c = ProviderEdit::default();
            self.sheet.clone_from(&self.cfg.configReturn);
            self.pendingHigh = 0;
            self.composition.clear();
            self.selecting = false;
            self.caret = utf16_len(&self.ask.chatDraft);
            self.focus.clear();
            return;
        }
        if !c.loaded {
            if action == "retry" {
                self.loadProvider();
            }
            return;
        }
        if action == "eye" {
            if !c.input[1].is_empty() {
                c.showKey = !c.showKey;
            }
            return;
        }
        if action.starts_with("field") {
            self.providerFocus(itemIndex(action, 5));
            return;
        }
        let popup = std::mem::take(&mut c.popup);
        c.showKey = false;
        c.field = -1;
        self.composition.clear();
        self.selecting = false;
        self.pendingHigh = 0;
        if let Some((page, _, _)) = ProviderPage::TABS
            .iter()
            .find(|(_, id, _)| id.strip_prefix("cfg/") == Some(action))
        {
            if c.page != *page {
                c.page = *page;
                // A late list reply must not open a model picker over another page.
                if !c.pending.is_empty() {
                    self.cfg.providerId += 1;
                    c.pending.clear();
                    c.note("", false);
                }
            }
            return;
        }
        match action {
            "dismiss" => return,
            "effort" | "models" | "visual" | "quality" => {
                if popup == action
                    || matches!(action, "visual" | "quality") && (!c.vision || !c.tools)
                    || action == "quality" && c.visual == 0
                {
                    return;
                }
                if action == "models" && c.models.is_empty() {
                    return self.providerAction("list");
                }
                if !c.pending.is_empty() {
                    self.cfg.providerId += 1;
                    c.pending.clear();
                    c.note("", false);
                }
                c.popup = action.into();
                c.offset = 0;
                c.browse(match action {
                    "visual" => c.visual,
                    "quality" => c.quality,
                    "effort" => c.effort,
                    _ => c.currentModelIndex(),
                });
                return;
            }
            _ if action.starts_with("choice") => {
                let n = itemIndex(action, 6);
                match popup.as_str() {
                    "models" if (n as usize) < c.models.len() => {
                        if c.input[2] != c.models[n as usize] {
                            c.resetConfirmation();
                            c.resetSoul();
                        }
                        c.input[2].clone_from(&c.models[n as usize]);
                        self.providerFocus(2);
                    }
                    "visual" if (0..3).contains(&n) && c.tools && c.vision => {
                        c.visual = n;
                        c.alwaysChosen = n == 2;
                    }
                    "quality" if (0..4).contains(&n) && c.tools && c.vision && c.visual != 0 => {
                        c.quality = n
                    }
                    "effort" if (0..6).contains(&n) => c.effort = n,
                    _ => return,
                }
            }
            "remove" => {
                c.resetConfirmation();
                c.eraseKey();
                c.clearKey = true;
                c.hasKey = false;
                c.models.clear();
                c.note("保存后移除密钥。", false);
            }
            "enabled" => c.enabled = !c.enabled,
            "confirmText" => {
                c.confirmText = !c.confirmText;
                c.directTextChosen = !c.confirmText;
            }
            "tools" | "vision" => {
                if action == "tools" {
                    c.tools = !c.tools;
                } else {
                    c.vision = !c.vision;
                }
                let grants = !c.confirmText || c.visual == 2 || c.memories || c.summarize;
                c.resetConfirmation();
                if grants {
                    c.note("模型能力已更改，请在「隐私与偏好」中重新确认权限。", false);
                }
            }
            "thinking" => c.thinking = !c.thinking,
            _ if action.starts_with("size") => {
                let n = itemIndex(action, 4);
                if !(0..8).contains(&n) {
                    return;
                }
                c.input[if n < 4 { 3 } else { 4 }] =
                    ((if n < 4 { 32768 } else { 8192 }) << (n % 4)).to_string();
                if c.error {
                    c.note("", false);
                }
            }
            "save" | "list" | "test" => return self.providerRequest(action),
            _ => {}
        }
        let c = &mut self.cfg.provider;
        if !c.pending.is_empty() {
            self.cfg.providerId += 1;
            c.pending.clear();
            c.note("", false);
        }
    }
}

#[cfg(test)]
mod memory_center_tests {
    use super::*;

    #[test]
    fn typing_invalidates_discard_and_submitted_memory_cannot_change_in_flight() {
        let mut m = Model::default();
        m.sheet = "model".into();
        m.cfg.provider.loaded = true;
        m.cfg.provider.memoryPage = true;
        m.cfg.provider.notes = vec![(14, "约定一".into()), (15, "约定二".into())];
        m.providerAction("memoItem0");
        assert!(m.editingProvider());
        m.cfg.provider.input[6] = "改一".into();
        m.providerChanged();
        m.providerAction("esc");
        assert_eq!(m.cfg.provider.memoConfirm, -2);
        m.cfg.provider.input[6].push('二');
        m.providerChanged();
        assert_eq!(m.cfg.provider.memoConfirm, 0);
        m.providerAction("esc");
        assert!(m.cfg.provider.memoryPage);
        m.providerAction("memoSave");
        m.providerFocus(6);
        assert!(!m.editingProvider() && m.cfg.provider.memoryBusy);
        m.providerAction("memoItem1");
        assert_eq!(m.cfg.provider.memoEdit, 14);
        assert!(m.memoryMessage(&json!({"op":"remember","error":"写入失败"})));
        m.providerFocus(6);
        assert!(m.editingProvider());
        assert_eq!(m.cfg.provider.input[6], "改一二");
        m.providerAction("esc");
        assert!(m.cfg.provider.memoryPage);
        m.providerAction("esc");
        assert!(!m.cfg.provider.memoryPage && m.cfg.provider.input[6].is_empty());
        COMMANDS.with_borrow_mut(VecDeque::clear);
    }
}
