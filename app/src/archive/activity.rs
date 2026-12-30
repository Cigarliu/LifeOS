//! Derive activity from the live frame ledger on the caller's read snapshot.
//! No background work, persisted summaries, or OCR/video decryption. Reopening
//! after pruning, annotation or interruption automatically sees the new truth.
use super::{crypt, memory, window::Breaks, Archive, Res};
use lifeos_core::activity::{aggregate, Observation, Segment, MAX_OBSERVATIONS};
use std::{cmp::Reverse, ops::Range};

mod integrity;
pub(crate) use integrity::Verifier;
#[cfg(test)]
mod tests;

pub(crate) struct Page {
    pub segments: Vec<Segment>,
    /// Resume both displays with the same [grant.start, before) interval.
    pub before: Option<i64>,
    /// Includes interrupted rows and work discarded at a shared page edge.
    pub scanned: usize,
    witnesses: Vec<integrity::Witness>,
}

pub(super) fn activity_sql(db: &crate::db::Db) -> Res<String> {
    let indexed = memory::guarded(db)? && db.one("SELECT 1 FROM memory_key WHERE id=1", &[])? == 1;
    Ok(query(indexed))
}

// Only the presence of the words key is authoritative. An optional keyed
// Bloom filter can suggest a change, never prove that two texts are equal.
// Bound even damaged imported blobs before materializing them in Rust.
fn query(indexed: bool) -> String {
    let (filter, join) = if indexed {
        (
            "CASE WHEN typeof(v.bits)='blob' AND length(v.bits) IN (32,64,128,256,512,1024) THEN v.bits END",
            "LEFT JOIN memory_v1 v ON v.m=w.m AND v.t=w.t",
        )
    } else {
        ("NULL", "")
    };
    format!(
        "SELECT f.t,f.stop,f.app,w.t IS NOT NULL,{filter}
         FROM frames f INDEXED BY moments
         LEFT JOIN words w ON w.m=f.m AND w.t=f.t {join}
         WHERE f.m=? AND f.t>=? AND f.t<? ORDER BY f.t DESC LIMIT ?"
    )
}

// The core compares adjacent samples only. Keep one prior filter per scan
// and give runs of equal filters the same ephemeral ordinal. Neither the
// ordinal nor the bytes leave this read.
#[derive(Default)]
struct Filters {
    last: Vec<u8>,
    ordinal: u64,
}
pub(super) fn evidence(row: &crate::db::Row) -> &[u8] {
    let bits = row.bytes(4);
    if bits.iter().all(|&b| b == 0) || bits.iter().all(|&b| b == 255) {
        &[]
    } else {
        bits
    }
}

impl Filters {
    fn observe(&mut self, bits: &[u8]) -> Option<u64> {
        if bits.is_empty() {
            return None;
        }
        if self.last != bits {
            self.last.clear();
            self.last.extend_from_slice(bits);
            self.ordinal += 1;
        }
        Some(self.ordinal)
    }
}

impl Archive {
    // A static image can cross the left edge. Seek just its latest key and
    // apply interruptions from the actual capture time, even before the grant.
    fn activity_lower(&self, screen: i64, from: i64, breaks: &mut Breaks) -> Res<i64> {
        let mut lower = from;
        self.db.query(
            "SELECT t,stop FROM frames INDEXED BY moments
             WHERE m=? AND t>=0 AND t<=? ORDER BY t DESC LIMIT 1",
            &[screen, from],
            |r| {
                let t = r.n(0);
                if t < from && r.n(1) > from && breaks.stop(&self.db, t, r.n(1))? > from {
                    lower = t;
                }
                Ok(())
            },
        )?;
        Ok(lower)
    }

