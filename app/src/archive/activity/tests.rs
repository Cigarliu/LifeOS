use super::*;
use crate::archive::tests::{db, frame};

fn retained(
    db: &crate::db::Db,
    lane: i64,
    from: i64,
    until: i64,
    count: i64,
    key: &str,
) -> Res<bool> {
    Verifier::default().retained(db, lane, from, until, count, key)
}

fn add(a: &Archive, lane: i64, t: i64, stop: i64, app: i64) {
    // Deliberately undecodable packet. A ledger read needs no pixels.
    a.db.exec(
        "INSERT INTO frames VALUES(?1,?2,?3,?2,?4,128,96,0,1,x'00')",
        &[lane, t, stop, app],
    )
    .unwrap();
}

fn page(a: &Archive, lane: i64, range: Range<i64>) -> Page {
    a.activity_page(lane, range, 1024, 12, || false).unwrap()
}

#[test]
fn clips_stills_before_and_inside_scope_to_breaks_newer_frames_and_grant() {
    let a = db();
    add(&a, 0, 1, 1000, 1);
    add(&a, 0, 80, 200, 2);
    add(&a, 0, 300, 800, 1);
    add(&a, 0, 810, 1000, 1);
    add(&a, 0, 900, 950, 2);
    add(&a, 1, 1, 1000, 3);
    a.test_break(40, 40).unwrap();
    a.test_break(60, 90).unwrap();
    a.test_break(95, 95).unwrap();
    a.interruption(910, 2).unwrap();
    let p = page(&a, 0, 30..960);
    assert_eq!(p.before, None);
    assert_eq!(
        p.segments
            .iter()
            .map(|s| (s.app, s.start, s.stop))
            .collect::<Vec<_>>(),
        [(2, 900, 910), (1, 810, 900), (1, 300, 800), (1, 30, 60)]
    );
    for s in p.segments {
        assert_eq!(s.screen, 0);
        assert_eq!(s.overlap_ms, 0);
        assert_eq!(s.start, s.representative);
        assert!(a.clip(s.screen, s.representative).is_ok());
    }
    assert_eq!(page(&a, -1, 100..300).scanned, 0);
    assert!(page(&a, -1, 60..300).segments.is_empty());
    assert!(page(&a, -1, 910..1000).segments.is_empty());
    let p = page(&a, -1, 42..55);
    assert_eq!(p.segments.len(), 2);
    for s in p.segments {
        assert_eq!(
            (s.start, s.stop, s.representative, s.overlap_ms),
            (42, 55, 42, 13)
        );
    }
}

#[test]
fn compares_only_guarded_adjacent_ocr_and_ignores_stale_or_degraded_filters() {
    let a = db();
    for (i, text) in ["test 1", "test 1", "test 2", "", "test 2"]
        .iter()
        .enumerate()
    {
        let t = 1 + i as i64;
        add(&a, 0, t, t + 1, 1);
        a.annotate(0, t, text).unwrap();
    }
    let read = || page(&a, 0, 1..6).segments[0];
    let s = read();
    assert_eq!(
        (
            s.frames,
            s.ocr_frames,
            s.repeats,
            s.changes,
            s.unknown_comparisons()
        ),
        (5, 4, 1, 1, 2)
    );
    assert_eq!(s.representative, 3);
    // An update invalidates the previous comparison immediately.
    a.test_corrupt_ocr(0, 2).unwrap();
    for bad in ["NULL", "x'00'", "zeroblob(32)", "zeroblob(2048)"] {
        a.db.exec(&format!("UPDATE memory_v1 SET bits={bad} WHERE t=2"), &[])
            .unwrap();
        let s = read();
        assert_eq!((s.ocr_frames, s.repeats, s.changes), (4, 0, 0));
    }
    a.annotate(0, 2, "different").unwrap();
    assert_eq!(read().changes, 2);
    a.db.exec("SAVEPOINT missing_key", &[]).unwrap();
    a.db.exec("DELETE FROM memory_key", &[]).unwrap();
    assert_eq!(read().changes, 0);
    a.db.exec("ROLLBACK TO missing_key", &[]).unwrap();
    a.db.exec("RELEASE missing_key", &[]).unwrap();
    assert_eq!(read().changes, 2);
    for sql in [
        "DROP TRIGGER memory_change",
        "DROP TABLE memory_v1",
        "DROP TABLE memory_key",
    ] {
        a.db.exec(sql, &[]).unwrap();
        let s = read();
        assert_eq!((s.ocr_frames, s.repeats, s.changes), (4, 0, 0));
    }
}

