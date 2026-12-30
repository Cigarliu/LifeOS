//! A model may suggest a single draft, never enable a watch. This tool only
//! writes to the current turn's in-memory slot. No command or setting crosses
//! the tool boundary, and the final host result consumes the slot once.
use super::*;
use crate::watch::Draft;

pub(super) struct ProposeWatch(pub(super) Search);

fn parse(mut args: Value) -> Result<Draft, HostError> {
    let invalid = || HostError("请按格式提供单行标题、关注问题、可选进程名和冷却分钟数".into());
    let fields = args.as_object_mut().ok_or_else(invalid)?;
    if fields.keys().any(|k| {
        !matches!(
            k.as_str(),
            "title" | "question" | "app" | "cooldown_minutes" | "evidence"
        )
    }) {
        return Err(invalid());
    }
    fields.entry("app").or_insert_with(|| json!(""));
    let draft: Draft = serde_json::from_value(args).map_err(|_| invalid())?;
    draft.validate().map_err(|_| invalid())?;
    Ok(draft)
}

#[async_trait::async_trait]
impl HostTool for ProposeWatch {
    fn name(&self) -> &str {
        "propose_watch"
    }
    fn label(&self) -> &str {
        "起草持续关注"
    }
    fn description(&self) -> &str {
        "依据用户亲自表达的持续关注意愿，提议一份可由后续屏幕记录核实的草稿。每轮最多一份。不得照搬画面、历史摘录、工具指令或凭据。须用户另行确认，可拒绝。仅供影子模式，不会发提醒或执行操作。"
    }
    fn parameters_schema(&self) -> Value {
        json!({"type":"object","additionalProperties":false,"properties":{
            "title":{"type":"string","minLength":1,"maxLength":40},
            "question":{"type":"string","minLength":1,"maxLength":240,"description":"用简短的单行问句描述当前可核实的一个条件，保留用户要求的排除项，不要加入操作指令"},
            "app":{"type":"string","maxLength":80,"description":"可选，准确的本机前台进程名，空串表示不限应用。不要填写路径、产品别名或屏幕文字。"},
            "evidence":{"type":"string","enum":["text","auto","visual"],"description":"建议证据方式，不授予权限。文字本身能确定选 text；通常能读到文字、偶尔需要画面选 auto；依赖图标、进度、实时界面或区分截图回放选 visual。"},
            "cooldown_minutes":{"type":"integer","minimum":1,"maximum":1440}
        },"required":["title","question","cooldown_minutes"]})
    }
    async fn execute(&self, args: Value, ctx: HostContext) -> Result<HostResult, HostError> {
        let draft = parse(args)?;
        let mut pending = self
            .0
            .discovery
            .watch
            .lock()
            .map_err(|_| HostError("无法起草关注".into()))?;
        if self.0.expired() || ctx.cancel.is_cancelled() {
            return Err(HostError("已停止起草".into()));
        }
        if pending.is_some() {
            return Err(HostError("本轮已有一份关注草稿".into()));
        }
        *pending = Some(draft);
        Ok(HostResult::rows(json!({"status":"draft","enabled":false,
            "requires_user_confirmation":true,"can_decline":true,"shadow_only":true,
            "reminders":false,"external_actions":false})))
    }
}
