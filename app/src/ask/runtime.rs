//! Host-facing engine contract. Every framework receives the same scoped
//! request, capability set and cancellation signal. No framework message,
//! callback, or provider type crosses this API. No dynamic loading required.
use super::{sight::Eyes, tools::HostTool, Endpoint, Res, Search, Value};

#[derive(Clone)]
pub(super) struct Exchange {
    pub supplements: Vec<String>,
    pub issued: u64,
    pub question: String,
    // Empty when scope permits only the user's own words. Do not fabricate
    // an assistant message or expose tool metadata for that exchange.
    pub answer: String,
}

// Deliberately no source IDs, seek target or saved-memory commands.
// Adapters can return prose. Only the host can validate its references.
pub(super) struct Answer {
    pub generation: Generation,
    pub text: String,
    pub activity: Vec<String>,
    pub truncated: bool,
    pub used: u64,
    pub reported: bool,
    pub turns: usize,
    pub questions: usize,
    pub compacted: bool,
}

// One user question, possibly spanning multiple assistant/tool steps.
// A zero count explicitly clears a discarded draft after a provider retry.
#[derive(Clone, Copy, Default)]
pub(super) struct Generation {
    pub tokens: u64,
    pub estimated: bool,
    pub per_second: Option<f64>,
}
impl Generation {
    pub fn attach(&self, out: &mut Value) {
        out["outputTokens"] = self.tokens.into();
        out["outputEstimated"] = self.estimated.into();
        if let Some(rate) = self.per_second {
            out["tokensPerSecond"] = rate.into();
        }
    }
}

// Text, scoped tool calls, cancellation and local compaction are required.
// Optional features must be positively declared by each runtime. Do not
// route an incompatible request elsewhere or silently drop a user setting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Capabilities {
    pub vision: bool,
    pub attachments: bool,
    pub live_input: bool,
    pub memory: bool,
    pub profile: bool,
    pub summary: bool,
    pub reasoning: bool,
}

impl Capabilities {
    pub fn validate(self, ep: &crate::model_config::Config, input: &Value) -> Res<()> {
        for (requested, supported, feature) in [
            (input["image"] == true, self.attachments, "附图"),
            (ep.vision, self.vision, "看图"),
            (ep.memories, self.memory, "个人记忆"),
            (!ep.soul.is_empty(), self.profile, "灵魂设定"),
            (ep.summarize, self.summary, "模型摘要"),
            (ep.thinking, self.reasoning, "推理选项"),
        ] {
            if requested && !supported {
                return Err(format!("当前对话引擎不支持{feature}，本次问题未发送"));
            }
        }
        Ok(())
    }
}

// Adapters have no reason to open an archive, inspect its path, allocate
// source IDs or mutate the host's cancellation epoch.
pub(super) struct Control<'a>(&'a Search);
impl<'a> Control<'a> {
    pub fn new(s: &'a Search) -> Self {
        Self(s)
    }
    pub fn expired(&self) -> bool {
        self.0.expired()
    }
    pub fn stop_reason(&self) -> Option<&'static str> {
        self.0.stop_reason()
    }
    // Report actual model or tool progress, never timer ticks or UI refreshes.
    pub fn progress(&self) {
        if !self.0.stale() {
            self.0.idle.progress();
        }
    }
    pub fn max_turns(&self, _visual: bool) -> usize {
        // A runaway-loop safeguard independent of the history access grant.
        64
    }
    pub fn drain(&self, input: &Value) -> Vec<Value> {
        super::session::drain(input, self.0.ticket)
    }
}

pub(super) struct Request<'a> {
    pub control: Control<'a>,
    pub instructions: String,
    pub prompt: String,
    pub endpoint: Endpoint,
    pub input: &'a Value,
    pub prior: Vec<Exchange>,
    pub tools: Vec<Box<dyn HostTool>>,
    pub eyes: Eyes,
    // Encoded only after host validation of the exact approved frame.
    pub attachment: Option<String>,
    // Called at a native user-message boundary, after the previous public
    // answer has finished. The host validates input identity and sources.
    pub boundary: &'a dyn Fn(u64, &str, Option<Answer>) -> Res<()>,
}

pub(super) trait Runtime: Send + Sync {
    fn capabilities(&self) -> Capabilities;
    fn run(&self, request: Request<'_>, events: &dyn Fn(Value)) -> Res<Answer>;
    fn intervene(&self, request: &Value, generation: u64) -> bool;
    fn revoke(&self);
    fn retry_after_ms(&self, _grant: &str) -> Option<u64> {
        None
    }
    #[cfg(all(windows, feature = "acceptance"))]
    fn qa_moment_trace(&self, _at: i64) -> Vec<String> {
        Vec::new()
    }
}

pub(super) fn active() -> &'static dyn Runtime {
    &super::adapter::YoAgent
}
