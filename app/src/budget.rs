//! Background accounting only. All percentages use the whole machine.
//! Never wait on the capture owner or slow down video to meet an OCR budget.
use std::{
    cell::RefCell,
    collections::VecDeque,
    time::{Duration, Instant},
};

// Single OCR worker, whole-machine target 12/1000. Bound postponement
// on low-core machines and after an unusually expensive first scan.
const OCR_MAX_WAIT_MS: i64 = 12_000;
const OCR_PER_MILLE: u64 = 12;
const PROCESS_PER_MILLE: u64 = 18;
const EXTRA_WAIT_MS: u64 = 250;

#[derive(Default)]
pub struct Budget {
    samples: VecDeque<(f64, f64)>,
    pub peak: f64,
    pub deferred: u64,
    consecutive: u8,
    processors: usize,
    ocr_due: Option<i64>,
    started: bool,
}
impl Budget {
    pub fn sample(&mut self, elapsed_ms: f64, cpu_ms: f64, processors: usize) {
        if !(elapsed_ms > 0.0 && cpu_ms >= 0.0 && processors > 0) {
            return;
        }
        let pct = 100.0 * cpu_ms / (elapsed_ms * processors as f64);
        if !pct.is_finite() {
            return;
        }
        self.peak = self.peak.max(pct);
        self.processors = processors;
        self.samples.push_back((elapsed_ms, pct));
        if self.samples.len() > 60 {
            self.samples.pop_front();
        }
    }
    pub fn mean(&self, count: usize) -> Option<f64> {
        let (ms, used) = self
            .samples
            .iter()
            .rev()
            .take(count)
            .fold((0.0, 0.0), |(t, s), &(dt, v)| (t + dt, s + v * dt));
        (ms > 0.0).then_some(used / ms)
    }
    pub fn p95(&self) -> Option<f64> {
        let mut v: Vec<_> = self.samples.iter().map(|s| s.1).collect();
        v.sort_by(f64::total_cmp);
        (!v.is_empty()).then(|| v[(95 * v.len()).div_ceil(100) - 1])
    }
    // Charge once, from dispatch rather than completion. Time spent in
    // inference already pays down this delay, even if the codec lags behind.
    pub fn charge_ocr(&mut self, start: i64, cpu_ms: u64) {
        if self.processors == 0 {
            self.processors = std::thread::available_parallelism().map_or(1, usize::from);
        }
        let wait = cpu_ms
            .saturating_mul(1000)
            .div_ceil(OCR_PER_MILLE.saturating_mul(self.processors as u64))
            .min(OCR_MAX_WAIT_MS as u64) as i64;
        self.ocr_due = Some(start.saturating_add(wait));
    }
    pub fn admit(&mut self, now: i64, running: bool) -> bool {
        // Both gates run concurrently. A high-CPU tick during cooldown
        // counts towards the same three-tick cap. A fresh session can seed
        // one screen immediately, before it has any actual scan timings.
        let hot = self.started
            && self.consecutive < 3
            && (self.mean(10).is_some_and(|v| v > 1.7) || self.mean(1).is_some_and(|v| v > 2.0));
        if hot {
            self.consecutive += 1;
        }
        let cooling = self
            .ocr_due
            .is_some_and(|due| (1..=OCR_MAX_WAIT_MS).contains(&due.saturating_sub(now)));
        if hot || cooling || running {
            self.deferred += 1;
            return false;
        }
        self.started = true;
        self.consecutive = 0;
        true
    }
}

