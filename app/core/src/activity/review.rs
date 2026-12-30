//! Streaming union of already authorized, clipped, newest-first segments.
//! Keeps constant space per application even when a whole day is scanned.
//! A longest *visible* span can cross displays; its lookup sample is always
//! one real segment on one display, never a synthetic cross-display frame.
use super::Segment;
use std::ops::Range;

#[derive(Clone, Copy)]
pub struct Span {
    pub start: i64,
    pub stop: i64,
    pub sample: Segment,
}

impl Span {
    pub fn duration(&self) -> i64 {
        self.stop - self.start
    }
}

#[derive(Default)]
pub struct Visibility {
    pub visible_ms: i64,
    pub overlap_ms: i64,
    pub runs: usize,
    pub longest: Option<Span>,
    latest_stop: Option<i64>,
    previous_stop: Option<i64>,
    current: Option<Span>,
    longest_gap: Option<Range<i64>>,
}

fn prefer_gap(best: &mut Option<Range<i64>>, gap: Range<i64>) {
    if !gap.is_empty()
        && best
            .as_ref()
            .is_none_or(|r| gap.end - gap.start > r.end - r.start)
    {
        *best = Some(gap);
    }
}

fn score(s: Segment) -> (bool, bool, i64) {
    (s.changes > 0, s.ocr_frames > 0, s.stop - s.start)
}

impl Visibility {
    /// Accept one result of activity::aggregate. Adjacent pages must be
    /// non-overlapping and traversed in reverse chronological order.
    pub fn add(&mut self, s: Segment) -> Result<(), &'static str> {
        if s.start < 0 || s.stop <= s.start || self.previous_stop.is_some_and(|prev| s.stop > prev)
        {
            return Err("活动区间顺序错误");
        }
        self.latest_stop.get_or_insert(s.stop);
        self.previous_stop = Some(s.stop);
        let mut fresh = s.stop - s.start;
        let span = if let Some(mut run) = self.current.filter(|r| s.stop >= r.start) {
            fresh = (run.start - s.start).max(0);
            run.start = run.start.min(s.start);
            if score(s) > score(run.sample) {
                run.sample = s;
            }
            run
        } else {
            if let Some(last) = self.current {
                prefer_gap(&mut self.longest_gap, s.stop..last.start);
            }
            self.runs += 1;
            Span {
                start: s.start,
                stop: s.stop,
                sample: s,
            }
        };
        self.visible_ms += fresh;
        self.overlap_ms += (s.stop - s.start) - fresh;
        self.current = Some(span);
        if self
            .longest
            .is_none_or(|r| span.duration() > r.duration() || span.stop == r.stop)
        {
            self.longest = Some(span);
        }
        Ok(())
    }

    /// Only the scanned part is eligible. Unscanned history is not a gap.
    pub fn largest_gap(&self, scanned: Range<i64>) -> Option<Range<i64>> {
        if let (Some(old), Some(new)) = (self.current, self.latest_stop) {
            let mut gap = self.longest_gap.clone();
            prefer_gap(&mut gap, new..scanned.end);
            prefer_gap(&mut gap, scanned.start..old.start);
            gap
        } else {
            (!scanned.is_empty()).then_some(scanned)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::activity::{aggregate, Observation};

    #[test]
    fn all_short_traces_match_a_per_tick_oracle_across_pages() {
        // Empty, app A, app B, independently for each of the eight slots.
        for mut code in 0..3_i64.pow(8) {
            let mut ticks = [[0; 2]; 4];
            for pair in &mut ticks {
                for cell in pair {
                    *cell = code % 3;
                    code /= 3;
                }
            }
            for split in 1..=4 {
                let mut sets = [
                    Visibility::default(),
                    Visibility::default(),
                    Visibility::default(),
                ];
                for page in [split..4, 0..split] {
                    let mut rows = vec![];
                    for t in page {
                        for (screen, &app) in ticks[t].iter().enumerate() {
                            if app > 0 {
                                rows.push(Observation {
                                    start: t as i64,
                                    stop: t as i64 + 1,
                                    screen: screen as i64,
                                    app,
                                    has_ocr: false,
                                    change: None,
                                });
                            }
                        }
                    }
                    for seg in aggregate(&mut rows).unwrap() {
                        sets[0].add(seg).unwrap();
                        sets[seg.app as usize].add(seg).unwrap();
                    }
                }
                for (i, v) in sets.iter().enumerate() {
                    let mut sum = 0;
                    let mut overlap = 0;
                    let (mut runs, mut run, mut best, mut gap, mut missing) = (0, 0, 0, 0, 0);
                    for pair in &ticks {
                        match pair
                            .iter()
                            .filter(|&&x| x != 0 && (i == 0 || x == i as i64))
                            .count()
                        {
                            0 => {
                                run = 0;
                                gap += 1;
                                missing = missing.max(gap);
                            }
                            n => {
                                overlap += i64::from(n == 2);
                                sum += 1;
                                runs += usize::from(run == 0);
                                run += 1;
                                best = best.max(run);
                                gap = 0;
                            }
                        }
                    }
                    assert_eq!((v.visible_ms, v.overlap_ms, v.runs), (sum, overlap, runs));
                    assert_eq!(v.longest.map_or(0, |r| r.duration()), best);
                    assert_eq!(v.largest_gap(0..4).map_or(0, |r| r.end - r.start), missing);
                    if let Some(r) = v.longest {
                        assert!((r.start..r.stop).contains(&r.sample.representative));
                        assert_eq!(
                            ticks[r.sample.representative as usize][r.sample.screen as usize],
                            r.sample.app
                        );
                    }
                }
            }
        }
    }
}
