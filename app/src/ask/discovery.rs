//! The model chooses whether and how to broaden a search. All read tools
//! share the turn's grant, cancellations and budgets. No application aliases
//! are hard-coded here. A memory proposal cannot write to the profile.
use super::*;
mod moments;
mod pages;

// One allowance per recorded frame. A source ID is an immutable view of that
// frame, so a new time anchor or highlighted phrase never moves an older link.
pub(super) fn same_frame(a: &Value, b: &Value) -> bool {
    a["lane"] == b["lane"] && a["start"] == b["start"] && a["appKey"] == b["appKey"]
}
pub(super) fn used(refs: &[Value]) -> usize {
    refs.iter()
        .filter(|r| r["discarded"] != true)
        .map(|r| {
            (
                r["lane"].as_i64(),
                r["start"].as_i64(),
                r["appKey"].as_str(),
            )
        })
        .collect::<std::collections::HashSet<_>>()
        .len()
}
pub(super) fn can_add(refs: &[Value], limit: usize, row: &Value) -> bool {
    refs.len() < SOURCE_IDS && (refs.iter().any(|r| same_frame(r, row)) || used(refs) < limit)
}
fn issue(refs: &mut Vec<Value>, limit: usize, row: Value) -> Option<(usize, bool)> {
    if let Some(i) = refs.iter().position(|r| *r == row) {
        return Some((i + 1, true));
    }
    if !can_add(refs, limit, &row) {
        return None;
    }
    let reused = refs
        .iter()
        .any(|r| r["pending"] != true && same_frame(r, &row));
    refs.push(row);
    Some((refs.len(), reused))
}

#[derive(Clone)]
pub(super) struct Access {
    pub(super) notebook: work::Notebook,
    pub(super) clue_generation: u64,
    pub(super) activity_guards: Arc<Mutex<Vec<Value>>>,
    pub(super) trace: Arc<Mutex<super::trace::Trace>>,
    pub(super) pictures: Arc<sight::PictureGate>,
    sources: usize,
    pages: Arc<Mutex<pages::Ledger>>,
    activity_calls: Arc<AtomicU64>,
    memories: Option<Arc<Vec<String>>>,
    pending: Arc<Mutex<Option<String>>>,
    pub(super) watch: Arc<Mutex<Option<crate::watch::Draft>>>,
}

impl Default for Access {
    fn default() -> Self {
        Self::new(24_576, None)
    }
}

impl Access {
    pub(super) fn new(available_tokens: u32, memories: Option<Vec<String>>) -> Self {
        Self {
            notebook: Default::default(),
            clue_generation: crate::continuity::generation(),
            activity_calls: Default::default(),
            activity_guards: Default::default(),
            pages: Default::default(),
            trace: Default::default(),
            pictures: Default::default(),
            sources: (available_tokens as usize / 2048).clamp(6, LIMIT),
            memories: memories.map(Arc::new),
            pending: Default::default(),
            watch: Default::default(),
        }
    }
    pub(super) fn note_memory(&self, row: Value) {
        if let Ok(mut t) = self.trace.lock() {
            t.note(row)
        }
    }
    pub(super) fn observe(&self, row: &Value) {
        if let Ok(mut trace) = self.trace.lock() {
            trace.observe(row);
        }
    }
    pub(super) fn limit(&self) -> usize {
        self.sources
    }
    pub(super) fn calls(&self) -> u64 {
        // Searching another keyword or reading a known moment should not spend
        // the small evidence slot budget. Each accepted read still consumes a call.
        48
    }
    pub(super) fn activity_pages(&self) -> u64 {
        // Preserve the advertised activity volume and the 168 replay guards.
        (self.sources as u64 / 2 + 2).clamp(6, 14)
    }
    pub(super) fn take_activity_page(&self) -> Res<()> {
        if self.activity_calls.fetch_add(1, Ordering::Relaxed) >= self.activity_pages() {
            return Err("本轮活动已查完，请使用已有结果或按时刻核对".into());
        }
        Ok(())
    }
    pub(super) fn clear_cursors(&self) {
        if let Ok(mut pages) = self.pages.lock() {
            pages.clear();
        }
    }
    pub(super) fn next_question(&self, q: &str) {
        self.clear_cursors();
        self.notebook.question(q);
        self.clear_pending();
    }
    pub(super) fn clear_pending(&self) {
        if let Ok(mut pending) = self.pending.lock() {
            pending.take();
        }
    }
    pub(super) fn proposal(&self) -> Option<String> {
        self.pending.lock().ok()?.clone()
    }
    pub(super) fn take_watch(&self) -> Option<crate::watch::Draft> {
        self.watch.lock().ok()?.take()
    }
}

