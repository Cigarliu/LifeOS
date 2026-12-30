//! Covering-index seeks only. Never enumerate the frames table or touch a
//! compressed packet when opening the timeline. Keep a common time range
//! even when a slow display has very long intervals spanning the window.
use super::*;

impl Archive {
    pub fn timeline(&self) -> Res<Value> {
        self.timeline_at(i64::MAX)
    }
    pub fn timeline_at(&self, center: i64) -> Res<Value> {
        let mut earliest = i64::MAX;
        let mut latest = 0;
        for m in 0..2 {
            self.db.query(
                "SELECT t FROM frames INDEXED BY moments WHERE m=? ORDER BY t LIMIT 1",
                &[m],
                |r| {
                    earliest = earliest.min(r.n(0));
                    Ok(())
                },
            )?;
            self.db.query(
                "SELECT stop FROM frames INDEXED BY moments WHERE m=? ORDER BY t DESC LIMIT 1",
                &[m],
                |r| {
                    latest = latest.max(r.n(0));
                    Ok(())
                },
            )?;
        }
        if earliest == i64::MAX {
            earliest = 0;
        }
        let (mut lo, mut hi) = (earliest, latest);
        let newest = center >= latest.saturating_sub(1);
        let oldest = center <= earliest;
        for m in 0..2 {
            if !oldest {
                let offset = if newest { 1023 } else { 511 };
                self.db.query("SELECT t FROM frames INDEXED BY moments WHERE m=? AND t<=? ORDER BY t DESC LIMIT 1 OFFSET ?",&[m,center,offset],|r|{
                    lo=lo.max(r.n(0));Ok(())
                })?;
            }
            if !newest {
                let offset = if oldest { 1023 } else { 512 };
                self.db.query("SELECT t FROM frames INDEXED BY moments WHERE m=? AND t>? ORDER BY t LIMIT 1 OFFSET ?",&[m,center.max(earliest),offset],|r|{
                    hi=hi.min(r.n(0));Ok(())
                })?;
            }
        }
        let mut runs: Vec<(i64, i64, i64, String)> = vec![];
        let mut times: [Vec<i64>; 2] = [vec![], vec![]];
        // Legacy samples may extend past a pause. Probe from the actual
        // frame start, even when the interruption ended before this window
        // or falls outside the capped list of gap labels below.
        const WINDOW: &str = "SELECT f.t,
                CASE WHEN EXISTS(SELECT 1 FROM breaks
                    WHERE a=(SELECT max(a) FROM breaks WHERE a<=f.t AND (b IS NULL OR b>a))
                    AND (b IS NULL OR b>f.t)) THEN f.t
                ELSE COALESCE((SELECT min(a) FROM breaks
                    WHERE a>f.t AND a<f.stop AND (b IS NULL OR b>a)),f.stop) END,
                f.app FROM frames AS f INDEXED BY moments WHERE m=?1
                AND t>=COALESCE((SELECT t FROM frames INDEXED BY moments WHERE m=?1 AND t<=?2 ORDER BY t DESC LIMIT 1),?2)
                AND t<?3 AND stop>?2 ORDER BY t LIMIT 1025";
        for m in 0..2 {
            self.db.query(WINDOW, &[m, lo, hi], |r| {
                let (t, end) = (r.n(0), r.n(1).min(hi));
                if end <= t.max(lo) {
                    return Ok(());
                }
                let name = &self.apps.get(&r.n(2)).ok_or("应用索引损坏")?.0;
                times[m as usize].push(t);
                if let Some(last) = runs.last_mut() {
                    if last.2 == m && last.1 == t && last.3 == *name {
                        last.1 = end;
                        return Ok(());
                    }
                }
                runs.push((t.max(lo), end, m, name.clone()));
                Ok(())
            })?;
        }
        let icons: HashMap<_, _> = self.apps.values().map(|(s, i)| (s, i)).collect();
        let mut gaps = Vec::new();
        // Include the interrupt that crosses the left edge. An open break
        // may start after the most recent frame has stopped.
        self.db.query(
            "SELECT a,COALESCE(b,0),reason FROM breaks
            WHERE a>=COALESCE((SELECT MAX(a) FROM breaks WHERE a<=?1 AND (b IS NULL OR b>a)),?1) AND a<?2
            AND (b IS NULL OR (b>a AND b>?1)) ORDER BY a LIMIT 4096",
            &[lo, if hi == latest { i64::MAX } else { hi }],
            |r| {
                gaps.push([r.n(0), r.n(1), r.n(2)]);
                Ok(())
            },
        )?;
        let mut stars = vec![];
        self.db.query(
            "SELECT m,t FROM stars WHERE t>=? AND t<? ORDER BY t DESC,m DESC LIMIT 4096",
            &[lo, hi],
            |r| {
                stars.push((r.n(0), r.n(1)));
                Ok(())
            },
        )?;
        Ok(
            json!({"type":"timeline","gaps":gaps,"icons":icons,"runs":runs,"times":times,"stars":stars,
            "minTime":earliest,"maxTime":latest,"windowStart":lo,"windowEnd":hi,"hasEarlier":lo>earliest,"hasLater":hi<latest}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{db, frame};
    use serde_json::json;

    #[test]
    fn interrupted_frame_never_resumes_until_a_new_sample() {
        let mut a = db();
        frame(&mut a, 0, 1000, 1000, None);
        frame(&mut a, 0, 3000, 3000, None);
        frame(&mut a, 1, 1600, 1600, None);
        a.test_break(1200, 1200).unwrap();
        a.test_break(1500, 2000).unwrap();
        a.test_break(3100, 3100).unwrap();
        a.interruption(4500, 8).unwrap();
        let view = a.timeline().unwrap();
        assert_eq!(view["times"], json!([[1000, 3000], []]));
        assert_eq!(
            view["runs"],
            json!([[1000, 1500, 0, "Code"], [3000, 4500, 0, "Code"]])
        );
        assert_eq!(view["gaps"], json!([[1500, 2000, 1], [4500, 0, 8]]));
    }

    #[test]
    fn retained_sample_cannot_cross_a_break_before_the_window() {
        let mut a = db();
        frame(&mut a, 0, 1, 1, None);
        a.extend(0, 1, 3000).unwrap();
        a.test_break(100, 200).unwrap();
        a.db.exec(
            "WITH RECURSIVE ticks(t) AS (VALUES(500) UNION ALL SELECT t+1 FROM ticks WHERE t<2000)
             INSERT INTO frames SELECT 1,t,t+1,t,1,128,96,0,1,X'00' FROM ticks",
            &[],
        )
        .unwrap();
        let view = a.timeline().unwrap();
        assert!(view["windowStart"].as_i64().unwrap() > 200);
        assert_eq!(view["gaps"], json!([]));
        assert_eq!(view["times"][0], json!([]));
        assert_eq!(view["times"][1].as_array().unwrap().len(), 1024);
    }
}
