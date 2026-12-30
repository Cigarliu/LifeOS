//! Capture health runs on the recorder's owning thread. Wall time labels the
//! archive; retries and encoder deadlines must not depend on clock adjustments.
use crate::archive::Archive;
use lifeos::Res;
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
impl Archive {
    // At most two covering-index tail seeks. Never seek through payloads
    // or extend old video to fill the time between processes.
    pub fn last_coverage(&self) -> Res<i64> {
        let mut latest = 0;
        for m in 0..2 {
            latest = latest.max(self.db.one(
                "SELECT stop FROM frames INDEXED BY moments WHERE m=? ORDER BY t DESC LIMIT 1",
                &[m],
            )?);
        }
        Ok(latest)
    }
    pub fn recording_floor(&self) -> Res<i64> {
        Ok(self
            .last_coverage()?
            .max(self.db.one("SELECT MAX(a) FROM breaks", &[])?)
            .max(self.db.one("SELECT MAX(b) FROM breaks", &[])?))
    }
    pub fn mark_stop(&self, at: i64, reason: i64, recorded: bool) -> Res<()> {
        let end = self.last_coverage()?;
        if recorded && end > 0 {
            // After a drain, including a failed one, the last committed tail
            // is authoritative even when the wall clock has jumped backward.
            return self.interruption(end, reason);
        }
        let floor = self.recording_floor()?;
        if at < floor
            && self
                .db
                .one("SELECT EXISTS(SELECT 1 FROM breaks WHERE b IS NULL)", &[])?
                != 0
        {
            return Ok(());
        }
        self.interruption(at.max(floor), reason)
    }
    pub fn recover_gap(&self, at: i64) -> Res<()> {
        let end = self.last_coverage()?;
        if end > 0
            && end < at
            && self.db.one(
                "SELECT EXISTS(SELECT 1 FROM breaks WHERE b IS NULL OR b>=?)",
                &[end],
            )? == 0
        {
            self.interruption(end, 9)?;
        }
        Ok(())
    }
    // stop may have been provisionally written for the full 2s period.
    // Cut only this session's frame. In particular, never extend a short tail.
    pub fn truncate_sample(&self, m: i64, t: i64, at: i64) -> Res<()> {
        self.db.exec(
            "UPDATE frames SET stop=?3 WHERE m=?1 AND t=?2 AND stop>?3",
            &[m, t, at.max(t + 1)],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::Sample;
    use std::path::Path;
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
    fn history() -> Archive {
        let mut a = Archive::open(Path::new(":memory:")).unwrap();
        let app = a.label("test".into(), String::new).unwrap();
        for m in 0..2 {
            let s = Sample {
                m,
                t: 1000,
                until: 3000,
                app,
                size: (128, 96),
                hevc: false,
            };
            a.store(&s, 1000, None, &[0, 0, 1, 101]).unwrap();
        }
        a
    }
    #[test]
    fn abrupt_exit_has_exactly_one_uncovered_interval_until_real_commit() {
        let a = history();
        a.recover_gap(6000).unwrap();
        a.recover_gap(9000).unwrap();
        assert_eq!(
            a.timeline().unwrap()["gaps"],
            serde_json::json!([[3000, 0, 9]])
        );
        a.interruption(9000, 7).unwrap();
        assert!(a.clip(0, 3000).is_err());
        a.store(
            &Sample {
                m: 0,
                t: 9200,
                until: 11200,
                app: 1,
                size: (128, 96),
                hevc: false,
            },
            9200,
            None,
            &[0, 0, 1, 101],
        )
        .unwrap();
        assert_eq!(
            a.timeline().unwrap()["gaps"],
            serde_json::json!([[3000, 9000, 9], [9000, 9200, 7]])
        );
        assert!(a.clip(1, 9200).is_err());
    }
    #[test]
    fn rollback_does_not_shorten_long_static_history_or_overwrite_an_open_pause() {
        let a = history();
        a.extend(0, 1000, 3_601_000).unwrap();
        let end = stop_boundary(3_599_000, 1_800_000);
        a.truncate_sample(0, 1000, end).unwrap();
        assert!(a.clip(0, 3_600_999).is_ok());
        a.mark_stop(1_800_000, 2, true).unwrap();
        a.mark_stop(1_800_010, 4, false).unwrap();
        assert_eq!(a.recording_floor().unwrap(), 3_601_000);
        assert_eq!(
            a.timeline().unwrap()["gaps"],
            serde_json::json!([[3_601_000, 0, 2]])
        );
        a.mark_stop(3_650_000, 3, false).unwrap();
        assert_eq!(a.recording_floor().unwrap(), 3_650_000);
        assert_eq!(stop_boundary(1_000, 1_650), 1_650);
    }
    #[test]
    fn delayed_failed_pair_starts_gap_at_the_last_real_commit() {
        let a = history();
        a.mark_stop(12000, 4, true).unwrap();
        assert_eq!(
            a.timeline().unwrap()["gaps"],
            serde_json::json!([[3000, 0, 4]])
        );
    }
    #[test]
    fn privacy_cut_never_extends_video_or_converts_pause_to_crash() {
        let a = history();
        for m in 0..2 {
            a.truncate_sample(m, 1000, 1800).unwrap();
            a.truncate_sample(m, 1000, 9000).unwrap();
            assert!(a.clip(m, 1799).is_ok());
            assert!(a.clip(m, 1800).is_err());
        }
        a.interruption(1800, 8).unwrap();
        a.recover_gap(45000).unwrap();
        assert_eq!(
            a.timeline().unwrap()["gaps"],
            serde_json::json!([[1800, 0, 8]])
        );
    }
}
