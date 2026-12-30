use super::*;
use crate::{archive::Archive, watch::Watch};
use serde_json::json;
use std::sync::atomic::Ordering;

// Intent only determines whether to OFFER a grant. consent() binds the exact
// prompt + destination + range. Neither OCR nor a model can provide the grant.
pub(in crate::ask) fn wants_review(v: &Value) -> bool {
    let q = super::super::string(v, "q").to_lowercase();
    let has = |list: &[&str]| list.iter().any(|s| q.contains(s));
    if has(&[
        "别查",
        "不要查",
        "不用查",
        "无需查",
        "不要读取",
        "别读取",
        "不允许",
        "不要发送",
        "别发送",
        "禁止",
        "do not",
        "don't",
        "don’t",
        "never ",
    ]) {
        return false;
    }
    (has(&["关注", "监控规则", "跟进规则", "监测规则"])
        && has(&[
            "命中",
            "误报",
            "触发",
            "关注记录",
            "关注历史",
            "关注结果",
            "有没有报",
            "报过几次",
            "提醒过",
            "漏报",
            "关注的规则最近",
            "关注的任务进展",
            "关注的事情怎么样",
        ]))
        || (has(&["让你关注", "后台关注", "关注规则", "持续关注的"])
            && has(&[
                "几次",
                "几条",
                "多少次",
                "多少条",
                "有没有",
                "是否",
                "发生过",
                "怎么样了",
                "进展如何",
            ]))
        || (has(&["watch ", "watchlist", "watch_", "watch-"])
            && has(&[
                "hit",
                "history",
                "triggered",
                "false positive",
                "matches",
                "review_watch",
            ]))
        || q.contains("review_watch")
}

pub(in crate::ask) fn enable_review(s: &Search, v: &Value, tools: &mut Vec<Box<dyn HostTool>>) {
    if v["consent"] == true && v["rememberText"] != true && wants_review(v) {
        tools.push(Box::new(ReviewWatch {
            search: s.clone(),
            question: super::super::string(v, "q").to_lowercase(),
        }));
    }
}

struct ReviewWatch {
    search: Search,
    question: String,
}

#[async_trait::async_trait]
impl HostTool for ReviewWatch {
    fn name(&self) -> &str {
        "review_watch"
    }
    fn label(&self) -> &str {
        "核对关注命中"
    }
    fn description(&self) -> &str {
        "查指定范围仍可回看的关注命中。可用用户原话中的短词在本机筛选规则标题。group 仅在本次查询内区分规则。仅供定位，请用 screen、at 复核原画面。"
    }
    fn parameters_schema(&self) -> Value {
        json!({"type":"object","additionalProperties":false,"properties":{
            "title":{"type":"string","maxLength":40},
            "screen":{"type":"integer","enum":[1,2]},
            "from":{"type":"integer"},"until":{"type":"integer"},
            "offset":{"type":"integer","minimum":0,"maximum":63}
        }})
    }
    async fn execute(&self, mut args: Value, ctx: HostContext) -> Result<HostResult, HostError> {
        let bad = || HostError("请检查关注查询范围，筛选限本次问题中的规则标题短词".into());
        let fields = args.as_object_mut().ok_or_else(bad)?;
        let title = match fields.remove("title") {
            Some(Value::String(term)) => term.trim().to_lowercase(),
            None => String::new(),
            _ => return Err(bad()),
        };
        if title.chars().count() > 40 || !self.question.contains(&title) {
            return Err(bad());
        }
        let offset = match fields.remove("offset") {
            Some(v) => v.as_u64().filter(|n| *n < 64).ok_or_else(bad)? as usize,
            None => 0,
        };
        let s = &self.search;
        let (from, until, lane) = s.bounds(&args, false).map_err(discovery::failure)?;
        let stopped = || ctx.cancel.is_cancelled() || s.expired();
        if stopped() {
            return Err(HostError("已停止检索".into()));
        }
        s.take_lookup().map_err(discovery::failure)?;
        let db = Archive::read_snapshot(&s.path).map_err(discovery::failure)?;
        let mut page = Watch::review_hits(&db, s.scope.now, from..until, lane, &title, stopped)
            .map_err(discovery::failure)?;
        db.end_snapshot().map_err(discovery::failure)?;
        if stopped() {
            return Err(HostError("已停止检索".into()));
        }
        let items = page["items"].as_array_mut().ok_or_else(bad)?;
        let total = items.len();
        if offset > total {
            return Err(bad());
        }
        let end = (offset + 12).min(total);
        items.truncate(end);
        items.drain(..offset);
        page["from"] = json!(from);
        page["until"] = json!(until);
        page["evidence"] = json!("watch_candidates_only");
        page["partial"] = json!(end < total);
        if end < total {
            page["next_offset"] = json!(end)
        }
        page["note"]=json!("仅列尚保留且可回看的命中。总数含误报(user_rejected)及未核实(unreviewed)，各页勿相加。非事实证据，零条不代表没发生。");
        s.completed.fetch_add(1, Ordering::Relaxed);
        Ok(HostResult::rows(page))
    }
}

#[cfg(test)]
mod tests;