// Account in CPU microseconds. Sleeping or getting preempted pays down
// the work since the previous checkpoint, but can never bank more than
// one small burst. Cap an individual wait, never the lifetime of a scan.
struct Meter {
    cpu: u64,
    elapsed: u64,
    debt: i64,
    rate: i64,
    limit: i64,
}
impl Meter {
    const BURST: i64 = 6_000;
    fn new(processors: usize, per_mille: u64, limit_ms: i64) -> Self {
        let rate = processors.max(1) as i64 * per_mille as i64;
        Self {
            cpu: 0,
            elapsed: 0,
            debt: -Self::BURST,
            rate,
            limit: limit_ms * rate,
        }
    }
    fn pause_ms(&mut self, cpu: u64, elapsed: u64) -> u64 {
        let cost = i128::from(cpu.saturating_sub(self.cpu)) * 1000;
        let allowance = i128::from(elapsed.saturating_sub(self.elapsed)) * i128::from(self.rate);
        self.cpu = cpu;
        self.elapsed = elapsed;
        self.debt = (i128::from(self.debt) + cost - allowance)
            .clamp(-i128::from(Self::BURST), i128::from(self.limit)) as i64;
        (self.debt.max(0) as u64).div_ceil(self.rate as u64)
    }
}

fn process_ms() -> Option<u64> {
    #[cfg(windows)]
    {
        let ms = crate::native::cpu();
        (ms >= 0. && ms.is_finite()).then_some(ms as u64)
    }
    #[cfg(not(windows))]
    None
}

// Inference is synchronous with one CPU worker and one recognition shard.
// Scope the controller to that thread so a manual scan, test or capture
// cannot inherit an automatic job's throttling or cancellation state.
struct Pacer {
    start: Instant,
    cpu: Option<u64>,
    process_cpu: Option<u64>,
    worker: Meter,
    process: Meter,
    extra_left: u64,
    slept: Duration,
    wait: Box<dyn Fn(Duration) -> bool>,
}
thread_local! {
    static PACER: RefCell<Option<Pacer>> = const { RefCell::new(None) };
}

pub fn paced<T>(
    processors: usize,
    wait: impl Fn(Duration) -> bool + 'static,
    work: impl FnOnce() -> T,
) -> (T, u64) {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            PACER.with(|p| p.take());
        }
    }
    PACER.with(|p| {
        *p.borrow_mut() = Some(Pacer {
            start: Instant::now(),
            cpu: thread_ms(),
            process_cpu: process_ms(),
            worker: Meter::new(processors, OCR_PER_MILLE, OCR_MAX_WAIT_MS),
            // Include concurrent capture/encoding in the pressure signal.
            // Share the extra wait across the whole frame. A busy host
            // cannot add a separate 250 ms penalty to every text line.
            process: Meter::new(processors, PROCESS_PER_MILLE, EXTRA_WAIT_MS as i64),
            extra_left: EXTRA_WAIT_MS,
            slept: Duration::ZERO,
            wait: Box::new(wait),
        })
    });
    let _reset = Reset;
    let result = work();
    let slept = PACER.with(|p| p.borrow().as_ref().unwrap().slept);
    (result, slept.as_millis() as u64)
}

pub fn automatic() -> bool {
    PACER.with(|p| p.borrow().is_some())
}

pub fn checkpoint() -> bool {
    PACER.with(|p| {
        let mut state = p.borrow_mut();
        let Some(active) = state.as_mut() else {
            return true;
        };
        let elapsed = active.start.elapsed();
        let cpu = active.cpu.zip(thread_ms()).map_or_else(
            || elapsed.saturating_sub(active.slept).as_millis() as u64,
            |(a, b)| b.saturating_sub(a),
        );
        let elapsed = elapsed.as_millis() as u64;
        let mut delay = active.worker.pause_ms(cpu, elapsed);
        if active.extra_left > 0 {
            if let Some((a, b)) = active.process_cpu.zip(process_ms()) {
                let shared = active.process.pause_ms(b.saturating_sub(a), elapsed);
                let extra = shared.saturating_sub(delay).min(active.extra_left);
                active.extra_left -= extra;
                delay += extra;
            }
        }
        let before = Instant::now();
        let keep = (active.wait)(Duration::from_millis(delay));
        if delay != 0 {
            active.slept += before.elapsed();
        }
        keep
    })
}

