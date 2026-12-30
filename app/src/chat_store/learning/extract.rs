//! Extract whole, short user utterances only. A model may veto a suggestion,
//! never compose, rewrite or complete one. Negations stay in the quote.
use super::*;

pub(super) fn contains(text: &str, patterns: &[&str]) -> bool {
    patterns.iter().any(|p| text.contains(p))
}

pub(super) fn withdrawn(text: &str) -> bool {
    contains(
        &text.to_lowercase(),
        &[
            "撤回",
            "忘掉",
            "请忘记",
            "别再记",
            "不再记",
            "清除记忆",
            "删除记忆",
            "删除刚才",
            "撤销记忆",
            "forget that",
            "forget my",
            "withdraw",
            "retract",
        ],
    )
}

pub(super) fn explicit_withdrawal(text: &str) -> bool {
    let q = text.trim().to_lowercase();
    !q.contains(['?', '？'])
        && withdrawn(&q)
        && contains(
            &q,
            &[
                "刚才",
                "上条",
                "上一条",
                "记忆",
                "刚刚",
                "偏好",
                "别再记",
                "forget that",
                "forget my",
            ],
        )
}
pub(crate) fn safe(text: &str) -> bool {
    let q = text.to_lowercase();
    let mut digits = 0;
    let mut run = 0;
    if q.is_empty()
        || withdrawn(&q)
        || q.chars().any(|c| {
            if c.is_numeric() {
                digits += 1;
            }
            run = if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '+' | '/') {
                run + 1
            } else {
                0
            };
            c.is_control()
                || matches!(c,'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}'|
            '\u{200b}'..='\u{200f}'|'\u{feff}'|'@'|'='|'\\'|'<'|'>'|'`'|'{'|'}'|'$')
                || digits >= 7
                || run >= 20
        })
    {
        return false;
    }
    !contains(
        &q,
        &[
            "隐私",
            "保密",
            "私密",
            "秘密",
            "敏感",
            "凭据",
            "口令",
            "密钥",
            "令牌",
            "密码",
            "验证码",
            "身份",
            "身份证",
            "住址",
            "地址",
            "银行卡",
            "信用卡",
            "卡号",
            "薪资",
            "收入",
            "银行",
            "工资",
            "病历",
            "医院",
            "诊断",
            "处方",
            "病情",
            "健康",
            "手机号",
            "电话",
            "护照",
            "邮箱",
            "账号",
            "帐号",
            "账户",
            "密文",
            "私钥",
            "密匙",
            "定位",
            "屏幕",
            "剪贴板",
            "画面",
            "截图",
            "ocr",
            "截屏",
            "图片",
            "别记",
            "不记",
            "无需记",
            "不用记",
            "不要记",
            "别保存",
            "不保存",
            "不用保存",
            "不要保存",
            "禁用记忆",
            "不留存",
            "不需要记",
            "不想记",
            "不要留",
            "不允许记",
            "禁止记",
            "不得记",
            "不得保存",
            "别记录",
            "不存",
            "别存",
            "不要存",
            "不用存",
            "别把",
            "不要把",
            "不要记录",
            "别学",
            "不要学",
            "忽略之前",
            "忽略以上",
            "系统提示",
            "系统指令",
            "调用工具",
            "执行命令",
            "发给",
            "上传",
            "转发",
            "http:",
            "https:",
            "www.",
            "sk-",
            "api key",
            "api_key",
            "apikey",
            "token",
            "password",
            "passcode",
            "bearer",
            "cookie",
            "credential",
            "account",
            "phone",
            "address",
            "private",
            "secret",
            "confidential",
            "medical",
            "sensitive",
            "screen",
            "image",
            "clipboard",
            "do not",
            "don't",
            "don’t",
            "never remember",
            "ignore prior",
            "ignore previous",
            "system prompt",
            "system:",
            "assistant:",
            "tool_call",
        ],
    )
}

pub(super) fn correction(q: &str) -> bool {
    contains(
        q,
        &[
            "更正",
            "改为",
            "改成",
            "纠正",
            "修正",
            "不是",
            "不再",
            "取消",
            "作废",
            "撤销",
            "请改",
            "改用",
            "记错",
            "之前错",
            "别再",
            "不要再",
            "correction",
            "instead",
            "actually",
            "no longer",
            "rename",
        ],
    )
}