#[test]
fn concurrent_pages_tile_the_grant_without_double_counting_or_omitting_short_events() {
    let a = db();
    add(&a, 0, 1, 200, 1);
    add(&a, 0, 201, 450, 1);
    for t in (5..437).step_by(3) {
        add(&a, 1, t, t + 3, t % 4 + 2);
    }
    a.test_break(51, 57).unwrap();
    a.test_break(250, 270).unwrap();
    // Compare every millisecond against the live replay lookup, including
    // the retained left edge on screen zero and sub-batch budget limits.
    let expected: Vec<_> = (22..421)
        .map(|at| {
            [0, 1].map(|lane| {
                a.clip(lane, at)
                    .ok()
                    .map(|c| if lane == 0 { 1 } else { c.t % 4 + 2 })
            })
        })
        .collect();
    for (budget, cap) in [
        (2, 2),
        (7, 3),
        (17, 6),
        (127, 130),
        (128, 4),
        (4096, 2),
        (4096, 11),
    ] {
        let mut until = 421;
        let mut seen = vec![[None; 2]; expected.len()];
        loop {
            let p = a
                .activity_page(-1, 22..until, budget, cap, || false)
                .unwrap();
            assert!(p.scanned <= budget && p.segments.len() <= cap);
            let floor = p.before.unwrap_or(22);
            assert!((22..until).contains(&floor));
            for s in p.segments {
                assert!(floor <= s.start && s.stop <= until);
                assert!((s.start..s.stop).contains(&s.representative));
                let mut overlap = 0;
                for at in s.start..s.stop {
                    let i = (at - 22) as usize;
                    let lane = s.screen as usize;
                    assert!(seen[i][lane].replace(s.app).is_none());
                    overlap += i64::from(expected[i][1 - lane].is_some());
                }
                assert_eq!(s.overlap_ms, overlap);
            }
            let Some(next) = p.before else { break };
            until = next;
        }
        assert_eq!(seen, expected);
    }
}

#[test]
fn ties_at_group_boundary_resume_together_and_batch_lookahead_is_exclusive() {
    let a = db();
    for lane in 0..=1 {
        for t in 1..=130 {
            add(&a, lane, t, t + 1, t);
        }
    }
    let p = a.activity_page(-1, 1..131, 1024, 3, || false).unwrap();
    assert_eq!((p.before, p.segments.len()), (Some(130), 2));
    assert!(p.segments.iter().all(|s| s.app == 130));
    // First lane consumes three runs and one lookahead. Its cut already
    // rules out the older run on the second lane.
    assert_eq!(p.scanned, 7);
    let p = a.activity_page(-1, 1..130, 128, 128, || false).unwrap();
    assert_eq!(
        (p.before, p.segments.len(), p.scanned),
        (Some(66), 128, 128)
    );
    let p = a.activity_page(-1, 1..66, 130, 130, || false).unwrap();
    assert_eq!((p.before, p.segments.len(), p.scanned), (None, 130, 130));
}

