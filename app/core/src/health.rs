//! Capture health runs on the recorder's owning thread. Wall time labels the
//! archive; retries and encoder deadlines must not depend on clock adjustments.
use std::time::{Duration, Instant};

pub const PERIOD: i64 = 2000;
pub const STALL: Duration = Duration::from_secs(6);

#[derive(Default)]
pub struct OutputWatch(Option<Instant>);
impl OutputWatch {
    pub fn submit(&mut self, at: Instant) {
        self.0.get_or_insert(at);
    }
    pub fn committed(&mut self, more: bool, at: Instant) {
        self.0 = more.then_some(at);
    }
    pub fn flush_quiet(&self, at: Instant) -> bool {
        self.0
            .is_some_and(|t| at.saturating_duration_since(t) >= Duration::from_millis(3000))
    }
    pub fn stalled(&self, at: Instant) -> bool {
        self.0
            .is_some_and(|t| at.saturating_duration_since(t) >= STALL)
    }
}

// A successful device open does not prove that video reached the archive.
// Retry promptly on isolated failures and avoid busy re-opening broken devices.
#[derive(Default)]
pub struct Recovery {
    since: Option<Instant>,
    consecutive: u32,
    failures: u64,
    recovered: u64,
    last_ms: u128,
    pub last: String,
}
impl Recovery {
    pub fn fail(&mut self, now: Instant, error: &str) -> Duration {
        self.since.get_or_insert(now);
        self.failures += 1;
        self.consecutive = self.consecutive.saturating_add(1);
        self.last = error.chars().take(180).collect();
        Duration::from_millis(match self.consecutive {
            1 => 250,
            2 => 1000,
            3 => 2000,
            4 => 4000,
            _ => 8000,
        })
    }
    pub fn interrupted(&mut self) {
        // Pauses, sleep, privacy and viewing history are not recovery time.
        self.since = None;
        self.consecutive = 0;
    }
    pub fn observe(&mut self, now: Instant, all_committed: bool) -> bool {
        if !all_committed {
            return false;
        }
        if let Some(start) = self.since.take() {
            self.last_ms = now.saturating_duration_since(start).as_millis();
            self.recovered += 1;
            self.consecutive = 0;
        }
        true
    }
    pub fn summary(&self) -> String {
        let status = if self.since.is_some() {
            format!("连续失败 {} 次 · 等待各屏入库", self.consecutive)
        } else if self.recovered > 0 {
            format!("上次恢复 {} ms", self.last_ms)
        } else {
            "暂无恢复计时".into()
        };
        format!(
            "本次启动异常 {} 次 · 自动恢复 {} 次 · {status}",
            self.failures, self.recovered
        )
    }
}

pub fn contiguous(previous: i64, t: i64) -> bool {
    previous == 0 || (1..(PERIOD + PERIOD / 2)).contains(&t.saturating_sub(previous))
}

pub fn stop_boundary(previous: i64, now: i64) -> i64 {
    let end = previous.saturating_add(PERIOD);
    if now < previous {
        end
    } else {
        now.min(end)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quiet_desktop_and_busy_peer_cannot_hide_a_missing_first_packet() {
        let start = Instant::now();
        let mut lanes = [OutputWatch::default(), OutputWatch::default()];
        lanes[0].submit(start);
        for i in 1..=6 {
            let now = start + Duration::from_secs(i);
            lanes[1].submit(now);
            lanes[1].committed(false, now);
            lanes[0].submit(now);
            assert_eq!(lanes[0].flush_quiet(now), i >= 3);
            assert!(!lanes[1].flush_quiet(now));
            assert_eq!(lanes[0].stalled(now), i == 6);
            assert!(!lanes[1].stalled(now));
        }
        lanes[0].committed(true, start + STALL);
        assert!(!lanes[0].stalled(start + STALL + Duration::from_secs(5)));
        lanes[0].committed(false, start + STALL);
        assert!(!lanes[0].stalled(start + Duration::from_secs(3600)));
    }
    #[test]
    fn bounded_retries_require_a_committed_pair_and_ignore_sleep() {
        let start = Instant::now();
        let mut r = Recovery::default();
        for expected in [250, 1000, 2000, 4000, 8000, 8000] {
            assert_eq!(r.fail(start, "device lost").as_millis(), expected);
            assert!(!r.observe(start, false));
        }
        assert_eq!(r.recovered, 0);
        assert!(r.observe(start + Duration::from_secs(8), true));
        assert!(r.observe(start + Duration::from_secs(9), true));
        assert_eq!((r.last_ms, r.recovered), (8000, 1));
        assert_eq!(r.fail(start, "storage").as_millis(), 250);
        r.interrupted();
        r.observe(start + Duration::from_secs(3600), true);
        assert_eq!(r.recovered, 1);
    }
    #[test]
    fn skipped_samples_and_clock_rollback_need_fresh_streams() {
        assert!(contiguous(0, 100000));
        assert!(contiguous(1000, 3200));
        assert!(!contiguous(1000, 4000));
        assert!(!contiguous(1000, 5000));
        assert!(!contiguous(1000, 999));
    }
}
