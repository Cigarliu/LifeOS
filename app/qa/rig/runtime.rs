//! Only compiled by the isolated Linux proof. Rig owns every completion,
//! decision, tool dispatch and transcript update. No custom agent loop.
use super::{
    field, runtime,
    tools::{HostContext, HostTool},
    Res, Value,
};
use futures::StreamExt;
use rig_agent::{agent::MultiTurnStreamItem, prelude::AgentBuilder};
use rig_core::{
    completion::{FinishReason, Message},
    message::ToolName,
    providers::openai::OpenAIConfig,
    tool::{DynamicTool, ToolExecutionError, ToolOutput},
};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc, Mutex,
};
use tokio_util::sync::CancellationToken;

pub(super) struct Rig;

fn bind(
    tool: Box<dyn HostTool>,
    cancelled: CancellationToken,
    calls: Arc<AtomicU64>,
    activity: Arc<Mutex<Vec<String>>>,
    limit: u64,
) -> Res<DynamicTool> {
    let name = ToolName::new(tool.name().to_owned()).map_err(|_| "invalid tool name")?;
    let label = tool.label().to_owned();
    let schema = tool.parameters_schema();
    let description = tool.description().to_owned();
    let tool = Arc::<dyn HostTool>::from(tool);
    Ok(DynamicTool::new(name, description, schema, move |args| {
        let token = cancelled.clone();
        let tool = tool.clone();
        let id = calls.fetch_add(1, Ordering::Relaxed);
        let activity = activity.clone();
        let label = label.clone();
        Box::pin(async move {
            if id >= limit || token.is_cancelled() {
                return Err(ToolExecutionError::refused("tool unavailable"));
            }
            // A request-local id, never derived from provider-supplied text.
            let ctx = HostContext {
                tool_call_id: format!("rig-{id}"),
                cancel: token,
            };
            let value = tool
                .execute(args, ctx)
                .await
                .map_err(|e| ToolExecutionError::refused(e.0))?;
            if let Ok(mut entries) = activity.lock() {
                entries.push(label)
            }
            Ok(ToolOutput::text(value.text))
        })
    }))
}

impl runtime::Runtime for Rig {
    fn capabilities(&self) -> runtime::Capabilities {
        runtime::Capabilities::default()
    }
    fn run(&self, r: runtime::Request<'_>, progress: &dyn Fn(Value)) -> Res<runtime::Answer> {
        let ep = r.endpoint.profile;
        self.capabilities().validate(&ep, r.input)?;
        if r.attachment.is_some() || r.eyes.enabled() || r.control.expired() {
            return Err("unsupported or expired grant".into());
        }
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| "rig executor")?;
        let active = CancellationToken::new();
        let _guard = active.clone().drop_guard();
        let calls = Arc::new(AtomicU64::new(0));
        let activity = Arc::new(Mutex::new(Vec::new()));
        let limit = r.control.max_turns(false) as u64;
        let tools = r
            .tools
            .into_iter()
            .map(|t| bind(t, active.clone(), calls.clone(), activity.clone(), limit))
            .collect::<Res<Vec<_>>>()?;
        let preamble = r.instructions;
        let prompt = r.prompt;
        // Rig takes a bounded slice of whole, already authorized exchanges.
        // Reserve room for the preamble, schemas, tools and output. UTF-8
        // bytes are a conservative history allowance, not reported usage.
        let max_output = ep.output.min(ep.context.saturating_sub(2048));
        let mut available = (ep.context - max_output) as usize;
        available = available.saturating_sub(preamble.len() + prompt.len() + 1024);
        let mut first = r.prior.len();
        for pair in r.prior.iter().rev() {
            let n = pair.question.len()
                + pair.answer.len()
                + 48
                + pair.supplements.iter().map(|s| s.len() + 24).sum::<usize>();
            if n > available {
                break;
            }
            first -= 1;
            available -= n;
        }
        let mut history = Vec::new();
        let mut turns = 0;
        let mut questions = 0;
        for exchange in r.prior.into_iter().skip(first) {
            history.push(Message::user(exchange.question));
            history.extend(exchange.supplements.into_iter().map(Message::user));
            if exchange.answer.is_empty() {
                questions += 1;
            } else {
                turns += 1;
                history.push(Message::assistant(exchange.answer));
            }
        }
        rt.block_on(async {
            let http = reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .read_timeout(std::time::Duration::from_secs(300))
                .build()
                .map_err(|_| "rig transport")?;
            let key = if ep.key.is_empty() {
                "local".into()
            } else {
                ep.key
            };
            let client = OpenAIConfig::new(key)
                .with_base_url(ep.base)
                .connect(rig_reqwest::ReqwestClient::from(http));
            let agent = AgentBuilder::new(client.chat(ep.model))
                .preamble(preamble)
                .dynamic_tools(tools)
                .default_max_turns(limit as usize)
                .max_tokens(max_output as u64)
                .build();
            let mut stream = agent.prompt(prompt).history(history).stream();
            // Poll only the framework's event stream and cancellation signal.
            let mut tick = tokio::time::interval(std::time::Duration::from_millis(50));
            let response = loop {
                if r.control.expired() {
                    return Err("rig cancelled".into());
                }
                let event = tokio::select! {
                    _ = tick.tick() => continue,
                    item = stream.next() => item.ok_or("rig ended without an answer")?
                        .map_err(|_| "rig request failed")?,
                };
                match event {
                    MultiTurnStreamItem::ToolExecutionStarted { .. } => {
                        progress(serde_json::json!({"state":"working","text":"正在调用工具"}))
                    }
                    MultiTurnStreamItem::ToolExecutionCommitted { .. } => {
                        // Publish after the host has issued the scoped result.
                        // The final tool may be followed directly by an answer.
                        progress(serde_json::json!({"state":"working","text":"正在整理工具结果"}))
                    }
                    MultiTurnStreamItem::FinalResponse(response) => break response,
                    _ => {}
                }
            };
            // Bill every call separately. Aggregate usage can mask a model
            // that did not report the cost of intermediate tool requests.
            for turn in &response.completion_calls {
                let usage = turn.usage;
                let cached = usage.cached_input_tokens.unwrap_or(0);
                let written = usage.cache_creation_input_tokens.unwrap_or(0);
                field::bill(
                    usage
                        .input_tokens
                        .unwrap_or(0)
                        .saturating_sub(cached)
                        .saturating_sub(written),
                    usage.output_tokens.unwrap_or(0),
                    cached,
                    written,
                );
            }
            let last = response.completion_calls.last();
            Ok(runtime::Answer {
                generation: Default::default(),
                text: response.output(),
                activity: activity.lock().map_err(|_| "rig activity")?.clone(),
                used: last.and_then(|c| c.usage.total_tokens).unwrap_or(0),
                compacted: first > 0,
                reported: last
                    .and_then(|c| c.usage.total_tokens)
                    .is_some_and(|n| n > 0),
                turns,
                questions,
                truncated: matches!(
                    last.and_then(|c| c.finish_reason.as_ref()),
                    Some(FinishReason::Length)
                ),
            })
        })
    }

    fn intervene(&self, _: &Value, _: u64) -> bool {
        false
    }
    // No shared state. Host cancellation is polled per request.
    fn revoke(&self) {}
}
