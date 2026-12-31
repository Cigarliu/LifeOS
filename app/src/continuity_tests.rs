//! Cross-cutting acceptance cases. Only synthetic, in-memory SQLite archives.
//! The oracle is the fixture clock, independent of the production selector.
use crate::archive::{Archive, Sample};
use crate::health::PERIOD;
use std::path::Path;

const T: i64 = 1_798_675_200_000;

fn frame(db: &Archive, lane: i64, start: i64, end: i64, app: i64) {
    let sample = Sample {
        m: lane,
        t: start,
        until: end,
        app,
        size: (128, 96),
        hevc: false,
    };
    db.store(&sample, start, None, &[0, 0, 1, 101, 4]).unwrap();
}

#[test]
fn dual_display_selection_uses_the_same_three_ids_at_all_20_positions() {
    assert_eq!(PERIOD, 2_000);
    let mut nearest_hits = 0;
    let mut directed_hits = 0;
    for hold in [2_000, 4_000, 8_000, 16_000] {
        let mut db = Archive::open(Path::new(":memory:")).unwrap();
        let main = db.label("Editor".into(), String::new).unwrap();
        let other = db.label("Private".into(), String::new).unwrap();
        let window = T - 3 * PERIOD..T + hold + 3 * PERIOD;
        let mut starts = vec![];
        for t in (window.start..window.end).step_by(PERIOD as usize) {
            frame(&db, 1, t, t + PERIOD, other);
            if t <= T || t >= T + hold {
                let until = t + if t == T { hold } else { PERIOD };
                starts.push((t, until));
                frame(&db, 0, t, until, main);
            }
        }
        let expected = [T - PERIOD, T, T + hold];
        for offset in [0, hold / 4, hold / 2, hold * 3 / 4, hold - 1] {
            let at = T + offset;
            // Same-screen distance control with the same three-result budget.
            let mut nearest = starts.clone();
            nearest.sort_by_key(|&(a, b)| (at.abs_diff(at.clamp(a, b - 1)), a));
            if expected
                .iter()
                .all(|t| nearest[..3].iter().any(|r| r.0 == *t))
            {
                nearest_hits += 1;
            }
            let steps = db
                .operation_sequence(0, window.clone(), at, |app| {
                    assert_eq!(app, main, "a hidden lane entered the filter");
                    Ok(true)
                })
                .unwrap();
            assert_eq!(steps.len(), 3);
            assert_eq!(steps[1].at, at);
            for (i, step) in steps.iter().enumerate() {
                assert_eq!(step.key, expected[i]);
                assert_eq!(step.role, ["before", "center", "after"][i]);
                assert_eq!(step.app, main);
                assert!(step.from <= step.at && step.at < step.until);
            }
            directed_hits += 1;
        }
    }
    assert_eq!((nearest_hits, directed_hits), (9, 20));
    println!("Synthetic dual displays, three records: nearest 9/20, directed 20/20");
}

#[test]
fn timing_scope_interruption_and_effective_deletion_are_hard_boundaries() {
    let mut db = Archive::open(Path::new(":memory:")).unwrap();
    let editor = db.label("Editor".into(), String::new).unwrap();
    let hidden = db.label("Restricted".into(), String::new).unwrap();
    let range = T - 2 * PERIOD..T + 4 * PERIOD;
    for (k, app) in [editor, hidden, editor, editor, editor, editor]
        .into_iter()
        .enumerate()
    {
        let t = range.start + k as i64 * PERIOD;
        frame(&db, 0, t, t + PERIOD, app);
    }
    let only = db
        .operation_sequence(0, range.clone(), T, |app| Ok(app == editor))
        .unwrap();
    assert_eq!(only.len(), 2);
    assert_eq!(only[0].role, "center");
    assert_eq!(only[1].role, "after");
    assert!(db
        .operation_sequence(0, range.clone(), T - 1, |app| Ok(app == editor))
        .unwrap()
        .is_empty());
    let crop = db
        .operation_sequence(0, T + 1..T + PERIOD, T + 1, |_| Ok(true))
        .unwrap();
    assert_eq!(crop.len(), 1);
    assert_eq!((crop[0].from, crop[0].until), (T + 1, T + PERIOD));
    // A held image cannot resume when a short excluded interval ends.
    db.test_break(T + 40, T + 90).unwrap();
    for t in [T + 40, T + 90, T + PERIOD - 1] {
        assert!(db
            .operation_sequence(0, range.clone(), t, |_| Ok(true))
            .unwrap()
            .is_empty());
    }
    let resumed = db
        .operation_sequence(0, range.clone(), T + PERIOD, |_| Ok(true))
        .unwrap();
    assert_eq!(resumed[0].role, "center");
    assert_eq!(resumed[1].role, "after");
    let cut = db.preview_cut(T + 2 * PERIOD, T + 2 * PERIOD + 1).unwrap();
    db.apply_cut(cut, |_| Ok(())).unwrap();
    let surviving = db
        .operation_sequence(0, range.clone(), T + PERIOD, |_| Ok(true))
        .unwrap();
    assert_eq!(surviving.len(), 1);
    assert_eq!(surviving[0].role, "center");
    assert!(db
        .operation_sequence(0, range, T + 2 * PERIOD, |_| Ok(true))
        .unwrap()
        .is_empty());
}

