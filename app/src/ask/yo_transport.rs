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
            config.tools.clear();
            config.system_prompt.push_str(
                "\n本次检索已结束。请直接依据已经核实的结果作答，引用已有来源，明确尚未查证的部分。"
            );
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