#[cfg(windows)]
pub fn thread_ms() -> Option<u64> {
    extern "system" {
        fn GetCurrentThread() -> *mut std::ffi::c_void;
        fn GetThreadTimes(
            thread: *mut std::ffi::c_void,
            start: *mut u64,
            end: *mut u64,
            kernel: *mut u64,
            user: *mut u64,
        ) -> i32;
    }
    let (mut a, mut b, mut k, mut u) = (0, 0, 0, 0);
    let ok = unsafe { GetThreadTimes(GetCurrentThread(), &mut a, &mut b, &mut k, &mut u) };
    (ok != 0).then_some((k + u) / 10_000)
}
#[cfg(not(windows))]
pub fn thread_ms() -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn long_scan_stays_paced_and_cannot_bank_preempted_time() {
        let mut worker = Meter::new(16, OCR_PER_MILLE, OCR_MAX_WAIT_MS);
        assert_eq!(worker.pause_ms(6, 0), 0);
        assert_eq!(worker.pause_ms(198, 300), 700);
        assert_eq!(worker.pause_ms(198, 1000), 0);
        assert_eq!(worker.pause_ms(198, 20_000), 0);
        assert_eq!(worker.pause_ms(396, 20_300), 700);
        assert_eq!(worker.pause_ms(u64::MAX, 21_000), 12_000);
        assert_eq!(worker.pause_ms(u64::MAX, 33_000), 0);
    }
    #[test]
    fn process_pressure_overlaps_worker_wait_without_blocking_progress() {
        let mut worker = Meter::new(8, OCR_PER_MILLE, OCR_MAX_WAIT_MS);
        let mut process = Meter::new(8, PROCESS_PER_MILLE, 250);
        assert_eq!(worker.pause_ms(54, 400), 100);
        assert_eq!(process.pause_ms(150, 400), 250);
        assert_eq!(worker.pause_ms(54, 650), 0);
        assert_eq!(process.pause_ms(150, 650), 0);
    }
    #[test]
    fn cancellation_and_unwind_never_leak_into_manual_scan() {
        assert!(!paced(8, |_| false, checkpoint).0);
        assert!(!automatic());
        assert!(checkpoint());
        let _ = std::panic::catch_unwind(|| paced(8, |_| false, || panic!("test")));
        assert!(checkpoint());
    }
    #[test]
    fn spikes_weighted_and_expire() {
        let mut b = Budget::default();
        assert!(b.admit(0, false));
        b.sample(0., 5., 1);
        b.sample(12., -1., 4);
        b.sample(10., 4., 0);
        assert_eq!(b.p95(), None);
        b.sample(1000., 880., 8);
        assert_eq!(b.p95(), Some(11.));
        b.sample(1200., 0., 8);
        assert_eq!(b.mean(10), Some(5.));
        for _ in 0..3 {
            assert!(!b.admit(0, false))
        }
        assert!(b.admit(0, false));
        for _ in 0..60 {
            b.sample(1000., 40., 8)
        }
        assert_eq!(b.mean(60), Some(0.5));
        assert_eq!(b.p95(), Some(0.5));
        assert_eq!(b.peak, 11.);
        assert!(b.admit(0, false));
    }

    #[test]
    fn measured_ocr_shares_one_deadline_with_pressure_and_cannot_starve() {
        let mut b = Budget::default();
        b.sample(1000., 800., 8);
        assert!(b.admit(1000, false));
        b.charge_ocr(1000, 799);
        for t in [3000, 5000, 7000, 9000, 9322] {
            assert!(!b.admit(t, false));
        }
        assert_eq!(b.deferred, 5);
        assert!(b.admit(9323, false)); // ceil(799ms / (8 * 1.2%))
        b.sample(1000., 150., 1);
        b.charge_ocr(9323, u64::MAX);
        for t in (11323..21323).step_by(2000) {
            assert!(!b.admit(t, false));
        }
        assert!(b.admit(21323, false));
    }
    #[test]
    fn fast_reuse_does_not_inherit_a_full_scan_cooldown() {
        let mut b = Budget::default();
        b.sample(1000., 0., 16);
        assert!(b.admit(0, false));
        b.charge_ocr(0, 799);
        assert!(!b.admit(4000, false));
        assert!(b.admit(6000, false));
        b.charge_ocr(6000, 1);
        assert!(!b.admit(8000, true));
        assert!(b.admit(8000, false));
    }
}