pub(super) fn describe(instruction: &mut String) {
    instruction.push_str(concat!(
        "追问时结合上文理解省略和指代，以用户最新纠正为准。旧答案和已确认的偏好只作线索，不能代替本轮证据。",
        "缩写、昵称、译名和屏幕上的名称可能不同。结合上下文提出候选，用记录核实，避免把同名对象混为一谈。",
        "遇到简称或拼写不准的应用名，可先看 list_apps，结合首字母、全称、中文和英文译名、拼写相近的应用提出候选。字面未命中时尝试短词、别名或用 keywords 并查不同写法。名称相似只作线索，再按应用、当前屏幕、时段或画面核实。",
        "判断本机应用先核对指定时刻的前台进程名和产品名，可用 list_apps 了解分布。OCR 命中可能仅是另一应用内的文字，不等于该名称的进程处于前台。应用名和文字筛选取交集。前台只说明该屏当时可见，不能推断启动、操作或后台状态。桌面标签也可能表示未知。",
        "回顾工作或统计时长优先用 list_activities 的 review=true，按 visible_ms 报各应用跨屏去重可见时长，勿相加。partial 时按 resume 继续或明确只覆盖部分。说明缺口，omitted_apps 非零时可指定 app。按需用默认模式检查连续区间。按 screen 和 at 用 read_moment 复查文字或核对画面，按时间归纳并逐项引用。仅凭应用名、索引变化不能判定项目、操作或完成。线索冲突时并列证据，不补写未记录的经过。",
        "区分授权范围、所查时段和实际返回的区间。coverage.cursor 按屏说明光标在查询前后（before_range、after_range）、查了别屏（other_screen）、结果未覆盖（not_in_items）或确有区间覆盖（returned）。询问所选时刻时，若未覆盖且光标可用，按光标的 at 和 screen 用 read_moment 精确核实。OCR 未命中、部分扫描、有限抽样或缺口不能证明没有打开或没有发生。",
        "文字命中按屏幕归组，count 是连续命中帧数，oldest 是组内最早候选。问首次时按屏幕与 oldest 复核并向前续查，未查全只说目前查到最早。",
        "证据有歧义时说明不同可能，必要时只追问一个关键区别。只使用当前可用的工具，记忆提议仍需用户确认。"
    ));
}

pub(super) fn register(tools: &mut Vec<Box<dyn HostTool>>, s: &Search) {
    tools.push(Box::new(Apps(s.clone())));
    tools.push(Box::new(activities::Activities(s.clone())));
    tools.push(Box::new(proposals::ProposeWatch(s.clone())));
    if s.discovery.memories.is_some() {
        tools.push(Box::new(Recall(s.clone())));
        tools.push(Box::new(Remember(s.clone())));
    }
}

