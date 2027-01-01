//! Bind an explicit follow-up to the original stored turn. The UI may supply
//! coordinates, never its own excerpt or account identity.
use super::*;
const MISSING: &str = "找不到这条引用的原始记录，请重新检索。";
pub(super) fn check_reference(
    s: &Search,
    v: &Value,
    ep: &crate::model_config::Config,
    rows: &[Value],
) -> Res<()> {
    let mid = v["referenceMid"]
        .as_i64()
        .filter(|n| *n > 0)
        .ok_or(MISSING)?;
    let start = v["referenceStart"]
        .as_i64()
        .filter(|n| *n > 0)
        .ok_or(MISSING)?;
    let at = s
        .scope
        .focus
        .ok_or("引用不在本次选择的时间或屏幕范围内，请核对查找范围。")?;
    let lane = s.scope.lane;
    if !ep.tools || !(0..=1).contains(&lane) || v["cursorLane"] != lane || at < start {
        return Err(MISSING.into());
    }
    let mut grants = session::Grants::new(ep);
    // chat_store has already checked the persisted frame and appKey in its
    // read snapshot. Never accept a sibling branch or skip an account change.
    for row in rows.iter().rev() {
        grants
            .previous(row)
            .ok_or("对话的模型或账号已变更，请切回原配置或重新检索。")?;
        if row["mid"] != mid {
            continue;
        }
        // Expiry of an activity summary, cursor or sibling blocks replay
        // of the old answer in history(). check_sources has already removed
        // every dead link. Only accept the exact surviving link below.
        if row["tools"] != true {
            return Err(MISSING.into());
        }
        let issued = row["issued"]
            .as_i64()
            .filter(|n| *n > 0 && *n <= s.scope.now)
            .ok_or(MISSING)?;
        let old = Scope::resolve(row, issued, true).map_err(|_| MISSING)?;
        if (old.lane >= 0 && old.lane != lane) || !(old.from..old.until).contains(&at) {
            return Err(MISSING.into());
        }
        let matched = row["refs"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|r| r["lane"] == lane && r["at"] == at && r["start"] == start)
            .ok_or(MISSING)?;
        let current = sight::read_record(&s.path, lane, at).map_err(|_| MISSING)?;
        if current["t"] != start || current["app"] != matched["app"] {
            return Err(MISSING.into());
        }
        return Ok(());
    }
    Err(MISSING.into())
}

pub(super) fn cancel_if_steered(items: &[Value], out: &mut Value) {
    if items.iter().any(|r| r["mode"] == "steer") {
        if let Some(o) = out.as_object_mut() {
            for key in ["reveal", "proposal", "watchDraft"] {
                o.remove(key);
            }
        }
    }
}

// A source ID proves provenance, not the truth of an assertion. Limit this
// deterministic check to concrete, high-impact claims with recognizable
// receipt language. Never treat a timeline sample or app name as a receipt.
fn unsupported(
    line: &str,
    links: &[&Value],
    views: &[Value],
    attached: bool,
) -> Option<&'static str> {
    if line.ends_with(['？', '?']) || line.starts_with("你问的是") || line.starts_with("用户原话")
    {
        return None;
    }
    if !links.is_empty() {
        for (screen, labels) in [
            (0, ["主屏", "屏幕 1", "屏幕1", "屏1", "屏 1", "屏幕一"]),
            (1, ["副屏", "屏幕 2", "屏幕2", "屏2", "屏 2", "屏幕二"]),
        ] {
            if labels.iter().any(|label| line.contains(label))
                && links.iter().all(|r| r["lane"] != screen)
            {
                return Some("这条引用与所述屏幕不一致，请核对原画面。");
            }
        }
    }
    let matches_view = |p: &&Value| {
        links
            .iter()
            .any(|r| p["lane"] == r["lane"] && p["start"] == r["start"] && p["at"] == r["at"])
    };
    let mut seen = views.iter().filter(|v| links.is_empty() || matches_view(v));
    let visual = seen.clone().next().is_some() || (attached && links.is_empty());
    if affirmative(line, &["我放大了截图", "我已放大", "我放大了画面"])
        && !seen.any(|p| p["crop"] == true)
    {
        return Some("本次没有对应的局部放大记录，无法核实细节。");
    }
    if !visual
        && affirmative(
            line,
            &[
                "从截图看到",
                "我看到了截图",
                "看图确认",
                "从画面上可以看到",
                "截图中可以看到",
            ],
        )
    {
        return Some("这次未取得对应图片，无法核实画面细节。");
    }
    if !visual && !links.is_empty() && links.iter().all(|r| r["sampled"] == true) {
        if let Some(warning) = action_warning(line) {
            return Some(warning);
        }
    }
    let tests: &[(&[&str], &[&str], &str)] = &[
        (
            &["已经退款", "已退款", "退款成功", "退款已到账"],
            &["已退款", "已经退款", "退款成功", "退款已到账", "退款完成"],
            "仅凭这条记录无法确认退款已完成。",
        ),
        (
            &["已经提交", "已提交", "提交成功"],
            &["已经提交", "已提交", "提交成功", "提交完成"],
            "仅凭这条记录无法确认提交成功。",
        ),
        (
            &[
                "构建通过",
                "构建已通过",
                "构建成功",
                "构建最终通过",
                "构建已经通过",
                "流水线通过",
            ],
            &[
                "构建通过",
                "构建已通过",
                "构建成功",
                "构建完成并通过",
                "build succeeded",
                "build successful",
                "all checks passed",
                "build passed",
                "流水线通过",
            ],
            "未找到这次构建通过的明确结果。",
        ),
        (
            &["已经付款", "已付款", "支付成功", "已支付"],
            &["已付款", "付款成功", "支付成功", "已支付", "已经付款"],
            "仅凭这条记录无法确认付款成功。",
        ),
        (
            &[
                "已发送消息",
                "已经回复了",
                "发送了消息",
                "聊过天",
                "聊了天",
                "聊过微信",
            ],
            &["消息已发送", "已发送消息", "发送成功", "我：", "我:"],
            "仅凭这条记录无法确认实际发送过消息。",
        ),
    ];
    for &(claims, signals, warning) in tests {
        if affirmative(line, claims)
            && !links.iter().any(|r| {
                r["sampled"] != true
                    && r["text"]
                        .as_str()
                        .is_some_and(|t| affirmative(&t.to_ascii_lowercase(), signals))
            })
        {
            return Some(if visual {
                "此处仅有图像线索，未能从文字确认结果。"
            } else {
                warning
            });
        }
    }
    None
}