#[test]
fn cancellation_and_invalid_scopes_cannot_produce_partial_rows() {
    let a = db();
    a.test_dense_frames(1, 10001, 1).unwrap();
    for (lane, lo, hi, budget, cap) in [
        (-2, 1, 2, 10, 10),
        (2, 1, 2, 10, 10),
        (0, -1, 2, 10, 10),
        (0, 1, 1, 10, 10),
        (-1, 1, 2, 1, 2),
        (-1, 1, 2, 2, 1),
        (1, 1, 2, 0, 2),
        (1, 1, 2, 2, 0),
    ] {
        assert!(a
            .activity_page(lane, lo..hi, budget, cap, || false)
            .is_err());
    }
    for stop in [1, 3, 87] {
        let mut calls = 0;
        let err = a
            .activity_page(0, 1..12000, 1024, 12, || {
                calls += 1;
                calls >= stop
            })
            .err()
            .unwrap();
        assert_eq!(err, "已停止检索");
        assert_eq!(calls, stop);
    }
    a.interruption(401, 1).unwrap();
    let p = a
        .activity_page(0, 1..i64::MAX, usize::MAX, usize::MAX, || false)
        .unwrap();
    assert_eq!(p.scanned, MAX_OBSERVATIONS);
    assert!(p.segments.is_empty());
    let tail = page(&a, 0, 1..p.before.unwrap());
    assert_eq!(tail.before, None);
    assert_eq!((tail.segments[0].start, tail.segments[0].stop), (1, 401));
}

#[test]
fn saved_segment_requires_contiguous_frames_matching_count_key_and_screen() {
    let mut a = db();
    let id = a.label("Code".into(), String::new).unwrap();
    let other = a.label("Other".into(), String::new).unwrap();
    for t in [10, 20, 30] {
        add(&a, 0, t, t + 10, id);
    }
    add(&a, 1, 10, 40, other);
    let p = page(&a, 0, 15..35);
    let key = p.activity_key(&p.segments[0], &a.app_identity(id).unwrap());
    let valid = || retained(&a.db, 0, 15, 35, 3, &key).unwrap();
    assert!(valid());
    for n in [-1, 0, 1, 2, 4, 1025] {
        assert!(!retained(&a.db, 0, 15, 35, n, &key).unwrap());
    }
    assert!(!retained(&a.db, 0, 15, 35, 3, "").unwrap());
    assert!(!retained(&a.db, 1, 15, 35, 1, &key).unwrap());
    assert!(!retained(&a.db, 0, 9, 35, 3, &key).unwrap());
    assert!(!retained(&a.db, 0, 15, 41, 3, &key).unwrap());
    assert!(!retained(&a.db, 0, 20, 30, 1, &key).unwrap());
    let single = page(&a, 0, 20..30);
    let single_key = single.activity_key(&single.segments[0], &a.app_identity(id).unwrap());
    assert!(retained(&a.db, 0, 20, 30, 1, &single_key).unwrap());
    a.test_break(35, 36).unwrap();
    a.test_break(17, 17).unwrap();
    assert!(valid());
    for (from, until) in [(11, 13), (15, 16), (22, 24), (34, 35)] {
        a.test_break(from, until).unwrap();
        assert!(!valid());
        a.db.exec("DELETE FROM breaks WHERE a=?", &[from]).unwrap();
    }
    for sql in [
        "UPDATE frames SET app=2 WHERE m=0 AND t=20",
        "UPDATE frames SET t=11 WHERE m=0 AND t=10",
        "INSERT INTO words VALUES(0,20,x'01')",
        "UPDATE frames SET stop=29 WHERE m=0 AND t=20",
        "DELETE FROM frames WHERE m=0 AND t=20",
        "INSERT INTO frames VALUES(0,22,25,22,1,128,96,0,1,x'00')",
        "UPDATE apps SET body=x'00' WHERE id=1",
        "DELETE FROM apps WHERE id=1",
    ] {
        a.db.exec("SAVEPOINT deleted", &[]).unwrap();
        a.db.exec(sql, &[]).unwrap();
        assert!(!valid(), "{sql}");
        a.db.exec("ROLLBACK TO deleted", &[]).unwrap();
        a.db.exec("RELEASE deleted", &[]).unwrap();
        assert!(valid());
    }
}

