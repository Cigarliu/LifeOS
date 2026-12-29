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

extern "C" {
    fn measurement_guard() -> i32;
    fn qa_open() -> i32;
    fn qa_draw(a: i32, b: i32, round: i32) -> i32;
    fn qa_active() -> i32;
    fn qa_foreground() -> i32;
    fn qa_close();
    fn qa_match(data: *const u8, w: i32, h: i32, code: i32) -> f64;
}
const ROUNDS: i32 = 50;
fn code(n: i32) -> i32 {
    12_375_493 + (n as i64 * 7_925_609 % 86_500_000) as i32
}
enum Signal {
    Open(i32),
    Scene(i32, i64),
    Done,
}
fn display(tx: Sender<Signal>, rx: Receiver<()>) {
    struct Close;
    impl Drop for Close {
        fn drop(&mut self) {
            unsafe { qa_close() }
        }
    }
    let _close = Close;
    let status = unsafe { qa_open() };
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
            if i <= ROUNDS {
                let (a, b) = if i < ROUNDS {
                    (code(i * 2), code(i * 2 + 1))
                } else {
                    (0, 0)
                };
                if unsafe { qa_draw(a, b, i + 1) } != 1 || tx.send(Signal::Scene(i, now())).is_err()
                {
                    return;
                }
                next = Some(Instant::now() + Duration::from_secs(if i == ROUNDS { 32 } else { 8 }));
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
fn record(tx: &Sender<()>, rx: &Receiver<Signal>) -> Res<(Archive, Vec<Event>)> {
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
        if unsafe { qa_foreground() } != 1 {
            return Err("foreground".into());
        }
        rec.cycle(&mut db, &mut idx, &mut diag, false)?;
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
    if events.len() != 100 || events.iter().any(|e| !(30000..=31000).contains(&e.checked)) {
        return Err("invalid schedule".into());
    }
    Ok((db, events))
}
fn report(db: Archive, events: Vec<Event>) -> Res<()> {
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
    let verdict = if a >= 99 && b >= 95 {
        "数字样本达标"
    } else {
        "数字样本未达标"
    };
    let min = if a > 0 {
        format!("{worst:.1} dB")
    } else {
        "无".to_owned()
    };
    let out = format!(
        r#"<!doctype html><html lang=zh-CN><meta charset=utf-8><title>LifeOS · 双屏记录与检索</title>
<style>body{{max-width:780px;margin:6vh auto;color:#162538;font:16px/1.7 "Segoe UI",sans-serif;padding:12px}}h2{{color:#1450ad}}table{{width:100%;text-align:left;border-collapse:collapse}}td,th{{padding:8px;border-bottom:1px solid #dbe1eb}}p{{color:#42526b}}</style>
<h1>双屏记录与检索 · {verdict}</h1><p>LifeOS 0.6.4 · {} · DDA · 双屏同时切换 50 轮，每轮 8 秒</p>
<h2>画面正确 {a} / 100　·　可检索 {b} / 100</h2>
<p>主屏 {} / 50 与 {} / 50　·　副屏 {} / 50 与 {} / 50。目标分别为 ≥99 和 ≥95。</p>
<p>画面按实录解码后的数字墨迹核对。检索在每轮结束 30 秒后查询原数字，前五条内须命中正确屏幕、时间和画面。两项分母均为 100。此测试只覆盖高对比数字，不代表复杂桌面、小字或中文。</p>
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
        .with_file_name("LifeOS-064-coverage.html");
    std::fs::write(path, out).map_err(|_| "file".into())
}
pub fn run() -> i32 {
    if unsafe { measurement_guard() } != 1 {
        return 4;
    }
    let (signals, rx) = mpsc::channel();
    let (tx, control) = mpsc::channel();
    let ui = thread::spawn(move || display(signals, control));
    let outcome = match rx.recv() {
        Ok(Signal::Open(0)) => record(&tx, &rx).map_err(|_| 8),
        Ok(Signal::Open(code)) => Err(code),
        _ => Err(7),
    };
    drop(tx);
    if ui.join().is_err() {
        return 7;
    }
    match outcome {
        Ok((db, events)) => {
            if report(db, events).is_ok() {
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
    extern "C" {
        fn qa_reference_test() -> i32;
    }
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
    extern "C" {
        fn qa_fixture(frame: *mut u8, code: i32) -> i32;
    }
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