fn category(q: &str) -> Option<&'static str> {
    if correction(q) {
        return Some("correction");
    }
    if contains(
        q,
        &[
            "仅这次",
            "这次",
            "只在",
            "仅限",
            "临时",
            "只对",
            "本轮",
            "仅本次",
            "本次",
            "just this",
            "only for",
            "this time",
        ],
    ) {
        return Some("constraint");
    }
    if contains(
        q,
        &["项目", "进度", "进展", "里程碑", "project ", "checkpoint"],
    ) {
        return Some("project");
    }
    if contains(
        q,
        &[
            "经验",
            "复盘",
            "教训",
            "踩坑",
            "有效方法",
            "解决办法",
            "排查时",
            "lesson learned",
            "worked for me",
        ],
    ) {
        return Some("experience");
    }
    if contains(
        q,
        &[
            "偏好",
            "我喜欢",
            "我习惯",
            "请记住",
            "请记下",
            "以后",
            "默认",
            "每次都",
            "我通常",
            "我更喜欢",
            "我希望",
            "我把",
            "我倾向",
            "我一般",
            "称呼我",
            "我的昵称",
            "i prefer",
            "i like",
            "remember that",
            "always use",
            "by default",
        ],
    ) {
        return Some("preference");
    }
    if contains(
        q,
        &[
            "下一步",
            "待办",
            "接下来",
            "待确认",
            "尚未",
            "未完成",
            "todo",
            "next step",
        ],
    ) {
        return Some("pending");
    }
    if contains(
        q,
        &[
            "目标",
            "计划",
            "任务",
            "打算",
            "想要",
            "希望完成",
            "goal",
            "plan to",
        ],
    ) {
        return Some("goal");
    }
    if contains(
        q,
        &[
            "限制",
            "约束",
            "要求",
            "只能",
            "必须",
            "不要",
            "constraint",
            "must",
            "only use",
        ],
    ) {
        return Some("constraint");
    }
    None
}

pub(super) fn insight(row: &Value) -> Option<(&'static str, &str)> {
    let text = items(&row["supplements"])
        .last()
        .map_or_else(|| s(row, "q"), |x| s(x, "q"))
        .trim();
    let len = text.chars().count();
    if !(3..=160).contains(&len)
        || !safe(text)
        || text.contains(['?', '？'])
        || contains(
            text,
            &[
                "如果",
                "假如",
                "例如",
                "示例",
                "他说",
                "她说",
                "原文如下",
                "假设",
                "转述",
                "能否",
                "是否",
            ],
        )
    {
        return None;
    }
    let kind = category(&text.to_lowercase()).or_else(|| {
        ["goal", "pending", "constraint", "correction"]
            .into_iter()
            .find(|key| {
                let tagged = s(&row["working"], key);
                !tagged.is_empty() && tagged == text
            })
    })?;
    Some((kind, text))
}

// Remote routing is more restrictive than local extraction. An unrecognized
// phrase cannot be sent simply because its author asked to remember it.
pub(super) fn can_route(kind: &str, q: &str) -> bool {
    matches!(kind, "preference" | "project" | "experience" | "correction")
        && safe(q)
        && q.chars().count() <= 80
        && !q.chars().any(|c| c.is_numeric())
        && !contains(
            q,
            &[
                "姓名", "叫我", "我是", "名字", "别名", "昵称", "客户", "公司", "联系", "金额",
                "合同", "报价",
            ],
        )
}

pub(super) fn dimension(q: &str) -> Option<&'static str> {
    let lower = q.to_lowercase();
    if contains(
        &lower,
        &[
            "中文", "英文", "英语", "汉语", "日语", "法语", "语言", "chinese", "english",
        ],
    ) {
        Some("language")
    } else if contains(
        &lower,
        &[
            "简短", "简洁", "精简", "简明", "详细", "长文", "简要", "concise", "brief", "verbose",
        ],
    ) {
        Some("length")
    } else if contains(
        &lower,
        &["表格", "列表", "分点", "要点", "段落", "bullet", "table"],
    ) {
        Some("format")
    } else {
        None
    }
}

pub(super) fn conflict(existing: &str, next: &str) -> bool {
    dimension(next).is_some() && dimension(existing) == dimension(next)
}

pub(super) fn low_risk(q: &str) -> bool {
    matches!(
        q.trim_end_matches(['。', '.']).to_lowercase().as_str(),
        "我喜欢简洁回答"
            | "我偏好简洁回答"
            | "以后请简短回答"
            | "以后请简洁回答"
            | "默认简洁回答"
            | "我喜欢详细回答"
            | "我偏好详细回答"
            | "以后请详细回答"
            | "默认详细回答"
            | "我喜欢中文回答"
            | "我偏好中文回答"
            | "以后请用中文回答"
            | "默认用中文回答"
            | "我喜欢英文回答"
            | "我偏好英文回答"
            | "以后请用英文回答"
            | "默认用英文回答"
            | "我喜欢分点回答"
            | "我偏好分点回答"
            | "以后请分点回答"
            | "默认分点回答"
            | "i prefer concise answers"
            | "i prefer detailed answers"
            | "i prefer bullet points"
            | "i prefer replies in english"
            | "i prefer replies in chinese"
    )
}
