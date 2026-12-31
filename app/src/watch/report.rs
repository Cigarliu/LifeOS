//! Offline aggregate-only field report, compiled out of LifeOS.exe.
use super::*;
fn html(book: &Book) -> String {
    let u = &book.stats;
    let mut ms = u.saved_ms.clone();
    ms.sort_unstable();
    let percentile = |p: usize| match ms.get((p * ms.len()).div_ceil(100).saturating_sub(1)) {
        Some(t) => format!("{t} ms"),
        None => "无样本".into(),
    };
    let correct = book.hits.iter().filter(|h| h.feedback == "correct").count();
    let incorrect = book
        .hits
        .iter()
        .filter(|h| h.feedback == "incorrect")
        .count();
    let precision = if correct + incorrect == 0 {
        "待标记".into()
    } else {
        format!(
            "{:.1}%",
            100. * correct as f64 / (correct + incorrect) as f64
        )
    };
    let on = book
        .policies
        .iter()
        .filter(|p| p.state == Status::Enabled)
        .count();
    let mut rows = String::new();
    for (name, n) in [
        (
            "已开启 / 全部规则",
            format!("{on} / {}", book.policies.len()),
        ),
        ("已处理判断批次", u.batches.to_string()),
        (
            "屏幕 1 / 屏幕 2 已处理批次",
            format!("{} / {}", u.per_display[0], u.per_display[1]),
        ),
        ("画面判断成功的批次", u.visual.to_string()),
        ("问题判断数", book.checks.to_string()),
        ("证据不足", book.unknown.to_string()),
        ("服务或取证失败批次", u.failures.to_string()),
        ("已保存的重复跳过数（下限）", u.dedup.to_string()),
        (
            "工作线程耗时 P50 / P95",
            format!("{} / {}", percentile(50), percentile(95)),
        ),
        ("保留命中数", book.hits.len().to_string()),
        ("已标正确 / 误报", format!("{correct} / {incorrect}")),
        ("已标注命中准确率", precision),
    ] {
        rows.push_str(&format!("<tr><td>{name}</td><th>{n}</th></tr>"))
    }
    format!(
        r#"<!doctype html><html lang="zh-CN"><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'"><title>LifeOS · 静默验证</title>
<style>body{{background:#eef2fa;color:#202f4b;font:15px/1.7 'Microsoft YaHei UI',sans-serif;margin:4vw auto;max-width:680px;padding:18px}}b{{color:#405dc9}}main{{background:white;padding:5%;border-radius:22px}}table{{width:100%;border-collapse:collapse;margin:16px 0}}th,td{{padding:11px 4px;border-bottom:1px solid #e6eaf4}}th{{text-align:right}}p{{color:#536883}}</style>
<main><b>LifeOS 1.0.0-rc.2　 /　 本机统计</b><h1>后台关注 · 静默验证</h1>
<p>仅统计判断结果。通知遵循托盘设置，不会自动发送对话或执行工具。</p><table>{rows}</table>
<p>命中和人工标注取最近 7 天内保留的最多 64 条。未标记的命中不参与准确率计算。未采集漏报真值，无法据此推断召回率。</p>
<p>其余计数自首次使用或清空历史后累计。每批最多处理十个命题，画面判断失败计入失败批次。耗时取最近 {} 个已处理批次，从读取记录至完成处理，含画面解码和画面判断失败的批次，不含调度等待。重复计数随下次写入保存。</p></main></html>"#,
        ms.len()
    )
}
#[cfg(all(windows, feature = "acceptance"))]
pub fn run() -> i32 {
    let result = (|| -> Res<Book> {
        let root = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("路径不可用")?)
            .join("LifeOS")
            .join("Rewind");
        if !root.is_absolute() {
            return Err("路径不可用".into());
        }
        let db = Archive::cursor_snapshot(&crate::storage::locate_readonly(&root)?)?;
        let mut b = Book::load(&db)?;
        b.clean(crate::now());
        Ok(b)
    })();
    let Ok(book) = result else { return 2 };
    let Ok(exe) = std::env::current_exe() else {
        return 9;
    };
    if crate::activity_check::publish(
        &exe.with_file_name("LifeOS-100-rc2-Watch.html"),
        &html(&book),
    )
    .is_err()
    {
        return 9;
    }
    if book.checks == 0 {
        5
    } else {
        0
    }
}
#[test]
fn export_never_formats_untrusted_strings() {
    let mut b = Book::default();
    b.service.key = "sensitive-key".into();
    b.propose(super::tests::draft()).unwrap();
    b.hits.push(Hit {
        unread: false,
        id: 2,
        policy_id: 1,
        at: 123456789,
        lane: 0,
        app: "sensitive-process".into(),
        feedback: "incorrect".into(),
        visual: false,
    });
    let output = html(&b);
    for secret in [
        &b.service.key,
        &b.service.base,
        &b.policies[0].draft.question,
        &b.hits[0].app,
    ] {
        assert!(!output.contains(secret));
    }
    assert!(!output.contains("123456789") && output.contains("0.0%"));
}
