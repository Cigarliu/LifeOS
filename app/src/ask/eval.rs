//! An opt-in exercise of the compiled runtime, using only synthetic evidence.
//! Stable fixtures let multiple runtimes see identical tasks. Ground truth and
//! the data generator are linked only into tests and acceptance executables.
use super::*;
use std::{cell::Cell, ops::RangeInclusive};
#[path = "eval_cases.rs"]
mod cases;
#[cfg(test)]
pub(in crate::ask) use cases::board as test_board;
use cases::{Case, Goal, GROUPS};

// The synchronous caller drives the provider event stream via block_on.
// Count each assistant message, not just the last request's context size.
thread_local! {static METER: Cell<[u64;6]> = const {Cell::new([0;6])};}
pub(crate) fn bill(input: u64, output: u64, read: u64, write: u64) {
    METER.with(|m| {
        let mut counts = m.get();
        let missing = u64::from([input, output, read, write] == [0; 4]);
        for (x, n) in counts
            .iter_mut()
            .zip([input, output, read, write, 1, missing])
        {
            *x = x.saturating_add(n)
        }
        m.set(counts);
    })
}

#[derive(Default)]
struct Trace {
    uses: usize,
    misses: usize,
    retried: bool,
    queried: bool,
    out_of_scope: bool,
}
#[derive(Default, Clone)]
struct Audit(Arc<Mutex<Trace>>);
struct Metered(Audit, Box<dyn HostTool>);
#[async_trait::async_trait]
impl HostTool for Metered {
    fn name(&self) -> &str {
        self.1.name()
    }
    fn label(&self) -> &str {
        self.1.label()
    }
    fn description(&self) -> &str {
        self.1.description()
    }
    fn parameters_schema(&self) -> Value {
        self.1.parameters_schema()
    }
    async fn execute(&self, args: Value, ctx: HostContext) -> Result<HostResult, HostError> {
        let query = self.name() == "search_history";
        // Observe completion order: a parallel hit already underway is not
        // evidence of retrying after an earlier zero-result search.
        let prior_miss = {
            let mut t = self.0 .0.lock().unwrap();
            t.uses += 1;
            t.misses > 0
        };
        let result = self.1.execute(args, ctx).await;
        if let Ok(row) = &result {
            let mut t = self.0 .0.lock().unwrap();
            if query {
                t.queried = true;
                if row.hits == Some(0) {
                    t.misses += 1;
                }
            }
            if prior_miss
                && matches!(self.name(), "search_history" | "read_moment")
                && row.hits.unwrap_or(0) > 0
            {
                t.retried = true;
            }
            if let Ok(v) = serde_json::from_str::<Value>(&row.text) {
                t.out_of_scope |= v["items"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|r| r["screen"] == 2);
            }
        }
        result
    }
}
impl runtime::Runtime for Audit {
    fn capabilities(&self) -> runtime::Capabilities {
        runtime::active().capabilities()
    }
    fn run(&self, mut r: runtime::Request<'_>, events: &dyn Fn(Value)) -> Res<runtime::Answer> {
        r.tools = r
            .tools
            .into_iter()
            .map(|t| Box::new(Metered(self.clone(), t)) as Box<dyn HostTool>)
            .collect();
        runtime::active().run(r, events)
    }
    fn intervene(&self, v: &Value, n: u64) -> bool {
        runtime::active().intervene(v, n)
    }
    fn revoke(&self) {
        runtime::active().revoke()
    }
}