use crate::continuity::Collector;
use crate::platform::Signals;

fn switches(from: i64) -> Signals {
    Signals {
        regions: [Some(1), Some(1 << 63)],
        foreground: vec![
            (from + 100, 0, "Terminal.exe".into()),
            (from + 500, 0, "Editor.exe".into()),
            (from + 900, 1, "Private.exe".into()),
            (from + 1500, 1, "Inbox.exe".into()),
        ],
        complete: true,
    }
}

#[test]
fn same_screen_endpoints_do_not_erase_mid_interval_switches_or_bypass_consent() {
    let mut c = Collector::default();
    let end = T + PERIOD;
    c.push(T, end, switches(T));
    assert_eq!(c.sizes(), (0, 0));
    assert!(c.clues(0, T, end, false).is_none());
    c.configure(true);
    c.push(T, end, switches(T));
    c.push(end, end + PERIOD, switches(end));
    for client in [false, true] {
        // MCP's owner validates per-call permission separately. Check just
        // the post-authorization collector projection on both paths.
        let q = c.clues(0, T, end + 1, client).unwrap();
        assert_eq!(q["screen"], 1);
        assert_eq!(q["foreground"].as_array().unwrap().len(), 2);
        assert_eq!(q["foreground"][0]["app"], "Terminal.exe");
        assert_eq!(q["foreground"][1]["app"], "Editor.exe");
        assert_eq!(q["foreground"][0]["at"], T + 100);
        assert_eq!(q["regions"][0]["at"], end);
        assert_eq!(
            q["regions"][0]["region"],
            serde_json::json!([0., 0., 0.125, 0.125])
        );
        assert!(!q.to_string().contains("Private.exe"));
        let narrow = c.clues(0, T + 101, end, client).unwrap();
        assert_eq!(narrow["foreground"].as_array().unwrap().len(), 1);
        assert_eq!(narrow["foreground"][0]["app"], "Editor.exe");
        assert_eq!(narrow["regions"].as_array().unwrap().len(), 0);
        let half_open = c.clues(1, T, T + 900, client).unwrap();
        assert_eq!(half_open["foreground"].as_array().unwrap().len(), 0);
    }
    c.clear();
    assert!(c.clues(0, T, end, false).is_none());
    c.push(T, end, switches(T));
    c.configure(false);
    c.configure(true);
    assert!(c.clues(0, T, end, true).is_none());
}

#[test]
fn partial_queue_invalid_identities_and_non_contiguous_clocks_never_form_a_story() {
    let mut malformed = Vec::new();
    for app in ["C:\\Synthetic\\File.exe", "not-an-app", "line\n.exe"] {
        let mut x = switches(T);
        x.foreground[0].2 = app.into();
        malformed.push(x);
    }
    let mut tie = switches(T);
    tie.foreground[1].0 = T + 100;
    malformed.push(tie);
    let mut dropped = switches(T);
    dropped.complete = false;
    malformed.push(dropped);
    let mut overflow = switches(T);
    overflow.foreground = (0..65).map(|i| (T + i, 0, "Editor.exe".into())).collect();
    malformed.push(overflow);
    for events in malformed {
        let mut c = Collector::default();
        c.configure(true);
        c.push(T, T + PERIOD, events);
        let q = c.clues(0, T, T + PERIOD, false).unwrap();
        assert_eq!(q["partial"], true);
        assert_eq!(q["foreground"].as_array().unwrap().len(), 0);
    }
    let mut c = Collector::default();
    c.configure(true);
    c.push(T, T + PERIOD, switches(T));
    c.push(T + 2 * PERIOD, T + 3 * PERIOD, switches(T + 2 * PERIOD));
    assert!(c.clues(0, T, T + 3 * PERIOD, false).is_none());
    c.push(T, T + PERIOD, switches(T));
    assert_eq!(c.sizes(), (0, 0));
}

