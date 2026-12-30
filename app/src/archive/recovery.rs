use super::*;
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
    // One commit for a quiet desktop. The last real frames may be
    // minutes apart. Seek the exact key of each lane, never a shared time.
    pub fn extend_pair(&self, first: i64, second: i64, end: i64) -> Res<()> {
        if end <= first.max(second) {
            return Err("异常双屏时间索引".into());
        }
        self.db.transaction(|| {
            self.db.exec(
                "UPDATE frames SET stop=?3
                 WHERE ((m=0 AND t=?1) OR (m=1 AND t=?2)) AND stop<=?3
                   AND NOT EXISTS(SELECT 1 FROM frames n WHERE n.m=frames.m AND n.t>frames.t)",
                &[first, second, end],
            )?;
            if self.db.one("SELECT changes()", &[])? != 2 {
                return Err("双屏续写缺少对应画面或时间已过期".into());
            }
            Ok(())
        })
    }
    // Only idle ticks are extensions. store() and truncate_sample() may
    // legitimately trim the tentative end to an earlier frame boundary.
    pub fn extend_idle(&self, m: i64, t: i64, end: i64) -> Res<()> {
        self.db.exec(
            "UPDATE frames SET stop=?3 WHERE m=?1 AND t=?2 AND stop<=?3 AND t<?3
               AND NOT EXISTS(SELECT 1 FROM frames WHERE m=?1 AND t>?2)",
            &[m, t, end],
        )?;
        if self.db.one("SELECT changes()", &[])? != 1 {
            return Err("续写缺少对应画面或时间已过期".into());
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
    use crate::health::stop_boundary;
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
    fn stale_idle_updates_cannot_shrink_or_overwrite_a_newer_tail() {
        let a = history();
        a.extend_idle(1, 1000, 9000).unwrap();
        assert!(a.extend_pair(1000, 1000, 5000).is_err());
        assert!(a.extend_idle(1, 1000, 5000).is_err());
        let stop = |lane| {
            a.db.one("SELECT stop FROM frames WHERE m=? AND t=1000", &[lane])
                .unwrap()
        };
        assert_eq!((stop(0), stop(1)), (3000, 9000));
        a.extend_pair(1000, 1000, 9000).unwrap();
        a.extend_pair(1000, 1000, 9000).unwrap();
        let next = Sample {
            m: 1,
            t: 8000,
            until: 10000,
            app: 1,
            size: (128, 96),
            hevc: false,
        };
        a.store(&next, 8000, Some(1000), &[0, 0, 1, 101]).unwrap();
        assert!(a.extend_pair(1000, 1000, 11000).is_err());
        assert!(a.extend_idle(1, 1000, 11000).is_err());
        assert_eq!((stop(0), stop(1)), (9000, 8000));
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
