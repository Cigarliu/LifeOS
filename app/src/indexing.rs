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
    time::{Duration, Instant},
};
const IDLE: Duration = Duration::from_secs(20);
const WRITE_ATTEMPTS: u8 = 3;
struct Job {
    m: usize,
    t: i64,
    size: Size,
    // Automatic scans own packed RGB. Manual requests carry BGRA.
    pixels: Vec<u8>,
    manual: Option<i64>,
}
struct Done {
    generation: u64,
    m: usize,
    t: i64,
    manual: Option<i64>,
    cpu_ms: Option<u64>,
    waited_ms: u64,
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
// An invalidated generation stops at the next inference boundary. A
// manual request wakes the worker immediately and skips further sleeps,
// finishing the active automatic frame without losing its searchable text.
fn wait_for_budget(q: &Queue, generation: u64, delay: Duration) -> bool {
    let mut pending = q.0.lock().unwrap();
    if !delay.is_zero() {
        pending =
            q.1.wait_timeout_while(pending, delay, |p| {
                !p.closed && p.generation == generation && p.slots[2].is_none()
            })
            .unwrap()
            .0;
    }
    !pending.closed && pending.generation == generation
}
fn worker(q: Queue, done: mpsc::Sender<Done>, notify: fn()) {
    crate::platform::resources::prepare_indexer();
    let processors = std::thread::available_parallelism().map_or(1, usize::from);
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
        let (out, waited_ms) = if manual.is_some() {
            (
                guarded_scan(&mut scanner, |s| s.scan(m, size, &pixels, true)),
                0,
            )
        } else {
            let queue = q.clone();
            crate::budget::paced(
                processors,
                move |delay| wait_for_budget(&queue, generation, delay),
                || guarded_scan(&mut scanner, |s| s.scan_rgb(m, size, pixels)),
            )
        };
        let cpu_ms = before
            .zip(crate::budget::thread_ms())
            .map(|(a, b)| b.saturating_sub(a));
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
                    waited_ms,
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
    quiet: bool,
    resumed: bool,
    earliest: Option<i64>,
    started: Option<i64>,
    charge: Option<(i64, u64)>,
    retry_write: Option<Instant>,
    write_failures: u8,
}
impl Lane {
    fn due(&mut self, t: i64, changed: bool) -> Option<i64> {
        if changed {
            // A fresh change following a quiet video tick can be brief.
            // Keep its latest timestamp even if the CPU gate or the other
            // screen wins this tick.
            self.resumed |= self.quiet;
            self.wanted = Some(t);
        }
        // If the screen changed immediately after a scan (for example
        // an app finished loading), two consecutive quiet ticks confirm
        // that there is now a stable, unindexed frame. Never rescan a
        // static screen with no pending change.
        let settled = !changed
            && self.quiet
            && self
                .wanted
                .is_some_and(|since| t.saturating_sub(since) >= 3_500);
        self.quiet = !changed;
        // Continuous activity and failures keep the old deadlines.
        // Neither early path can bypass CPU pressure or a running scan.
        let early = (self.resumed || settled) && self.earliest.is_some_and(|at| t >= at);
        if self.busy || (!early && (1..=10_000).contains(&self.next.saturating_sub(t))) {
            None
        } else {
            self.wanted
        }
    }
    fn sent(&mut self, t: i64) {
        self.wanted = None;
        self.resumed = false;
        // Preserve a quiet tick when dispatching deferred work.
        self.earliest = None;
        self.busy = true;
        self.started = Some(t);
        self.write_failures = 0;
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
            Err(_) => {
                // No new capture may arrive after a transient failure.
                // Keep the original timestamp unless a newer texture won.
                self.wanted.get_or_insert(result.t);
                (10_000, 0)
            }
        };
        self.earliest = result.out.is_ok().then(|| start.saturating_add(4_000));
        self.next = start.saturating_add(delay);
        self.charge = Some((
            start,
            result
                .cpu_ms
                .unwrap_or_else(|| elapsed.saturating_sub(result.waited_ms)),
        ));
    }
}
pub struct Indexer {
    reply: fn(i64, &str),
    pub enabled: bool,
    pub status: String,
    fault: Option<String>,
    queue: Queue,
    rx: Receiver<Done>,
    generation: u64,
    lanes: [Lane; 2],
    last_manual: Option<i64>,
    pub(crate) backfill_result: Option<Res<bool>>,
    deferred: [Option<Done>; 2],
    counts: [usize; 5],
    turn: usize,
}
impl Indexer {
    #[cfg(windows)]
    pub(crate) fn inactive(&self) -> bool {
        self.last_manual.is_none()
            && !self.lanes.iter().any(|l| l.busy)
            && self.deferred.iter().all(Option::is_none)
    }
    pub fn new(enabled: bool) -> Self {
        Self::with_events(enabled, || {}, |_, _| {})
    }
    pub fn with_events(enabled: bool, notify: fn(), reply: fn(i64, &str)) -> Self {
        let q = Queue::default();
        let (done, rx) = mpsc::channel();
        let clone = q.clone();
        let spawned = std::thread::Builder::new()
            .name("lifeos-ocr".into())
            .spawn(move || worker(clone, done, notify))
            .is_ok();
        if !spawned {
            q.0.lock().unwrap().closed = true
        }
        Self {
            enabled,
            reply,
            fault: (!spawned).then(|| "识别线程启动失败".into()),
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
            backfill_result: None,
            deferred: Default::default(),
            counts: [0; 5],
            turn: 0,
        }
    }
    pub(crate) fn take_fault(&mut self) -> Option<String> {
        self.fault.take()
    }
    pub fn reset(&mut self) {
        self.fault = None;
        self.generation += 1;
        self.turn = 0;
        self.lanes = Default::default();
        self.last_manual = None;
        self.backfill_result = None;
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
    pub fn offer_rgb(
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
            Err(e) => {
                self.fault = Some(e.clone());
                self.status = e;
            }
        }
    }
    pub fn collect(&mut self, db: &Archive) -> Res<()> {
        self.collect_committed(db, [Some(i64::MAX); 2])
    }
    // A codec may keep a frame pending across ticks, even as the other display
    // commits. Only release the corresponding lane after its own frame exists.
    pub fn collect_committed(&mut self, db: &Archive, through: [Option<i64>; 2]) -> Res<()> {
        let now = Instant::now();
        let mut error = None;
        let previous = std::mem::take(&mut self.deferred);
        for result in previous.into_iter().flatten().chain(self.rx.try_iter()) {
            if result.generation != self.generation {
                continue;
            }
            let m = result.m;
            if let Some(id) = result.manual {
                if self.last_manual != Some(id) {
                    continue;
                }
                self.last_manual = None;
                // Explicit local history backfill uses the same single manual
                // slot. Never export text to the overlay or overwrite user OCR.
                if id == i64::MIN {
                    self.backfill_result = Some(result.out.and_then(|out| {
                        if !self.enabled {
                            return Err("本地识别已关闭".into());
                        }
                        db.write_backfill(m as i64, result.t, &out)
                    }));
                    continue;
                }
                (self.reply)(
                    id,
                    result
                        .out
                        .as_ref()
                        .map(|v| v.text.as_str())
                        .unwrap_or_else(|e| e.as_str()),
                );
                if self.enabled {
                    if let Ok(v) = result.out {
                        if let Err(e) =
                            db.try_idle(|a| a.annotate_ocr(m as i64, result.t, &v, true))
                        {
                            error.get_or_insert(e);
                        }
                    }
                }
                continue;
            }
            let lane = &mut self.lanes[m];
            lane.measured(&result);
            if !self.enabled {
                lane.busy = false;
                lane.retry_write = None;
                continue;
            }
            // During recording, retry a write at most once per video
            // interval. An explicit final drain can retry immediately.
            if !through[m].is_some_and(|t| t >= result.t)
                || (through[m] != Some(i64::MAX) && lane.retry_write.is_some_and(|at| at > now))
            {
                self.deferred[m] = Some(result);
                continue;
            }
            lane.retry_write = None;
            let v = match &result.out {
                Ok(v) => v,
                Err(e) => {
                    lane.busy = false;
                    self.fault = Some(e.clone());
                    self.status.clone_from(e);
                    continue;
                }
            };
            // Hold just the completed output. Do not re-read pixels,
            // double-charge inference, or drop another screen on error.
            if !v.text.is_empty() {
                if let Err(e) = db.try_idle(|a| a.annotate_ocr(m as i64, result.t, v, false)) {
                    lane.write_failures += 1;
                    if lane.write_failures < WRITE_ATTEMPTS {
                        lane.retry_write = Some(now + Duration::from_secs(2));
                        self.deferred[m] = Some(result);
                    } else {
                        // A permanently bad row cannot pin the lane. Admit
                        // its newest texture, or retry the same quiet frame
                        // through the scanner's unchanged-pixel fast path.
                        lane.busy = false;
                        lane.wanted.get_or_insert(result.t);
                    }
                    error.get_or_insert(e);
                    continue;
                }
            }
            lane.busy = false;
            self.counts[match v.kind {
                "全屏" => 0,
                "增量" => 1,
                _ => 2,
            }] += 1;
            self.counts[3] += v.retried;
            self.counts[4] += v.improved;
            let [full, part, reused, tries, better] = self.counts;
            let cpu = result
                .cpu_ms
                .map_or_else(|| "缺测".to_owned(), |v| format!("{v} ms"));
            let waited_ms = result.waited_ms;
            self.status=format!("屏 {} · {} {} ms · 线程 CPU {cpu} · 限速等待 {waited_ms} ms · 全屏 {full} / 增量 {part} / 复用 {reused} · 重试 {tries} / 采纳 {better}",m+1,v.kind,v.ms);
        }
        if let Some(e) = error {
            self.status = format!("本地文字写入失败 · {e}");
            self.fault = Some(self.status.clone());
            return Err(e);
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
            waited_ms: 0,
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
    fn interruption_and_manual_priority_are_generation_scoped() {
        let queue = Queue::default();
        assert!(wait_for_budget(&queue, 0, Duration::ZERO));
        assert!(!wait_for_budget(&queue, 1, Duration::from_millis(10)));
        queue.0.lock().unwrap().slots[2] = Some(Job {
            m: 0,
            t: 1000,
            size: (8, 8),
            pixels: vec![],
            manual: Some(2),
        });
        // The queue predicate is already false. An automatic scan may
        // finish, but must not wait while manual work is pending.
        assert!(wait_for_budget(&queue, 0, Duration::from_millis(50)));
        queue.0.lock().unwrap().closed = true;
        assert!(!wait_for_budget(&queue, 0, Duration::ZERO));
    }
    #[test]
    fn fresh_change_after_quiet_only_advances_successful_scan() {
        let lane = |failed| {
            let mut l = Lane::default();
            l.sent(0);
            let mut done = completed(0, None, "全屏");
            done.waited_ms = 600;
            if failed {
                done.out = Err("failed".into());
            }
            l.measured(&done);
            l.busy = false;
            l
        };
        let mut active = lane(false);
        assert_eq!(active.charge, Some((0, 199)));
        for t in [2000, 4000, 6000, 8000] {
            assert_eq!(active.due(t, true), None);
        }
        assert_eq!(active.due(10000, false), Some(8000));
        for failed in [true, false] {
            let mut l = lane(failed);
            for t in [2000, 4000, 6000] {
                assert_eq!(l.due(t, false), None);
            }
            assert_eq!(l.due(8000, true), (!failed).then_some(8000));
            assert_eq!(l.due(10000, false), Some(8000));
            l.sent(10000);
            assert!(!l.resumed && l.wanted.is_none());
        }
    }

    #[test]
    fn transient_scan_failure_retries_the_latest_frame_after_quiet() {
        for changed in [false, true] {
            let mut lane = Lane::default();
            lane.sent(2_000);
            assert_eq!(lane.due(4_000, changed), None);
            let mut done = completed(0, Some(57), "全屏");
            done.out = Err("transient".into());
            lane.measured(&done);
            lane.busy = false;
            assert_eq!(lane.charge.take(), Some((2_000, 57)));
            assert_eq!(lane.due(10_000, false), None);
            assert_eq!(
                lane.due(12_000, false),
                Some(if changed { 4_000 } else { 0 })
            );
        }
    }

    #[test]
    fn permanent_write_error_releases_lane_and_preserves_latest_origin() {
        let db = Archive::open(std::path::Path::new(":memory:")).unwrap();
        db.db.exec("PRAGMA busy_timeout=812", &[]).unwrap();
        db.db.exec("DROP TABLE words", &[]).unwrap();
        for newer in [false, true] {
            let mut idx = Indexer::new(true);
            idx.lanes[0].sent(1000);
            idx.lanes[0].due(3000, newer);
            let mut done = completed(1000, Some(25), "增量");
            done.out.as_mut().unwrap().text = "文字".into();
            idx.deferred[0] = Some(done);
            for attempt in 1..=WRITE_ATTEMPTS {
                assert!(idx.collect(&db).is_err());
                assert!(idx.take_fault().is_some());
                assert!(idx.take_fault().is_none());
                assert_eq!(idx.lanes[0].busy, attempt < WRITE_ATTEMPTS);
                assert_eq!(
                    idx.lanes[0].charge.take(),
                    (attempt == 1).then_some((1000, 25))
                );
                assert_eq!(db.db.one("PRAGMA busy_timeout", &[]).unwrap(), 812);
            }
            assert!(idx.deferred[0].is_none());
            assert_eq!(
                idx.lanes[0].due(11_000, false),
                Some(if newer { 3000 } else { 1000 })
            );
            idx.reset();
            assert_eq!(idx.lanes[0].due(13_000, false), None);
        }
    }

    #[test]
    fn write_failure_preserves_other_deferred_results_and_retries_without_rescanning() {
        let mut db = Archive::open(std::path::Path::new(":memory:")).unwrap();
        let app = db.label("synthetic".into(), String::new).unwrap();
        let mut idx = Indexer::new(true);
        let (tx, rx) = mpsc::channel();
        idx.rx = rx;
        for m in 0..2 {
            let sample = crate::archive::Sample {
                m: m as i64,
                t: 1000,
                until: 3000,
                app,
                size: (512, 384),
                hevc: false,
            };
            db.store(&sample, 1000, None, &[1, 2, 3]).unwrap();
            let mut done = completed(1000, Some(37), "增量");
            done.m = m;
            done.out.as_mut().unwrap().text = "验收报告".into();
            idx.lanes[m].sent(1000);
            tx.send(done).unwrap();
        }
        idx.collect_committed(&db, [None; 2]).unwrap();
        for lane in &mut idx.lanes {
            assert_eq!(lane.charge.take(), Some((1000, 37)));
        }
        db.db
            .exec(
                "CREATE TRIGGER fail_word BEFORE INSERT ON words WHEN NEW.m = 0
             BEGIN SELECT RAISE(ABORT, 'transient'); END",
                &[],
            )
            .unwrap();
        assert!(idx.collect_committed(&db, [Some(1000); 2]).is_err());
        assert!(idx.lanes[0].busy && !idx.lanes[1].busy);
        assert_eq!(idx.counts[1], 1);
        assert_eq!(
            db.db
                .one("SELECT COUNT(*) FROM words WHERE m=1", &[])
                .unwrap(),
            1
        );
        assert_eq!(idx.deferred[0].as_ref().unwrap().t, 1000);
        db.db.exec("DROP TRIGGER fail_word", &[]).unwrap();
        idx.collect(&db).unwrap();
        assert_eq!(idx.counts[1], 2);
        assert!(idx.lanes.iter().all(|l| !l.busy && l.charge.is_none()));
        assert_eq!(db.db.one("SELECT COUNT(*) FROM words", &[]).unwrap(), 2);
        assert_eq!(
            db.find("验收报告", "", &serde_json::Value::Null, "", || false)
                .unwrap()
                .as_array()
                .unwrap()
                .len(),
            2
        );
    }
    // Model two independent event streams. Advance the *real* admission
    // logic on each video tick. Feed it delayed scan completions and the
    // CPU charge only once work is done. A second screen may be offered on
    // a quiet tick and must keep the original event's timestamp.
    fn event_streams(period: i64, skew: i64, full_cpu: u64, incremental_cpu: u64, warmup: bool) {
        let mut idx = Indexer::new(true);
        let mut budget = crate::budget::Budget::default();
        let mut pending: Option<(i64, usize, Done)> = None;
        let mut observed = [Vec::new(), Vec::new()];
        let mut expected = observed.clone();
        let events = 50;
        let first = if warmup { 2_000 } else { 0 };
        for t in (0..first + events * period + skew + 12_000).step_by(2_000) {
            if pending.as_ref().is_some_and(|(end, _, _)| *end <= t) {
                let (_, m, done) = pending.take().unwrap();
                idx.lanes[m].measured(&done);
                idx.lanes[m].busy = false;
                if done.t >= first {
                    observed[m].push(done.t);
                }
            }
            // 1.6% total CPU including background capture, below the
            // pressure threshold. The separate measured gate still runs.
            budget.sample(2_000., 512., 16);
            let changed = std::array::from_fn(|m| {
                let age = t - first - m as i64 * skew;
                let due = (0..events * period).contains(&age) && age % period == 0;
                if due {
                    expected[m].push(t);
                }
                due || (warmup && t == 0)
            });
            if let Some(m) = idx.choose(t, changed, 2, &mut budget) {
                assert!(pending.is_none());
                let origin = idx.lanes[m].wanted.unwrap();
                idx.lanes[m].sent(t);
                let full = observed[m].len() % 13 == 0;
                let cpu = if full { full_cpu } else { incremental_cpu };
                let end = t + (cpu * 1000).div_ceil(12 * 16) as i64;
                let done = completed(origin, Some(cpu), if full { "全屏" } else { "增量" });
                pending = Some((end, m, done));
            }
        }
        assert_eq!(observed, expected, "period {period}, skew {skew}");
    }
    #[test]
    fn simultaneous_and_staggered_short_events_fit_available_cpu() {
        for skew in [0, 2_000] {
            // A 4s event on each screen uses every readback opportunity.
            event_streams(4_000, skew, 350, 210, false);
            // A 730ms full scan spans two video ticks with pacing.
            event_streams(8_000, skew, 730, 210, false);
        }
    }
    #[test]
    fn settled_first_event_after_warmup_reaches_both_screens() {
        // A startup screen fills tick zero. Both displays change before
        // the next tick, while the first full scan is still in flight.
        event_streams(8_000, 0, 730, 210, true);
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
        idx.offer_rgb(0, 10, true, (128, 128), || panic!());
        idx.enabled = true;
        idx.offer_rgb(0, 3000, false, (128, 128), || panic!());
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
    fn cancelled_backfill_is_never_displayed_or_written_over_a_manual_result() {
        let mut db = Archive::open(std::path::Path::new(":memory:")).unwrap();
        let app = db.label("Editor".into(), String::new).unwrap();
        for t in [1000, 3000, 5000] {
            db.store(
                &crate::archive::Sample {
                    m: 0,
                    t,
                    until: t + 2000,
                    app,
                    size: (128, 96),
                    hevc: false,
                },
                t,
                None,
                &[1, 2, 3],
            )
            .unwrap();
        }
        db.annotate(0, 3000, "原文").unwrap();
        let mut idx =
            Indexer::with_events(true, || {}, |_, _| panic!("backfill leaked to overlay"));
        let (tx, rx) = mpsc::channel();
        idx.rx = rx;
        for (t, expected) in [
            (1000, Some(Ok(true))),
            (3000, Some(Ok(false))),
            (5000, None),
        ] {
            let mut result = completed(t, None, "全屏");
            result.manual = Some(i64::MIN);
            result.out.as_mut().unwrap().text = "追加".into();
            idx.last_manual = result.manual;
            if t == 5000 {
                idx.reset();
            }
            tx.send(result).unwrap();
            idx.collect(&db).unwrap();
            assert_eq!(idx.backfill_result.take(), expected);
        }
        assert_eq!(db.missing_ocr(1000, 6000).unwrap(), [(0, 5000)]);
        assert_eq!(
            db.find("原文", "", &serde_json::Value::Null, "", || false)
                .unwrap()
                .as_array()
                .unwrap()
                .len(),
            1
        );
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
            waited_ms: 0,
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
                waited_ms: 0,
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
            idx.offer_rgb(m as usize, 1000, true, sample.size, || {
                let mut rgb = Vec::new();
                for &v in include_bytes!("../qa/samples/desk.gray") {
                    let c = if m == 1 && (80..128).contains(&(rgb.len() / 3 / 512)) {
                        255
                    } else {
                        v
                    };
                    rgb.extend_from_slice(&[c, c, c]);
                }
                Ok(rgb)
            });
        }
        // Two actual, paced scans. Allow 3 CPU seconds in aggregate at
        // 1.2% of the available logical processors, including 1-core CI.
        let processors = std::thread::available_parallelism().map_or(1, usize::from);
        let limit = Duration::from_secs(35.max(3000u64.div_ceil(12 * processors as u64)));
        let start = Instant::now();
        while idx.lanes.iter().any(|l| l.busy) {
            assert!(
                start.elapsed() < limit,
                "timed out after {limit:?} on {processors} processors"
            );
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
