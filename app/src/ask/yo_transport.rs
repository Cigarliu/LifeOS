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

#[derive(Clone, Default)]
pub(super) struct Transport(Arc<Mutex<Option<Eyes>>>, Arc<Mutex<Option<u64>>>);

impl Transport {
    pub fn rate_limit_ms(&self) -> Option<u64> {
        *self.1.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn bind(&self, eyes: Option<Eyes>) {
        if eyes.is_some() {
            *self.1.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = eyes;
    }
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
        let reply = match OpenAiCompatProvider.stream(config, tx, cancel).await {
            // A user's retry must not fan out into additional throttled requests.
            // Keep the structured delay, never forward the provider's body.
            Err(ProviderError::RateLimited { retry_after_ms }) => {
                *self.1.lock().unwrap_or_else(|e| e.into_inner()) =
                    Some(retry_after_ms.unwrap_or_default());
                return Err(ProviderError::Other("服务暂时限流".into()));
            }
            other => other?,
        };
        eyes.delivered(sent).map_err(|_| fail())?;
        Ok(reply)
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