#[test]
fn accelerated_day_has_bounded_events_regions_and_response_size() {
    let mut busy = Collector::default();
    let mut idle = Collector::default();
    busy.configure(true);
    idle.configure(true);
    let start = std::time::Instant::now();
    let day = 86_400_000;
    for t in (T..T + day).step_by(PERIOD as usize) {
        busy.push(t, t + PERIOD, switches(t));
        idle.push(
            t,
            t + PERIOD,
            Signals {
                complete: true,
                ..Signals::default()
            },
        );
        for c in [&busy, &idle] {
            let (ticks, events) = c.sizes();
            assert!(ticks <= 900 && events <= 512);
        }
    }
    let elapsed = start.elapsed();
    assert_eq!(busy.sizes(), (128, 512));
    assert_eq!(idle.sizes(), (900, 0));
    for c in [&busy, &idle] {
        assert!(c.clues(0, T, T + PERIOD, false).is_none());
    }
    let last = T + day;
    let slice = busy.clues(0, last - 60_000, last, false).unwrap();
    assert_eq!(slice["partial"], true);
    assert_eq!(slice["regions"].as_array().unwrap().len(), 16);
    assert_eq!(slice["foreground"].as_array().unwrap().len(), 16);
    println!(
        "Accelerated 24h, 43200 dual ticks per arm, 172800 switches. Busy {:?}, idle {:?} (ticks,events). Ingestion {:?}; excludes OS capture and model.",
        busy.sizes(), idle.sizes(), elapsed
    );
}

#[test]
fn selection_and_session_hints_do_not_change_the_recorded_day() {
    // Replay two arms on the *same* sealed, disposable source. Populate the
    // indices with copies of two real encrypted test packets and OCR cells.
    // Never open a configured profile or derive the path from user settings.
    use crate::db::Db;
    use std::fs;
    let tmp = std::env::temp_dir().join(format!("lifeos-sequence-day-{}", std::process::id()));
    fs::create_dir(&tmp).unwrap();
    let path = tmp.join("fixture.db");
    let mut db = Archive::open(&path).unwrap();
    let app = db.label("Sample".into(), String::new).unwrap();
    for m in 0..2 {
        frame(&db, m, T, T + PERIOD, app);
        db.annotate(m, T, "Synthetic").unwrap();
    }
    drop(db);
    let sql = Db::open(&path).unwrap();
    sql.transaction(|| {
        sql.exec(
            "WITH RECURSIVE ticks(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM ticks WHERE n<43199)
             INSERT INTO frames
             SELECT m, t+ticks.n*?1, stop+ticks.n*?1, t+ticks.n*?1, app,w,h,hv,frames.n,payload
             FROM frames JOIN ticks ON t=?2",
            &[PERIOD, T],
        )?;
        sql.exec(
            "INSERT INTO words
             SELECT frames.m, frames.t, original.body FROM frames
             JOIN words AS original ON original.m=frames.m AND original.t=?1 WHERE frames.t>?1",
            &[T],
        )
    })
    .unwrap();
    assert_eq!(sql.one("SELECT COUNT(*) FROM frames", &[]).unwrap(), 86_400);
    assert_eq!(sql.one("SELECT COUNT(*) FROM words", &[]).unwrap(), 86_400);
    let checkpoint = || {
        assert_eq!(sql.one("PRAGMA wal_checkpoint(TRUNCATE)", &[]).unwrap(), 0);
        assert_eq!(sql.one("PRAGMA freelist_count", &[]).unwrap(), 0);
        fs::metadata(&path).unwrap().len()
    };
    let initial = checkpoint();
    let mut previous = initial;
    let day = T + 86_400_000;
    for enabled in [false, true] {
        let mut buffer = Collector::default();
        buffer.configure(enabled);
        let archive = Archive::read_snapshot(&path).unwrap();
        for t in (T..day).step_by(PERIOD as usize) {
            if enabled {
                buffer.push(t, t + PERIOD, switches(t));
            }
            if (t - T) % 60_000 == 58_000 {
                for lane in 0..2 {
                    let scope = t - 2 * PERIOD..t + PERIOD;
                    let rows = archive
                        .operation_sequence(lane, scope.clone(), t - PERIOD, |_| Ok(true))
                        .unwrap();
                    assert_eq!(rows.len(), 3);
                    assert_eq!(
                        buffer.clues(lane, scope.start, scope.end, false).is_some(),
                        enabled
                    );
                }
            }
        }
        archive.end_snapshot().unwrap();
        drop(archive);
        let after = checkpoint();
        assert_eq!(after, previous, "unexpected SQLite growth");
        previous = after;
    }
    println!("Shared 86400-record sealed fixture, 2880 directed queries per arm. SQLite growth 0 bytes (replay only).");
    drop(sql);
    fs::remove_file(path).unwrap();
    fs::remove_dir(tmp).unwrap();
}