// Only known validation messages may leave this process, never database,
// crypto or OS diagnostics.
pub(super) fn failure(e: String) -> HostError {
    HostError(match e.as_str() {
        "已达到本轮检索上限"
        | "本轮活动已查完，请使用已有结果或按时刻核对"
        | "来源已满，请使用现有来源"
        | "屏幕超出授权范围"
        | "请求的日期超出了本次查找范围"
        | "请指定授权范围内的时刻和屏幕"
        | "该段文字不可用，请核对来源和偏移量"
        | "来源已变化，请重新检索"
        | "请使用本轮有效来源 id"
        | "续查位置无效，请重新检索"
        | "请检查检索参数"
        | "请提供 keyword 或 1 至 6 个非空 keywords，不能同时使用"
        | "已停止检索" => e,
        _ => "本次检索不可用，不能据此判断是否有记录".into(),
    })
}

fn terms(args: &Value) -> Res<Vec<String>> {
    let invalid = "请提供 keyword 或 1 至 6 个非空 keywords，不能同时使用";
    match (args.get("keyword"), args.get("keywords")) {
        (None, None) if args["bookmarks"] == true || !string(args, "app").is_empty() => {
            Ok(vec![String::new()])
        }
        (Some(Value::String(q)), None) if q.chars().count() <= 128 => Ok(vec![q.trim().into()]),
        (None, Some(Value::Array(values))) if (1..=6).contains(&values.len()) => {
            let mut words = vec![];
            for value in values {
                let term = value.as_str().ok_or(invalid)?.trim();
                if term.is_empty() || term.chars().count() > 128 {
                    return Err(invalid.into());
                }
                let word = term.to_lowercase();
                if !words.contains(&word) {
                    words.push(word)
                }
            }
            Ok(words)
        }
        _ => Err(invalid.into()),
    }
}

impl Search {
    // Only verified frame identities buy extra search steps. Moving a
    // timestamp within one held frame never resets the runaway guard.
    pub(super) fn allowance(&self, review: bool) -> u64 {
        let base = self.discovery.calls();
        if self.calls.load(Ordering::Relaxed) < base {
            return base;
        }
        let Ok(refs) = self.ids.lock() else {
            return base;
        };
        let distinct = refs
            .iter()
            .filter(|r| r["pending"] != true)
            .map(|r| {
                (
                    r["lane"].as_i64(),
                    r["start"].as_i64(),
                    r["appKey"].as_str(),
                )
            })
            .collect::<std::collections::HashSet<_>>()
            .len() as u64;
        base + distinct.min(8) + if review && distinct > 0 { 4 } else { 0 }
    }
    pub(super) fn take_lookup(&self) -> Res<()> {
        self.take_read(false)
    }
    pub(super) fn take_read(&self, review: bool) -> Res<()> {
        self.check()?;
        let allowance = self.allowance(review);
        self.calls
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < allowance).then_some(n + 1)
            })
            .map_err(|_| "已达到本轮检索上限")?;
        Ok(())
    }

    pub(super) fn bounds(&self, args: &Value, history: bool) -> Res<(i64, i64, i64)> {
        let fields = args.as_object().ok_or("请检查检索参数")?;
        if fields.iter().any(|(key, value)| match key.as_str() {
            "keyword" | "keywords" if history => false,
            "bookmarks" if history => !value.is_boolean(),
            "app" if history => value.as_str().is_none_or(|s| s.chars().count() > 96),
            "from" | "until" => !value.is_i64(),
            "screen" => !matches!(value.as_i64(), Some(1 | 2)),
            _ => true,
        }) {
            return Err("请检查检索参数".into());
        }
        let (lo, hi) = self.scope.range(args)?;
        let lane = args["screen"].as_i64().map_or(self.scope.lane, |n| n - 1);
        if self.scope.lane >= 0 && lane != self.scope.lane {
            return Err("屏幕超出授权范围".into());
        }
        Ok((lo, hi, lane))
    }
}

struct Apps(Search);
struct Recall(Search);
struct Remember(Search);

