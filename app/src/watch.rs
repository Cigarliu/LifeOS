//! Proposal, consent and shadow results. This module has no chat runtime,
//! notifications, general-purpose tool runner or capability to change capture.
mod evaluate;
mod provider;
mod service;
#[cfg(windows)]
pub(crate) use provider::{DEFAULT_ENDPOINT, DEFAULT_MODEL};
pub(crate) const SELF_HOSTED_MODEL: &str = "d1-2b";
#[cfg(windows)]
pub(crate) use service::revoke;
#[cfg(any(test, all(windows, feature = "acceptance")))]
pub(crate) mod report;
#[cfg(test)]
mod tests;
use crate::archive::Archive;
use lifeos::Res;
use provider::DecisionProvider;
pub(crate) use provider::{Jev, Judgment};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
pub(crate) use service::Watch;
const DAY: i64 = 86_400_000;
const MAX_RULES: usize = 32;
const MAX_HITS: usize = 64;
const LEASE: i64 = 30 * DAY;

// A recommendation is never a grant. Missing on drafts from older versions.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Evidence {
    Text,
    Auto,
    Visual,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Draft {
    pub title: String,
    pub question: String,
    pub app: String,
    pub cooldown_minutes: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<Evidence>,
}
fn unsafe_label(c: char) -> bool {
    c.is_control()
        || matches!(c,'\u{2028}'|'\u{2029}'|'\u{200b}'..='\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
}

impl Draft {
    pub(crate) fn validate(&self) -> Res<()> {
        for (s, limit, empty) in [
            (&self.title, 40, false),
            (&self.question, 240, false),
            (&self.app, 80, true),
        ] {
            if (!empty && s.trim().is_empty())
                || s.trim() != s
                || s.chars().count() > limit
                || s.chars().any(unsafe_label)
            {
                return Err("请使用简明的单行标题、问题和应用名".into());
            }
        }
        if self.app.contains(['/', '\\', ':', '*', '?'])
            || !(1..=1440).contains(&self.cooldown_minutes)
        {
            return Err("应用名或冷却时间无效".into());
        }
        Ok(())
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
struct Settings {
    base: String,
    model: String,
    key: String,
    text: bool,
    images: bool,
    #[serde(default)]
    direct: bool,
    // These grants are independent of the background scheduler and its rules.
    #[serde(default)]
    ask: bool,
    #[serde(default)]
    ask_images: bool,
    #[serde(default)]
    memory_remote: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            base: provider::DEFAULT_ENDPOINT.into(),
            model: provider::DEFAULT_MODEL.into(),
            key: String::new(),
            text: false,
            images: false,
            direct: false,
            ask: false,
            ask_images: false,
            memory_remote: false,
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Status {
    Draft,
    Enabled,
    Paused,
}
#[derive(Clone, Serialize, Deserialize)]
struct Rule {
    id: u64,
    state: Status,
    draft: Draft,
    since: i64,
    images: bool,
    #[serde(default)]
    direct: bool,
    last_hit: [i64; 2],
}
// The Windows sampler stores the file stem. An optional executable
// extension in a proposal must not turn exact matching into a substring.
fn same_process(filter: &str, stem: &str) -> bool {
    if stem.is_empty() {
        return false;
    }
    if filter.eq_ignore_ascii_case(stem) {
        return true;
    }
    filter.rsplit_once('.').is_some_and(|(name, ext)| {
        ext.eq_ignore_ascii_case("exe") && name.eq_ignore_ascii_case(stem)
    })
}
impl Rule {
    fn active(&self, now: i64) -> bool {
        self.state == Status::Enabled
            && self.since > 0
            && (self.since..self.since.saturating_add(LEASE)).contains(&now)
    }
    fn pause(&mut self) {
        if self.state == Status::Enabled {
            self.state = Status::Paused;
        }
        self.images = false;
        self.direct = false;
    }
    fn eligible(&self, lane: usize, now: i64, app: &str) -> bool {
        let last = self.last_hit[lane];
        self.active(now)
            && (last == 0
                || now.saturating_sub(last) >= i64::from(self.draft.cooldown_minutes) * 60_000)
            && (self.draft.app.is_empty() || same_process(&self.draft.app, app))
    }
}
#[derive(Clone, Serialize, Deserialize)]
struct Hit {
    #[serde(default)]
    unread: bool,
    id: u64,
    policy_id: u64,
    at: i64,
    lane: i64,
    app: String,
    feedback: String,
    visual: bool,
}
#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Book {
    #[serde(default)]
    stats: Usage,
    service: Settings,
    next: u64,
    policies: Vec<Rule>,
    hits: Vec<Hit>,
    checks: u64,
    unknown: u64,
}
#[derive(Default, Clone, Serialize, Deserialize)]
struct Usage {
    batches: u64,
    #[serde(default)]
    per_display: [u64; 2],
    visual: u64,
    failures: u64,
    dedup: u64,
    saved_ms: Vec<u32>,
}
pub(crate) fn pause_restored(db: &Archive) -> Res<()> {
    if db.watch_read()?.is_some() {
        let mut book = Book::load(db)?;
        book.service = Settings::default();
        for p in &mut book.policies {
            p.pause();
        }
        book.store(db)?;
    }
    Ok(())
}

impl Book {
    fn load(db: &Archive) -> Res<Self> {
        let Some(body) = db.watch_read()? else {
            return Ok(Self::default());
        };
        let book: Self = serde_json::from_slice(&body).map_err(|_| "关注数据格式异常")?;
        if book.policies.len() > MAX_RULES
            || book.hits.len() > MAX_HITS
            || book
                .policies
                .iter()
                .any(|p| p.draft.validate().is_err() || p.id == 0 || p.id > book.next)
            || book.hits.iter().any(|h| !(0..=1).contains(&h.lane))
        {
            return Err("关注数据验证失败".into());
        }
        if book.service.text || book.service.ask || book.service.memory_remote {
            book.service.provider()?;
        }
        Ok(book)
    }
    fn store(&self, db: &Archive) -> Res<()> {
        db.watch_write(&serde_json::to_vec(self).map_err(|_| "无法保存关注设置")?)
    }
    fn clean(&mut self, now: i64) {
        for p in &mut self.policies {
            if !p.active(now) {
                p.pause();
            }
        }
        self.hits
            .retain(|h| h.at <= now && h.at > now.saturating_sub(7 * DAY));
        self.hits.truncate(MAX_HITS);
    }
    fn can_run(&self, now: i64) -> bool {
        self.service.text && self.policies.iter().any(|p| p.active(now))
    }
    fn propose(&mut self, draft: Draft) -> Res<()> {
        draft.validate()?;
        if self.policies.iter().any(|p| {
            p.draft.question == draft.question && p.draft.app.eq_ignore_ascii_case(&draft.app)
        }) {
            return Err("已有相同的关注问题".into());
        }
        if self.policies.len() >= MAX_RULES {
            return Err("关注规则已满，请先删除不需要的规则".into());
        }
        self.next = self.next.checked_add(1).ok_or("编号耗尽")?;
        self.policies.insert(
            0,
            Rule {
                id: self.next,
                state: Status::Draft,
                draft,
                since: 0,
                images: false,
                direct: false,
                last_hit: [0; 2],
            },
        );
        Ok(())
    }
    fn edit(&mut self, v: &Value, now: i64) -> Res<&'static str> {
        let id = v["id"].as_u64().unwrap_or_default();
        let verb = v["action"].as_str().ok_or("缺少操作类型")?;
        match verb {
            "save" => {
                let old = &self.service;
                let (base, model, key) = old.credentials(v)?;
                let changed = base != old.base || model != old.model || key != old.key;
                let clear = changed && (old.ask || old.ask_images || old.memory_remote);
                let text = v["allowText"].as_bool().ok_or("请确认文字权限")?;
                let images = text && v["allowImages"] == true;
                let direct = images && v["allowDirect"] == true;
                let ask = !clear && v["allowAsk"] == true;
                let s = Settings {
                    base,
                    model,
                    key,
                    text,
                    images,
                    direct,
                    ask,
                    ask_images: ask && v["allowAskImages"] == true,
                    memory_remote: !clear && v["allowMemory"] == true,
                };
                if s.text || s.ask || s.memory_remote || !s.key.is_empty() {
                    s.provider()?;
                } else if s.base.len() > 1024
                    || s.model.len() > 128
                    || s.base.contains(['?', '#', '@'])
                {
                    return Err("地址或模型无效".into());
                }
                if &s == old {
                    return Ok("服务设置未变更");
                }
                let pause = changed || (text, images, direct) != (old.text, old.images, old.direct);
                self.service = s;
                if pause {
                    for p in &mut self.policies {
                        p.pause();
                    }
                }
                Ok(if clear {
                    "服务已更换，请重新确认聊天判断、记忆分类和关注规则的授权"
                } else if pause && !self.policies.is_empty() {
                    "服务已保存，原有规则需重新确认"
                } else {
                    "服务已保存"
                })
            }
            "enable" | "pause" | "delete" => {
                let pos = self
                    .policies
                    .iter()
                    .position(|p| p.id == id)
                    .ok_or("找不到该规则")?;
                if verb == "delete" {
                    self.policies.remove(pos);
                    self.hits.retain(|h| h.policy_id != id);
                    return Ok("已删除规则及相关命中");
                }
                if verb == "enable"
                    && self.policies[pos].state != Status::Enabled
                    && self.policies.iter().filter(|r| r.active(now)).count() >= 10
                {
                    return Err("后台验证一次最多启用 10 条，请先暂停其他规则".into());
                }
                let p = &mut self.policies[pos];
                if verb == "pause" {
                    p.pause();
                    return Ok("已暂停该规则");
                }
                if !self.service.text {
                    return Err("请先配置服务并允许发送文字".into());
                }
                self.service.provider()?;
                if v["images"] == true && !self.service.images {
                    return Err("服务未获图片权限".into());
                }
                let direct = v["direct"] == true;
                if direct && (v["images"] != true || !self.service.direct) {
                    return Err("请先在服务和规则中明确允许每次附图".into());
                }
                p.images = v["images"] == true;
                p.direct = direct;
                p.state = Status::Enabled;
                p.since = now;
                p.last_hit = [0; 2];
                Ok("已开启后台验证，30 天内有效")
            }
            "read" | "readAll" => {
                if !self.hits.iter().any(|h| h.id == id) {
                    return Err("命中记录已失效".into());
                }
                for hit in &mut self.hits {
                    if hit.id == id || (verb == "readAll" && hit.id <= id) {
                        hit.unread = false;
                    }
                }
                Ok("已标记为已读")
            }
            "feedback" => {
                let val = v["feedback"]
                    .as_str()
                    .filter(|f| matches!(*f, "correct" | "incorrect"))
                    .ok_or("标记无效")?;
                let h = self
                    .hits
                    .iter_mut()
                    .find(|h| h.id == id)
                    .ok_or("记录已失效")?;
                h.feedback = val.to_owned();
                h.unread = false;
                Ok("反馈已保存在本机")
            }
            _ => Err("未知关注操作".into()),
        }
    }
    fn view(&self, status: &str) -> Value {
        let policies: Vec<_> = self
            .policies
            .iter()
            .map(|p| {
                json!({"id":p.id,"title":p.draft.title,
     "question":p.draft.question,"app":p.draft.app,"cooldown_minutes":p.draft.cooldown_minutes,
     "state":p.state,"images":p.images,"direct":p.direct,"evidence":p.draft.evidence,"expires":p.since.saturating_add(LEASE)})
            })
            .collect();
        let hits:Vec<_>=self.hits.iter().filter_map(|h|{
       let p=self.policies.iter().find(|p|p.id==h.policy_id)?;
       Some(json!({"id":h.id,"unread":h.unread,"policy_id":p.id,"title":p.draft.title,"at":h.at,"lane":h.lane,
       "app":h.app,"reason":if h.visual {"画面判断命中"}else{"文字与应用命中"},"feedback":h.feedback}))
    }).collect();
        json!({"base":self.service.base,"model":self.service.model,"hasKey":!self.service.key.is_empty(),
       "allowAsk":self.service.ask,"allowAskImages":self.service.ask && self.service.ask_images,"allowMemory":self.service.memory_remote,
       "allowText":self.service.text,"allowImages":self.service.images,"allowDirect":self.service.direct,"policies":policies,"hits":hits,
       "status":status,"checks":self.checks,"unknown":self.unknown})
    }
}
impl Settings {
    fn credentials(&self, v: &Value) -> Res<(String, String, String)> {
        let base = v["base"].as_str().ok_or("请设置服务地址")?.trim();
        let model = v["model"].as_str().ok_or("请填写模型")?.trim();
        let mut key = v["key"].as_str().unwrap_or("");
        if v["clearKey"] == true {
            key = "";
        } else if key.is_empty() && base == self.base {
            key = &self.key;
        }
        Ok((base.into(), model.into(), key.into()))
    }
    fn provider(&self) -> Res<Jev> {
        Jev::new(&self.base, &self.model, &self.key)
    }
}

// This projection deliberately contains no background evidence or rule state.
// Re-read it at the send boundary to detect revocation or credential rotation.
#[derive(Clone)]
pub(crate) struct DecisionService {
    pub client: std::sync::Arc<Jev>,
    pub images: bool,
}
impl DecisionService {
    pub(crate) fn image_turn(v: &Value) -> bool {
        v["selection"].is_null()
            && ["textOnly", "image"]
                .iter()
                .all(|field| v.get(field).is_none_or(|value| value == false))
    }
}
pub(crate) fn decision_service(db: &Archive) -> Res<Option<DecisionService>> {
    let s = Book::load(db)?.service;
    if !s.ask {
        return Ok(None);
    }
    Ok(Some(DecisionService {
        client: std::sync::Arc::new(s.provider()?),
        images: s.ask_images,
    }))
}
