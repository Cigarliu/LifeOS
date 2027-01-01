//! Covering-index seeks only. Never enumerate the frames table or touch a
//! compressed packet when opening the timeline. Keep a common time range
//! even when a slow display has very long intervals spanning the window.
use super::*;
mod ask_bookmarks;

// Read both physical frame keys in the same statement as the bookmark.
// A dual bookmark requires two live pictures, even under a one-screen filter.
pub(super) const BOOKMARKS: &str = "SELECT s.m,s.t,l.t,l.stop,l.app,r.t,r.stop,r.app
    FROM stars s
    LEFT JOIN frames l INDEXED BY moments ON s.m IN (0,2) AND l.m=0 AND l.t=(
        SELECT max(t) FROM frames INDEXED BY moments WHERE m=0 AND t<=s.t)
    LEFT JOIN frames r INDEXED BY moments ON s.m IN (1,2) AND r.m=1 AND r.t=(
        SELECT max(t) FROM frames INDEXED BY moments WHERE m=1 AND t<=s.t)
    WHERE (s.t,s.m)<(?1,?2) AND s.t>=?3 AND s.t<?4
    ORDER BY s.t DESC,s.m DESC LIMIT ?5";

// Two indexed seeks per span between interruptions, shared across consecutive
// samples on either display. The cache never outlives a single read operation.
#[derive(Default)]
pub(super) struct Breaks {
    span: std::ops::Range<i64>,
    resume: i64,
}
impl Breaks {
    pub(super) fn bookmark(&mut self, db: &Db, row: &crate::db::Row) -> Res<bool> {
        let (lane, at) = (row.n(0), row.n(1));
        if !(0..=2).contains(&lane) || at < 0 {
            return Ok(false);
        }
        for (screen, col) in [(0, 2), (1, 5)] {
            if (lane == screen || lane == 2)
                && (row.n(col + 1) <= at || self.stop(db, row.n(col), row.n(col + 1))? <= at)
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub(super) fn stop(&mut self, db: &Db, t: i64, end: i64) -> Res<i64> {
        if !self.span.contains(&t) {
            let (mut start, mut resume) = (i64::MIN, i64::MIN);
            db.query(
                "SELECT a,COALESCE(b,?2) FROM breaks
                 WHERE a<=?1 AND (b IS NULL OR b>a) ORDER BY a DESC LIMIT 1",
                &[t, i64::MAX],
                |row| {
                    (start, resume) = (row.n(0), row.n(1));
                    Ok(())
                },
            )?;
            let next = db.one(
                "SELECT COALESCE(min(a),?2) FROM breaks WHERE a>?1 AND (b IS NULL OR b>a)",
                &[t, i64::MAX],
            )?;
            self.span = start..next;
            self.resume = resume;
        }
        // A frame sampled during a break never becomes visible when it ends.
        Ok(if t < self.resume {
            t
        } else {
            end.min(self.span.end)
        })
    }
}

impl Archive {
    pub(super) fn visible_stars(&self, lo: i64, hi: i64, limit: i64) -> Res<Vec<(i64, i64)>> {
        let mut stars = vec![];
        let mut breaks = Breaks::default();
        self.db.query(BOOKMARKS, &[hi, 3, lo, hi, limit], |row| {
            if breaks.bookmark(&self.db, row)? {
                stars.push((row.n(0), row.n(1)));
            }
            Ok(())
        })?;
        Ok(stars)
    }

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
        let mut runs: Vec<(i64, i64, i64, &str)> = vec![];
        let mut times: [Vec<i64>; 2] = [vec![], vec![]];
        // Legacy samples may extend past a pause. Probe from the actual
        // frame start, even when the interruption ended before this window
        // or falls outside the capped list of gap labels below.
        const WINDOW: &str = "SELECT t,stop,app FROM frames INDEXED BY moments WHERE m=?1
                AND t>=COALESCE((SELECT t FROM frames INDEXED BY moments WHERE m=?1 AND t<=?2 ORDER BY t DESC LIMIT 1),?2)
                AND t<?3 AND stop>?2 ORDER BY t LIMIT 1025";
        let mut breaks = Breaks::default();
        for m in 0..2 {
            self.db.query(WINDOW, &[m, lo, hi], |r| {
                let t = r.n(0);
                let end = breaks.stop(&self.db, t, r.n(1).min(hi))?;
                if end <= t.max(lo) {
                    return Ok(());
                }
                let name = &self.apps.get(&r.n(2)).ok_or("应用索引损坏")?.0;
                times[m as usize].push(t);
                if let Some(last) = runs.last_mut() {
                    if last.2 == m && last.1 == t && last.3 == name.as_str() {
                        last.1 = end;
                        return Ok(());
                    }
                }
                runs.push((t.max(lo), end, m, name.as_str()));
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
        let stars = self.visible_stars(lo, hi, 4096)?;
        Ok(
            json!({"type":"timeline","gaps":gaps,"icons":icons,"runs":runs,"times":times,"stars":stars,
            "minTime":earliest,"maxTime":latest,"windowStart":lo,"windowEnd":hi,"hasEarlier":lo>earliest,"hasLater":hi<latest}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{db, frame};
    use super::Archive;
    use lifeos_core::search::Query;
    use serde_json::json;

    #[test]
    fn legacy_date_and_text_filters_observe_the_first_break_across_midnight() {
        let path = std::env::temp_dir().join(format!("lifeos-date-{}.db", std::process::id()));
        assert!(!path.exists());
        let mut a = Archive::open(&path).unwrap();
        let midnight = 1_700_006_400_000;
        for (m, at) in [(0, -2000), (1, -900), (0, 7000), (1, 7000)] {
            let t = midnight + at;
            frame(&mut a, m, t, t, None);
            if at < 0 {
                a.extend(m, t, midnight + 7000).unwrap();
            }
            a.annotate(m, t, "needle").unwrap();
        }
        a.test_break(midnight - 1000, midnight - 800).unwrap();
        a.test_break(midnight, midnight).unwrap();
        // 0.7.1 layout with no optional maintenance index. A reader must
        // work directly from the original moments index without migration.
        for sql in [
            "DROP TRIGGER drop_app_title",
            "DROP TABLE app_titles",
            "DROP INDEX frames_by_app",
        ] {
            a.db.exec(sql, &[]).unwrap();
        }
        drop(a);
        let mut a = Archive::reader(&path).unwrap();
        for indexed in [true, false] {
            if !indexed {
                a.memory = None;
            }
            assert_eq!(a.memory.is_some(), indexed);
            for (term, filter) in [("", "all"), ("code", "all"), ("needle", "text")] {
                let search = |start, end| {
                    let q = Query {
                        text: term.into(),
                        filter: filter.into(),
                        from: midnight + start,
                        until: midnight + end,
                        ..Default::default()
                    };
                    a.search_page(&q, || false).unwrap().rows
                };
                let early = search(-1001, 0);
                assert_eq!(early.len(), 1);
                assert_eq!((early[0].lane, early[0].at), (0, midnight - 2000));
                assert!(search(-1000, 0).is_empty());
                assert!(search(0, 7000).is_empty());
                let live = search(0, 86_400_000);
                assert_eq!(live.len(), 2);
                assert!(live.iter().all(|hit| hit.at == midnight + 7000));
            }
            let items = a
                .ask(
                    "needle",
                    "",
                    -1,
                    midnight - 2000,
                    midnight,
                    None,
                    10,
                    || false,
                )
                .unwrap();
            assert_eq!(items["items"].as_array().unwrap().len(), 1);
            assert_eq!(items["items"][0]["stop"], midnight - 1000);
        }
        drop(a);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn invalid_bookmarks_stay_stored_but_only_playable_selections_are_shown() {
        let mut a = db();
        for (m, t) in [(0, 1000), (1, 1000), (0, 3000), (1, 5000)] {
            frame(&mut a, m, t, t, None);
            a.annotate(m, t, "needle").unwrap();
        }
        a.extend(1, 1000, 5000).unwrap();
        for (m, t) in [
            (2, 1200),
            (2, 1500),
            (1, 2500),
            (2, 3100),
            (0, 3100),
            (1, 5100),
        ] {
            a.star(m, t, true).unwrap();
        }
        a.test_break(1500, 2000).unwrap();
        let expected = vec![(1, 5100), (0, 3100), (2, 1200)];
        assert_eq!(a.stars().unwrap(), expected);
        assert_eq!(a.timeline().unwrap()["stars"], json!(expected));
        for (term, filter) in [("", "star"), ("needle", "textstar")] {
            let page = a
                .search_page(
                    &Query {
                        text: term.into(),
                        filter: filter.into(),
                        until: i64::MAX,
                        ..Default::default()
                    },
                    || false,
                )
                .unwrap();
            assert_eq!(
                page.rows
                    .iter()
                    .map(|hit| (hit.lane, hit.at))
                    .collect::<Vec<_>>(),
                expected
            );
        }
        assert_eq!(a.db.one("SELECT count(*) FROM stars", &[]).unwrap(), 6);
    }

    #[test]
    fn complete_interrupted_batch_cannot_hide_later_search_pages() {
        let mut a = db();
        for n in 1..=190 {
            let t = n * 12_000;
            frame(&mut a, 0, t, t, None);
            a.star(0, t, true).unwrap();
            a.annotate(0, t, "needle").unwrap();
        }
        a.interruption(63 * 12_000, 8).unwrap();
        for (term, filter) in [
            ("", "all"),
            ("code", "all"),
            ("needle", "text"),
            ("", "star"),
        ] {
            let mut q = Query {
                text: term.into(),
                filter: filter.into(),
                until: i64::MAX,
                ..Default::default()
            };
            let first = a.search_page(&q, || false).unwrap();
            assert_eq!(first.rows.len(), 60);
            assert_eq!(first.rows[0].at, 62 * 12_000);
            assert!(first.next.is_some());
            q.before = first.next;
            let second = a.search_page(&q, || false).unwrap();
            assert!(second.next.is_none());
            assert_eq!(second.rows.len(), 2);
            assert_eq!((second.rows[0].at, second.rows[1].at), (24_000, 12_000));
        }
    }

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
