//! A bound provider has exactly one source of visual authority. Detach it
//! before parking the agent. Never mutate the agent's message history.
use super::sight::Eyes;
use base64::Engine;
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;
use yoagent::{
    provider::{
        ApiProtocol, OpenAiCompatProvider, ProviderError, StreamConfig, StreamEvent, StreamProvider,
    },
    Content, Message,
};

/// Do not keep the upstream body, URL, keys or generated text in the failure
/// state. The SDK uses Error for both a failed attempt and a failed turn.
#[derive(Clone, Copy)]
pub(super) enum Failure {
    Throttled(u64),
    Notice(&'static str),
}

fn status(message: &str) -> Option<u16> {
    // yoagent 0.28.4 classifies HTTP errors with a fixed "HTTP <code> "
    // prefix. An error *inside* a successful stream uses structured JSON.
    if let Some(rest) = message.strip_prefix("HTTP ") {
        return rest.split_whitespace().next()?.parse().ok();
    }
    let value: serde_json::Value = serde_json::from_str(message).ok()?;
    let code = &value["error"]["code"];
    code.as_u64()
        .and_then(|n| u16::try_from(n).ok())
        .or_else(|| code.as_str()?.parse().ok())
}

impl Failure {
    fn from_provider(error: &ProviderError, image: bool) -> Self {
        use ProviderError::*;
        let (message, code) = match error {
            RateLimited { retry_after_ms } => return Self::Throttled(retry_after_ms.unwrap_or(0)),
            ContextOverflow { .. } => {
                return Self::Notice(
                    "本轮内容超出模型的上下文窗口。请缩小查询范围或减少附图后重试。",
                )
            }
            Cancelled => return Self::Notice("本次请求已停止，可以重新提问。"),
            Api(s) | Network(s) | Auth(s) => (s, status(s)),
            Other(_) => {
                return Self::Notice("无法建立或解析模型的流式响应。请确认服务支持流式对话。")
            }
        };
        let notice = match code {
            Some(429 | 503 | 529) => return Self::Throttled(0),
            Some(401) => "模型服务未接受凭据（401）。请检查密钥是否有效。",
            Some(403) => "模型服务拒绝访问（403）。请检查账号和模型权限。",
            Some(402) => "模型服务要求付费（402）。请检查账户余额和额度。",
            Some(404) => "模型接口或模型不存在（404）。请核对服务地址和模型名称。",
            Some(408 | 504) => "模型服务或网关等待超时。请稍后重试。",
            Some(413) => "请求过大（413）。请减少附图或缩小查询范围后重试。",
            Some(502) => "网关未能连接上游模型（502）。请稍后重试。",
            Some(500..=599) => "模型服务内部出错。请稍后重试。",
            _ if matches!(error, Auth(_)) => "模型服务拒绝认证。请检查密钥和模型权限。",
            _ if matches!(error, Network(_)) => {
                "与模型服务的连接中断或未能建立。请检查网络后重试。"
            }
            _ if message.contains("reasoning_content") => {
                "模型未接受工具调用所需的思考记录。请尝试关闭思考或工具后重试。"
            }
            _ if message.contains("tool_calls")
                || message.contains("tool_choice")
                || message.contains("function calling") =>
            {
                "模型未接受工具调用格式。请检查模型的工具支持或关闭工具后重试。"
            }
            Some(400 | 422) if image => "模型未接受带图请求。请核对视觉能力或改用纯文字重试。",
            Some(400 | 422) => "模型未接受本轮请求参数。请检查模型、工具和思考设置。",
            _ => "模型服务在生成时报告错误。请稍后重试。",
        };
        Self::Notice(notice)
    }
}

#[derive(Clone, Default)]
pub(super) struct Transport(Arc<Mutex<Option<Eyes>>>, Arc<Mutex<Option<Failure>>>);

impl Transport {
    pub fn failure(&self) -> Option<Failure> {
        *self.1.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn bind(&self, eyes: Option<Eyes>) {
        if eyes.is_some() {
            *self.1.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = eyes;
    }
}
// DeepSeek's thinking/tool protocol can reject a continuation without its
// reasoning_content. Restrict the SDK switch to the current tool chain on
// the outbound copy. Never replay a prior question, correction or model.
// https://api-docs.deepseek.com/guides/thinking_mode/
fn deepseek_continuation(config: &mut StreamConfig) -> bool {
    let Some(cfg) = config.model_config.as_mut() else {
        return false;
    };
    if config.tools.is_empty()
        || cfg.id != config.model
        || !matches!(
            config.model.as_str(),
            "deepseek-v4-flash" | "deepseek-v4-pro" | "deepseek-flash" | "deepseek-reasoner"
        )
    {
        return false;
    }
    let Some(compat) = cfg.compat.as_mut() else {
        return false;
    };
    let mut in_current_turn = true;
    let mut replay = false;
    for message in config.messages.iter_mut().rev() {
        match message {
            Message::User { .. } => in_current_turn = false,
            Message::Assistant { model, content, .. } => {
                let tool_step = in_current_turn
                    && model == &config.model
                    && content
                        .iter()
                        .any(|c| matches!(c, Content::ToolCall { .. }));
                if tool_step {
                    replay |= content.iter().any(
                        |c| matches!(c, Content::Thinking { thinking, .. } if !thinking.is_empty()),
                    );
                } else {
                    content.retain(|c| !matches!(c, Content::Thinking { .. }));
                }
            }
            _ => {}
        }
    }
    // Compaction should never remove the active user prompt. Fail closed
    // if no prompt remains, even when the host guard has already run.
    compat.replays_reasoning_content = replay && !in_current_turn;
    compat.replays_reasoning_content
}

#[async_trait::async_trait]
impl StreamProvider for Transport {
    fn protocol(&self) -> Option<ApiProtocol> {
        OpenAiCompatProvider.protocol()
    }
    async fn stream(
        &self,
        mut config: StreamConfig,
        tx: tokio::sync::mpsc::UnboundedSender<StreamEvent>,
        cancel: CancellationToken,
    ) -> Result<Message, ProviderError> {
        *self.1.lock().unwrap_or_else(|e| e.into_inner()) = None;
        let fail = || ProviderError::Other("画面已过期或对话已停止".into());
        let eyes = self
            .0
            .lock()
            .map_err(|_| fail())?
            .clone()
            .ok_or_else(fail)?;
        if cancel.is_cancelled() {
            return Err(fail());
        }
        reduce_repeated_observations(&mut config.messages);
        let sent = eyes
            .take_images(|call, name, jpeg| {
                let target = config
                    .messages
                    .iter_mut()
                    .rev()
                    .skip_while(|m| matches!(m, Message::User { .. }))
                    .take_while(|m| matches!(m, Message::ToolResult { .. }))
                    .find_map(|m| match m {
                        Message::ToolResult {
                            tool_call_id,
                            tool_name,
                            is_error: false,
                            content,
                            ..
                        } if tool_call_id == call && tool_name == name => Some(content),
                        _ => None,
                    });
                let Some(content) = target else { return false };
                // The compaction strategy has reserved this batch already.
                content.push(Content::Image {
                    data: base64::engine::general_purpose::STANDARD.encode(jpeg),
                    mime_type: "image/jpeg".into(),
                });
                true
            })
            .map_err(|_| fail())?;
        if cancel.is_cancelled() {
            return Err(fail());
        }
        // On the last permitted lookup let the model finish with the evidence
        // already obtained, including any approved pictures for this request.
        if eyes.retrievals_exhausted() && !config.tools.is_empty() {
            if eyes.can_review() {
                config.tools.retain(|t| {
                    matches!(
                        t.name.as_str(),
                        "read_moment" | "show_moment" | "inspect_region" | "inspect_frames"
                    )
                });
                config.system_prompt.push_str(
                    "\n新的记录已查完，仅可使用本轮已有来源 id 补读或复核，完成后直接作答。",
                );
            } else {
                config.tools.clear();
                config.system_prompt.push_str(
                    "\n本次检索已结束。请直接依据已经核实的结果作答，引用已有来源，明确尚未查证的部分。"
                );
            }
        }
        let replay = deepseek_continuation(&mut config);
        let attached = config.messages.iter().any(|m| {
            matches!(m, Message::User { content, .. } | Message::ToolResult { content, .. }
                if content.iter().any(|c| matches!(c, Content::Image { .. })))
        });
        // Only the batch actually attached and revalidated by take_images
        // may move the local view while the provider is still responding.
        if cancel.is_cancelled() {
            return Err(fail());
        }
        let preview = eyes.preview_images(&sent);
        // Enqueuing a local preview is not a transport grant. Cancellation
        // or revocation may have won the race while the UI was being notified.
        if (!sent.is_empty() && preview.is_none())
            || cancel.is_cancelled()
            || eyes.s.check().is_err()
        {
            return Err(fail());
        }
        let mut with_clues = project_batch(&eyes.s, &mut config.messages).map_err(|_| fail())?;
        let operation = project_operation(&eyes, &mut config.messages).map_err(|_| fail())?;
        with_clues |= operation == Some(true);
        if cancel.is_cancelled()
            || eyes.s.check().is_err()
            || (with_clues && eyes.s.discovery.clue_generation != crate::continuity::generation())
        {
            return Err(fail());
        }
        let response = OpenAiCompatProvider.stream(config, tx, cancel).await;
        let reply = match response {
            Ok(message) => message,
            Err(error) => {
                let failure = Failure::from_provider(&error, attached);
                *self.1.lock().unwrap_or_else(|e| e.into_inner()) = Some(failure);
                // Do not let the SDK fan out throttled requests. Preserve its
                // transient network retry behavior for approved text requests.
                if matches!(failure, Failure::Throttled(_)) {
                    return Err(ProviderError::Other("服务暂时限流".into()));
                }
                return Err(retry_guard(
                    error,
                    replay || operation.is_some(),
                    with_clues,
                ));
            }
        };
        eyes.delivered(sent).map_err(|_| fail())?;
        drop(preview);
        Ok(reply)
    }
}

pub(super) const OPERATION_TOKENS: usize = 1024;

// Never project onto a different question, an agent history or a replay.
// The caller holds the independent, short-lived copy of the actual request.
pub(super) fn project_operation(eyes: &Eyes, messages: &mut [Message]) -> super::Res<Option<bool>> {
    const GONE: &str = "本轮操作查询已过期";
    let Some((expected, mut page)) = eyes.operation.lock().map_err(|_| GONE)?.take() else {
        return Ok(None);
    };
    let Some(Message::User { content, .. }) = messages.last_mut() else {
        return Err(GONE.into());
    };
    let Some(Content::Text { text }) = content.first_mut() else {
        return Err(GONE.into());
    };
    if *text != expected {
        return Err(GONE.into());
    }
    let mut data: serde_json::Value = serde_json::from_str(text).map_err(|_| GONE)?;
    if !data["cursor_foreground"].is_object() || !data["question"].is_string() {
        return Err(GONE.into());
    }
    let mut transient = eyes.s.project_sequence(&mut page)?;
    let mut summary = super::Search::summarize_page(&page);
    if yoagent::context::estimate_tokens(&summary.to_string()) + 32 > OPERATION_TOKENS {
        page["clues"] = serde_json::Value::Null;
        summary = super::Search::summarize_page(&page);
        summary["线索有缺失"] = true.into();
        transient = false;
    }
    if yoagent::context::estimate_tokens(&summary.to_string()) + 32 > OPERATION_TOKENS {
        return Err(GONE.into());
    }
    let refs = page["items"]
        .as_array()
        .ok_or(GONE)?
        .iter()
        .map(|r| {
            r["id"]
                .as_u64()
                .and_then(|id| id.checked_sub(1))
                .map(|id| id as usize)
                .ok_or(GONE)
        })
        .collect::<Result<Vec<_>, _>>()?;
    *eyes.operation_refs.lock().map_err(|_| GONE)? = refs;
    data["operation_sequence"] = summary;
    *text = data.to_string();
    Ok(Some(transient))
}

// A correction can be queued immediately after a tool batch. Still validate
// every sequence in that batch, but never extend its disclosure after a steer.
pub(super) fn project_batch(search: &super::Search, messages: &mut [Message]) -> super::Res<bool> {
    let steered = matches!(messages.last(), Some(Message::User { .. }));
    let mut with_clues = false;
    for message in messages
        .iter_mut()
        .rev()
        .skip_while(|m| matches!(m, Message::User { .. }))
    {
        let Message::ToolResult {
            tool_name,
            content,
            is_error,
            ..
        } = message
        else {
            break;
        };
        if tool_name != "sample_timeline" || *is_error {
            continue;
        }
        const INVALID: &str = "无法核对操作记录";
        let [Content::Text { text }] = content.as_mut_slice() else {
            return Err(INVALID.into());
        };
        let mut page = serde_json::from_str::<serde_json::Value>(text).map_err(|_| INVALID)?;
        if page["strategy"] != "sequence" {
            continue;
        }
        // A projected page is only valid for one outgoing request.
        if page.get("clues").is_some() || page.get("sequence_summary").is_some() {
            return Err(INVALID.into());
        }
        if steered {
            page["include_clues"] = false.into();
        }
        let projected = search.project_sequence(&mut page)?;
        with_clues |= projected;
        page["sequence_summary"] = super::Search::summarize_page(&page);
        *text = page.to_string();
    }
    Ok(with_clues)
}

// A retry would disclose the same transient clues or reasoning a second time.
pub(super) fn retry_guard(error: ProviderError, replay: bool, with_clues: bool) -> ProviderError {
    if (replay || with_clues) && matches!(error, ProviderError::Network(_)) {
        ProviderError::Other("本次工具请求连接中断".into())
    } else {
        error
    }
}

// Compact only the outgoing copy. Rebuild references on every request so
// compaction can never leave a pointer to an evicted tool result. The caller
// retains each requested time, screen, source ID and the raw receipt.
fn reduce_repeated_observations(messages: &mut [Message]) {
    use serde_json::{json, Value};
    let mut seen = std::collections::HashMap::<String, u64>::new();
    let mut previous_inventory = None;
    for message in messages {
        let Message::ToolResult {
            tool_name,
            content,
            is_error: false,
            ..
        } = message
        else {
            continue;
        };
        if !matches!(tool_name.as_str(), "read_moment" | "search_history") {
            continue;
        }
        let [Content::Text { text }] = content.as_mut_slice() else {
            continue;
        };
        let Ok(mut page) = serde_json::from_str::<Value>(text) else {
            continue;
        };
        let mut changed = false;
        if tool_name == "search_history"
            && page["status"] == "no_literal_match"
            && page["foreground"].is_object()
        {
            let key = json!([page["from"], page["until"], page["foreground"]]);
            if previous_inventory.as_ref() == Some(&key) {
                page.as_object_mut().unwrap().remove("foreground");
                page["note"] = json!("同一时段的应用清单未变，可尝试其他应用、关键词或时间范围。");
                changed = true;
            } else {
                previous_inventory = Some(key);
            }
        }
        if tool_name == "read_moment" {
            for item in page
                .get_mut("items")
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
            {
                let Some(id) = item["id"].as_u64() else {
                    continue;
                };
                if !item["ocr"].is_string() || !item["from"].is_i64() || !item["until"].is_i64() {
                    continue;
                }
                let key = json!([
                    item["screen"],
                    item["from"],
                    item["until"],
                    item["app"],
                    item["offset"],
                    item["ocr_status"],
                    item["ocr"]
                ])
                .to_string();
                let first = seen.entry(key).or_insert(id);
                if item["reused"] == true && *first != id {
                    *item = json!({"id":id,"at":item["at"],"screen":item["screen"],"same_ocr_as_id":*first});
                    changed = true;
                }
            }
            if changed
                && page["partial"] == false
                && page["gaps"].as_array().is_some_and(Vec::is_empty)
            {
                page = json!({"items":page["items"],"remaining":page["remaining"]});
            }
        }
        if changed {
            *text = page.to_string();
        }
    }
}
