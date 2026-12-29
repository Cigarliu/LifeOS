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
    pub text: String,
    pub activity: Vec<String>,
    pub truncated: bool,
    pub used: u64,
    pub reported: bool,
    pub turns: usize,
    pub questions: usize,
    pub compacted: bool,
}

pub(super) struct Request<'a> {
    pub scope: &'a Search,
    pub endpoint: Endpoint,
    pub input: &'a Value,
    pub prior: Vec<Exchange>,
    pub tools: Vec<Box<dyn HostTool>>,
    pub eyes: Eyes,
    pub attachment: Option<i64>,
    // Called at a native user-message boundary, after the previous public
    // answer has finished. The host validates input identity and sources.
    pub boundary: &'a dyn Fn(u64, &str, Option<Answer>) -> Res<()>,
}

pub(super) trait Runtime: Send + Sync {
    fn run(&self, request: Request<'_>, events: &dyn Fn(Value)) -> Res<Answer>;
    fn intervene(&self, request: &Value, generation: u64) -> bool;
    fn revoke(&self);
}

pub(super) fn active() -> &'static dyn Runtime {
    &super::adapter::YoAgent
}