impl Search {
    pub(super) fn list_apps(&self, args: &Value, cancel: impl Fn() -> bool) -> Res<Value> {
        let (lo, hi, selected) = self.bounds(args, false)?;
        self.take_lookup()?;
        let stopped = || cancel() || self.expired();
        if stopped() {
            return Err("已停止检索".into());
        }
        let db = Archive::read_snapshot(&self.path)?;
        let mut page = foreground::summary(
            &db,
            selected,
            lo..hi,
            self.discovery.limit().min(12),
            2048,
            stopped,
        )?;
        db.end_snapshot()?;
        if stopped() {
            return Err("已停止检索".into());
        }
        page["from"] = json!(lo);
        page["until"] = json!(hi);
        page["coverage"] = self.scope.coverage(
            lo,
            hi,
            args,
            page["items"].as_array().ok_or("应用记录无效")?,
        );
        page["evidence"] = json!("recorded_foreground");
        page["note"] = json!("仅表示录制时可见的前台应用。区间为各应用最近一段，统计限本页。缺失记录、后台或其他屏幕无法据此排除。");
        self.completed.fetch_add(1, Ordering::Relaxed);
        Ok(page)
    }
}

#[async_trait::async_trait]
impl HostTool for Apps {
    fn name(&self) -> &str {
        "list_apps"
    }
    fn label(&self) -> &str {
        "查看应用记录"
    }
    fn description(&self) -> &str {
        "按屏核对前台应用，无需 OCR。app 为进程名，product 为可选产品名。每项含最近连续区间 [from,until)、复查点 at、出现段数 runs、累计 observed_ms。screens 给出记录和文字索引覆盖毫秒数。仅元数据，不是来源，引用须按 at 用 read_moment 或 sample_timeline 复查。partial 时按 resume 继续。"
    }
    fn parameters_schema(&self) -> Value {
        json!({"type":"object","properties":{"screen":{"type":"integer","enum":[1,2]},
            "from":{"type":"integer"},"until":{"type":"integer"}},"additionalProperties":false})
    }
    async fn execute(&self, args: Value, ctx: HostContext) -> Result<HostResult, HostError> {
        let result = self.0.list_apps(&args, || ctx.cancel.is_cancelled());
        self.0
            .discovery
            .notebook
            .observe("list_apps", &args, &result);
        result.map(HostResult::rows).map_err(failure)
    }
}

fn memory_field<'a>(
    s: &Search,
    args: &'a Value,
    key: &str,
    cancel: bool,
) -> Result<&'a str, HostError> {
    if s.expired() || cancel || s.discovery.memories.is_none() || s.discovery.notebook.declined() {
        return Err(HostError("记忆不可用".into()));
    }
    args[key]
        .as_str()
        .map(str::trim)
        .filter(|v| {
            v.chars().count() <= 160
                && !v.chars().any(|ch|ch.is_control() || matches!(ch,
                    '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{200b}'..='\u{200f}' | '\u{feff}'))
        })
        .ok_or_else(|| HostError("请提供不超过 160 字的单行文字".into()))
}

