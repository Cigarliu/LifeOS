//! The only mapping between the LifeOS tool contract and yoagent. Keep the
//! native cancellation token and call ID intact for one-shot visual results.
use super::tools::{HostContext, HostTool};
use serde_json::{json, Value};
use yoagent::{AgentTool, Content, ToolContext, ToolError, ToolResult};

pub(super) fn adapt(tools: Vec<Box<dyn HostTool>>) -> Vec<Box<dyn AgentTool>> {
    tools
        .into_iter()
        .map(|tool| Box::new(Adapter(tool)) as Box<dyn AgentTool>)
        .collect()
}

struct Adapter(Box<dyn HostTool>);

#[async_trait::async_trait]
impl AgentTool for Adapter {
    fn name(&self) -> &str {
        self.0.name()
    }
    fn label(&self) -> &str {
        self.0.label()
    }
    fn description(&self) -> &str {
        self.0.description()
    }
    fn parameters_schema(&self) -> Value {
        self.0.parameters_schema()
    }
    async fn execute(&self, args: Value, ctx: ToolContext) -> Result<ToolResult, ToolError> {
        if ctx.cancel.is_cancelled() {
            return Err(ToolError::Cancelled);
        }
        let host = HostContext {
            tool_call_id: ctx.tool_call_id,
            cancel: ctx.cancel.clone(),
        };
        let output = self.0.execute(args, host).await;
        if ctx.cancel.is_cancelled() {
            return Err(ToolError::Cancelled);
        }
        let row = output.map_err(|e| ToolError::Failed(e.0))?;
        let mut details = row.hits.map_or(Value::Null, |hits| json!({"hits":hits}));
        if matches!(
            self.name(),
            "read_moment" | "search_history" | "sample_timeline"
        ) && row.hits.is_some_and(|h| h > 0)
        {
            if let Ok(page) = serde_json::from_str::<Value>(&row.text) {
                let reused = page["items"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|item| item["reused"] == true)
                    .count();
                if reused > 0 {
                    details["reused"] = json!(reused);
                }
            }
        }
        Ok(ToolResult {
            content: vec![Content::Text { text: row.text }],
            details,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ask::tools::{HostError, HostResult};
    use tokio_util::sync::CancellationToken;

    struct Probe;
    #[async_trait::async_trait]
    impl HostTool for Probe {
        fn name(&self) -> &str {
            "probe"
        }
        fn label(&self) -> &str {
            "检查"
        }
        fn description(&self) -> &str {
            "contract test"
        }
        fn parameters_schema(&self) -> Value {
            json!({"type":"object"})
        }
        async fn execute(&self, args: Value, ctx: HostContext) -> Result<HostResult, HostError> {
            assert_eq!(ctx.tool_call_id, "ordered");
            if args["fail"] == true {
                return Err(HostError("拒绝访问".into()));
            }
            if args["abort"] == true {
                ctx.cancel.cancel();
            }
            Ok(HostResult::rows(json!({"items":["ok"]})))
        }
    }

    #[tokio::test]
    async fn adapter_preserves_schema_identity_cancellation_errors_and_counts() {
        let tools = adapt(vec![Box::new(Probe)]);
        let tool = &tools[0];
        assert_eq!(tool.name(), Probe.name());
        assert_eq!(tool.label(), Probe.label());
        assert_eq!(tool.description(), Probe.description());
        assert_eq!(tool.parameters_schema(), Probe.parameters_schema());
        let context = || ToolContext::new("ordered", tool.name());
        let result = tool.execute(json!({}), context()).await.unwrap();
        assert_eq!(result.details, json!({"hits":1}));
        assert!(
            matches!(&result.content[..], [Content::Text{text}] if text==r#"{"items":["ok"]}"#)
        );
        let fail = tool
            .execute(json!({"fail":true}), context())
            .await
            .unwrap_err();
        assert!(matches!(fail,ToolError::Failed(msg) if msg=="拒绝访问"));
        let cancel = CancellationToken::new();
        let stopped = tool
            .execute(json!({"abort":true}), context().with_cancel(cancel.clone()))
            .await
            .unwrap_err();
        assert!(matches!(stopped, ToolError::Cancelled));
        assert!(cancel.is_cancelled());
        let prior = ToolContext::new("must_not_run", "probe").with_cancel(cancel);
        assert!(matches!(
            tool.execute(json!({}), prior).await,
            Err(ToolError::Cancelled)
        ));
    }
}