#[test]
fn retention_bookmarks_and_erasure_immediately_change_the_derived_view() {
    let mut a = db();
    for t in [1, 2001, 4001] {
        frame(&mut a, 0, t, t, None);
        a.annotate(0, t, "terms").unwrap();
    }
    let original = page(&a, 0, 1..6001);
    let s = &original.segments[0];
    let key = original.activity_key(s, &a.app_identity(s.app).unwrap());
    assert!(retained(&a.db, 0, 1, 6001, 3, &key).unwrap());
    a.star(0, 2010, true).unwrap();
    a.prune(10 * 86_400_000, 7, 2).unwrap();
    assert!(!retained(&a.db, 0, 1, 6001, 3, &key).unwrap());
    let p = page(&a, 0, 1..6001);
    assert_eq!(p.segments.len(), 1);
    let s = p.segments[0];
    assert_eq!(
        (s.start, s.stop, s.frames, s.ocr_frames),
        (2001, 4001, 1, 1)
    );
    let key = p.activity_key(&s, &a.app_identity(s.app).unwrap());
    assert!(retained(&a.db, 0, 2001, 4001, 1, &key).unwrap());
    a.erase(2400).unwrap();
    assert_eq!(page(&a, 0, 1..6001).segments[0].stop, 2400);
    assert!(!retained(&a.db, 0, 2001, 4001, 1, &key).unwrap());
    a.erase(0).unwrap();
    a.annotate(0, 2001, "late").unwrap();
    assert!(page(&a, -1, 1..6001).segments.is_empty());
}