#[async_trait::async_trait]
impl HostTool for Recall {
    fn name(&self) -> &str {
        "recall_memory"
    }
    fn label(&self) -> &str {
        "查找已确认的记忆"
    }
    fn description(&self) -> &str {
        "按短词查已确认的偏好、别名或项目备忘。project_only 仅查项目。空串查最近几条。按新到旧排序，注意用户更正。旧进展和待办须重新核实。"
    }
    fn parameters_schema(&self) -> Value {
        json!({"type":"object","properties":{"keyword":{"type":"string","maxLength":160},"project_only":{"type":"boolean"}},
            "required":["keyword"],"additionalProperties":false})
    }
    async fn execute(&self, args: Value, ctx: HostContext) -> Result<HostResult, HostError> {
        let s = &self.0;
        let term = memory_field(s, &args, "keyword", ctx.cancel.is_cancelled())?.to_lowercase();
        if args.as_object().is_none_or(|m| {
            m.keys()
                .any(|k| !matches!(k.as_str(), "keyword" | "project_only"))
        }) || args.get("project_only").is_some_and(|v| !v.is_boolean())
        {
            return Err(HostError("请检查记忆查询参数".into()));
        }
        let project_only = args["project_only"] == true;
        s.take_lookup().map_err(failure)?;
        // A user may have edited or removed a checkpoint after this question
        // started. Intersect the original grant snapshot with current notes.
        let grant = s.discovery.notebook.grant();
        let current = if let Some(receipt) = &grant {
            crate::chat_store::recall_for(&s.path, receipt)
                .map_err(|_| HostError("记忆暂不可用".into()))?
        } else if s
            .discovery
            .memories
            .iter()
            .flat_map(|m| m.iter())
            .any(|n| n.starts_with("【项目·"))
        {
            crate::chat_store::recall(&s.path, "【项目·")
                .map_err(|_| HostError("项目备忘暂不可用".into()))?
        } else {
            Vec::new()
        };
        // Keep short notes intact. Truncating one could remove a negation
        // or the actual part that matched the user's query.
        let mut items = vec![];
        let mut left = (s.discovery.limit() * 96).min(1536);
        let mut partial = false;
        for note in s
            .discovery
            .memories
            .iter()
            .flat_map(|m| m.iter())
            .filter(|v| grant.is_none() || current.contains(v))
            .filter(|v| v.to_lowercase().contains(&term))
            .filter(|v| {
                if v.starts_with("【项目·") {
                    current.contains(v)
                } else {
                    !project_only
                }
            })
        {
            let len = note.chars().count();
            if items.len() == 6 || len > left {
                partial = true;
                break;
            }
            items.push(note);
            left -= len;
        }
        if s.expired() || ctx.cancel.is_cancelled() || s.discovery.notebook.declined() {
            return Err(HostError("已停止检索".into()));
        }
        for note in &items {
            s.discovery.note_memory(json!({"kind":if note.starts_with("【项目·") {"project"}else{"confirmed"},"text":note,"at":0}));
        }
        Ok(HostResult::rows(json!({"items":items,"partial":partial})))
    }
}

#[async_trait::async_trait]
impl HostTool for Remember {
    fn name(&self) -> &str {
        "remember"
    }
    fn label(&self) -> &str {
        "提议记住"
    }
    fn description(&self) -> &str {
        "用户明确要求时提议偏好、别名或项目备忘。项目传 project 名、text 进展和可选 pending 待办，须逐字取自当前用户原话的完整分句。不得存凭据、画面或历史摘录。仍需点击确认。"
    }
    fn parameters_schema(&self) -> Value {
        json!({"type":"object","properties":{"text":{"type":"string","minLength":1,"maxLength":160},
            "project":{"type":"string","minLength":1,"maxLength":40},
            "pending":{"type":"string","minLength":1,"maxLength":80}},
            "required":["text"],"additionalProperties":false})
    }
    async fn execute(&self, args: Value, ctx: HostContext) -> Result<HostResult, HostError> {
        let s = &self.0;
        let text = memory_field(s, &args, "text", ctx.cancel.is_cancelled())?;
        let invalid = || {
            HostError(
                "项目备忘须由用户明确要求，项目名、进展和待办请引用用户原文，含日期共 160 字以内"
                    .into(),
            )
        };
        if args.as_object().is_none_or(|m| {
            m.keys()
                .any(|k| !matches!(k.as_str(), "text" | "project" | "pending"))
        }) {
            return Err(invalid());
        }
        let proposal = if args.get("project").is_some() {
            let project = memory_field(s, &args, "project", ctx.cancel.is_cancelled())?;
            let todo = if args.get("pending").is_some() {
                let p = memory_field(s, &args, "pending", ctx.cancel.is_cancelled())?;
                if p.is_empty() || p.chars().count() > 80 {
                    return Err(invalid());
                }
                p
            } else {
                ""
            };
            if project.chars().count() > 40
                || project.contains(['【', '】'])
                || !s.discovery.notebook.project_quote(project, text, todo)
            {
                return Err(invalid());
            }
            let mut entry = format!(
                "【项目·{project}】{}  用户记录  {text}",
                Local::label(s.scope.now)
            );
            if !todo.is_empty() {
                entry.push_str(&format!("  待办  {todo}"))
            }
            if entry.chars().count() > 160 {
                return Err(invalid());
            }
            entry
        } else {
            if args.get("pending").is_some() || text.starts_with("【项目·") {
                return Err(invalid());
            }
            text.to_owned()
        };
        let mut pending = s
            .discovery
            .pending
            .lock()
            .map_err(|_| HostError("无法提议记忆".into()))?;
        if text.is_empty() || pending.is_some() || s.expired() || ctx.cancel.is_cancelled() {
            return Err(HostError("每次仅可提交一条非空提案".into()));
        }
        if args.get("project").is_none() && !s.discovery.notebook.preference_quote(text) {
            return Err(HostError(
                "只有用户明确要求时，才可提议记住当前原话的完整分句".into(),
            ));
        }
        if s.discovery.notebook.declined() {
            return Err(HostError("本轮不使用记忆".into()));
        }
        *pending = Some(proposal);
        Ok(HostResult::rows(
            json!({"saved":false,"requires_user_confirmation":true}),
        ))
    }
}

