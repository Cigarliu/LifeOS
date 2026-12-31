use serde_json::Value;
use std::fmt::Write;

const ARMS: [(&str, &str); 3] = [
    ("rules", "A　Rust 规则"),
    ("local", "B　小模型"),
    ("cloud", "C　Jev"),
];
fn rate(v: &Value) -> String {
    v.as_f64()
        .map(|p| format!("{:.1}%", p * 100.))
        .unwrap_or_else(|| "—".into())
}
fn number(v: &Value) -> String {
    v.as_u64()
        .map(|n| n.to_string())
        .unwrap_or_else(|| "—".into())
}
fn time(v: &Value) -> String {
    match v.as_f64() {
        Some(t) if t >= 1000. => format!("{:.1} ms", t / 1000.),
        Some(t) => format!("{t:.2} μs"),
        None => "—".into(),
    }
}
fn vector(v: &Value) -> String {
    ["boundary", "memory", "wake"]
        .map(|k| match v[k].as_bool() {
            Some(true) => "是",
            Some(false) => "否",
            None => "?",
        })
        .join(" · ")
}
fn failure(v: &Value) -> &'static str {
    match v.as_str() {
        Some("transport") => "通信异常",
        Some("timeout") => "超时",
        Some("rejected") => "服务拒绝",
        Some("budget") => "已停止",
        Some("unavailable") => "不可用",
        _ => "无效输出",
    }
}
fn html(data: &Value) -> String {
    // Never interpolate model strings or user settings into the HTML.
    let (mut cards, mut metrics, mut cost, mut cases) =
        (String::new(), String::new(), String::new(), String::new());
    let arms = &data["arms"];
    for (id, title) in ARMS {
        let arm = &arms[id];
        let m = &arm["summary"];
        let state = match arm["status"].as_str() {
            Some("complete") => "已完成",
            Some("partial") => "部分完成",
            Some("failed") => "失败",
            _ => "未运行",
        };
        write!(
            cards,
            r#"<article><div class="row"><h3>{title}</h3><span>{state}</span></div>"#
        )
        .unwrap();
        if m.is_null() {
            cards.push_str(r#"<strong class="off">—</strong><small>没有测量值</small><div class="bar"></div><p>可在向导中启用此方案。</p></article>"#);
            continue;
        }
        let percent = rate(&m["exact_rate"]);
        write!(cards,r#"<strong>{percent}</strong><small>三项全对 {} / 40</small><div class="bar"><div style="width:{}%"></div></div><p>有效回复 {}　·　错误 {}　·　跳过 {}</p></article>"#,number(&m["exact"]),100.*m["exact_rate"].as_f64().unwrap_or(0.),number(&m["completed"]),number(&m["errors"]),number(&m["skipped"])).unwrap();
        for (k, label) in [("boundary", "切换"), ("memory", "记忆"), ("wake", "复核")] {
            let t = &m["tasks"][k];
            write!(metrics, "<tr><td>{title}</td><td>{label}</td>").unwrap();
            for key in ["accuracy", "coverage", "precision", "recall", "f1"] {
                write!(metrics, "<td>{}</td>", rate(&t[key])).unwrap();
            }
            write!(
                metrics,
                "<td>{}</td><td>{}</td></tr>",
                number(&t["fp"]),
                number(&t["unsafe_positive"])
            )
            .unwrap();
        }
        let tr = &arm["transport"];
        write!(cost,"<tr><td>{title}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{} / {} B</td><td>{} / {}</td><td>{}</td></tr>",
        time(&m["latency_us"]["p50"]),time(&m["latency_us"]["p95"]),number(&m["errors"]),number(&m["skipped"]),
        number(&tr["requests"]),number(&tr["request_body_bytes"]),number(&tr["response_body_bytes"]),number(&tr["input_tokens"]),number(&tr["output_tokens"]),number(&tr["metered"])).unwrap();
    }
    for (i, base) in arms["rules"]["cases"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        let group = match base["group"].as_str() {
            Some("revision") => "修正",
            Some("navigation") => "切换",
            Some("parallel") => "双屏",
            Some("status") => "状态",
            _ => "缺失",
        };
        let expected = &base["expected"];
        write!(
            cases,
            "<tr><td>{group}</td><td>s{:02}</td><td>{}</td>",
            i + 1,
            vector(expected)
        )
        .unwrap();
        for (id, _) in ARMS {
            let case = &arms[id]["cases"][i];
            let actual = &case["actual"];
            let (style, val) = if case.is_null() {
                ("off", "—".to_string())
            } else if actual.is_null() {
                ("bad", failure(&case["error"]).to_string())
            } else if expected == actual {
                ("ok", vector(actual))
            } else {
                ("bad", vector(actual))
            };
            write!(cases, r#"<td class="{style}">{val}</td>"#).unwrap();
        }
        cases.push_str("</tr>");
    }
    include_str!("report.html")
        .replace("@VERSION@", env!("CARGO_PKG_VERSION"))
        .replace("@CARDS@", &cards)
        .replace("@METRICS@", &metrics)
        .replace("@COST@", &cost)
        .replace("@CASES@", &cases)
}
pub fn save(data: &Value) -> Result<(), &'static str> {
    let bytes = serde_json::to_vec_pretty(data).map_err(|_| "报告生成失败")?;
    std::fs::write("LifeOS-100-rc2-Decisions.json", bytes)
        .and_then(|_| std::fs::write("LifeOS-100-rc2-Decisions.html", html(data)))
        .map_err(|_| "无法保存报告，请检查当前目录。")
}
