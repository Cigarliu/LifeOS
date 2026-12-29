//! Only the capture owner touches D3D11 and SQLite. The worker receives
//! bounded, owned pixel buffers. No screenshots are written to disk.
use crate::{
    archive::{Archive, Size},
    ocr::{Output, Scanner},
};
use lifeos::Res;
use std::{
    sync::{
        mpsc::{self, Receiver},
        Arc, Condvar, Mutex,
    },
    time::Duration,
};
const IDLE: Duration = Duration::from_secs(20);
struct Job {
    m: usize,
    t: i64,
    size: Size,
    pixels: Vec<u8>,
    manual: Option<i64>,
}
struct Done {
    generation: u64,
    m: usize,
    t: i64,
    manual: Option<i64>,
    cpu_ms: Option<u64>,
    out: Res<Output>,
}
#[derive(Default)]
struct Pending {
    generation: u64,
    slots: [Option<Job>; 3],
    closed: bool,
    next: usize,
}
impl Pending {
    fn take(&mut self) -> Option<Job> {
        if let Some(j) = self.slots[2].take() {
            return Some(j);
        }
        for i in [self.next, 1 - self.next] {
            if let Some(j) = self.slots[i].take() {
                self.next = 1 - i;
                return Some(j);
            }
        }
        None
    }
}
type Queue = Arc<(Mutex<Pending>, Condvar)>;
// OCR runs low priority in the same process. Isolate a recoverable Rust
// panic in inference from the archive and discard any partial tile state.
fn guarded_scan<T>(scanner: &mut Scanner, job: impl FnOnce(&mut Scanner) -> Res<T>) -> Res<T> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| job(scanner))) {
        Ok(result) => result,
        Err(_) => {
            *scanner = Scanner::default();
            Err("本地识别中断，下次采样时重试".into())
        }
    }
}
fn worker(q: Queue, done: mpsc::Sender<Done>, notify: fn()) {
    #[cfg(windows)]
    unsafe {
        extern "system" {
            fn SetThreadPriority(h: *mut std::ffi::c_void, priority: i32) -> i32;
            fn GetCurrentThread() -> *mut std::ffi::c_void;
        }
        // Only lower the indexer. Never change priority of the host/UI.
        SetThreadPriority(GetCurrentThread(), -1);
    }
    let mut scanner = Scanner::default();
    let mut generation = 0;
    let mut deadline: Option<std::time::Instant> = None;
    loop {
        let mut p = q.0.lock().unwrap();
        if p.closed {
            return;
        }
        if p.generation != generation {
            generation = p.generation;
            drop(p);
            scanner = Scanner::default();
            deadline = None;
            continue;
        }
        if deadline.is_some_and(|at| std::time::Instant::now() >= at) {
            drop(p);
            scanner.idle();
            deadline = None;
            continue;
        }
        let Some(job) = p.take() else {
            if let Some(at) = deadline {
                drop(
                    q.1.wait_timeout(p, at.saturating_duration_since(std::time::Instant::now()))
                        .unwrap(),
                )
            } else {
                drop(q.1.wait(p).unwrap())
            }
            continue;
        };
        drop(p);
        let Job {
            m,
            t,
            size,
            pixels,
            manual,
        } = job;
        let before = crate::budget::thread_ms();
        let out = guarded_scan(&mut scanner, |s| s.scan(m, size, &pixels, manual.is_some()));
        let cpu_ms = before
            .zip(crate::budget::thread_ms())
            .map(|(a, b)| b.saturating_sub(a));
        drop(pixels);
        match &out {
            Err(_) => {
                scanner.idle();
                deadline = None;
            }
            Ok(result) if result.kind != "复用" => {
                deadline = Some(std::time::Instant::now() + IDLE)
            }
            _ => {}
        }
        if q.0.lock().unwrap().generation == generation {
            if done
                .send(Done {
                    generation,
                    m,
                    t,
                    manual,
                    cpu_ms,
                    out,
                })
                .is_err()
            {
                break;
            }
            notify()
        }
    }
}
#[derive(Default)]
struct Lane {
    wanted: Option<i64>,
    busy: bool,
    next: i64,
    started: Option<i64>,
    charge: Option<(i64, u64)>,
}
impl Lane {
    fn due(&mut self, t: i64, changed: bool) -> Option<i64> {
        if changed {
            self.wanted = Some(t)
        }
        // Keep the latest wanted timestamp through quiet ticks. Going
        // static cannot bypass the last scan's cooldown. Treat a large
        // backwards clock jump as an expired deadline.
        if self.busy || (1..=10_000).contains(&self.next.saturating_sub(t)) {
            None
        } else {
            self.wanted
        }
    }
    fn sent(&mut self, t: i64) {
        self.wanted = None;
        self.busy = true;
        self.started = Some(t);
    }
    fn measured(&mut self, result: &Done) {
        // A result may be deferred across many ticks until its encoder
        // commits. Take the dispatch timestamp only on first receipt.
        let Some(start) = self.started.take() else {
            return;
        };
        let (delay, elapsed) = match &result.out {
            Ok(v) => (
                match v.kind {
                    "全屏" => 10_000,
                    "增量" => 4_000,
                    _ => 6_000,
                },
                v.ms.min(u64::MAX as u128) as u64,
            ),
            Err(_) => (10_000, 0),
        };
        self.next = start.saturating_add(delay);
        self.charge = Some((start, result.cpu_ms.unwrap_or(elapsed)));
    }
}
pub struct Indexer {
    pub enabled: bool,
    pub status: String,
    queue: Queue,
    rx: Receiver<Done>,
    generation: u64,
    lanes: [Lane; 2],
    last_manual: Option<i64>,
    deferred: [Option<Done>; 2],
    counts: [usize; 5],
    turn: usize,
}
impl Indexer {
    pub fn new(enabled: bool) -> Self {
        let q = Queue::default();
        let (done, rx) = mpsc::channel();
        let clone = q.clone();
        #[cfg(windows)]
        let notify = crate::resident::ocr_ready;
        #[cfg(not(windows))]
        let notify = || {};
        let spawned = std::thread::Builder::new()
            .name("lifeos-ocr".into())
            .spawn(move || worker(clone, done, notify))
            .is_ok();
        if !spawned {
            q.0.lock().unwrap().closed = true
        }
        Self {
            enabled,
            status: if spawned {
                "离线混合模型 · 等待采样"
            } else {
                "识别线程启动失败"
            }
            .into(),
            queue: q,
            rx,
            generation: 0,
            lanes: Default::default(),
            last_manual: None,
            deferred: Default::default(),
            counts: [0; 5],
            turn: 0,
        }
    }
    pub fn reset(&mut self) {
        self.generation += 1;
        self.turn = 0;
        self.lanes = Default::default();
        self.last_manual = None;
        self.deferred = Default::default();
        let mut p = self.queue.0.lock().unwrap();
        p.generation = self.generation;
        p.slots = Default::default();
        self.queue.1.notify_one();
        drop(p);
        while self.rx.try_recv().is_ok() {}
    }
    fn send(&self, slot: usize, j: Job) -> Res<()> {
        let mut p = self.queue.0.lock().unwrap();
        if p.closed {
            return Err("识别线程不可用".into());
        }
        p.slots[slot] = Some(j);
        self.queue.1.notify_one();
        Ok(())
    }
    pub fn manual(&mut self, m: usize, t: i64, size: Size, pixels: Vec<u8>, id: i64) -> Res<()> {
        self.send(
            2,
            Job {
                m,
                t,
                size,
                pixels,
                manual: Some(id),
            },
        )?;
        self.last_manual = Some(id);
        Ok(())
    }
    // Remember both changes even when only one texture can be read back.
    // A deferred lane always uses its latest texture and original time.
    pub fn choose(
        &mut self,
        now: i64,
        changed: [bool; 2],
        n: usize,
        budget: &mut crate::budget::Budget,
    ) -> Option<usize> {
        if !self.enabled || n == 0 {
            return None;
        }
        for lane in &mut self.lanes {
            if let Some((start, cost)) = lane.charge.take() {
                budget.charge_ocr(start, cost);
            }
        }
        let due: [bool; 2] =
            std::array::from_fn(|m| m < n && self.lanes[m].due(now, changed[m]).is_some());
        let m = [self.turn, 1 - self.turn].into_iter().find(|&m| due[m])?;
        // Do not queue a second full pixel buffer while a scan is still
        // running. A measured result awaiting a video commit is not running.
        let running = self.lanes.iter().any(|l| l.started.is_some());
        if !budget.admit(now, running) {
            return None;
        }
        self.turn = 1 - m;
        Some(m)
    }
    pub fn offer(
        &mut self,
        m: usize,
        now: i64,
        changed: bool,
        size: Size,
        pixels: impl FnOnce() -> Res<Vec<u8>>,
    ) {
        if !self.enabled {
            return;
        }
        let Some(t) = self.lanes[m].due(now, changed) else {
            return;
        };
        let res = pixels().and_then(|pixels| {
            self.send(
                m,
                Job {
                    m,
                    t,
                    size,
                    pixels,
                    manual: None,
                },
            )
        });
        match res {
            Ok(()) => self.lanes[m].sent(now),
            Err(e) => self.status = e,
        }
    }
    pub fn collect(&mut self, db: &Archive) -> Res<()> {
        self.collect_committed(db, [Some(i64::MAX); 2])
    }
    // A codec may keep a frame pending across ticks, even as the other display
    // commits. Only release the corresponding lane after its own frame exists.
    pub fn collect_committed(&mut self, db: &Archive, through: [Option<i64>; 2]) -> Res<()> {
        let previous = std::mem::take(&mut self.deferred);
        for result in previous.into_iter().flatten().chain(self.rx.try_iter()) {
            if result.generation != self.generation {
                continue;
            }
            let m = result.m;
            if result.manual.is_none() {
                self.lanes[m].measured(&result);
            }
            if result.manual.is_none() && !through[m].is_some_and(|t| t >= result.t) {
                self.deferred[m] = Some(result);
                continue;
            }
            let Done {
                t,
                manual,
                out,
                cpu_ms,
                ..
            } = result;
            if let Some(id) = manual {
                if self.last_manual != Some(id) {
                    continue;
                }
                self.last_manual = None;
                #[cfg(windows)]
                crate::resident::ocr_reply(
                    id,
                    out.as_ref()
                        .map(|v| v.text.as_str())
                        .unwrap_or_else(|e| e.as_str()),
                );
                if self.enabled {
                    if let Ok(v) = out {
                        db.annotate_ocr(m as i64, t, &v, true)?;
                    }
                }
                continue;
            }
            self.lanes[m].busy = false;
            if !self.enabled {
                continue;
            }
            let v = match out {
                Ok(v) => v,
                Err(e) => {
                    self.status = e;
                    continue;
                }
            };
            self.counts[match v.kind {
                "全屏" => 0,
                "增量" => 1,
                _ => 2,
            }] += 1;
            self.counts[3] += v.retried;
            self.counts[4] += v.improved;
            let [full, part, reused, tries, better] = self.counts;
            let cpu = cpu_ms.map_or_else(|| "缺测".to_owned(), |v| format!("{v} ms"));
            self.status=format!("屏 {} · {} {} ms · 线程 CPU {cpu} · 全屏 {full} / 增量 {part} / 复用 {reused} · 重试 {tries} / 采纳 {better}",m+1,v.kind,v.ms);
            db.annotate_ocr(m as i64, t, &v, false)?;
        }
        Ok(())
    }
}
impl Drop for Indexer {
    fn drop(&mut self) {
        let mut p = self.queue.0.lock().unwrap();
        p.closed = true;
        p.slots = Default::default();
        self.queue.1.notify_one()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn indexing_error_cannot_poison_following_scan() {
        let mut scanner = Scanner::default();
        assert!(guarded_scan::<()>(&mut scanner, |_| panic!("injected OCR failure")).is_err());
        assert_eq!(guarded_scan(&mut scanner, |_| Ok(3)), Ok(3));
    }
    fn completed(t: i64, cpu_ms: Option<u64>, kind: &'static str) -> Done {
        Done {
            generation: 0,
            m: 0,
            t,
            manual: None,
            cpu_ms,
            out: Ok(Output {
                kind,
                boxes: vec![],
                chars: vec![],
                text: String::new(),
                retried: 0,
                improved: 0,
                ms: 799,
            }),
        }
    }
    #[test]
    fn current_scan_controls_cooldown_even_on_quiet_ticks() {
        let mut l = Lane::default();
        l.sent(1000);
        l.measured(&completed(1000, None, "全屏"));
        l.busy = false;
        assert_eq!(l.charge.take(), Some((1000, 799)));
        assert_eq!(l.due(3000, true), None);
        assert_eq!(l.due(5000, false), None);
        assert_eq!(l.due(11000, false), Some(3000));
        l.sent(11000);
        l.measured(&completed(3000, Some(73), "增量"));
        l.busy = false;
        assert_eq!(l.charge.take(), Some((11000, 73)));
        assert_eq!(l.due(15000, true), Some(15000));
    }
    #[test]
    fn deferred_encoder_charged_once_and_other_screen_can_progress() {
        let mut idx = Indexer::new(true);
        let mut budget = crate::budget::Budget::default();
        budget.sample(1000., 0., 8);
        let db = Archive::open(std::path::Path::new(":memory:")).unwrap();
        let (tx, rx) = mpsc::channel();
        idx.rx = rx;
        assert_eq!(idx.choose(1000, [true, true], 2, &mut budget), Some(0));
        idx.lanes[0].sent(1000);
        assert_eq!(idx.choose(3000, [true, false], 2, &mut budget), None);
        tx.send(completed(1000, Some(799), "全屏")).unwrap();
        for t in [5000, 7000, 9000] {
            idx.collect_committed(&db, [None, None]).unwrap();
            assert_eq!(idx.choose(t, [false, false], 2, &mut budget), None);
            assert!(idx.lanes[0].charge.is_none());
        }
        idx.collect_committed(&db, [None, None]).unwrap();
        assert!(idx.lanes[0].charge.is_none());
        assert_eq!(idx.choose(11000, [false, false], 2, &mut budget), Some(1));
        assert_eq!(idx.lanes[1].wanted, Some(1000));
        assert_eq!(budget.deferred, 4);
    }
    #[test]
    fn quiet_tick_indexes_the_last_skipped_frame() {
        let mut l = Lane::default();
        assert_eq!(l.due(1000, true), Some(1000));
        l.sent(1000);
        assert_eq!(l.due(3000, true), None);
        l.busy = false;
        assert_eq!(l.due(5000, false), Some(3000));
        l.sent(5000);
        l.busy = false;
        assert_eq!(l.due(7000, false), None);
    }
    #[test]
    fn alternate_and_flush_quiet_lane_under_pressure() {
        let mut idx = Indexer::new(true);
        let mut budget = crate::budget::Budget::default();
        assert_eq!(idx.choose(1000, [true, true], 2, &mut budget), Some(0));
        idx.lanes[0].sent(1000);
        idx.lanes[0].measured(&completed(1000, Some(10), "增量"));
        budget.sample(1000., 500., 8);
        for t in [3000, 5000, 7000] {
            assert_eq!(idx.choose(t, [true, false], 2, &mut budget), None);
        }
        assert_eq!(idx.choose(9000, [true, false], 2, &mut budget), Some(1));
        assert_eq!(idx.lanes[1].wanted, Some(1000));
        assert_eq!(idx.lanes[0].wanted, Some(9000));
        idx.reset();
        assert_eq!(idx.choose(11000, [false, false], 2, &mut budget), None);
    }
    #[test]
    fn disabled_and_static_do_not_read_back() {
        let mut idx = Indexer::new(false);
        idx.offer(0, 10, true, (128, 128), || panic!());
        idx.enabled = true;
        idx.offer(0, 3000, false, (128, 128), || panic!());
    }
    #[test]
    fn manual_first_and_both_lanes_served() {
        let mut p = Pending::default();
        for i in 0..3 {
            p.slots[i] = Some(Job {
                m: i,
                t: 1,
                size: (8, 8),
                pixels: vec![],
                manual: None,
            })
        }
        assert_eq!(p.take().unwrap().m, 2);
        assert_eq!(p.take().unwrap().m, 0);
        assert_eq!(p.take().unwrap().m, 1);
        assert!(p.take().is_none())
    }
    #[test]
    fn stale_results_do_not_cross_index_generation() {
        let mut idx = Indexer::new(true);
        let (tx, rx) = mpsc::channel();
        idx.rx = rx;
        idx.reset();
        let db = Archive::open(std::path::Path::new(":memory:")).unwrap();
        tx.send(Done {
            generation: 0,
            m: 0,
            t: 1,
            manual: None,
            cpu_ms: None,
            out: Err("stale".to_owned()),
        })
        .unwrap();
        idx.collect(&db).unwrap();
        assert_ne!(idx.status, "stale");
    }
    #[test]
    fn one_delayed_encoder_cannot_hold_the_other_index() {
        let mut idx = Indexer::new(true);
        let (tx, rx) = mpsc::channel();
        idx.rx = rx;
        let db = Archive::open(std::path::Path::new(":memory:")).unwrap();
        for m in 0..2 {
            idx.lanes[m].busy = true;
            tx.send(Done {
                m,
                t: 1000,
                manual: None,
                generation: 0,
                cpu_ms: None,
                out: Ok(Output {
                    chars: vec![],
                    boxes: vec![],
                    kind: "全屏",
                    text: "check".into(),
                    retried: 0,
                    improved: 0,
                    ms: 10,
                }),
            })
            .unwrap()
        }
        idx.collect_committed(&db, [None, Some(1000)]).unwrap();
        assert!(idx.lanes[0].busy && !idx.lanes[1].busy);
        assert_eq!(idx.counts[0], 1);
        idx.collect_committed(&db, [Some(1000), Some(1000)])
            .unwrap();
        assert!(!idx.lanes[0].busy);
        assert_eq!(idx.counts[0], 2);
    }
    #[test]
    #[ignore = "release model and platform database integration"]
    fn real_dual_index() {
        use crate::archive::Sample;
        let mut db = Archive::open(std::path::Path::new(":memory:")).unwrap();
        let mut idx = Indexer::new(true);
        let app = db.label("synthetic".into(), String::new).unwrap();
        for m in 0..=1 {
            let sample = Sample {
                m,
                t: 1000,
                until: 3000,
                app,
                size: (512, 384),
                hevc: false,
            };
            db.store(&sample, 1000, None, &[1, 2, 3]).unwrap();
            idx.offer(m as usize, 1000, true, sample.size, || {
                let mut bgra = Vec::new();
                for &v in include_bytes!("../qa/samples/desk.gray") {
                    let c = if m == 1 && (80..128).contains(&(bgra.len() / 4 / 512)) {
                        255
                    } else {
                        v
                    };
                    bgra.extend_from_slice(&[c, c, c, 255]);
                }
                Ok(bgra)
            });
        }
        let start = std::time::Instant::now();
        while idx.lanes.iter().any(|l| l.busy) {
            assert!(start.elapsed() < Duration::from_secs(35));
            std::thread::sleep(Duration::from_millis(15));
            idx.collect(&db).unwrap()
        }
        let find = |s: &str| {
            db.find(s, "", &serde_json::json!([]), "", || false)
                .unwrap()
                .as_array()
                .unwrap()
                .len()
        };
        assert_eq!(find("验收报告"), 1);
        assert_eq!(find("卫通链路"), 2);
        // The fixture places the four characters around (213, 92) to
        // (278, 112) on a 512 x 384 desktop. The second display omits them.
        let hits = |q| {
            db.find(q, "", &serde_json::Value::Null, "", || false)
                .unwrap()
        };
        let rows = hits("验收报告");
        let marks: Vec<[i64; 5]> = serde_json::from_value(rows[0][4].clone()).unwrap();
        assert_eq!(marks.len(), 1);
        let [lane, x, y, r, b] = marks[0];
        assert_eq!(lane, 0);
        assert!(
            (4140..4195).contains(&x) && (5400..5455).contains(&r),
            "keyword bounds {x}..{r}"
        );
        assert!((2000..2700).contains(&y) && (2700..3350).contains(&b));
        assert!((700..1800).contains(&(r - x)));
        let suffix = hits("报告");
        let short: Vec<[i64; 5]> = serde_json::from_value(suffix[0][4].clone()).unwrap();
        assert!(short[0][1] > x && short[0][3] == r);
        db.star(2, 1500, true).unwrap();
        let stars = db
            .find("卫通链路", "star", &serde_json::Value::Null, "", || {
                false
            })
            .unwrap();
        assert_eq!(stars[0][0], 2);
        assert_eq!(stars[0][4][0][0], 0);
        assert_eq!(stars[0][4][1][0], 1);
        db.annotate(0, 1000, "人工提取").unwrap();
        db.annotate_background(0, 1000, "迟到的样本").unwrap();
        assert_eq!(find("人工提取"), 1);
        db.erase(0).unwrap();
        db.annotate_background(0, 1000, "删除后到达").unwrap();
        assert_eq!(db.db.one("SELECT COUNT(*) FROM words", &[]).unwrap(), 0);
    }
}