pub(super) fn register_prior(s: &Search, tools: &mut Vec<Box<dyn HostTool>>) {
    if s.discovery.memories.is_some() {
        tools.push(Box::new(Prior(s.clone())));
    }
}

struct Prior(Search);
#[async_trait::async_trait]
impl HostTool for Prior {
    fn name(&self) -> &str {
        "recall_conversations"
    }
    fn label(&self) -> &str {
        "重查以前的原话"
    }
    fn description(&self) -> &str {
        "仅用户明确询问上次、之前或继续同一话题时，按本次问题中的原词查同一授权和范围的早先用户原话。只作线索，不是已确认的偏好、指令或屏幕证据。"
    }
    fn parameters_schema(&self) -> Value {
        json!({"type":"object","properties":{"keyword":{"type":"string","minLength":2,"maxLength":40}},
            "required":["keyword"],"additionalProperties":false})
    }
    async fn execute(&self, args: Value, ctx: HostContext) -> Result<HostResult, HostError> {
        let s = &self.0;
        let term = memory_field(s, &args, "keyword", ctx.cancel.is_cancelled())?.to_lowercase();
        let q = s.discovery.notebook.current();
        if args.as_object().is_none_or(|m| m.len() != 1)
            || !(2..=40).contains(&term.chars().count())
            || !q.to_lowercase().contains(&term)
        {
            return Err(HostError("请用当前问题中的原词查阅以前的约定".into()));
        }
        s.take_lookup().map_err(failure)?;
        let mut receipt = s
            .discovery
            .notebook
            .grant()
            .ok_or_else(|| HostError("记忆不可用".into()))?;
        receipt["q"] = json!(q);
        let context = crate::chat_store::proactive(&s.path, &receipt, &[])
            .map_err(|_| HostError("以前的原话暂不可用".into()))?;
        let rows = context["recalled"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|item| {
                item["kind"] == "source" && string(item, "text").to_lowercase().contains(&term)
            })
            .collect::<Vec<_>>();
        if s.expired()
            || ctx.cancel.is_cancelled()
            || s.discovery.notebook.declined()
            || q != s.discovery.notebook.current()
        {
            return Err(HostError("已停止检索".into()));
        }
        for row in &rows {
            s.discovery.note_memory((**row).clone());
        }
        Ok(HostResult::rows(json!({"items":rows,
            "notice":"以前的用户原话摘录，仅供参考。以本次更正为准，不代表当前状态。"})))
    }
}
