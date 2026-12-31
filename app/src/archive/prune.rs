//! Idle retention slices. Only the recording owner calls this, with pending
//! encoder labels protected. A GOP is indivisible, even when unusually large.
use super::*;
use std::collections::HashSet;

const CHECK_GROUPS: usize = 8;
const DELETE_GROUPS: usize = 2;
const DELETE_BYTES: i64 = 2 * 1024 * 1024;

impl Archive {
    // A bookmarked group or a long static sample can outlive retention.
    // Removing an interruption that overlaps such a sample would make its
    // pixels readable again. Per lane, only the last sample before b can
    // cross a, or it is itself inside [a,b). Both are covering-index seeks.
    pub(super) fn prune_breaks(&self, cutoff: i64, limit: i64) -> Res<()> {
        self.db.exec(
            "DELETE FROM breaks WHERE a IN (
                SELECT br.a FROM breaks br WHERE br.b<?1 AND
                (br.b<=br.a OR (
                    NOT COALESCE((SELECT stop>br.a FROM frames INDEXED BY moments
                        WHERE m=0 AND t<br.b ORDER BY t DESC LIMIT 1),0)
                    AND NOT COALESCE((SELECT stop>br.a FROM frames INDEXED BY moments
                        WHERE m=1 AND t<br.b ORDER BY t DESC LIMIT 1),0)
                )) ORDER BY br.b LIMIT ?2)",
            &[cutoff, limit],
        )
    }

    /// The owning thread runs optional writes without waiting behind another
    /// connection. Always restore normal durability-path timeout on error.
    pub fn try_idle<T>(&self, f: impl FnOnce(&Self) -> Res<T>) -> Res<T> {
        let timeout = self.db.one("PRAGMA busy_timeout", &[])?;
        self.db.exec("PRAGMA busy_timeout=0", &[])?;
        let result = f(self);
        self.db
            .exec(&format!("PRAGMA busy_timeout={timeout}"), &[])?;
        result
    }

    #[cfg(test)]
    fn prune_background(&mut self, now: i64, days: i64, gib: i64) -> Res<bool> {
        self.prune_recording(now, days, gib, &[])
    }
    /// True requests another idle slice. Explicit retention changes use the
    /// synchronous prune, which completes the entire pass before returning.
    pub fn prune_recording(&mut self, now: i64, days: i64, gib: i64, pending: &[i64]) -> Res<bool> {
        if super::storage::preview(self)? {
            return Ok(false);
        }
        // A writer on another connection must not consume the next video
        // deadline. This connection has one owner. Restore its normal timeout
        // on both success and failure, before any further recording writes.
        let timeout = self.db.one("PRAGMA busy_timeout", &[])?;
        self.db.exec("PRAGMA busy_timeout=0", &[])?;
        let result = self.prune_slice(now, days, gib, pending);
        self.db
            .exec(&format!("PRAGMA busy_timeout={timeout}"), &[])?;
        result
    }

    fn prune_slice(&mut self, now: i64, days: i64, gib: i64, pending: &[i64]) -> Res<bool> {
        let cutoff = now - days * 86_400_000;
        let protected = now - 65_000;
        let mut excess = self.bytes()? - gib * 1_073_741_824;
        let before = if excess > 0 {
            protected
        } else {
            cutoff.min(protected)
        };
        let mut after = self.prune_after.unwrap_or([i64::MIN; 2]);
        // Groups in a lane do not overlap. Merge just the oldest prefixes
        // across lanes by end time. The extra group tells us when to continue
        // past a long run of bookmarks without rescanning it every slice.
        let mut groups = Vec::with_capacity(2 * (CHECK_GROUPS + 1));
        for (m, &cursor) in after.iter().enumerate() {
            self.db.query(
                "SELECT g,MAX(stop),SUM(n) FROM frames INDEXED BY groups_idx
                 WHERE m=? AND g>? AND g<? GROUP BY g ORDER BY g LIMIT ?",
                &[m as i64, cursor, before, CHECK_GROUPS as i64 + 1],
                |r| {
                    groups.push((r.n(1), m as i64, r.n(0), r.n(2)));
                    Ok(())
                },
            )?;
        }
        groups.sort_unstable();
        let mut remove = Vec::with_capacity(DELETE_GROUPS);
        let mut bytes: i64 = 0;
        let mut more = false;
        for (i, (end, m, g, n)) in groups.into_iter().enumerate() {
            if end >= protected || end >= cutoff && excess <= 0 {
                break;
            }
            if i == CHECK_GROUPS {
                more = true;
                break;
            }
            if self.db.one(
                "SELECT EXISTS(SELECT 1 FROM stars WHERE m IN (?,2) AND t>=? AND t<?)",
                &[m, g, end],
            )? == 0
            {
                let next = bytes.saturating_add(n);
                if remove.len() == DELETE_GROUPS || (!remove.is_empty() && next > DELETE_BYTES) {
                    more = true;
                    break;
                }
                remove.push((m, g));
                bytes = next;
                excess = excess.saturating_sub(n);
            }
            after[m as usize] = g;
        }
        let breaks = self
            .db
            .one("SELECT EXISTS(SELECT 1 FROM breaks WHERE b<?)", &[cutoff])?
            != 0;
        let mut deleted = Vec::new();
        let mut more_breaks = false;
        if breaks || !remove.is_empty() {
            self.db.transaction(|| {
                let mut labels = HashSet::new();
                for &(m, g) in &remove {
                    let args = [m, g];
                    self.db.query(
                        "SELECT app FROM frames INDEXED BY groups_idx WHERE m=? AND g=?",
                        &args,
                        |r| {
                            labels.insert(r.n(0));
                            Ok(())
                        },
                    )?;
                    // Remove only these frames' OCR. Existing delete triggers
                    // invalidate the matching encrypted search filters.
                    self.db.exec(
                        "DELETE FROM words WHERE m=?1 AND t IN
                         (SELECT t FROM frames INDEXED BY groups_idx WHERE m=?1 AND g=?2)",
                        &args,
                    )?;
                    self.db
                        .exec("DELETE FROM frames WHERE m=? AND g=?", &args)?;
                }
                if breaks {
                    self.prune_breaks(cutoff, 64)?;
                    // A retained break alone must not schedule endless retries.
                    more_breaks = self.db.one("SELECT changes()", &[])? == 64;
                }
                // Only retire labels referenced by this batch. An unrelated
                // freshly allocated label may not yet have a committed frame.
                if self.db.one("SELECT COUNT(*) FROM sqlite_master WHERE type='index' AND name='frames_by_app'", &[])? == 0 {
                    // Never retain expired video because an optional lookup
                    // index is missing. Full retention also sweeps orphan apps.
                    return Ok(());
                }
                for id in labels {
                    if pending.contains(&id) {
                        continue;
                    }
                    self.db.exec(
                        "DELETE FROM apps WHERE id=?1 AND NOT EXISTS
                         (SELECT 1 FROM frames INDEXED BY frames_by_app WHERE app=?1)",
                        &[id],
                    )?;
                    if self.db.one("SELECT changes()", &[])? != 0 {
                        deleted.push(id);
                    }
                }
                Ok(())
            })?;
        }
        // Never retain evidence for frames removed under space pressure.
        if !remove.is_empty() && before == protected && crate::continuity::enabled() {
            crate::continuity::clear();
        }
        // Publish cursor and cache changes only after COMMIT.
        for id in deleted {
            self.apps.remove(&id);
            self.titles.remove(&id);
            self.sources.retain(|_, v| *v != id);
        }
        self.prune_after = more.then_some(after);
        more |= more_breaks;
        let free = self.db.one("PRAGMA freelist_count", &[])?;
        if free > 0 {
            self.db.exec("PRAGMA incremental_vacuum(256)", &[])?;
            let left = self.db.one("PRAGMA freelist_count", &[])?;
            // Older databases without incremental vacuum cannot make progress.
            more |= left > 0 && left < free;
        }
        Ok(more)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::tests::{db, frame};

    const NOW: i64 = 10 * 86_400_000;

    #[test]
    fn retention_cannot_reopen_an_interrupted_bookmarked_frame() {
        for background in [false, true] {
            let mut a = db();
            frame(&mut a, 0, 1000, 1000, None);
            frame(&mut a, 1, 1700, 1700, None);
            frame(&mut a, 1, 3700, 1700, Some(1700));
            a.star(0, 1200, true).unwrap();
            a.star(1, 3900, true).unwrap();
            a.test_break(1500, 2000).unwrap();
            a.test_break(6000, 6500).unwrap();
            let prune = |a: &mut Archive| {
                if background {
                    assert!(!a.prune_background(NOW, 7, 1).unwrap());
                } else {
                    a.prune(NOW, 7, 1).unwrap();
                }
            };
            prune(&mut a);
            assert_eq!(a.stars().unwrap(), [(1, 3900), (0, 1200)]);
            assert!(a.clip(0, 1499).is_ok());
            assert!(a.clip(0, 2500).is_err());
            assert!(a.clip(1, 2500).is_err());
            assert_eq!(a.timeline().unwrap()["gaps"], json!([[1500, 2000, 1]]));
            a.star(0, 1200, false).unwrap();
            prune(&mut a);
            assert!(a.clip(1, 2500).is_err());
            assert!(a.clip(1, 3900).is_ok());
            a.star(1, 3900, false).unwrap();
            prune(&mut a);
            assert_eq!(a.db.one("SELECT COUNT(*) FROM breaks", &[]).unwrap(), 0);
        }
    }

    fn labelled(a: &mut Archive, m: i64, t: i64, g: i64, name: &str) -> i64 {
        let app = a.label(name.into(), || "icon".into()).unwrap();
        a.store(
            &Sample {
                m,
                t,
                until: t + 2000,
                app,
                size: (128, 96),
                hevc: false,
            },
            g,
            None,
            &[0, 0, 1, if g == t { 101 } else { 65 }, 1],
        )
        .unwrap();
        app
    }

    #[test]
    fn delayed_encoder_can_reference_the_last_copy_of_an_expired_label() {
        let mut a = db();
        let id = labelled(&mut a, 0, 1000, 1000, "Same");
        assert!(!a.prune_recording(NOW, 7, 1, &[id]).unwrap());
        assert!(a.clip(0, 1000).is_err());
        assert_eq!(
            a.db.one("SELECT COUNT(*) FROM apps WHERE id=?", &[id])
                .unwrap(),
            1
        );
        assert_eq!(a.apps[&id].0, "Same");
        assert_eq!(labelled(&mut a, 1, NOW, NOW, "Same"), id);
        assert!(a.timeline().unwrap()["icons"].get("Same").is_some());
    }

    #[test]
    fn removes_only_the_retired_groups_text_filters_and_labels() {
        let mut a = db();
        let retired = labelled(&mut a, 0, 1000, 1000, "Retired");
        let shared = labelled(&mut a, 0, 3000, 1000, "Shared");
        labelled(&mut a, 1, NOW - 4000, NOW - 4000, "Shared");
        let pending = a.label("Pending".into(), String::new).unwrap();
        a.annotate(0, 3000, "expired").unwrap();
        a.annotate(1, NOW - 4000, "kept").unwrap();
        assert!(!a.prune_background(NOW, 7, 1).unwrap());
        assert!(a.clip(0, 1000).is_err() && a.clip(0, 3000).is_err());
        assert!(a.clip(1, NOW - 4000).is_ok());
        assert!(!a.apps.contains_key(&retired));
        assert_eq!(a.apps[&shared].0, "Shared");
        assert_eq!(a.apps[&pending].0, "Pending");
        assert_eq!(a.db.one("SELECT COUNT(*) FROM apps", &[]).unwrap(), 2);
        assert_eq!(a.db.one("SELECT COUNT(*) FROM words", &[]).unwrap(), 1);
        assert_eq!(a.db.one("SELECT COUNT(*) FROM memory_v1", &[]).unwrap(), 1);
        assert_eq!(a.moment(1, NOW - 4000).unwrap()["text"], "kept");
        assert_eq!(labelled(&mut a, 0, NOW, NOW, "Pending"), pending);
        assert!(a.timeline().unwrap()["icons"].get("Retired").is_none());
    }

    #[test]
    fn slices_progress_past_bookmarks_and_keep_the_same_groups_as_full_prune() {
        let seed = || {
            let mut a = db();
            for i in 0..14 {
                let t = 1000 + i * 4000;
                for m in 0..2 {
                    frame(&mut a, m, t, t, None);
                }
                if i < 5 {
                    a.star(2, t + 1, true).unwrap();
                }
                if i == 8 {
                    a.star(1, t + 1, true).unwrap();
                }
            }
            // An old key with a recent static tail is still live.
            a.extend(1, 53_000, NOW - 65_000).unwrap();
            frame(&mut a, 0, NOW - 2000, NOW - 2000, None);
            a
        };
        let mut whole = seed();
        let mut a = seed();
        // Zero bytes forces the quota path even on this small fixture.
        whole.prune(NOW, 365, 0).unwrap();
        let count = |a: &Archive| a.db.one("SELECT COUNT(*) FROM frames", &[]).unwrap();
        let mut n = count(&a);
        assert!(a.prune_background(NOW, 365, 0).unwrap());
        assert_eq!(count(&a), n);
        for _ in 0..24 {
            let more = a.prune_background(NOW, 365, 0).unwrap();
            let next = count(&a);
            assert!(n - next <= DELETE_GROUPS as i64);
            n = next;
            if !more {
                break;
            }
        }
        assert!(a.prune_after.is_none());
        assert_eq!(a.timeline().unwrap(), whole.timeline().unwrap());
        assert_eq!(a.clip(1, NOW - 65_001).unwrap().t, 53_000);
        assert!(a.clip(0, NOW - 1).is_ok());
    }

    #[test]
    fn oversized_gop_stays_atomic_and_break_cleanup_is_bounded() {
        let mut a = db();
        frame(&mut a, 0, 1000, 1000, None);
        frame(&mut a, 0, 3000, 1000, Some(1000));
        frame(&mut a, 1, 5000, 5000, None);
        a.db.exec("UPDATE frames SET n=? WHERE m=0", &[DELETE_BYTES])
            .unwrap();
        a.db.exec(
            "WITH RECURSIVE x(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM x WHERE i<65)
             INSERT INTO breaks SELECT i,i+1,4 FROM x",
            &[],
        )
        .unwrap();
        a.interruption(NOW - 10, 8).unwrap();
        assert!(a.prune_background(NOW, 7, 1).unwrap());
        assert!(a.clip(0, 1000).is_err() && a.clip(0, 3000).is_err());
        assert!(a.clip(1, 5000).is_ok());
        assert_eq!(a.db.one("SELECT COUNT(*) FROM breaks", &[]).unwrap(), 2);
        assert!(!a.prune_background(NOW, 7, 1).unwrap());
        assert!(a.clip(1, 5000).is_err());
        assert_eq!(a.db.one("SELECT COUNT(*) FROM breaks", &[]).unwrap(), 1);
        assert_eq!(
            a.db.one("SELECT reason FROM breaks WHERE b IS NULL", &[])
                .unwrap(),
            8
        );
    }

    #[test]
    fn failed_cleanup_keeps_sql_cache_and_cursor_consistent_for_retry() {
        let mut a = db();
        let id = labelled(&mut a, 0, 1000, 1000, "Retired");
        a.annotate(0, 1000, "retry").unwrap();
        a.db.exec("PRAGMA busy_timeout=812", &[]).unwrap();
        a.db.exec(
            "CREATE TRIGGER reject_cleanup BEFORE DELETE ON apps
             BEGIN SELECT RAISE(ABORT,'injected cleanup failure'); END",
            &[],
        )
        .unwrap();
        let err = a.prune_background(NOW, 7, 1).unwrap_err();
        assert!(err.contains("injected cleanup failure"));
        assert_eq!(a.db.one("PRAGMA busy_timeout", &[]).unwrap(), 812);
        assert!(a.prune_after.is_none());
        assert!(a.apps.contains_key(&id));
        assert_eq!(a.moment(0, 1000).unwrap()["text"], "retry");
        assert_eq!(a.db.one("SELECT COUNT(*) FROM memory_v1", &[]).unwrap(), 1);
        a.db.exec("DROP TRIGGER reject_cleanup", &[]).unwrap();
        assert!(!a.prune_background(NOW, 7, 1).unwrap());
        assert_eq!(a.db.one("PRAGMA busy_timeout", &[]).unwrap(), 812);
        assert!(a.clip(0, 1000).is_err() && !a.apps.contains_key(&id));
    }

    #[test]
    fn missing_optional_index_preserves_recording_and_explicit_retention() {
        let mut a = db();
        a.db.exec("DROP INDEX frames_by_app", &[]).unwrap();
        frame(&mut a, 0, 1000, 1000, None);
        assert!(!a.prune_background(NOW, 7, 1).unwrap());
        assert!(a.clip(0, 1000).is_err());
        frame(&mut a, 0, NOW, NOW, None);
        a.prune(NOW, 7, 1).unwrap();
        assert!(a.clip(0, 1000).is_err() && a.clip(0, NOW).is_ok());
    }

    #[test]
    fn only_writable_open_upgrades_and_busy_writer_defers_cleanup() {
        let file = std::env::temp_dir().join(format!("lifeos-prune-{}.db", std::process::id()));
        assert!(!file.exists());
        let mut a = Archive::open(&file).unwrap();
        frame(&mut a, 0, 1000, 1000, None);
        a.db.exec("DROP INDEX frames_by_app", &[]).unwrap();
        drop(a);
        let reader = Archive::reader(&file).unwrap();
        let index = "SELECT COUNT(*) FROM sqlite_master WHERE name='frames_by_app'";
        assert_eq!(reader.db.one(index, &[]).unwrap(), 0);
        drop(reader);
        let mut a = Archive::open(&file).unwrap();
        assert_eq!(a.db.one(index, &[]).unwrap(), 1);
        let other = Db::open(&file).unwrap();
        other.exec("BEGIN IMMEDIATE", &[]).unwrap();
        assert!(a.prune_background(NOW, 7, 1).is_err());
        assert_eq!(a.db.one("PRAGMA busy_timeout", &[]).unwrap(), 2500);
        assert!(a.clip(0, 1000).is_ok());
        other.exec("ROLLBACK", &[]).unwrap();
        drop(other);
        frame(&mut a, 0, NOW, NOW, None);
        assert!(!a.prune_background(NOW, 7, 1).unwrap());
        assert!(a.clip(0, 1000).is_err() && a.clip(0, NOW).is_ok());
        drop(a);
        std::fs::remove_file(file).unwrap();
    }
}