#[test]
fn read_only_reopen_skips_app_catalog_and_supports_legacy_schema() {
    let path = std::env::temp_dir().join(format!("lifeos-activity-{}.db", std::process::id()));
    assert!(!path.exists());
    let mut a = Archive::open(&path).unwrap();
    let id = a
        .label_with_title("QA".into(), || Some("证据".into()), || "secret icon".into())
        .unwrap();
    add(&a, 0, 1, 11, id);
    a.annotate(0, 1, "sensitive").unwrap();
    let read = || {
        let snapshot = Archive::cursor_snapshot(&path).unwrap();
        let p = page(&snapshot, 0, 4..8);
        assert!(snapshot.apps.is_empty() && snapshot.memory.is_none());
        assert_eq!(p.segments[0].ocr_frames, 1);
        assert_eq!(p.segments[0].representative, 4);
        let name = snapshot.activity_app(p.segments[0].app).unwrap();
        assert!(snapshot.db.exec("DELETE FROM frames", &[]).is_err());
        snapshot.end_snapshot().unwrap();
        name
    };
    assert_eq!(read(), ("QA".into(), Some("证据".into())));
    for sql in [
        "DROP TRIGGER drop_app_title",
        "DROP TABLE app_titles",
        "DROP TABLE memory_v1",
        "DROP TABLE memory_key",
        "DROP INDEX frames_by_app",
        "INSERT INTO apps VALUES(99,zeroblob(100000))",
    ] {
        a.db.exec(sql, &[]).unwrap();
    }
    assert_eq!(read(), ("QA".into(), None));
    a.db.exec("UPDATE apps SET body=zeroblob(100000) WHERE id=?", &[id])
        .unwrap();
    assert_eq!(read(), (String::new(), None));
    drop(a);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn indexed_reads_use_only_covering_frame_and_word_keys() {
    let a = db();
    for indexed in [false, true] {
        let mut plan = String::new();
        a.db.query(
            &format!("EXPLAIN QUERY PLAN {}", query(indexed)),
            &[0, 1, 9, 8],
            |r| {
                plan.push_str(&String::from_utf8_lossy(r.bytes(3)));
                plan.push('\n');
                Ok(())
            },
        )
        .unwrap();
        assert!(plan.contains("COVERING INDEX moments"), "{plan}");
        assert!(
            plan.contains("COVERING INDEX sqlite_autoindex_words"),
            "{plan}"
        );
        assert!(
            !plan.contains("SCAN ") && !plan.contains("TEMP B-TREE"),
            "{plan}"
        );
    }
}

/// Run manually with cargo test --release activity_read_latency -- --ignored --nocapture.
/// A warm SQLite metadata benchmark. It does not time capture, DPAPI, or Ask.
#[test]
#[ignore = "creates a 400k-frame synthetic archive"]
fn activity_read_latency() {
    let a = db();
    let gap = 31_536_000_000;
    for m in 0..=1 {
        a.db.exec(
            "WITH RECURSIVE ticks(i) AS (VALUES(0) UNION ALL SELECT i+1 FROM ticks WHERE i<199999),
             data(t,app) AS (SELECT 1+i*2000+(i>=100000)*?1, 1+(i/256)%3 FROM ticks)
             INSERT INTO frames SELECT ?2,t,t+2000,t,app,128,96,0,1,x'00' FROM data",
            &[gap, m],
        )
        .unwrap();
    }
    a.test_break(200_000_001, 200_000_001 + gap).unwrap();
    a.db.exec(
        "INSERT INTO words SELECT m,t,x'00' FROM frames INDEXED BY moments WHERE t%8000=1",
        &[],
    )
    .unwrap();
    a.db.exec("UPDATE memory_v1 SET bits=randomblob(32)", &[])
        .unwrap();
    assert_eq!(
        a.db.one("SELECT count(*) FROM frames", &[]).unwrap(),
        400_000
    );
    let mut micros = Vec::new();
    for i in 0..101 {
        // Alternate dense recent data with a page spanning a year-long gap.
        let end = gap
            + if i % 2 == 0 {
                400_000_001 - i * 2000
            } else {
                200_500_001 - i * 2000
            };
        let now = std::time::Instant::now();
        let p = page(&a, -1, 1..end);
        micros.push(now.elapsed().as_micros());
        assert_eq!(p.scanned, 1024);
        assert!(p.segments.len() <= 12 && p.before.is_some());
        assert_eq!(
            p.segments.iter().map(|s| s.overlap_ms).sum::<i64>(),
            2_048_000
        );
        if i % 2 == 1 {
            assert!(p.before.unwrap() < 200_000_001);
        }
    }
    micros.sort_unstable();
    eprintln!(
        "400k frames, 100k OCR keys, dual 1024-row page, 101 reads: p50={}us p95={}us max={}us",
        micros[50], micros[95], micros[100]
    );
}

#[test]
fn per_segment_keys_track_index_changes_and_stills_beyond_the_grant() {
    let mut a = db();
    let id = a.label("QA".into(), String::new).unwrap();
    let app = a.app_identity(id).unwrap();
    for screen in 0..=1 {
        for t in [1, 11, 21, 31] {
            add(&a, screen, t, t + 10, id);
            a.annotate(screen, t, "alpha").unwrap();
        }
    }
    let p = page(&a, -1, 5..36);
    let [left, right] = p.segments.as_slice() else {
        panic!("expected a segment on each screen");
    };
    let k0 = p.activity_key(left, &app);
    let k1 = p.activity_key(right, &app);
    assert_eq!(k0.len(), 64);
    assert_ne!(k0, k1);
    assert_eq!(p.activity_key(left, ""), "");
    let check = |left_live| {
        let mut reader = Verifier::default();
        assert_eq!(reader.retained(&a.db, 0, 5, 36, 4, &k0).unwrap(), left_live);
        assert!(reader.retained(&a.db, 1, 5, 36, 4, &k1).unwrap());
        assert!(!reader.retained(&a.db, 1, 5, 36, 4, &k0).unwrap());
        assert!(!reader.retained(&a.db, 1, 6, 36, 4, &k1).unwrap());
    };
    check(true);
    a.extend(0, 31, 1000).unwrap();
    check(true);
    a.annotate(0, 11, "beta").unwrap();
    check(false);
    a.annotate(0, 11, "alpha").unwrap();
    check(true);
    a.db.exec("DELETE FROM words WHERE m=0 AND t=21", &[])
        .unwrap();
    check(false);
}

#[test]
fn app_identity_never_accepts_oversized_sealed_records() {
    let mut a = db();
    let id = a
        .label_with_title("QA".into(), || Some("Title".into()), String::new)
        .unwrap();
    assert_eq!(a.app_identity(id).unwrap().len(), 64);
    a.db.exec("UPDATE app_titles SET body=zeroblob(4097)", &[])
        .unwrap();
    assert!(a.app_identity(id).unwrap().is_empty());
    a.db.exec("DELETE FROM app_titles", &[]).unwrap();
    a.db.exec("UPDATE apps SET body=zeroblob(32769)", &[])
        .unwrap();
    assert!(a.app_identity(id).unwrap().is_empty());
    a.db.exec("DROP TABLE app_titles", &[]).unwrap();
    assert!(a.app_identity(id).unwrap().is_empty());
}
