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
            .div_ceil(12u64.saturating_mul(self.processors as u64))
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

// The admission gate averages 1.2% across scans. Within a scan, aim for
// 1.4% of the machine, with one small burst allowance. Both clocks start
// at dispatch so that yielding, preemption and actual work pay down the
// same deadline. Never sleep after the final result is already available.
fn pause_ms(cpu: u64, elapsed: u64, processors: usize) -> u64 {
    cpu.saturating_sub(12)
        .saturating_mul(1000)
        .div_ceil(14u64.saturating_mul(processors.max(1) as u64))
        .min(OCR_MAX_WAIT_MS as u64)
        .saturating_sub(elapsed)
}

// Inference is synchronous with one CPU worker and one recognition shard.
// Scope the controller to that thread so a manual scan, test or capture
// cannot inherit an automatic job's throttling or cancellation state.
struct Pacer {
    start: Instant,
    cpu: Option<u64>,
    processors: usize,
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
            processors,
            slept: Duration::ZERO,
            wait: Box::new(wait),
        })
    });
    let _reset = Reset;
    let result = work();
    let slept = PACER.with(|p| p.borrow().as_ref().unwrap().slept);
    (result, slept.as_millis() as u64)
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
        let delay = pause_ms(cpu, elapsed.as_millis() as u64, active.processors);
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
    fn within_scan_pacing_shares_elapsed_time_and_bounds_delay() {
        assert_eq!(pause_ms(12, 0, 16), 0);
        assert_eq!(pause_ms(236, 300, 16), 700);
        assert_eq!(pause_ms(236, 1000, 16), 0);
        assert_eq!(pause_ms(236, 1000, 8), 1000);
        assert_eq!(pause_ms(u64::MAX, 700, 1), 11_300);
        assert_eq!(pause_ms(u64::MAX, 12_000, 1), 0);
    }
    #[test]
    fn cancellation_and_unwind_never_leak_into_manual_scan() {
        assert!(!paced(8, |_| false, checkpoint).0);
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