// A foreground transition records states, not who performed an action.
// Only intercept an explicit attribution, preserving observations, quoted
// instructions, uncertainty and examples.
fn action_warning(line: &str) -> Option<&'static str> {
    if line.ends_with(['？', '?', '吗'])
        || line.starts_with("你问的是")
        || line.starts_with("用户原话")
    {
        return None;
    }
    const ACTIONS: &[&str] = &[
        "点击了",
        "点了",
        "按下了",
        "输入了",
        "执行了",
        "运行了",
        "敲了",
        "粘贴了",
        "双击了",
        "拖动了",
    ];
    let claimed = affirmative_if(line, ACTIONS, |before| {
        let before = before.trim_end();
        let actor = ["随后", "然后", "刚才", "手动", "先", "又"]
            .iter()
            .find_map(|word| before.strip_suffix(word))
            .unwrap_or(before);
        (actor.ends_with(['你', '您']) || actor.ends_with("用户"))
            && !["疑似", "推测", "猜测", "或许", "也许", "似乎", "好像", "`"]
                .iter()
                .any(|word| before.contains(word))
    });
    claimed.then_some("仅凭前后状态无法确认具体操作。")
}

fn affirmative(text: &str, terms: &[&str]) -> bool {
    affirmative_if(text, terms, |_| true)
}

fn affirmative_if(text: &str, terms: &[&str], applies: fn(&str) -> bool) -> bool {
    terms.iter().any(|term| {
        text.match_indices(term).any(|(idx, _)| {
            let before = text[..idx]
                .rsplit(['。', '！', '\n', '；', '，'])
                .next()
                .unwrap_or("");
            if !applies(before) {
                return false;
            }
            let after = &text[idx + term.len()..];
            ![
                "“",
                "‘",
                "「",
                "『",
                "\"",
                "如何",
                "帮助中心",
                "示例",
                "教程",
                "若",
                "怎样",
                "怎么",
                "能否",
                "例如",
                "假设",
            ]
            .iter()
            .any(|w| before.contains(w))
                && ![
                    "失败",
                    "未通过",
                    "不成功",
                    "错误",
                    "作废",
                    "已取消",
                    "待审批",
                    "？",
                    "?",
                    "吗",
                    "了吗",
                    "的订单",
                    "状态说明",
                ]
                .iter()
                .any(|w| after.trim_start().starts_with(w))
                && ![
                    "不",
                    "未",
                    "无",
                    "否",
                    "不能",
                    "无法",
                    "不确定",
                    "缺少",
                    "不可",
                    "没有",
                    "尚未",
                    "是否",
                    "可能",
                    "假如",
                    "如果",
                    "未知",
                    "待核实",
                    "并非",
                    "并不",
                    "unsuccess",
                    "not ",
                    "not a ",
                ]
                .iter()
                .any(|v| before.contains(v))
                && !after.starts_with(['吗', '？', '?'])
                && !after.starts_with("ful attempts")
                && !after.starts_with("了吗")
        })
    })
}