    /// Newest first. Both budgets must allow one observation per requested
    /// screen. Limits constrain *work* even when all frames are interrupted.
    pub(crate) fn activity_page(
        &self,
        lane: i64,
        range: Range<i64>,
        limit: usize,
        max_segments: usize,
        mut cancelled: impl FnMut() -> bool,
    ) -> Res<Page> {
        let screens = if lane == -1 { 2 } else { 1 };
        if !(-1..=1).contains(&lane)
            || range.start < 0
            || range.is_empty()
            || limit < screens
            || max_segments < screens
        {
            return Err("请检查活动记录的时间、屏幕与数量".into());
        }
        let mut check = || -> Res<()> {
            if cancelled() {
                return Err("已停止检索".into());
            }
            Ok(())
        };
        check()?;
        let budget = limit.min(MAX_OBSERVATIONS) / screens;
        let sql = activity_sql(&self.db)?;
        let mut witnesses = vec![];
        let mut rows = Vec::<Observation>::new();
        let mut ends = Vec::new();
        let mut breaks = Breaks::default();
        let mut floor = range.start;
        let mut scanned = 0;
        for screen in 0..=1 {
            if lane >= 0 && lane != screen {
                continue;
            }
            check()?;
            let low = self.activity_lower(screen, floor, &mut breaks)?;
            let mut upper = range.end;
            let mut filters = Filters::default();
            let mut remaining = budget;
            let mut groups = 0;
            let mut done = false;
            while upper > low && !done {
                // One extra key distinguishes a complete page from a cut.
                // Short batches avoid scanning the entire budget on app churn.
                let batch = (remaining + 1).min(64);
                let mut read = 0;
                self.db
                    .query(&sql, &[screen, low, upper, batch as i64], |r| {
                        if done {
                            return Ok(());
                        }
                        check()?;
                        if remaining == 0 {
                            floor = floor.max(upper);
                            done = true;
                            return Ok(());
                        }
                        read += 1;
                        remaining -= 1;
                        scanned += 1;
                        let t = r.n(0);
                        let start = t.max(floor);
                        let stop = breaks.stop(&self.db, t, r.n(1).min(upper))?;
                        // Even a bad or interrupted newer sample displaces the
                        // preceding one. Never revive an overlapping stale frame.
                        upper = t;
                        if start >= stop {
                            return Ok(());
                        }
                        let bits = evidence(r);
                        let row = Observation {
                            screen,
                            start,
                            stop,
                            app: r.n(2).max(0),
                            has_ocr: r.n(3) != 0,
                            change: filters.observe(bits),
                        };
                        if rows.last().is_none_or(|newer| !newer.continues(&row)) {
                            groups += 1;
                            if groups > max_segments {
                                floor = floor.max(stop);
                                done = true;
                                return Ok(());
                            }
                            ends.push(Reverse(stop));
                        }
                        witnesses.push(integrity::Witness::new(screen, stop, r, bits));
                        rows.push(row);
                        Ok(())
                    })?;
                if read < batch {
                    break;
                }
            }
        }
        check()?;
        // At most two runs share an end. Exclude *both* sides of a tie at
        // the cut. A still spanning the cut contributes only its visible
        // portion on each page. Clip before counting frames or overlap.
        if ends.len() > max_segments {
            let (_, Reverse(cut), _) = ends.select_nth_unstable(max_segments);
            floor = floor.max(*cut);
        }
        rows.retain_mut(|r| {
            r.start = r.start.max(floor);
            r.start < r.stop
        });
        let segments = aggregate(&mut rows)?;
        check()?;
        Ok(Page {
            segments,
            before: (floor > range.start).then_some(floor),
            scanned,
            witnesses,
        })
    }

    /// Resolve only a returned app id in the same snapshot. The legacy
    /// encrypted pair includes an icon, which is never exposed. Bound both
    /// fields before decrypting and tolerate an absent optional title table.
    pub(crate) fn activity_app(&self, id: i64) -> Res<(String, Option<String>)> {
        if id <= 0 {
            return Ok((String::new(), None));
        }
        if let Some(name) = self.ask_app(id).filter(|name| name.len() <= 1024) {
            return Ok((name.to_owned(), self.product_title(id).map(str::to_owned)));
        }
        let mut name = String::new();
        self.db.query(
            "SELECT body FROM apps WHERE id=? AND typeof(body)='blob' AND length(body) BETWEEN 1 AND 32768",
            &[id],
            |r| {
                if let Some((label, _)) = crypt(r.bytes(0), false)
                    .ok()
                    .and_then(|b| serde_json::from_slice::<(String, String)>(&b).ok())
                    .filter(|pair| pair.0.len() <= 1024)
                {
                    name = label;
                }
                Ok(())
            },
        )?;
        let mut title = None;
        if !name.is_empty() {
            let _ = self.db.query(
                "SELECT body FROM app_titles WHERE id=? AND typeof(body)='blob' AND length(body) BETWEEN 1 AND 4096",
                &[id],
                |r| {
                    title = crypt(r.bytes(0), false)
                        .ok()
                        .and_then(|b| String::from_utf8(b).ok())
                        .filter(|v| !v.is_empty() && v.len() <= 480);
                    Ok(())
                },
            );
        }
        Ok((name, title))
    }
}
