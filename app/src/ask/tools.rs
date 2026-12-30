//! LifeOS tools depend only on a call ID, cancellation, and their own scoped
//! capabilities. A runtime supplies the loop, transport and event protocol.
//! Pixels travel separately through the authorized one-shot image pipeline.
use super::{discovery, sight, timeline, ReadMoment, Search, ShowMoment};
use serde_json::Value;
use std::sync::{atomic::AtomicU64, Arc};
use tokio_util::sync::CancellationToken;
mod decision;
pub(super) use decision::enable_decisions;
mod review_watch;
pub(super) use review_watch::{enable_review, wants_review};

pub(super) struct HostContext {
    pub tool_call_id: String,
    pub cancel: CancellationToken,
}

pub(super) struct HostResult {
    pub text: String,
    pub hits: Option<usize>,
}

impl HostResult {
    pub(super) fn rows(rows: Value) -> Self {
        Self {
            hits: rows["items"].as_array().map(Vec::len),
            text: rows.to_string(),
        }
    }
}

// Only safe user-facing errors belong here. Raw database and OS diagnostics
// must be handled inside the tool before crossing the host boundary.
#[derive(Debug)]
pub(super) struct HostError(pub String);

#[async_trait::async_trait]
pub(super) trait HostTool: Send + Sync {
    fn name(&self) -> &str;
    fn label(&self) -> &str;
    fn description(&self) -> &str;
    fn parameters_schema(&self) -> Value;
    async fn execute(&self, args: Value, ctx: HostContext) -> Result<HostResult, HostError>;
}

// Construct once per granted request. Alternate runtimes get the identical
// scoped implementations, including opt-in memory and vision capabilities.
pub(super) fn catalog(
    s: &Search,
    requested: Arc<AtomicU64>,
    eyes: &sight::Eyes,
) -> Vec<Box<dyn HostTool>> {
    let mut tools: Vec<Box<dyn HostTool>> = vec![
        Box::new(s.clone()),
        Box::new(ReadMoment(s.clone())),
        Box::new(timeline::SampleTimeline(s.clone())),
        Box::new(ShowMoment {
            search: s.clone(),
            requested,
        }),
    ];
    discovery::register(&mut tools, s);
    eyes.add_tools(&mut tools);
    tools
}
