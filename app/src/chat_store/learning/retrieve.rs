//! Bounded local ranking. The common cold path reuses confirmed-note reads,
//! with no network, embedding model, archive scan or transcript replay.
use super::*;
use extract::contains;

pub(crate) fn recall_for(path: &Path, v: &Value) -> Res<Vec<String>> {
    if v["memoryEnabled"] != true || v["tools"] != true || s(v, "grant").is_empty() {
        return Ok(Vec::new());
    }
    let db = Db::reader(path)?;
    if !ready(&db)? {
        return Ok(Vec::new());
    }
    let mut result = Vec::new();
    let mut learned = Vec::new();
    for note in notes(&db, "", MAX_MEMORIES)? {
        let text = s(&note, "text").to_string();
        if note["automatic"] != true {
            result.push(text);
            continue;
        }
        if v["memoryAuto"] != true {
            continue;
        }
        let id = n(&note, "id");
        db.query(
            "SELECT first,second,proof FROM chat_auto WHERE id=?",
            &[id],
            |r| {
                let proof = unseal("auto", id, r.bytes(2))?;
                let now = n(v, "issued");
                let at = n(&proof, "at");
                if r.n(0) == n(&proof, "first")
                    && r.n(1) == n(&proof, "second")
                    && proof["grant"] == v["grant"]
                    && at > 0
                    && now >= at
                    && now - at <= AGE
                {
                    learned.push(text.clone());
                }
                Ok(())
            },
        )?;
    }
    learned.retain(|p| !result.iter().any(|x| extract::conflict(x, p)));
    result.extend(learned);
    Ok(result)
}

fn terms(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !c.is_alphanumeric() || "的和与是我你他在把为了吗，。".contains(c))
        .filter(|s| s.chars().count() >= 2)
        .map(str::to_lowercase)
}

fn project(text: &str) -> Option<&str> {
    if let Some((name, _)) = text
        .strip_prefix("【项目·")
        .and_then(|p| p.split_once('】'))
    {
        return (!name.is_empty()).then_some(name);
    }
    let (prefix, suffix) = text.split_once("项目")?;
    let mut name = prefix.trim();
    for marker in ["请记住", "关于", "更新", "更正", "请记下", "我的"] {
        name = name
            .strip_prefix(marker)
            .unwrap_or(name)
            .trim_start_matches([' ', '：', ':', '，', ',']);
    }
    if name.is_empty() {
        name = suffix
            .trim_start_matches(['：', ':', ' '])
            .split(['，', '。', '：', ',', ':', ' '])
            .next()?;
    }
    (name.chars().count() >= 2).then_some(name)
}

// The host's date label is not a phone number. Only skip the exact numeric
// date slot in an explicit project checkpoint; still check the full payload.
fn safe_note(text: &str) -> bool {
    if let Some((header, rest)) = text
        .strip_prefix("【项目·")
        .and_then(|s| s.split_once('】'))
    {
        if let Some((date, quote)) = rest.split_once("  用户记录  ") {
            return date
                .chars()
                .all(|c| c.is_ascii_digit() || matches!(c, '-' | ' ' | ':'))
                && safe(header)
                && safe(quote);
        }
    }
    safe(text)
}

fn named(text: &str, name: &str) -> bool {
    if !name.is_ascii() {
        return text.contains(name);
    }
    text.match_indices(name).any(|(i, _)| {
        !text[..i].ends_with(|c: char| c.is_ascii_alphanumeric())
            && !text[i + name.len()..].starts_with(|c: char| c.is_ascii_alphanumeric())
    })
}

// Do not apply an unrelated project's settings based on generic words like
// “progress” or “next”. Prefer complete names/aliases over a partial match.
fn score(text: &str, q: &str) -> u8 {
    let lower = text.to_lowercase();
    if let Some(name) = project(&lower) {
        return if named(q, name) { 10 } else { 0 };
    }
    if lower.contains("项目") {
        return 0;
    }
    if ["代表", "是指", "指的是", "指", "就是", "简称", " means "]
        .iter()
        .filter_map(|separator| lower.split_once(separator))
        .any(|(name, _)| name.trim().chars().count() >= 2 && named(q, name.trim()))
    {
        return 8;
    }
    if terms(&lower).any(|word| {
        named(q, &word)
            && !matches!(
                word.as_str(),
                "之前"
                    | "现在"
                    | "喜欢"
                    | "偏好"
                    | "用户"
                    | "记住"
                    | "项目"
                    | "最近"
                    | "上次"
                    | "下次"
                    | "以后"
                    | "待办"
                    | "工作"
                    | "this"
                    | "the"
                    | "to"
                    | "and"
                    | "use"
            )
    }) {
        return 7;
    }
    if terms(q).any(|word| lower.contains(&word) && word.chars().count() >= 3) {
        return 6;
    }
    if extract::dimension(&lower).is_some()
        && (extract::low_risk(&lower)
            || contains(
                &lower,
                &["回答", "回复", "默认", "偏好", "prefer", "answer", "reply"],
            ))
    {
        return 3;
    }
    0
}

fn visible(item: &Value, v: &Value) -> bool {
    let at = n(item, "at");
    let now = n(v, "issued");
    at > 0
        && at <= now
        && now - at <= AGE
        && item["grant"] == v["grant"]
        && item["lane"] == v["lane"]
        && item["scope"] == v["scope"]
        && match s(v, "scope") {
            "all" => true,
            "today" | "week" => n(v, "scopeFrom") > 0 && at >= n(v, "scopeFrom"),
            _ => false,
        }
}

