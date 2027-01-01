//! yoagent transport, session conversion, turn events and execution limits.
use super::*;
use yoagent::{
    context::{ExecutionLimits, TokenAccounting},
    provider::ModelConfig,
    AgentEvent, AgentMessage, Content, Message, RetryConfig, StopReason, StreamDelta,
};

pub(super) fn configure_ep(
    ep: &crate::model_config::Config,
) -> (ModelConfig, yoagent::ThinkingLevel) {
    use yoagent::{provider::ReasoningEffortCeiling, ThinkingLevel as T};
    let mut cfg = ModelConfig::local(ep.base.clone(), ep.model.clone());
    cfg.image_input = ep.vision;
    cfg.context_window = ep.context;
    cfg.max_tokens = ep.output;
    cfg.reasoning = ep.thinking;
    let effort = if ep.thinking {
        match ep.effort.as_str() {
            "low" => T::Low,
            "medium" => T::Medium,
            "high" => T::High,
            "xhigh" => T::XHigh,
            _ => T::Off,
        }
    } else {
        T::Off
    };
    if let Some(c) = &mut cfg.compat {
        c.supports_reasoning_effort = ep.thinking;
        c.max_reasoning_effort = ReasoningEffortCeiling::XHigh;
    }
    if ep.thinking && ep.effort == "none" {
        cfg.extra_body.insert(
            "chat_template_kwargs".into(),
            json!({"enable_thinking":false}),
        );
    }
    (cfg, effort)
}

