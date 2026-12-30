use super::*;

fn row(screen: i64, start: i64, stop: i64, app: i64) -> Observation {
    Observation {
        screen,
        start,
        stop,
        app,
        has_ocr: false,
        change: None,
    }
}

#[test]
fn compares_only_adjacent_measured_samples_and_prefers_the_latest_change() {
    let mut rows = [
        Some(0),
        Some(0),
        Some(1),
        None,
        Some(1),
        Some(2),
        Some(2),
        None,
    ]
    .into_iter()
    .enumerate()
    .map(|(i, key)| Observation {
        has_ocr: i != 7,
        change: key,
        ..row(0, i as i64, i as i64 + 1, 9)
    })
    .collect::<Vec<_>>();
    let expected = Segment {
        screen: 0,
        start: 0,
        stop: 8,
        app: 9,
        representative: 5,
        frames: 8,
        ocr_frames: 7,
        changes: 2,
        repeats: 2,
        overlap_ms: 0,
    };
    assert_eq!(expected.unknown_comparisons(), 3);
    rows.push(rows[4]);
    rows.push(rows[1]);
    rows.reverse();
    assert_eq!(aggregate(&mut rows).unwrap(), [expected]);

    let original = rows[0];
    let next = rows[1];
    assert_eq!(next.compare_ocr(&original), OcrComparison::Repeat);
    for other in [
        Observation { screen: 1, ..next },
        Observation { app: 2, ..next },
        Observation {
            start: 4,
            stop: 5,
            ..next
        },
        Observation {
            has_ocr: false,
            ..next
        },
        Observation {
            change: None,
            ..next
        },
    ] {
        assert_eq!(other.compare_ocr(&original), OcrComparison::Unknown);
    }
}

#[test]
fn gaps_and_switches_split_runs_even_when_the_same_app_returns() {
    let mut rows = [
        row(0, 11, 13, 0),
        row(0, 0, 5, 1),
        row(0, 10, 11, 1),
        row(0, 6, 9, 1),
        row(0, 9, 10, 2),
        row(0, 13, 18, 0),
        row(0, 18, 19, 0),
    ];
    rows[5].has_ocr = true;
    let segments = aggregate(&mut rows).unwrap();
    let spans: Vec<_> = segments
        .iter()
        .map(|s| (s.start, s.stop, s.app, s.representative))
        .collect();
    assert_eq!(
        spans,
        [
            (11, 19, 0, 13),
            (10, 11, 1, 10),
            (9, 10, 2, 9),
            (6, 9, 1, 6),
            (0, 5, 1, 0)
        ]
    );
    assert_eq!(segments[0].unknown_comparisons(), 2);
    assert!(segments.iter().all(|s| s.overlap_ms == 0));
}

#[test]
fn a_long_retained_frame_only_overlaps_the_recorded_parts_of_its_peer() {
    let mut rows = [
        row(1, 0, 5, 1),
        row(0, 5, i64::MAX, 1),
        row(1, 7, 11, 1),
        row(1, 11, 20, 2),
        row(1, 30, i64::MAX, 1),
    ];
    let segments = aggregate(&mut rows).unwrap();
    let spans: Vec<_> = segments.iter().map(|s| (s.screen, s.overlap_ms)).collect();
    assert_eq!(
        spans,
        [
            (0, i64::MAX - 17),
            (1, i64::MAX - 30),
            (1, 9),
            (1, 4),
            (1, 0)
        ]
    );
}

#[test]
fn all_small_dual_screen_timelines_preserve_coverage_under_permutation() {
    // Each of four ticks on each screen can be missing or show app 1 or 2.
    // Compare against a direct per-tick oracle, including one-sided gaps.
    for mut pattern in 0..3_i64.pow(8) {
        let mut rows = vec![];
        for screen in 0..=1 {
            for t in 0..4 {
                let app = pattern % 3;
                pattern /= 3;
                if app != 0 {
                    rows.push(row(screen, t, t + 1, app));
                }
            }
        }
        let original = rows.clone();
        let runs = aggregate(&mut rows).unwrap();
        rows.extend_from_slice(&original);
        rows.reverse();
        assert_eq!(aggregate(&mut rows).unwrap(), runs);
        assert_eq!(runs.iter().map(|s| s.frames).sum::<usize>(), original.len());
        for s in &runs {
            let covered = |r: &&Observation| (s.start..s.stop).contains(&r.start);
            let ticks = original.iter().filter(covered);
            let same = ticks
                .clone()
                .filter(|r| r.screen == s.screen && r.app == s.app);
            let peer = ticks.filter(|r| r.screen != s.screen);
            assert_eq!(same.count(), s.frames);
            assert_eq!(s.stop - s.start, s.frames as i64);
            assert_eq!(peer.count() as i64, s.overlap_ms);
            assert_eq!(s.representative, s.stop - 1);
            assert!(!runs.iter().any(|other| other.screen == s.screen
                && other.app == s.app
                && other.start == s.stop));
        }
    }
}

#[test]
fn rejects_invalid_or_contradictory_rows_without_partial_results() {
    let valid = row(0, 1, 9, 1);
    for bad in [
        row(-1, 1, 2, 1),
        row(2, 1, 2, 1),
        row(0, i64::MIN, 0, 1),
        row(0, 10, 10, 1),
        row(0, 11, 10, 1),
        row(0, 8, 12, 1),
        row(0, 1, 9, 2),
        Observation {
            has_ocr: true,
            ..valid
        },
    ] {
        assert!(aggregate(&mut [valid, bad]).is_err());
    }
}

#[test]
fn worst_case_page_has_bounded_storage_and_over_budget_rejects_before_sort() {
    use std::mem::size_of;
    let mut rows: Vec<_> = (0..MAX_OBSERVATIONS as i64)
        .rev()
        .map(|i| row(0, i, i + 1, 1 + i % 2))
        .collect();
    let runs = aggregate(&mut rows).unwrap();
    assert_eq!(runs.len(), MAX_OBSERVATIONS);
    let bytes = rows.capacity() * size_of::<Observation>() + runs.capacity() * size_of::<Segment>();
    assert!(bytes <= 600 * 1024);
    rows.push(rows[0]);
    rows.reverse();
    let tail = rows.last().unwrap().start;
    assert!(aggregate(&mut rows).is_err());
    assert_eq!(rows.last().unwrap().start, tail);
}