fn public(item: &Value, cross: bool) -> Value {
    json!({"kind":if cross{"source"}else{s(item,"kind")},"text":item["text"],"at":item["at"]})
}

fn history_quotes(path: &Path, v: &Value, q: &str, cross: bool) -> Res<Vec<Value>> {
    let cid = n(v, "cid");
    if cid <= 0
        || n(v, "parentCid") > 0
        || n(v, "beforeMid") > 0
        || n(v, "parentMid") > 0
        || s(v, "grant").is_empty()
        || v["memoryEnabled"] != true
        || v["tools"] != true
    {
        return Ok(Vec::new());
    }
    let db = Db::reader(path)?;
    if !present(&db)? || (cross && branch(&db, cid)?) {
        return Ok(Vec::new());
    }
    let sql = if cross {
        "SELECT l.id,l.cid,l.mid,l.body FROM chat_learning l
         WHERE l.cid<>? AND l.stage>0 AND NOT EXISTS
           (SELECT 1 FROM chat_guards g WHERE g.cid=l.cid AND g.input=0 AND g.parent<>0)
         AND NOT EXISTS(SELECT 1 FROM chat_learning newer WHERE newer.cid=l.cid AND newer.stage=0)
         ORDER BY l.id DESC LIMIT 16"
    } else {
        "SELECT id,cid,mid,body FROM chat_learning WHERE cid=? AND stage>0 ORDER BY id DESC LIMIT 12"
    };
    let mut result = Vec::new();
    let mut seen = Vec::new();
    let mut topics = Vec::new();
    let mut boundary = false;
    db.query(sql, &[cid], |r| {
        if boundary || result.len() >= if cross { 2 } else { 4 } {
            return Ok(());
        }
        let item = read(r.n(0), r.n(1), r.n(2), r.bytes(3))?;
        if !visible(&item, v) {
            if !cross {
                boundary = true;
            }
            return Ok(());
        }
        let kind = s(&item, "kind");
        let text = s(&item, "text");
        let topic = project(text).map(str::to_lowercase);
        if topic.as_ref().is_some_and(|name| topics.contains(name)) {
            return Ok(());
        }
        if cross {
            if !matches!(
                kind,
                "project" | "correction" | "goal" | "experience" | "pending"
            ) || score(s(&item, "text"), q) < 6
                || seen.contains(&r.n(1))
            {
                return Ok(());
            }
            seen.push(r.n(1));
        } else if result.iter().any(|row: &Value| s(row, "kind") == kind) {
            return Ok(());
        }
        if let Some(name) = topic {
            topics.push(name);
        }
        result.push(public(&item, cross));
        Ok(())
    })?;
    Ok(result)
}

pub(crate) fn proactive(path: &Path, v: &Value, confirmed: &[String]) -> Res<Value> {
    let mut result = json!({"summary":[],"recalled":[]});
    let q = s(v, "q").trim().to_lowercase();
    if v["memoryEnabled"] != true
        || v["tools"] != true
        || s(v, "grant").is_empty()
        || q.is_empty()
        || extract::withdrawn(&q)
        || extract::correction(&q)
        || contains(
            &q,
            &[
                "别用记忆",
                "不要使用记忆",
                "别记",
                "不要记",
                "不记",
                "不保存",
                "私密",
                "隐私",
                "ignore memory",
                "do not remember",
                "don't remember",
                "only this time",
                "这次只",
                "仅这次",
            ],
        )
    {
        return Ok(result);
    }
    let mut ranked = confirmed
        .iter()
        .take(MAX_MEMORIES as usize)
        .filter_map(|text| {
            let rank = score(text, &q);
            (rank > 0
                && text.chars().count() <= 240
                && safe_note(text)
                && !extract::conflict(text, &q))
            .then_some((rank, text))
        })
        .collect::<Vec<_>>();
    ranked.sort_by_key(|(rank, _)| std::cmp::Reverse(*rank));
    let mut recalled = Vec::new();
    let mut groups = Vec::new();
    for (_, text) in ranked {
        if recalled.len() >= 3 {
            break;
        }
        if let Some(group) = project(text).or_else(|| extract::dimension(text)) {
            if groups.contains(&group) {
                continue;
            }
            groups.push(group);
        }
        recalled.push(
            json!({"kind":if project(text).is_some(){"project"}else{"confirmed"},
            "text":text,"at":0}),
        );
    }
    let mut summary = history_quotes(path, v, &q, false)?;
    if contains(
        &q,
        &[
            "上次",
            "之前",
            "上回",
            "前次",
            "此前",
            "前面说",
            "接着",
            "继续",
            "last time",
            "earlier",
            "previous",
        ],
    ) && recalled.len() < 3
    {
        let quoted = history_quotes(path, v, &q, true)?;
        let filtered = quoted
            .into_iter()
            .filter(|row| {
                let text = s(row, "text");
                !recalled.iter().any(|known| {
                    let note = s(known, "text");
                    text == note || project(text).is_some_and(|name| project(note) == Some(name))
                })
            })
            .take(3 - recalled.len())
            .collect::<Vec<_>>();
        recalled.extend(filtered);
    }
    let mut left = 640;
    for rows in [&mut recalled, &mut summary] {
        rows.retain(|item| {
            let len = s(item, "text").chars().count();
            if len > left {
                return false;
            }
            left -= len;
            true
        });
    }
    result["summary"] = Value::Array(summary);
    result["recalled"] = Value::Array(recalled);
    Ok(result)
}