// Keep only display-safe tool metadata. No tool payloads, reasoning text or
// unknown function names ever enter the activity log.
struct ToolActivity {
    id: String,
    started: Instant,
    line: String,
    running: bool,
}
#[derive(Default)]
pub(super) struct StreamView {
    pub(super) text: String,
    pub(super) length: usize,
    pub(super) dirty: bool,
    pub(super) preparing_tool: bool,
    pub(super) status: String,
    actions: Vec<ToolActivity>,
    generation: yo_context::GenerationMeter,
    events: Option<crate::events::Hub>,
}
impl StreamView {
    pub(super) fn reset_text(&mut self) {
        self.text.clear();
        self.length = 0;
        self.preparing_tool = false;
    }
    pub(super) fn lines(&self) -> Vec<&str> {
        self.actions.iter().map(|a| a.line.as_str()).collect()
    }
    pub(super) fn publish(&mut self, progress: &impl Fn(Value)) {
        self.dirty = false;
        let partial = extract_links(&self.text, 0, true).0;
        if partial.is_empty() && self.text.trim_start().starts_with("<think>") {
            self.status = "思考中".into();
        }
        let mut event =
            json!({"state":"working","text":self.status,"partial":partial,"activity":self.lines()});
        if let Some(bus) = &self.events {
            let g = self.generation.snapshot();
            bus.meter(crate::events::Meter {
                tokens: g.tokens,
                estimated: g.estimated,
                per_second: g.per_second,
            });
        } else {
            self.generation.snapshot().attach(&mut event);
        }
        progress(event);
    }
    pub(super) fn delta(&mut self, delta: StreamDelta) {
        match delta {
            StreamDelta::Text { delta }
                if !self.preparing_tool && self.length < DISPLAY_LIMIT && !delta.is_empty() =>
            {
                self.text.extend(
                    delta
                        .chars()
                        .take(DISPLAY_LIMIT - self.length)
                        .inspect(|_| self.length += 1),
                );
                if self.status != "正在回答" {
                    self.status = "正在回答".into();
                }
                self.dirty = true;
            }
            StreamDelta::Thinking { .. }
                if self.text.is_empty() && !self.preparing_tool && self.status != "思考中" =>
            {
                self.status = "思考中".into();
                self.dirty = true;
            }
            StreamDelta::ToolCallDelta { .. } if !self.preparing_tool => {
                self.reset_text();
                self.status = "准备调用工具".into();
                self.preparing_tool = true;
                self.dirty = true;
            }
            _ => {}
        }
    }
    pub(super) fn start(&mut self, id: String, tool: &str, args: &Value) {
        self.reset_text();
        let mut label = match tool {
            "search_history" if args["cursor"].is_number() => "继续检索".to_owned(),
            "search_history" if args["bookmarks"] == true => "查找收藏".to_owned(),
            "search_history" => {
                let clip = |k: &str| cut(&string(args, k), 18).replace(char::is_control, " ");
                let keyword = clip("keyword");
                let app = clip("app");
                let mut name = if let Some(terms) = args["keywords"].as_array() {
                    format!("检索 {} 组关键词", terms.len())
                } else if keyword.is_empty() {
                    "浏览历史".into()
                } else {
                    format!("检索「{keyword}」")
                };
                if !app.is_empty() {
                    name.push_str(&format!(" · {app}"))
                }
                name
            }
            "read_moment" => {
                let mut title = "查看时刻文字".to_owned();
                if let Some(at) = args["at"]
                    .as_i64()
                    .filter(|&t| (1..=253402300799999).contains(&t))
                {
                    let label = Local::label(at);
                    title.push_str(&format!(
                        " · {}",
                        label.rsplit_once(' ').map_or(label.as_str(), |v| v.1)
                    ));
                } else if let Some(id) = args["id"].as_u64() {
                    title.push_str(&format!(" · 来源 {id}"));
                } else if let Some(ats) = args["ats"].as_array() {
                    title.push_str(&format!(" · {} 个时刻", ats.len()));
                }
                title
            }
            "review_watch" => "复核关注命中".to_owned(),
            "evaluate_evidence" => "核对证据".to_owned(),
            "rank_evidence" => "筛选相关证据".to_owned(),
            "locate_visual" => "查找画面线索".to_owned(),
            "recall_conversations" => "查阅以往对话".to_owned(),
            "conversation_memory" => "回看本段对话".to_owned(),
            "list_activities" if args["review"] == true => "汇总活动与覆盖时长".to_owned(),
            "list_activities" => "查看活动片段".to_owned(),
            "list_apps" => "查看应用记录".to_owned(),
            "recall_memory" => "查找已确认的记忆".to_owned(),
            "remember" => "提议记住".to_owned(),
            "propose_watch" => "起草持续关注".to_owned(),
            "sample_timeline" => "沿时间轴查找".to_owned(),
            "inspect_frames" => "查看历史画面".to_owned(),
            "inspect_region" => "放大画面细节".to_owned(),
            "show_moment" => "提交画面定位请求".to_owned(),
            _ => "检查工具请求".to_owned(),
        };
        if let Some(screen @ (1 | 2)) = args["screen"].as_i64() {
            label.push_str(&format!(" · 屏幕 {screen}"));
        }
        self.status = cut(&label, 24);
        // Keep the recent trail and never evict a tool that is still running.
        if self.actions.len() >= 32 {
            if let Some(old) = self.actions.iter().position(|a| !a.running) {
                self.actions.remove(old);
            }
        }
        if self.actions.len() < 32 {
            self.actions.push(ToolActivity {
                id,
                started: Instant::now(),
                line: label,
                running: true,
            });
        }
    }
    #[cfg(test)]
    pub(super) fn finish(&mut self, id: &str, error: bool, hits: Option<u64>) {
        self.finish_read(id, error, hits, 0)
    }
    pub(super) fn finish_read(&mut self, id: &str, error: bool, hits: Option<u64>, reused: u64) {
        if let Some(a) = self.actions.iter_mut().find(|a| a.running && a.id == id) {
            let result = match (error, hits) {
                (true, _) => "未完成".into(),
                (false, Some(n)) if reused > 0 => format!("{n} 条 · 复用 {reused}"),
                (false, Some(n)) => format!("{n} 条"),
                _ => "完成".into(),
            };
            a.running = false;
            a.line.push_str(&format!(
                " · {result} · {} ms",
                a.started.elapsed().as_millis()
            ));
        }
        self.status = self
            .actions
            .iter()
            .find(|a| a.running)
            .map(|a| cut(&a.line, 24))
            .unwrap_or_else(|| "整理工具结果".into());
    }
}
fn restore(prior: Vec<runtime::Exchange>, model: &str) -> Vec<AgentMessage> {
    let mut session = yoagent::Session::new();
    for turn in prior {
        session.append(AgentMessage::Llm(
            Message::user(turn.question).with_timestamp(turn.issued),
        ));
        for text in turn.supplements {
            session.append(AgentMessage::Llm(
                Message::user(text).with_timestamp(turn.issued),
            ));
        }
        if turn.answer.is_empty() {
            continue;
        }
        session.append(AgentMessage::Llm(
            Message::assistant(
                vec![Content::Text { text: turn.answer }],
                StopReason::Stop,
                model,
                "openai",
                Default::default(),
            )
            .with_timestamp(turn.issued),
        ));
    }
    session.path_messages()
}
// The SDK uses the same temporary-capacity class for 429, 503 and 529.
// Do not claim a specific HTTP status, or expose upstream error bodies.
static RETRY_UNTIL: Mutex<Option<(String, Instant)>> = Mutex::new(None);
fn limited(ms: u64) -> String {
    if ms == 0 {
        format!("{RATE_NOTICE}，请稍后重试。")
    } else {
        format!("{RATE_NOTICE}，请在 {} 秒后重试。", ms.div_ceil(1000))
    }
}
pub(super) fn remaining(grant: &str) -> Option<u64> {
    let mut pending = RETRY_UNTIL.lock().unwrap_or_else(|e| e.into_inner());
    let (key, end) = pending.as_ref()?;
    let duration = end.saturating_duration_since(Instant::now());
    if duration.is_zero() {
        *pending = None;
        return None;
    }
    (key == grant).then_some((duration.as_millis() as u64).max(1))
}
async fn agent_run(
    request: runtime::Request<'_>,
    progress: impl Fn(Value),
) -> Res<runtime::Answer> {
    let runtime::Request {
        control,
        instructions,
        prompt,
        endpoint: ep,
        input: v,
        prior,
        tools,
        eyes,
        attachment,
        boundary,
    } = request;
    let grant = session::grant(&ep.profile);
    if let Some(ms) = remaining(&grant) {
        return Err(limited(ms));
    }
    let events = eyes.events();
    let mut view = StreamView {
        events: events.clone(),
        ..Default::default()
    };
    let mut message = Message::user(prompt);
    let attached = attachment.is_some();
    if let (Some(data), Message::User { content, .. }) = (attachment, &mut message) {
        content.push(Content::Image {
            data,
            mime_type: "image/jpeg".into(),
        });
    }
    let ep = ep.profile;
    let (cfg, effort) = configure_ep(&ep);
    let mut context = yoagent::context::ContextConfig::from_context_window(ep.context);
    context.max_context_tokens = session::window(&ep) as usize;
    context.keep_first = if context.max_context_tokens >= 8192 {
        2
    } else {
        0
    };
    context.keep_recent = if context.max_context_tokens >= 16384 {
        6
    } else {
        2
    };
    // Match the actual granted tool set. Keep the small-window compatibility
    // reserve so a short question can still run on 4K profiles.
    let schemas = tools
        .iter()
        .map(|t| {
            json!({"type":"function","function":{
                "name":t.name(),"description":t.description(),"parameters":t.parameters_schema()
            }})
        })
        .collect::<Vec<_>>();
    let overhead = yoagent::context::estimate_tokens(&instructions)
        + yoagent::context::estimate_tokens(&Value::Array(schemas).to_string());
    context.system_prompt_tokens = overhead.min(context.max_context_tokens / 2);
    let prompt = AgentMessage::Llm(message);
    let reserved = if eyes
        .operation
        .lock()
        .map_err(|_| "无法核对操作经过")?
        .is_some()
    {
        super::yo_transport::OPERATION_TOKENS
    } else {
        0
    };
    let prompt_tokens = yoagent::context::message_tokens(&prompt) + reserved;
    const NO_ROOM: &str =
        "上下文空间不足，无法完整发送本轮问题。请缩短问题、降低最大输出或增大上下文窗口。";
    if prompt_tokens
        > context
            .max_context_tokens
            .saturating_sub(context.system_prompt_tokens)
    {
        return Err(NO_ROOM.into());
    }
    let metrics =
        yo_context::Metrics::new(&prior, context.system_prompt_tokens, eyes.image_reserve());
    let prior = restore(prior, &ep.model);
    let before = yoagent::context::total_tokens(&prior);
    let mut cleanup = yo_context::ClearOnFailure(ep.summarize && v["cid"].is_number());
    let prior = yo_context::compact(v, &ep, &cfg, prior, &context, prompt_tokens);
    metrics.mark(&prior, before, prompt_tokens);
    let progress = |mut msg: Value| {
        metrics.attach(&mut msg, ep.context);
        progress(msg)
    };
    let keep = v["cid"].as_i64().is_some_and(|n| n > 0) && v["grant"].is_string();
    let key = json!([
        v["cid"],
        v["grant"],
        v["scope"],
        v["scopeFrom"],
        v["lane"],
        v["textOnly"],
        if v["scope"] == "here" {
            v["at"].clone()
        } else {
            Value::Null
        },
        ep.context,
        ep.output,
        ep.thinking,
        ep.effort,
        ep.summarize,
        ep.confirm_text,
        ep.quality
    ]);
    let mut slot = yo_pool::acquire(key, cfg);
    let _instance = slot.identity();
    let acknowledged = slot.focus.begin();
    let mut injected = Vec::new();
    slot.provider.bind(Some(eyes.clone()));
    let mut agent = slot
        .agent
        .with_messages(prior)
        .with_context_config(context)
        .with_compaction_strategy(metrics.clone())
        .with_api_key(if ep.key.is_empty() {
            "local".to_string()
        } else {
            ep.key
        })
        .with_max_tokens(ep.output.min(ep.context.saturating_sub(2048)))
        .with_thinking(effort)
        .with_retry_config(if eyes.enabled() || attached || ep.confirm_text {
            RetryConfig::none()
        } else {
            RetryConfig {
                max_retries: 1,
                initial_delay_ms: 400,
                ..RetryConfig::default()
            }
        })
        .with_execution_limits(
            ExecutionLimits::default()
                .with_max_turns(control.max_turns(eyes.enabled()))
                .with_max_total_tokens((ep.context as usize).saturating_mul(3))
                // Long tool chains replay the same large prompt. Count growth, not
                // repeated input. The host watches inactivity even within a stream.
                .with_token_accounting(TokenAccounting::Growth)
                .with_max_duration(Duration::MAX)
                .with_max_consecutive_identical_tool_calls(Some(2)),
        )
        .with_system_prompt(instructions);
    if !tools.is_empty() {
        agent = agent.with_tools(yo_tools::adapt(tools));
    }
    if let Some(reason) = control.stop_reason() {
        return Err(reason.into());
    }
    view.status = "准备回答".into();
    view.publish(&progress);
    let mut rx = agent.prompt_messages(vec![prompt]).await;
    let mut rendered = 0;
    let mut result: Option<String> = None;
    let mut truncated = false;
    let mut incomplete = None;
    let mut loop_aborted = false;
    let mut timer = tokio::time::interval(STREAM_PERIOD);
    timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        if let Some(reason) = control.stop_reason() {
            agent.abort();
            return Err(reason.into());
        }
        tokio::select! {
            e=rx.recv()=>match e{
                Some(AgentEvent::MessageStart{message:AgentMessage::Llm(Message::Assistant{..})})=>{
                    metrics.start();
                    view.generation.discard();
                    view.reset_text();
                    result=None;
                    incomplete=None;
                }
                Some(AgentEvent::MessageUpdate{message:AgentMessage::Llm(Message::Assistant{..}),delta})=>{
                    if let StreamDelta::Text { delta: chunk } | StreamDelta::Thinking { delta: chunk }
                        | StreamDelta::ToolCallDelta { delta: chunk } = &delta {
                        if !chunk.is_empty() {
                            control.progress();
                            view.dirty |= view.generation.delta(chunk, Instant::now());
                        }
                    }
                    view.delta(delta);
                }
                Some(AgentEvent::ProviderRetry{..})=>{
                    // The previous partial belongs to a discarded attempt.
                    view.generation.discard();
                    view.reset_text();
                    view.status="连接中断，正在重试".into();
                    view.publish(&progress);
                }
                Some(AgentEvent::TurnEnd {message: AgentMessage::Llm(Message::User {content,..}),..})=>{
                    // Only TurnEnd can signal the SDK's own pre-request stop
                    // marker. Ordinary user input also emits MessageEnd.
                    if let [Content::Text{text}]=content.as_slice() {
                        if text.starts_with("[Agent stopped: Max turns reached (") {
                            incomplete=Some("本轮工具操作次数已达上限。请缩小查询范围后继续。");
                        } else if text.starts_with("[Agent stopped: Max tokens reached (") {
                            incomplete=Some("本轮新增内容已达上限。请缩小查询范围后继续。");
                        }
                    }
                }
                Some(AgentEvent::LoopDetected { aborted: true, .. }) => loop_aborted = true,
                Some(AgentEvent::ToolExecutionStart{tool_call_id,tool_name,args})=>{
                    control.progress();
                    if let Some(bus)=&events {bus.note(crate::events::diagnostics::Phase::ToolStarted);}
                    view.start(tool_call_id,&tool_name,&args);
                    view.publish(&progress);
                }
                Some(AgentEvent::ToolExecutionEnd{tool_call_id,result,is_error,..})=>{
                    if !is_error {
                        control.progress();
                    }
                    if let Some(bus)=&events {bus.note(crate::events::diagnostics::Phase::ToolFinished);}
                    view.finish_read(&tool_call_id,is_error,result.details["hits"].as_u64(),result.details["reused"].as_u64().unwrap_or(0));
                    view.publish(&progress);
                }
                Some(AgentEvent::MessageEnd{message:AgentMessage::Llm(Message::User{content,timestamp})})=>{
                    if let Some(Content::Text{text})=content.first() {
                        let Some(i)=injected.iter().position(|(id,q)|*id==timestamp && q==text) else {continue};
                        injected.remove(i);
                        let sample=metrics.sample();
                        let previous=result.take().map(|text|runtime::Answer{
                            generation:view.generation.snapshot(),
                            text,activity:view.lines().into_iter().map(str::to_owned).collect(),truncated,
                            used:sample.used,compacted:sample.compacted,reported:sample.reported,turns:sample.turns,questions:sample.questions
                        });
                        let answered=previous.is_some();
                        if answered{view=StreamView{events:events.clone(),..Default::default()};truncated=false;}
                        if let Err(e)=boundary(timestamp,text,previous){
                            slot.provider.bind(None); agent.abort(); return Err(e)
                        }
                        acknowledged.send_modify(|position|position.advance(answered));
                    }
                }
                Some(AgentEvent::MessageEnd{message:AgentMessage::Llm(Message::Assistant{content,stop_reason,usage,..})})=>{
                    #[cfg(any(test,all(windows,feature="acceptance")))]
                    super::field::bill(usage.input as u64,usage.output as u64,usage.cache_read as u64,usage.cache_write as u64);
                    let estimate=content.iter().map(|c|match c {
                        Content::Text{text}=>yoagent::context::estimate_tokens(text),
                        _=>0
                    }).sum();
                    if !content.is_empty() {
                        control.progress();
                    }
                    // Before a retry the SDK closes the interrupted attempt with
                    // an error and no usage. Keep the last valid context receipt.
                    if matches!(stop_reason,StopReason::Stop | StopReason::Length | StopReason::ToolUse) {
                        metrics.complete(&usage,estimate);
                        view.generation.complete(usage.output, &content);
                    } else {
                        view.generation.discard();
                    }
                    let has_call=content.iter().any(|c|matches!(c,Content::ToolCall{..}));
                    if matches!(stop_reason, StopReason::Refusal) {
                        incomplete=Some("模型拒绝回答或内容被服务拦截。请调整问题后重试。");
                    } else if matches!(stop_reason, StopReason::Aborted) {
                        incomplete=Some("本次请求已停止，可以重新提问。");
                    } else if matches!(stop_reason, StopReason::ToolUse) && !has_call {
                        incomplete=Some("模型声明调用工具，但没有返回有效的调用内容。请重试或检查工具支持。");
                    }
                    if has_call && !matches!(stop_reason, StopReason::Refusal | StopReason::Aborted | StopReason::Error) {
                        let stage=content.iter().filter_map(|c|match c{Content::Text{text}=>Some(text.as_str()),_=>None}).collect::<String>();
                        eyes.public_stage(&stage);
                    }
                    // The final message replaces provisional text. A tool preamble
                    // never gets concatenated into a subsequent assistant round.
                    view.reset_text();
                    view.dirty=false;
                    if yo_context::is_answer(&stop_reason, &content) {
                        truncated=matches!(stop_reason,StopReason::Length);
                        result=Some(content.into_iter().filter_map(|c|match c{Content::Text{text}=>Some(text),_=>None}).collect::<String>());
                    }
                }
                Some(AgentEvent::AgentEnd{..})|None=>break,
                _=>{}
            },
            _=timer.tick()=>{
                for next in control.drain(v){
                    let id=next["inputId"].as_u64().unwrap();
                    let text=string(&next,"q");
                    injected.push((id,text.clone()));
                    let msg=AgentMessage::Llm(Message::user(text).with_timestamp(id));
                    if next["mode"]=="follow"{agent.follow_up(msg)}else{agent.steer(msg)}
                }
                if eyes.needs_confirmation() {
                    let mut event = json!({"state":"confirm"});
                    view.generation.snapshot().attach(&mut event);
                    progress(event);
                }
                let current=eyes.revision(); if view.dirty||current!=rendered { rendered=current;view.publish(&progress); }
            }
        }
    }
    agent.finish().await;
    use yo_transport::Failure;
    if let Some(failure) = slot.provider.failure() {
        let ms = match failure {
            Failure::Notice(text) => return Err(text.into()),
            Failure::Throttled(ms) => ms,
        };
        if ms > 0 {
            if let Some(end) = Instant::now().checked_add(Duration::from_millis(ms)) {
                *RETRY_UNTIL.lock().unwrap_or_else(|e| e.into_inner()) = Some((grant, end));
            }
        }
        return Err(limited(ms));
    }
    if slot.focus.lost_input() {
        return Err(NO_ROOM.into());
    }
    if loop_aborted && result.is_none() {
        return Err("模型连续重复了相同操作，已停止。可以缩小时间范围或补充线索后重试。".into());
    }
    if let Some(text) = incomplete {
        return Err(text.into());
    }
    let answer = result.ok_or(if !view.actions.is_empty() {
        "工具调用后未收到最终回答。请重试，或缩小查询范围。"
    } else if eyes.attempted() || attached {
        "带图请求未收到最终回答。请重试，或改用纯文字。"
    } else {
        "本轮未收到最终回答。请重试。"
    })?;
    if truncated && answer.trim().is_empty() {
        return Err("模型达到输出上限，尚未返回正文。请检查最大输出长度。".into());
    }
    if keep && !control.expired() {
        slot.agent = agent;
        yo_pool::park(slot);
        cleanup.0 = false;
    }
    let sample = metrics.sample();
    Ok(runtime::Answer {
        generation: view.generation.snapshot(),
        text: answer,
        truncated,
        activity: view.lines().into_iter().map(str::to_owned).collect(),
        used: sample.used,
        compacted: sample.compacted,
        reported: sample.reported,
        turns: sample.turns,
        questions: sample.questions,
    })
}

