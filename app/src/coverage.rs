//! Opt-in on-device check. Generate the event schedule independently of the
//! recorder. Never inject fixture text, call manual OCR or consult user history.
use crate::{
    archive::Archive,
    border::Border,
    capture::{Indexer, Recorder},
    native::{Decoder, Device},
    now,
};
use lifeos::Res;
use serde_json::{json, Value};
use std::{
    path::Path,
    sync::mpsc::{self, Receiver, Sender, TryRecvError},
    thread,
    time::{Duration, Instant},
};

use crate::ui::shell::measurement_guard;
use lifeos_win::coverage::{open_rounds, qa_active, qa_close, qa_draw, qa_foreground, qa_match};
const ROUNDS: i32 = 50;
const QUICK: i32 = 12;
fn code(n: i32) -> i32 {
    12_375_493 + (n as i64 * 7_925_609 % 86_500_000) as i32
}
enum Signal {
    Open(i32),
    Scene(i32, i64),
    Done,
}
fn display(tx: Sender<Signal>, rx: Receiver<()>, rounds: i32) {
    // Never uncover the private desktop while the recorder is still
    // acquiring a frame. Also applies to Escape during the first DDA wait.
    struct Close<'a>(&'a Receiver<()>);
    impl Drop for Close<'_> {
        fn drop(&mut self) {
            crate::resident::cancel_coverage();
            while !matches!(self.0.try_recv(), Err(TryRecvError::Disconnected)) {
                unsafe {
                    qa_active();
                }
                thread::sleep(Duration::from_millis(10));
            }
            unsafe { qa_close() }
        }
    }
    let _close = Close(&rx);
    let status = unsafe { open_rounds(rounds) };
    if tx.send(Signal::Open(status)).is_err() || status != 0 {
        return;
    }
    let mut next = None;
    let mut i = 0;
    while unsafe { qa_active() } == 1 {
        match rx.try_recv() {
            Ok(()) if next.is_none() => next = Some(Instant::now() + Duration::from_secs(1)),
            Err(TryRecvError::Empty) => (),
            _ => return,
        }
        if next.is_some_and(|t| t <= Instant::now()) {
            if i <= rounds {
                let (a, b) = if i < rounds {
                    (code(i * 2), code(i * 2 + 1))
                } else {
                    (0, 0)
                };
                if unsafe { qa_draw(a, b, i + 1) } != 1 || tx.send(Signal::Scene(i, now())).is_err()
                {
                    return;
                }
                next = Some(Instant::now() + Duration::from_secs(if i == rounds { 32 } else { 8 }));
                i += 1;
            } else {
                // Keep both cards visible until the owner has stopped DDA.
                if tx.send(Signal::Done).is_ok() {
                    while matches!(rx.try_recv(), Err(TryRecvError::Empty))
                        && unsafe { qa_active() } == 1
                    {
                        thread::sleep(Duration::from_millis(10));
                    }
                }
                return;
            }
        }
        thread::sleep(Duration::from_millis(10));
    }
}
#[derive(Default)]
struct Event {
    lane: i64,
    code: i32,
    start: i64,
    end: i64,
    checked: i64,
    annotations: Vec<(i64, bool)>,
    top: Vec<(i64, i64)>,
}
impl Event {
    fn can_open(&self, t: i64) -> bool {
        self.annotations.contains(&(t, true)) && self.top.contains(&(self.lane, t))
    }
    fn query(&mut self, db: &Archive) -> Res<()> {
        let q = self.code.to_string();
        self.checked = now() - self.end;
        let hits = db.find(&q, "all", &Value::Null, "", || false)?;
        self.top = hits
            .as_array()
            .ok_or("results")?
            .iter()
            .take(5)
            .filter_map(|v| Some((v[0].as_i64()?, v[1].as_i64()?)))
            .collect();
        db.db.query(
            "SELECT f.t,w.body FROM frames f JOIN words w ON (w.m,w.t)=(f.m,f.t)
               WHERE f.m=? AND f.stop>? AND f.t<?",
            &[self.lane, self.start, self.end],
            |r| {
                let plain = lifeos::crypt(r.bytes(1), false)?;
                let literal = plain
                    .split(|b| *b == 255)
                    .next()
                    .is_some_and(|s| s.windows(q.len()).any(|v| v == q.as_bytes()));
                self.annotations.push((r.n(0), literal));
                Ok(())
            },
        )
    }
    fn result(
        &self,
        db: &Archive,
        device: &Device,
        dec: &mut Option<(Decoder, (i32, i32), bool)>,
    ) -> Res<(f64, bool, &'static str)> {
        let mut times = vec![];
        db.db.query(
            "SELECT t FROM frames WHERE m=? AND stop>? AND t<? ORDER BY t",
            &[self.lane, self.start, self.end],
            |r| {
                times.push(r.n(0));
                Ok(())
            },
        )?;
        if times.is_empty() {
            return Ok((0., false, "未入库"));
        }
        let mut best = 0f64;
        let mut hit = false;
        let mut errors = 0;
        let (mut indexed, mut literal) = (false, false);
        for t in times {
            let clip = db.clip(self.lane, t)?;
            if !matches!(dec,Some((_,s,h)) if *s==clip.size&&*h==clip.hevc) {
                *dec = Some((
                    Decoder::open(device, clip.size, clip.hevc)?,
                    clip.size,
                    clip.hevc,
                ))
            }
            let frame = match dec.as_mut().unwrap().0.read(db, self.lane, &clip) {
                Ok(v) => v,
                Err(_) => {
                    *dec = None;
                    errors += 1;
                    continue;
                }
            };
            let (w, h) = clip.size;
            if w <= 0 || h <= 0 || frame.len() != w as usize * h as usize * 4 {
                return Err("size".into());
            }
            let psnr = unsafe { qa_match(frame.as_ptr(), w, h, self.code) };
            if psnr > 0. {
                if best == 0. {
                    best = psnr
                }
                if let Some((_, matched)) = self.annotations.iter().find(|(at, _)| *at == t) {
                    indexed = true;
                    literal |= *matched;
                }
                if self.can_open(t) {
                    hit = true;
                    break;
                }
            }
        }
        let status = if hit {
            "命中"
        } else if best == 0. && errors > 0 {
            "解码失败"
        } else if best == 0. {
            "画面不符或不清晰"
        } else if !indexed {
            "未建索引"
        } else if !literal {
            "文字不符"
        } else if self.top.is_empty() {
            "检索遗漏"
        } else {
            "前五未定位对应帧"
        };
        Ok((best, hit, status))
    }
}
fn record(
    tx: &Sender<()>,
    rx: &Receiver<Signal>,
    rounds: i32,
) -> Res<(Archive, Vec<Event>, Value)> {
    // This executable runs on its own. Load the shared exclusion rules before
    // constructing a device, without opening the user's video archive.
    let root = std::env::var_os("LOCALAPPDATA").ok_or("profile")?;
    crate::privacy::init_measurement(
        &std::path::PathBuf::from(root).join("LifeOS").join("Rewind"),
    )?;
    crate::privacy::check()?;
    let mut db = Archive::open(Path::new(":memory:"))?;
    let mut diag = json!({});
    let mut rec = Recorder::open(&mut diag, &mut Border::new(false, 0), 3)?;
    if rec.displays() != 2 {
        return Err("displays".into());
    }
    let mut idx = Indexer::new(true);
    tx.send(()).map_err(|_| "stopped")?;
    let mut events = vec![];
    let mut start = 0;
    loop {
        match rx.try_recv() {
            Ok(Signal::Scene(n, t)) => {
                if n > 0 {
                    if !(8000..=8500).contains(&(t - start)) {
                        return Err("clock".into());
                    }
                    for lane in 0..2 {
                        events.push(Event {
                            lane: lane as i64,
                            code: code((n - 1) * 2 + lane),
                            start,
                            end: t,
                            ..Default::default()
                        });
                    }
                }
                start = t
            }
            Ok(Signal::Done) => break,
            Err(TryRecvError::Empty) => (),
            _ => return Err("stopped".into()),
        }
        if super::cancelled() || unsafe { qa_foreground() } != 1 {
            return Err("foreground".into());
        }
        rec.cycle(&mut db, &mut idx, &mut diag, false)?;
        if super::cancelled() {
            return Err("stopped".into());
        }
        for e in events
            .iter_mut()
            .filter(|e| e.checked == 0 && now() >= e.end + 30000)
        {
            e.query(&db)?;
        }
        thread::sleep(rec.wait().min(Duration::from_millis(45)));
    }
    rec.finish(&db, &mut diag)?;
    idx.collect(&db)?;
    if events.len() != (rounds * 2) as usize
        || events.iter().any(|e| !(30000..=31000).contains(&e.checked))
    {
        return Err("invalid schedule".into());
    }
    Ok((db, events, rec.metrics()))
}
fn report(db: Archive, events: Vec<Event>, stats: Value) -> Res<()> {
    let total = events.len();
    let rounds = total / 2;
    let quick = rounds == QUICK as usize;
    let number = |key: &str, suffix: &str| {
        stats[key]
            .as_f64()
            .filter(|v| *v >= 0.)
            .map_or_else(|| "缺测".to_string(), |x| format!("{x:.2}{suffix}"))
    };
    let cpu = number("cpu", "%");
    let lag = number("lag", " ms");
    let submit = number("p95", " ms");
    let peak = number("peakCpu", "%");
    let codec = if stats["hevc"] == true {
        "HEVC"
    } else {
        "H.264"
    };
    let n = |key: &str| stats[key].as_u64().unwrap_or(0);
    let (sent, reused, committed) = (n("sent"), n("reuse"), n("committed"));
    if sent != committed || sent + reused != n("samples") * 2 {
        return Err("accounting".into());
    }
    let mut rows = String::new();
    let mut visible = [0, 0];
    let mut searchable = [0, 0];
    let mut worst = f64::INFINITY;
    for m in 0..2 {
        let device = Device::for_display(m)?;
        let mut dec = None;
        for e in events.iter().filter(|e| e.lane == m as i64) {
            let (psnr, hit, status) = e.result(&db, &device, &mut dec)?;
            if psnr > 0. {
                visible[m as usize] += 1;
                worst = worst.min(psnr)
            }
            if hit {
                searchable[m as usize] += 1
            }
            rows.push_str(&format!(
                "<tr><td>{}<td>{}<td>{:.2} s<td>{:.1}<td>{status}",
                m + 1,
                e.code,
                e.checked as f64 / 1000.,
                psnr
            ));
        }
    }
    let a = visible[0] + visible[1];
    let b = searchable[0] + searchable[1];
    let verdict = if quick {
        "快速观察 · 不计入正式验收"
    } else if a >= 99 && b >= 95 {
        "数字样本达标"
    } else {
        "数字样本未达标"
    };
    let min = if a > 0 {
        format!("{worst:.1} dB")
    } else {
        "无".to_owned()
    };
    let note = if quick {
        "小样本用于快速排查。完整测试请运行 COVERAGE.cmd。"
    } else {
        "正式目标为画面正确至少 99 次、可检索至少 95 次。"
    };
    let out = format!(
        r#"<!doctype html><html lang=zh-CN><meta charset=utf-8><title>LifeOS · 双屏记录与检索</title>
<style>body{{max-width:780px;margin:6vh auto;color:#162538;font:16px/1.7 "Segoe UI",sans-serif;padding:12px}}h2{{color:#1450ad}}table{{width:100%;text-align:left;border-collapse:collapse}}td,th{{padding:8px;border-bottom:1px solid #dbe1eb}}p{{color:#42526b}}</style>
<h1>双屏记录与检索 · {verdict}</h1><p>LifeOS 1.0.0-rc.2 · {} · DDA · {codec} · 双屏同时切换 {rounds} 轮，每轮 8 秒</p>
<h2>画面正确 {a} / {total}　·　可检索 {b} / {total}</h2>
<p>主屏 {} / {rounds} 与 {} / {rounds}　·　副屏 {} / {rounds} 与 {} / {rounds}。{note}</p>
<p>提交 {sent} 帧，入库 {committed} 帧，复用 {reused} 次。采样提交 P95 {submit}，最大晚到 {lag}。</p>
<p>测试进程 CPU 平均 {cpu}，秒采样峰值 {peak}。包含测试卡绘制、内存历史库与查询，实际办公负载请用 OFFICE.cmd 复测。</p>
<p>画面按实录解码后的数字墨迹核对。检索在每轮结束 30 秒后查询原数字，前五条内须命中正确屏幕、时间和画面。两项分母均为 {total}。此测试只覆盖高对比数字，不代表复杂桌面、小字或中文。</p>
<p>通过图像核对的首个样本中，最低数字区域绿通道 PSNR 为 {min}。0 表示未能验证。报告不含实际屏幕图像或识别原文。</p>
<table><tr><th>屏幕<th>预定数字<th>查询延迟<th>PSNR (dB)<th>状态{rows}</table></html>"#,
        env!("BUILD_ID"),
        visible[0],
        searchable[0],
        visible[1],
        searchable[1]
    );
    let path = std::env::current_exe()
        .map_err(|_| "path")?
        .with_file_name(if quick {
            "LifeOS-100-rc2-quick.html"
        } else {
            "LifeOS-100-rc2-coverage.html"
        });
    std::fs::write(path, out).map_err(|_| "file".into())
}
pub fn run(quick: bool) -> i32 {
    let rounds = if quick { QUICK } else { ROUNDS };
    if unsafe { measurement_guard() } != 1 {
        return 4;
    }
    let (signals, rx) = mpsc::channel();
    let (tx, control) = mpsc::channel();
    let ui = thread::spawn(move || display(signals, control, rounds));
    let outcome = match rx.recv() {
        Ok(Signal::Open(0)) => {
            record(&tx, &rx, rounds).map_err(|e| if e == crate::privacy::BLOCKED { 10 } else { 8 })
        }
        Ok(Signal::Open(code)) => Err(code),
        _ => Err(7),
    };
    drop(tx);
    if ui.join().is_err() {
        return 7;
    }
    match outcome {
        Ok((db, events, stats)) => {
            if report(db, events, stats).is_ok() {
                0
            } else {
                9
            }
        }
        Err(code) => code,
    }
}
#[test]
fn coverage_reference() {
    use lifeos_win::coverage::qa_reference_test;
    assert_eq!(unsafe { qa_reference_test() }, 1);
    assert_eq!(
        (0..100)
            .map(code)
            .collect::<std::collections::HashSet<_>>()
            .len(),
        100
    );
}

#[test]
fn coverage_reference_offscreen_ocr_search() {
    use crate::{archive::Sample, ocr::Scanner};
    use lifeos_win::coverage::qa_fixture;
    let mut db = Archive::open(Path::new(":memory:")).unwrap();
    let app = db.label("Synthetic".into(), String::new).unwrap();
    let mut scanner = Scanner::default();
    let mut correct = [0, 0];
    for i in 0..100 {
        let lane = i % 2;
        let t = i64::from(i / 2) * 8000 + 1;
        let mut event = Event {
            start: t,
            end: t + 8000,
            lane: i64::from(lane),
            code: code(i),
            ..Default::default()
        };
        let mut bgra = vec![255; 640 * 480 * 4];
        unsafe {
            assert_eq!(qa_fixture(bgra.as_mut_ptr(), event.code), 1);
            assert!(qa_match(bgra.as_ptr(), 640, 480, event.code) > 60.);
            assert_eq!(qa_match(bgra.as_ptr(), 640, 480, code((i + 1) % 100)), 0.);
        }
        let sample = Sample {
            m: event.lane,
            t,
            until: t + 8000,
            app,
            size: (640, 480),
            hevc: false,
        };
        // Stub payload only for the OCR-to-search check. The independent AVC
        // test compares decoded pixels, and the manual test joins both paths.
        db.store(&sample, t, None, &[1]).unwrap();
        let rgb = bgra
            .chunks_exact(4)
            .flat_map(|v| [v[2], v[1], v[0]])
            .collect();
        let ocr = scanner.scan_rgb(lane as usize, sample.size, rgb).unwrap();
        db.annotate_ocr(sample.m, t, &ocr, false).unwrap();
        event.query(&db).unwrap();
        if event.can_open(t) {
            correct[lane as usize] += 1
        }
    }
    eprintln!("Offscreen OCR to encrypted search, dual logical tracks: {correct:?} of 50 each");
    assert!(correct[0] + correct[1] >= 95);
}

#[test]
fn coverage_reference_requires_exact_visible_ocr() {
    use crate::archive::Sample;
    let mut db = Archive::open(Path::new(":memory:")).unwrap();
    let app = db.label(code(0).to_string(), String::new).unwrap();
    let mut event = Event {
        lane: 0,
        start: 100,
        end: 8000,
        code: code(0),
        ..Default::default()
    };
    for t in [85, 4000] {
        let s = Sample {
            m: 0,
            t,
            until: t + 4000,
            app,
            size: (640, 480),
            hevc: false,
        };
        db.store(&s, t, None, &[1]).unwrap();
    }
    db.annotate(0, 85, &event.code.to_string()).unwrap();
    db.annotate(0, 4000, "other").unwrap();
    event.query(&db).unwrap();
    assert!(event.annotations.contains(&(85, true)));
    assert!(event.top.contains(&(0, 4000)));
    assert!(!event.can_open(4000));
    event.top = vec![(1, 85)];
    assert!(!event.can_open(85));
    event.top.push((0, 85));
    assert!(event.can_open(85));
}