// Treat each run of adjacent source markers as the evidence for the
// preceding fragment. Never lend a valid receipt to its neighbor.
pub(super) fn check_claims(
    s: &Search,
    answer: &str,
    views: &[Value],
    attached: bool,
) -> Res<String> {
    let all = s.ids.lock().map_err(|_| "无法读取来源")?;
    // Omitting a marker must not turn a sampling-only lookup into an
    // eyewitness account. Never apply this fallback to a mixed evidence run.
    let mut live = all
        .iter()
        .filter(|r| r["pending"] != true && r["discarded"] != true)
        .peekable();
    let only_samples = !attached
        && views.is_empty()
        && live.peek().is_some()
        && live.all(|r| r["sampled"] == true);
    let mut output = String::with_capacity(answer.len());
    let mut code = false;
    // Remove model-internal blocks before segmenting. A closing tag and
    // a real claim may be emitted in the same SSE delta.
    let mut public = String::new();
    let mut tail = answer;
    while let Some((start, inner)) = tail.split_once("<think>") {
        public.push_str(start);
        tail = inner.split_once("</think>").map_or("", |(_, after)| after);
    }
    public.push_str(tail);
    for row in public.split_inclusive('\n') {
        if row.trim_start().starts_with("```") {
            code = !code;
            output.push_str(row);
            continue;
        }
        if code {
            output.push_str(row);
            continue;
        }
        let mut rest = row.trim_end_matches('\n');
        while !rest.is_empty() {
            let end = rest
                .find("【来源")
                .and_then(|i| rest[i..].find('】').map(|n| i + n + '】'.len_utf8()));
            let mut split = end.unwrap_or(rest.len());
            while rest[split..].starts_with("【来源") {
                let Some(n) = rest[split..].find('】') else {
                    break;
                };
                split += n + '】'.len_utf8();
            }
            let part = &rest[..split];
            rest = &rest[split..];
            let cell = part
                .rmatch_indices('|')
                .find(|(i, _)| !part[..*i].ends_with('\\'))
                .map_or(0, |(i, _)| i + 1);
            let (plain, ids, _) = extract_links(&part[cell..], all.len(), false);
            let links = ids
                .iter()
                .map(|i| &all[*i])
                .filter(|r| r["pending"] != true)
                .collect::<Vec<_>>();
            let is_marker = end.is_some() && !plain.contains("【来源");
            let visual_claim = [
                "我放大了截图",
                "我已放大",
                "我放大了画面",
                "从截图看到",
                "我看到了截图",
                "看图确认",
                "从画面上可以看到",
                "截图中可以看到",
            ]
            .iter()
            .any(|w| plain.contains(w));
            let warning = if is_marker || visual_claim {
                unsupported(&plain, &links, views, attached)
            } else if only_samples {
                action_warning(&plain)
            } else {
                None
            };
            if let Some(reason) = warning {
                let prefix = part[cell..]
                    .trim_start_matches([' ', '\t', '，', '。', '；', ',', '、', '|', '-']);
                output.push_str(&part[..part.len() - prefix.len()]);
                output.push_str(if rest.starts_with(['。', '，', '；', ',', '.']) {
                    reason.trim_end_matches('。')
                } else {
                    reason
                });
                for id in ids {
                    if all[id]["pending"] != true {
                        output.push_str(&format!("【来源:{}】", id + 1));
                    }
                }
            } else {
                output.push_str(part);
                if is_marker
                    && links.is_empty()
                    && !plain.is_empty()
                    && !plain.ends_with(['？', '?'])
                    && ![
                        "没有证据",
                        "无法确认",
                        "未核实",
                        "未找到",
                        "没有找到",
                        "不确定",
                        "尚未找到",
                    ]
                    .iter()
                    .any(|q| plain.contains(q))
                {
                    output.push_str("（此处引用无效，结论待核实）");
                }
            }
        }
        if row.ends_with('\n') {
            output.push('\n');
        }
    }
    Ok(output)
}

pub(super) fn withdrawals(text: &str) -> u64 {
    let lower = text.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| lower.contains(w));
    if has(&[
        "取消全部",
        "全部取消",
        "算了",
        "只说结论",
        "只告诉我",
        "cancel all",
    ]) {
        return 7;
    }
    let mut mask = 0;
    if has(&[
        "别跳",
        "不要跳",
        "别打开",
        "不要打开",
        "不用打开",
        "别定位",
        "不要定位",
        "don't open",
        "do not open",
    ]) {
        mask |= 1;
    }
    if has(&[
        "别记",
        "不要记",
        "别保存",
        "不要保存",
        "不用记",
        "别存",
        "don't remember",
        "do not remember",
    ]) {
        mask |= 2;
    }
    if has(&[
        "别关注",
        "不要关注",
        "别跟进",
        "取消关注",
        "不再关注",
        "don't monitor",
        "stop monitoring",
    ]) {
        mask |= 4;
    }
    mask
}
pub(super) fn withhold(out: &mut Value, mask: u64) {
    if let Some(fields) = out.as_object_mut() {
        for (flag, key) in [(1, "reveal"), (2, "proposal"), (4, "watchDraft")] {
            if mask & flag != 0 {
                fields.remove(key);
            }
        }
    }
}