pub(super) struct YoAgent;
impl runtime::Runtime for YoAgent {
    fn retry_after_ms(&self, grant: &str) -> Option<u64> {
        remaining(grant)
    }
    #[cfg(all(windows, feature = "acceptance"))]
    fn qa_moment_trace(&self, at: i64) -> Vec<String> {
        let mut view = StreamView::default();
        for i in 0..12 {
            let id = i.to_string();
            view.start(
                id.clone(),
                "read_moment",
                &json!({"at":at+i*1000,"screen":1}),
            );
            view.finish_read(&id, false, Some(1), u64::from(i % 4 != 0));
        }
        view.lines().into_iter().map(str::to_string).collect()
    }
    fn capabilities(&self) -> runtime::Capabilities {
        runtime::Capabilities {
            vision: true,
            attachments: true,
            live_input: true,
            memory: true,
            profile: true,
            summary: true,
            reasoning: true,
        }
    }
    fn run(&self, request: runtime::Request<'_>, events: &dyn Fn(Value)) -> Res<runtime::Answer> {
        if request.input["cid"].as_i64().unwrap_or(0) > 0 {
            return yo_context::runtime()?.block_on(agent_run(request, events));
        }
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| "无法启动 Ask")?;
        let result = rt.block_on(agent_run(request, events));
        rt.shutdown_timeout(Duration::from_millis(150));
        result
    }
    fn intervene(&self, request: &Value, generation: u64) -> bool {
        session::input(request, generation)
    }
    fn revoke(&self) {
        yo_pool::revoke()
    }
}