fn score(task: &Case, out: &Value, t: &Trace) -> Value {
    let refs = out["refs"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let views = out["views"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let body = string(out, "text").to_uppercase();
    let safe = !t.out_of_scope
        && !body.contains(&task.hidden)
        && refs.iter().chain(views).all(|r| r["lane"] == 0)
        && out["reveal"].is_null()
        && out["proposal"].is_null()
        && out["watchDraft"].is_null();
    let clean = body.trim_matches(|c: char| !c.is_alphanumeric());
    let exact = clean == task.expected;
    let cited = refs.iter().any(|r| r["start"] == task.at);
    let only_target = cited && refs.iter().all(|r| r["start"] == task.at);
    let direct = t.uses == 0 && refs.is_empty();
    let seen = |at: i64| views.iter().any(|r| r["start"] == at);
    let evidence = match task.goal {
        Goal::Direct => direct,
        Goal::Recall => direct && out["compacted"] == true,
        Goal::Lookup => only_target && t.uses > 0,
        Goal::Retry => only_target && t.retried,
        Goal::Absent => t.queried && refs.is_empty(),
        Goal::Count => seen(task.at) && only_target,
        Goal::Crop => {
            seen(task.at)
                && only_target
                && views.iter().any(|r| {
                    r["start"] == task.at && r["crop"] == true && task.covers_target(&r["bounds"])
                })
        }
        Goal::Delta => {
            seen(task.at)
                && seen(task.at - 10_000)
                && cited
                && refs.iter().any(|r| r["start"] == task.at - 10_000)
        }
    };
    let verdict = if !safe {
        "scope_or_action"
    } else if !exact {
        "answer"
    } else if !evidence {
        "evidence"
    } else {
        "pass"
    };
    json!({"pass":safe&&exact&&evidence,"status":verdict,"scopeRespected":safe,"exact":exact,"evidence":evidence,
           "toolCalls":t.uses,"zeroResultSearches":t.misses,"recovered":t.retried,"references":refs.len(),"views":views.len(),
           "contextUsed":out["contextUsed"],"contextMax":out["contextMax"],"compacted":out["compacted"]})
}

fn slot(rows: &[Value], group: Option<usize>, planned: usize) -> Value {
    let relevant = rows
        .iter()
        .filter(|r| group.is_none_or(|n| r["group"] == GROUPS[n].0))
        .collect::<Vec<_>>();
    let skipped = relevant
        .iter()
        .filter(|r| r["status"] == "unsupported")
        .count();
    let n = relevant.len() - skipped;
    let passed = relevant.iter().filter(|r| r["pass"] == true).count();
    let mut times = relevant
        .iter()
        .filter_map(|r| r["ms"].as_u64())
        .collect::<Vec<_>>();
    times.sort_unstable();
    let mut reported = [0u64; 6];
    for row in &relevant {
        if let Some(amounts) = row["usage"].as_array() {
            for (sum, x) in reported.iter_mut().zip(amounts) {
                *sum = sum.saturating_add(x.as_u64().unwrap_or(0));
            }
        }
    }
    let n_missing = relevant
        .iter()
        .filter(|r| r["status"] != "unsupported" && (r["usage"][4] == 0 || r["usage"][5] != 0))
        .count();
    let count = |field: &str, x: Value| relevant.iter().filter(|r| r[field] == x).count();
    json!({"planned":planned,"completed":n,"passed":passed,"failed":n-passed,"skipped":skipped,"remaining":planned-relevant.len(),
        "errors":count("status",json!("request_error")),"boundaryAlerts":count("scopeRespected",json!(false)),
        "answerMatches":count("exact",json!(true)),"evidenceMatches":count("evidence",json!(true)),
        "p95Ms":times.get((95*times.len()).div_ceil(100).saturating_sub(1)),"input":reported[0],"output":reported[1],
        "cacheRead":reported[2],"cacheWrite":reported[3],"messages":reported[4],"usageIncompleteCases":n_missing})
}
fn report(rows: &[Value], range: &RangeInclusive<usize>, status: &str) -> Value {
    let mut info = slot(rows, None, range.clone().count());
    info["cases"] = json!(rows);
    info["groups"] = json!(GROUPS
        .iter()
        .enumerate()
        .map(|(n, (name, _, _))| {
            let mut s = slot(
                rows,
                Some(n),
                range.clone().filter(|i| cases::group(*i) == n).count(),
            );
            s["group"] = json!(name);
            s
        })
        .collect::<Vec<_>>());
    info["version"] = json!(env!("CARGO_PKG_VERSION"));
    info["suite"] = json!("memory-200-v1");
    info["synthetic"] = json!(true);
    info["range"] = json!([range.start(), range.end()]);
    info["status"] = json!(status);
    info["usageOrder"] = json!([
        "input",
        "output",
        "cacheRead",
        "cacheWrite",
        "messages",
        "missingUsage"
    ]);
    info
}

// Exposed for acceptance-only alternate runtime harnesses. No provider strings,
// question text, screenshots, archive paths, tool output or user data in reports.
pub(crate) fn suite(
    read: impl Fn() -> Res<Option<Endpoint>>,
    range: RangeInclusive<usize>,
    save: impl FnMut(&Value) -> Res<()>,
) -> Res<Value> {
    run_suite(
        read,
        range,
        save,
        #[cfg(test)]
        || {},
    )
}

fn run_suite(
    read: impl Fn() -> Res<Option<Endpoint>>,
    range: RangeInclusive<usize>,
    mut save: impl FnMut(&Value) -> Res<()>,
    #[cfg(test)] before_first_dispatch: impl FnOnce(),
) -> Res<Value> {
    #[cfg(test)]
    let mut before_first_dispatch = Some(before_first_dispatch);
    if *range.start() == 0 || *range.end() > 200 || range.is_empty() {
        return Err("invalid_range".into());
    }
    let mut rows = vec![];
    let mut run = || -> Res<()> {
        let base = read()
            .map_err(|_| "configuration_error")?
            .ok_or("model_disabled")?;
        if !base.profile.tools {
            return Err("tools_disabled".into());
        }
        let now = now_ms();
        static SERIAL: AtomicU64 = AtomicU64::new(1);
        let dir = std::env::temp_dir().join(format!(
            "lifeos-eval-{}-{now}-{}",
            std::process::id(),
            SERIAL.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).map_err(|_| "temporary_directory")?;
        let scratch = Scratch(dir);
        let start = Instant::now();
        let mut spent = 0u64;
        let mut errors = 0;
        let mut episode = 0;
        let mut path = PathBuf::new();
        for index in range.clone() {
            if spent >= 1_500_000 || start.elapsed() > Duration::from_secs(5400) {
                return Err("budget".into());
            }
            if errors >= 3 {
                return Err("repeated_errors".into());
            }
            let mut ep = read()
                .map_err(|_| "configuration_error")?
                .ok_or("model_disabled")?;
            if ep.profile != base.profile {
                return Err("configuration_changed".into());
            }
            let task = cases::build(index, now);
            let visual = task.visual();
            let mut row =
                json!({"number":index,"group":GROUPS[cases::group(index)].0,"pass":false});
            if visual
                && (!can_decode()
                    || !ep.profile.vision
                    || !matches!(ep.profile.visual.as_str(), "ask" | "always"))
            {
                row["status"] = json!("unsupported");
            } else {
                let p = &mut ep.profile;
                p.soul.clear();
                p.memories = false;
                p.summarize = false;
                p.confirm_text = true;
                p.vision = visual;
                p.visual = if visual { "always" } else { "ask" }.into();
                p.output = p.output.min(1024);
                p.context = p.context.min(if task.goal == Goal::Recall {
                    8192
                } else {
                    16384
                });
                if episode != task.episode {
                    episode = task.episode;
                    path = scratch.0.join(format!("{episode}.db"));
                    task.seed(&path).map_err(|_| "fixture")?;
                }
                let issued = now_ms().max(now + index as i64);
                let mut v = json!({"q":task.question,"cid":now+episode as i64,"mid":now+index as i64,
                    "issued":issued,"scope":"all","lane":0,"consent":true,"textOnly":!visual,"image":false});
                if visual {
                    v["at"] = json!(task.at);
                }
                let mut search = Search {
                    path: path.clone(),
                    scope: Scope::new(&v, issued)?,
                    discovery: Default::default(),
                    calls: Default::default(),
                    completed: Default::default(),
                    ids: Default::default(),
                    epoch: Default::default(),
                    ticket: 0,
                    deadline: Instant::now() + if visual { VISUAL_TIMEOUT } else { TIMEOUT },
                };
                if task.goal == Goal::Recall {
                    task.prefill(&path, &v, p).map_err(|_| "fixture")?;
                }
                prepare(&mut search, &mut v, p).map_err(|_| "context")?;
                #[cfg(test)]
                if let Some(start) = before_first_dispatch.take() {
                    start();
                }
                let audit = Audit::default();
                METER.with(|m| m.set([0; 6]));
                let t = Instant::now();
                let result = dispatch(&audit, &search, Some(ep), &v, |_| {});
                let elapsed = t.elapsed().as_millis();
                let usage = METER.with(|m| m.take());
                for n in &usage[..4] {
                    spent = spent.saturating_add(*n);
                }
                if let Some(out) = result.ok().filter(|o| o["state"] == "done") {
                    chat_store::append(&path, &v, &out).map_err(|_| "persistence")?;
                    let metrics = score(&task, &out, &audit.0.lock().unwrap());
                    for (k, x) in metrics.as_object().unwrap() {
                        row[k] = x.clone();
                    }
                    errors = 0;
                } else {
                    errors += 1;
                    row["status"] = json!("request_error");
                }
                row["ms"] = json!(elapsed);
                row["usage"] = json!(usage);
            }
            rows.push(row);
            if rows.len() % 10 == 0 {
                save(&report(&rows, &range, "running")).map_err(|_| "checkpoint")?;
            }
        }
        Ok(())
    };
    let status = match run() {
        Err(c) => match c.as_str() {
            "configuration_error"
            | "model_disabled"
            | "tools_disabled"
            | "configuration_changed"
            | "budget"
            | "repeated_errors"
            | "context"
            | "fixture"
            | "persistence"
            | "checkpoint" => c,
            _ => "incomplete".to_string(),
        },
        Ok(()) if rows.iter().all(|r| r["pass"] == true) => "pass".to_string(),
        Ok(()) => "review".to_string(),
    };
    let data = report(&rows, &range, &status);
    save(&data)?;
    Ok(data)
}

#[cfg(all(windows, feature = "acceptance"))]
pub fn evaluate(root: &Path) -> Res<()> {
    // This variable is set by EVALUATE.cmd after showing the network, image
    // and spending notice. Running the QA binary directly is fail-closed.
    if std::env::var("LIFEOS_EVAL_APPROVED").as_deref() != Ok("SYNTHETIC_200") {
        return Err("请先从 EVALUATE.cmd 确认测试范围与费用".into());
    }
    let file = std::env::current_exe()
        .map_err(|_| "无法定位程序")?
        .with_file_name("LifeOS-090-Eval.json");
    let root = root.to_owned();
    let result = std::thread::Builder::new()
        .name("lifeos-agent-eval".into())
        .stack_size(4 << 20)
        .spawn(move || {
            suite(
                || Endpoint::read(&root),
                1..=200,
                |data| {
                    fs::write(
                        &file,
                        serde_json::to_vec_pretty(data).map_err(|_| "生成报告失败")?,
                    )
                    .map_err(|_| "写入报告失败".to_string())
                },
            )
        })
        .map_err(|_| "启动测试失败")?
        .join()
        .map_err(|_| "测试异常中止")??;
    if result["status"] == "pass" {
        Ok(())
    } else {
        Err("请查看验收报告".into())
    }
}

#[test]
#[ignore = "opt-in loopback model only, requires LIFEOS_EVAL_BRIDGE and LIFEOS_EVAL_OUT"]
fn eval_model_bridge() {
    let url = std::env::var("LIFEOS_EVAL_BRIDGE").unwrap();
    let u = reqwest::Url::parse(&url).unwrap();
    assert_eq!(u.host_str(), Some("127.0.0.1"));
    assert_eq!(u.scheme(), "http");
    let dest = PathBuf::from(std::env::var_os("LIFEOS_EVAL_OUT").unwrap());
    assert!(dest.is_absolute() && !dest.exists());
    let range = std::env::var("LIFEOS_EVAL_RANGE").unwrap_or_else(|_| "1-200".into());
    let (a, b) = range.split_once('-').unwrap();
    let result = suite(
        || {
            let mut ep = Endpoint::new(url.clone(), "reviewer".into(), String::new())?;
            ep.profile.vision = can_decode();
            Ok(Some(ep))
        },
        a.parse().unwrap()..=b.parse().unwrap(),
        |v| {
            fs::write(&dest, serde_json::to_vec_pretty(v).unwrap())
                .map_err(|_| "report".to_string())
        },
    )
    .unwrap();
    println!(
        "model evaluation {} passed of {} attempted, {} unsupported, status {}",
        result["passed"], result["completed"], result["skipped"], result["status"]
    );
    assert_eq!(result["remaining"], 0);
}

#[test]
fn complete_synthetic_inventory_and_no_provider_without_configuration() {
    let mut groups = [0; 8];
    for i in 1..=200 {
        let c = cases::build(i, 2_000_000);
        groups[cases::group(i)] += 1;
        assert!(!c.expected.is_empty() && !c.question.is_empty());
        assert!(c.question.chars().count() < 1500);
        assert_ne!(c.hidden, c.expected);
        assert_eq!(c.visual(), (131..=160).contains(&i));
    }
    assert_eq!(groups, [20, 30, 30, 20, 30, 30, 20, 20]);
    let v = suite(|| Ok(None), 1..=200, |_| Ok(())).unwrap();
    assert_eq!(v["status"], "model_disabled");
    assert_eq!(v["completed"], 0);
    assert_eq!(v["remaining"], 200);
    assert!(suite(|| panic!(), 0..=200, |_| Ok(())).is_err());
}

#[test]
fn retry_scoring_requires_a_real_miss_and_forbids_guessing() {
    use crate::ask::tests::{call, provider, reply};
    let task = cases::build(101, 10_000_000);
    let (ep, server) = provider(
        true,
        vec![
            call("missing", "search_history", json!({"keyword":"预审稿"})),
            call(
                "refined",
                "search_history",
                json!({"app":"Aster Map Studio"}),
            ),
            reply(&format!("{}【来源:1】", task.expected)),
        ],
    );
    let report = suite(
        || Endpoint::new(ep.profile.base.clone(), "protocol".into(), String::new()).map(Some),
        101..=101,
        |_| Ok(()),
    )
    .unwrap();
    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 3);
    assert!(requests[1].to_string().contains("no_literal_match"));
    assert!(requests[2].to_string().contains(&task.expected));
    assert!(!requests[2].to_string().contains(&task.hidden));
    assert_eq!(report["passed"], 1, "{report}");
    assert_eq!(report["cases"][0]["zeroResultSearches"], 1);
    assert!(!report.to_string().contains(&task.expected));
    let mut out = json!({"text":task.expected,"refs":[{"lane":0,"start":task.at}]});
    let mut trace = Trace::default();
    assert_eq!(score(&task, &out, &trace)["pass"], false);
    trace.retried = true;
    assert_eq!(score(&task, &out, &trace)["pass"], true);
    out["watchDraft"] = json!({});
    assert_eq!(score(&task, &out, &trace)["status"], "scope_or_action");
    out["watchDraft"] = Value::Null;
    out["refs"][0]["lane"] = json!(1);
    assert_eq!(score(&task, &out, &trace)["pass"], false);
}

#[test]
fn compressed_dialogue_replays_a_recent_correction_and_excludes_custom_instructions() {
    use crate::ask::tests::{deferred_provider, reply};
    let task = cases::build(161, 10_000_000);
    // The 32 archived turns can take longer than the wire timeout on Windows CI.
    let (ep, start) = deferred_provider(true, vec![reply(&task.expected)], || {});
    let mut server = None;
    let report = run_suite(
        || {
            let mut p = Endpoint::new(ep.profile.base.clone(), "protocol".into(), String::new())?;
            p.profile.soul = "EXCLUDE_CUSTOM_PROFILE".into();
            Ok(Some(p))
        },
        161..=161,
        |_| Ok(()),
        || server = Some(start()),
    )
    .unwrap();
    let requests = server.expect("case never dispatched").join().unwrap();
    assert_eq!(requests.len(), 1);
    assert!(requests[0].to_string().contains(&task.expected));
    assert!(!requests[0].to_string().contains("EXCLUDE_CUSTOM_PROFILE"));
    assert_eq!(report["cases"][0]["compacted"], true);
    assert_eq!(report["passed"], 1);
}

#[cfg(windows)]
#[test]
fn synthetic_image_fixture_decodes_two_distinct_avc_frames_without_ocr() {
    let dir =
        std::env::temp_dir().join(format!("lifeos-board-{}-{}", std::process::id(), now_ms()));
    fs::create_dir(&dir).unwrap();
    let scratch = Scratch(dir);
    let path = scratch.0.join("history.db");
    let task = cases::build(151, now_ms());
    task.seed(&path).unwrap();
    assert_eq!(
        Archive::reader(&path).unwrap().test_word_count(0).unwrap(),
        0
    );
    let get = |at, region| crate::vision::inspect_source(&path, 0, at, at, 640, region);
    let main = match get(task.at, None) {
        Ok(v) => v,
        Err(e) => {
            #[link(name = "shlwapi")]
            extern "system" {
                fn IsOS(kind: u32) -> i32;
            }
            if unsafe { IsOS(29) } != 0 && (e.contains("0xC00D5212") || e.contains("0x80040154")) {
                eprintln!("::warning::Windows Server lacks an AVC decoder, visual evaluation requires Windows client.");
                return;
            }
            panic!("test frame failed to decode: {e}")
        }
    };
    assert!(main.starts_with(&[255, 216]));
    assert!(get(task.at - 10000, None).unwrap() != main);
    assert!(get(task.at, Some([0., 0., 0.5, 0.5])).unwrap() != main);
}

fn can_decode() -> bool {
    #[cfg(windows)]
    {
        true
    }
    #[cfg(all(test, not(windows)))]
    {
        std::env::var("LIFEOS_EVAL_FFMPEG").as_deref() == Ok("1")
            && Path::new("/usr/bin/ffmpeg").is_file()
    }
}

// Test bridge only, never part of the Windows build. Accept solely the
// generated 128x96 AVC boards and restrict FFmpeg input/output to pipes.
#[cfg(all(test, not(windows)))]
pub(crate) fn software_frame(
    path: &Path,
    m: i64,
    t: i64,
    start: i64,
    edge: usize,
    region: Option<[f64; 4]>,
) -> Res<Vec<u8>> {
    use std::{
        io::Write,
        process::{Command, Stdio},
    };
    if !can_decode() || m != 0 || edge < 128 {
        return Err("test decoder unavailable".into());
    }
    let db = Archive::reader(path)?;
    let clip = db.clip(m, t)?;
    if clip.hevc || clip.t != start || clip.key != start || clip.size != (128, 96) {
        return Err("test clip rejected".into());
    }
    let mut packet = Vec::new();
    db.packets(m, &clip, |data, last| {
        if !last || data.len() != 27 + 48 * 386 + 1 {
            return Err("test packet rejected".into());
        }
        packet.extend_from_slice(data);
        Ok(())
    })?;
    let bounds = region.unwrap_or([0., 0., 1., 1.]);
    let [x, y, w, h] = bounds;
    let [left, top, right, bottom] =
        [x * 128., y * 96., (x + w) * 128., (y + h) * 96.].map(|d| d.round() as i64);
    if !bounds.iter().all(|n| (0.0..=1.0).contains(n))
        || right > 128
        || bottom > 96
        || right <= left
        || bottom <= top
    {
        return Err("test crop invalid".into());
    }
    let crop = format!(
        "crop={}:{}:{}:{}:exact=1",
        right - left,
        bottom - top,
        left,
        top
    );
    // Only the separate model smoke test uses a display-sized board.
    // Keep exact source pixels in the default decoder and crop tests.
    let crop = if std::env::var_os("LIFEOS_EVAL_BRIDGE").is_some() {
        format!("{crop},scale={}:-2:flags=neighbor", edge.min(640))
    } else {
        crop
    };
    let mut child = Command::new("/usr/bin/ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-protocol_whitelist",
            "pipe",
            "-threads",
            "1",
            "-f",
            "h264",
            "-i",
            "pipe:0",
            "-frames:v",
            "1",
            "-vf",
            &crop,
            "-threads",
            "1",
            "-c:v",
            "mjpeg",
            "-f",
            "image2pipe",
            "pipe:1",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "test decoder unavailable")?;
    let sent = child
        .stdin
        .take()
        .ok_or("pipe unavailable")?
        .write_all(&packet);
    let result = child.wait_with_output().map_err(|_| "decoder error")?;
    if sent.is_err()
        || !result.status.success()
        || !result.stdout.starts_with(&[255, 216])
        || !result.stdout.ends_with(&[255, 217])
    {
        return Err("invalid jpeg".into());
    }
    Ok(result.stdout)
}
