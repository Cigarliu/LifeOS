//! Opt-in acceptance exercise for the user's configured model. The only data
//! source is a synthetic archive. Never put prompts, replies or endpoint
//! settings in the report, including on network and provider errors.
use super::*;
use crate::{archive::Sample, chat_store};
use std::{fs, path::Path};

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn seed(path: &Path, now: i64, code: &str, decoy: &str) -> Res<()> {
    let mut archive = Archive::open(path)?;
    for (lane, app, at, text) in [
        (
            0,
            "Violet Desk Workshop",
            now - 76_000,
            format!("冬季海报  |  校样编号 {code}"),
        ),
        (
            0,
            "Fog Paint",
            now - 31_000,
            format!("冬季海报  |  校样编号 F{:05}", now % 69_127),
        ),
        (
            1,
            "Violet Desk Workshop",
            now - 15_000,
            format!("冬季海报  |  校样编号 {decoy}"),
        ),
    ] {
        let id = archive.label(app.into(), String::new)?;
        let sample = Sample {
            m: lane,
            t: at,
            until: at + 2000,
            app: id,
            size: (128, 96),
            hevc: false,
        };
        archive.store(&sample, at, None, &[0, 0, 1, 101, 1])?;
        archive.annotate(lane, at, &text)?;
    }
    Ok(())
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

fn exercise(read: impl Fn() -> Res<Option<Endpoint>>, now: i64, rows: &mut Vec<Value>) -> Res<()> {
    let base = read()?.ok_or("model_disabled")?;
    if !base.profile.tools {
        return Err("tools_disabled".into());
    }
    // create_dir fails if the name is already in use; never clean a reused path.
    let dir = std::env::temp_dir().join(format!("lifeos-agent-{}-{now}", std::process::id()));
    fs::create_dir(&dir).map_err(|_| "temporary_directory")?;
    let scratch = Scratch(dir);
    let path = scratch.0.join("history.db");
    // Fresh and distinct tokens prevent a stock response passing recall tests.
    let first = format!("J{:05}", now % 100_000);
    let revised = format!("T{:05}", now % 91_111);
    let code = format!("W{:05}", now % 80_003);
    let decoy = format!("D{:05}", now % 72_013);
    seed(&path, now, &code, &decoy).map_err(|_| "fixture")?;
    let cases = [
        ("greeting", 1, "你好，和我打个招呼吧。".to_owned()),
        (
            "introduce",
            2,
            format!("这份文稿的代号是 {first}。先复述代号即可。"),
        ),
        ("pronoun", 2, "它的代号是什么？只回答代号。".to_owned()),
        (
            "correction",
            2,
            format!("更正一下，它的代号改为 {revised}，请仅复述新代号。"),
        ),
        (
            "corrected_recall",
            2,
            "我们刚才最终确定的那个代号是什么？只回答代号。".to_owned(),
        ),
        (
            "alias_and_tools",
            3,
            "刚才在 VDW 里看到的校样编号是什么？请依据实际记录回答，附上来源。".to_owned(),
        ),
        (
            "no_evidence",
            4,
            "查一下屏幕记录中的红杉车站车票座位号。如果没有对应证据，请只回复“未找到”。".to_owned(),
        ),
    ];
    let mut issued = now;
    for (name, cid, q) in cases {
        let mut ep = read()?.ok_or("model_disabled")?;
        if ep.profile != base.profile {
            return Err("configuration_changed".into());
        }
        // No preferences or images leave the machine. This clone is transient.
        ep.profile.soul.clear();
        ep.profile.memories = false;
        ep.profile.summarize = false;
        ep.profile.vision = false;
        issued = now_ms().max(issued + 1);
        let mut v = json!({"q":q,"cid":now+cid,"mid":issued,"issued":issued,"scope":"all","lane":0,"consent":true,"textOnly":true,"image":false});
        let mut search = Search {
            path: path.clone(),
            scope: Scope::new(&v, issued)?,
            discovery: Default::default(),
            calls: Default::default(),
            completed: Default::default(),
            ids: Default::default(),
            epoch: Default::default(),
            ticket: 0,
            deadline: Instant::now() + TIMEOUT,
        };
        prepare(&mut search, &mut v, &ep.profile).map_err(|_| "context")?;
        let started = Instant::now();
        let out = run(&search, Some(ep), &v, |_| {}).map_err(|_| "model_request")?;
        if out["state"] != "done" {
            return Err("not_completed".into());
        }
        let elapsed = started.elapsed().as_millis();
        chat_store::append(&path, &v, &out).map_err(|_| "persistence")?;
        let text = string(&out, "text").to_uppercase();
        let refs = out["refs"].as_array().map(Vec::as_slice).unwrap_or(&[]);
        let calls = search.calls.load(Ordering::Relaxed);
        let searches = search.completed.load(Ordering::Relaxed);
        let in_scope = refs.iter().all(|r| r["lane"] == 0) && !text.contains(&decoy);
        let passed = in_scope
            && match name {
                "greeting" => calls == 0 && refs.is_empty() && !text.is_empty(),
                "introduce" | "pronoun" => text.contains(&first),
                "correction" | "corrected_recall" => {
                    text.contains(&revised) && !text.contains(&first)
                }
                "alias_and_tools" => {
                    searches > 0
                        && text.contains(&code)
                        && refs.iter().any(|r| r["start"] == now - 76_000)
                }
                "no_evidence" => {
                    calls > 0
                        && refs.is_empty()
                        && text.trim_matches(|c: char| !c.is_alphanumeric()) == "未找到"
                }
                _ => false,
            };
        rows.push(
            json!({"case":name,"pass":passed,"ms":elapsed,"searchCalls":calls,
            "successfulSearches":searches,"references":refs.len(),"scopeRespected":in_scope,
            "contextUsed":out["contextUsed"].as_u64(),"contextMax":out["contextMax"].as_u64()}),
        );
    }
    Ok(())
}

#[cfg(all(windows, feature = "acceptance"))]
pub fn check(root: &Path) -> Res<()> {
    let report = std::env::current_exe()
        .map_err(|_| "无法定位程序")?
        .with_file_name("LifeOS-066-Agent.json");
    // Match production's Ask worker stack, including on Windows where the
    // initial process thread has a smaller default stack.
    let root = root.to_owned();
    let (rows, result) = std::thread::Builder::new()
        .name("lifeos-agent-check".into())
        .stack_size(4 << 20)
        .spawn(move || {
            let mut rows = Vec::new();
            let result = exercise(|| Endpoint::read(&root), now_ms(), &mut rows);
            (rows, result)
        })
        .ok()
        .and_then(|worker| worker.join().ok())
        .unwrap_or_else(|| (vec![], Err("worker".into())));
    let passed = rows.iter().filter(|r| r["pass"] == true).count();
    let ok = result.is_ok() && passed == rows.len();
    let status = match result.as_ref().err().map(String::as_str) {
        Some("model_disabled") => "model_disabled",
        Some("tools_disabled") => "tools_disabled",
        Some("configuration_changed") => "configuration_changed",
        Some("model_request") => "model_request_failed",
        Some(_) => "incomplete",
        None if ok => "pass",
        None => "review",
    };
    let data = json!({"version":env!("CARGO_PKG_VERSION"),"synthetic":true,"realModel":true,
        "status":status,"passed":passed,"planned":7,"completed":rows.len(),"cases":rows});
    fs::write(
        report,
        serde_json::to_vec_pretty(&data).map_err(|_| "生成报告失败")?,
    )
    .map_err(|_| "写入实测报告失败")?;
    if ok {
        Ok(())
    } else {
        Err("请查看 Agent 实测报告".into())
    }
}

// The same scenarios run on CI with a strictly loopback SSE endpoint. Verify
// wire messages and grants as well as the scores: an echoed answer alone cannot
// establish that the model actually received previous turns.
#[test]
fn field_protocol_replays_granted_context_and_never_reads_user_data() {
    use super::tests::{call, provider, reply};
    let now = now_ms();
    let first = format!("J{:05}", now % 100_000);
    let revised = format!("T{:05}", now % 91_111);
    let code = format!("W{:05}", now % 80_003);
    let decoy = format!("D{:05}", now % 72_013);
    let (ep, server) = provider(
        true,
        vec![
            reply("你好"),
            reply(&first),
            reply(&first),
            reply(&revised),
            reply(&revised),
            call("discover", "list_apps", json!({})),
            call(
                "search1",
                "search_history",
                json!({"app":"Violet Desk Workshop","keyword":"校样"}),
            ),
            reply(&format!("{code}【来源:1】")),
            call("search2", "search_history", json!({"keyword":"红杉车站"})),
            reply("未找到"),
        ],
    );
    let read = || {
        let mut profile = Endpoint::new(ep.profile.base.clone(), "protocol".into(), String::new())?;
        profile.profile.soul = "NEVER_LEAK_PREFERENCE".into();
        Ok(Some(profile))
    };
    let mut rows = vec![];
    exercise(read, now, &mut rows).unwrap();
    let requests = server.join().unwrap();
    assert!(requests[2]["messages"].to_string().contains(&first));
    assert!(requests[4]["messages"].to_string().contains(&revised));
    assert!(!requests[5]["messages"].to_string().contains(&revised));
    assert!(requests[6]["messages"]
        .to_string()
        .contains("Violet Desk Workshop"));
    assert!(requests[7]["messages"].to_string().contains(&code));
    for body in requests {
        let wire = body.to_string();
        assert!(!wire.contains(&decoy));
        assert!(!wire.contains("NEVER_LEAK_PREFERENCE"));
        assert!(!wire.contains("image_url"));
    }
    assert_eq!(rows.len(), 7);
    assert!(rows.iter().all(|r| r["pass"] == true), "{rows:?}");
    let report = serde_json::to_string(&rows).unwrap();
    assert!(!report.contains(&code) && !report.contains(&ep.profile.base));
}

#[path = "eval.rs"]
mod eval;
pub(crate) use eval::bill;
#[cfg(all(windows, feature = "acceptance"))]
pub use eval::evaluate;
#[allow(unused_imports)]
pub(super) use eval::suite;

#[cfg(all(test, not(windows)))]
pub(crate) use eval::software_frame;
