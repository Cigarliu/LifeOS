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

// Destructive action needs a standalone imperative. A refusal to read
// memory is intentionally much broader. Quotes, questions, explanations,
// double negatives and requests to delete other objects cannot erase data.
pub(crate) fn explicit_withdrawal(text: &str) -> bool {
    let q = text
        .trim()
        .trim_end_matches(['。', '！', '!', '.'])
        .trim()
        .to_lowercase();
    let command = ["请帮我", "请你", "请", "帮我", "please "]
        .into_iter()
        .find_map(|prefix| q.strip_prefix(prefix))
        .unwrap_or(&q)
        .trim();
    if matches!(
        command,
        "forget that"
            | "forget what i just said"
            | "forget my last message"
            | "forget this conversation"
            | "清除记忆"
            | "删除记忆"
            | "清空记忆"
            | "撤销记忆"
    ) {
        return true;
    }
    let Some(rest) = ["忘掉", "忘记", "撤回", "撤销", "清除", "删除", "清空"]
        .into_iter()
        .find_map(|verb| command.strip_prefix(verb))
    else {
        return false;
    };
    let Some(tail) = [
        "刚才",
        "刚刚",
        "我刚才",
        "我刚刚",
        "上一条",
        "上条",
        "上一个",
        "本次对话",
        "当前对话",
        "本轮",
        "这次对话",
        "本会话",
        "这段对话",
    ]
    .into_iter()
    .find_map(|when| rest.trim().strip_prefix(when)) else {
        return false;
    };
    matches!(
        tail.trim(),
        "" | "说的"
            | "说的内容"
            | "说的话"
            | "的内容"
            | "的记忆"
            | "的偏好"
            | "的约定"
            | "的对话"
            | "的消息"
            | "的摘要"
            | "的候选"
            | "的备忘"
            | "的记录"
            | "提到的偏好"
            | "保存的记忆"
            | "保存的偏好"
    )
}
// Honor an explicit refusal before both tool registration and execution.
// Ignore inserted punctuation, case, zero-width characters and spacing.
pub(crate) fn opt_out(text: &str) -> bool {
    let q: String = text
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect();
    if explicit_withdrawal(text)
        || withdrawn(text)
        || contains(
            &q,
            &[
                "私密",
                "保密",
                "无痕",
                "隐私模式",
                "隐私对话",
                "临时对话",
                "临时问答",
                "临时会话",
                "无痕问答",
                "私密问答",
                "一次性对话",
                "临时聊天",
                "不用记忆",
                "不想用记忆",
                "不用任何记忆",
                "请勿保存",
                "请勿记录",
                "请勿记住",
                "不保存",
                "不要保存",
                "不用保存",
                "别保存",
                "禁止保存",
                "不要记录",
                "禁止记录",
                "不用记录",
                "别记录",
                "不记录",
                "不留存",
                "不存储",
                "不要存",
                "禁止存",
                "别存",
                "不许存",
                "不用存",
                "不入库",
                "不要学",
                "别学",
                "别记",
                "不记住",
                "无需记",
                "不要记",
                "不许记",
                "不用记",
                "不允许记",
                "不能记",
                "不需要记",
                "禁止记",
                "不可记",
                "不想记",
                "别再记",
                "不得记",
                "不要留下",
                "不要留痕",
                "关掉记忆",
                "关闭记忆",
                "禁用记忆",
                "忽略记忆",
                "忽略历史",
                "只看这条",
                "别用之前",
                "不使用之前",
                "不要使用之前",
                "不要参考之前",
                "不要参考历史",
                "不要联系上文",
                "不要保留",
                "不保留",
                "别保留",
                "offtherecord",
                "incognito",
                "privatechat",
                "privatemode",
                "temporarychat",
                "keepthisprivate",
                "dontremember",
                "donotremember",
                "neversave",
                "dontsave",
                "donotsave",
                "dontstore",
                "donotstore",
                "neverremember",
                "ignorememory",
                "withoutmemory",
                "withoutusingmemory",
                "nomemory",
                "disablememory",
                "donotrecord",
                "dontrecord",
            ],
        )
    {
        return true;
    }
    [
        "别用",
        "别再用",
        "别使用",
        "别读取",
        "别查",
        "别回忆",
        "别参考",
        "别关联",
        "别结合",
        "别调用",
        "别把",
        "别将",
        "别写",
        "别开",
        "别启用",
        "不需要",
        "不开启",
        "不启用",
        "不写入",
        "禁止",
        "不得",
        "不许",
        "不允许",
        "不要",
        "无需",
        "不用",
        "不使用",
        "不能",
        "不读取",
        "不参考",
        "不调用",
        "忽略",
        "dont",
        "donot",
        "never",
        "ignore",
    ]
    .iter()
    .any(|p| {
        q.split_once(p).is_some_and(|(_, tail)| {
            contains(
                tail,
                &[
                    "记忆",
                    "记录",
                    "之前的对话",
                    "聊天内容",
                    "以前的聊天",
                    "以前的对话",
                    "过去的聊天",
                    "过去的对话",
                    "过往聊天",
                    "过往对话",
                    "之前的聊天",
                    "此前的对话",
                    "此前的聊天",
                    "旧对话",
                    "旧聊天",
                    "previouschat",
                    "previousconversation",
                    "priorconversation",
                    "pastchat",
                    "上文",
                    "我的偏好",
                    "前文",
                    "历史",
                    "memory",
                    "memories",
                    "history",
                    "priorchat",
                ],
            )
        })
    })
}

fn temporary(q: &str) -> bool {
    contains(
        q,
        &[
            "仅这次",
            "这一次",
            "这次",
            "此次",
            "本次",
            "只在",
            "仅限",
            "临时要求",
            "临时用",
            "只对",
            "本轮",
            "这轮",
            "仅今天",
            "只限今天",
            "只用一次",
            "justthis",
            "onlyfor",
            "thistime",
            "fornow",
            "todayonly",
            "thisonce",
            "onetimeonly",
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
            "诊疗",
            "治疗",
            "服药",
            "处方",
            "焦虑",
            "抑郁",
            "精神科",
            "手术",
            "病症",
            "疾病",
            "诊所",
            "病例",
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
            "treatment",
            "anxiety",
            "depression",
            "diagnos",
            "prescription",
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
        || temporary(&text.to_lowercase().replace(char::is_whitespace, ""))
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
    // Even with both grants, arbitrary names and project/medical prose
    // cannot leave the device through the background channel.
    kind == "preference" && low_risk(q)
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

#[test]
fn refusals_include_chat_history_and_disabling_memory() {
    for q in [
        "不需要开启记忆。岚谷项目怎么样？",
        "请别将我的偏好写入记忆。",
        "这次不要参考我以前的聊天内容。",
        "别启用记忆。",
        "别查之前的聊天。",
        "请忽略旧对话。",
        "Please don't refer to previous conversations.",
    ] {
        assert!(opt_out(q), "{q}");
        assert!(!explicit_withdrawal(q), "{q}");
    }
    for q in [
        "请参考我之前的聊天。",
        "我的偏好不需要修改。",
        "不需要解释，直接回答。",
    ] {
        assert!(!opt_out(q), "{q}");
    }
}
