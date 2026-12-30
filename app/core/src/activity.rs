//! Local, page-scoped evidence about what was visible. A segment describes
//! recorded foreground coverage, never a launch, user action or intent.
use std::cmp::Reverse;
pub mod review;

/// Total page budget. The archive shares it equally across selected displays.
pub const MAX_OBSERVATIONS: usize = 4096;

/// The archive clips [start, stop) in milliseconds to the grant, page, next
/// frame and recording breaks before aggregation. Screen ids are zero-based.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Observation {
    pub screen: i64,
    pub start: i64,
    pub stop: i64,
    /// Zero represents unknown foreground identity.
    pub app: i64,
    pub has_ocr: bool,
    /// Optional opaque local index fingerprint, comparable within this page.
    /// Never returned in a segment. Equal fingerprints need not mean equal text.
    pub change: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OcrComparison {
    Unknown,
    Repeat,
    Changed,
}

impl Observation {
    /// True if both observations belong to the same uninterrupted run.
    pub fn continues(&self, previous: &Self) -> bool {
        self.screen == previous.screen && self.app == previous.app && self.start == previous.stop
    }

    /// Compare adjacent samples only. Missing evidence breaks the comparison
    /// chain even if an older sample had an identical fingerprint.
    pub fn compare_ocr(&self, previous: &Self) -> OcrComparison {
        if !self.continues(previous) || !self.has_ocr || !previous.has_ocr {
            return OcrComparison::Unknown;
        }
        match (previous.change, self.change) {
            (Some(a), Some(b)) if a == b => OcrComparison::Repeat,
            (Some(_), Some(_)) => OcrComparison::Changed,
            _ => OcrComparison::Unknown,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Segment {
    pub screen: i64,
    pub start: i64,
    pub stop: i64,
    pub app: i64,
    /// In-scope lookup time. Prefer the latest measured change, then the
    /// latest indexed frame, then the latest frame. Revalidate before citing.
    pub representative: i64,
    pub frames: usize,
    pub ocr_frames: usize,
    pub changes: usize,
    pub repeats: usize,
    /// Milliseconds also covered on the *other* screen in this input page.
    /// Each side reports its own overlap. Do not sum this as elapsed time.
    pub overlap_ms: i64,
}

impl Segment {
    /// The first frame has no predecessor and contributes no comparison.
    pub fn unknown_comparisons(&self) -> usize {
        self.frames
            .saturating_sub(1)
            .saturating_sub(self.changes)
            .saturating_sub(self.repeats)
    }

    fn append(&mut self, row: &Observation, previous: &Observation) {
        match row.compare_ocr(previous) {
            OcrComparison::Changed => {
                self.changes += 1;
                self.representative = row.start;
            }
            OcrComparison::Repeat => self.repeats += 1,
            OcrComparison::Unknown => {}
        }
        if self.changes == 0 && (row.has_ocr || self.ocr_frames == 0) {
            self.representative = row.start;
        }
        self.frames += 1;
        self.ocr_frames += usize::from(row.has_ocr);
        self.stop = row.stop;
    }
}

/// Sort a bounded page in place and return runs newest end first, breaking
/// ties by screen. Exact duplicate rows count once. Reject ambiguous overlaps
/// on one screen instead of inventing precedence or extending an older frame.
pub fn aggregate(rows: &mut [Observation]) -> Result<Vec<Segment>, &'static str> {
    if rows.len() > MAX_OBSERVATIONS {
        return Err("活动记录超出单页上限");
    }
    // The archive scans screen 0 then 1, newest first on each. Sorting by
    // the inverse order lets the standard sort reverse this common input in
    // linear time, while still accepting independently shuffled observations.
    rows.sort_unstable_by_key(|r| (Reverse(r.screen), r.start));
    let mut segments: Vec<Segment> = Vec::new();
    let mut previous: Option<&Observation> = None;
    for row in rows.iter() {
        if !(0..=1).contains(&row.screen) || row.start < 0 || row.start >= row.stop {
            return Err("活动记录的屏幕或时间无效");
        }
        if let (Some(prev), Some(last)) = (previous, segments.last_mut()) {
            if row == prev {
                continue;
            }
            if prev.screen == row.screen && row.start < prev.stop {
                return Err("同屏活动记录重叠");
            }
            if row.continues(prev) {
                last.append(row, prev);
                previous = Some(row);
                continue;
            }
        }
        segments.push(Segment {
            screen: row.screen,
            start: row.start,
            stop: row.stop,
            app: row.app,
            representative: row.start,
            frames: 1,
            ocr_frames: usize::from(row.has_ocr),
            changes: 0,
            repeats: 0,
            overlap_ms: 0,
        });
        previous = Some(row);
    }
    add_overlap(&mut segments);
    segments.sort_unstable_by_key(|s| (Reverse(s.stop), s.screen));
    Ok(segments)
}

// Each screen's runs are sorted and disjoint. Advance the earlier end to
// visit every intersection once, even with a long still on one screen.
fn add_overlap(segments: &mut [Segment]) {
    let split = segments.partition_point(|s| s.screen == 1);
    let (left, right) = segments.split_at_mut(split);
    let (mut i, mut j) = (0, 0);
    while let (Some(a), Some(b)) = (left.get_mut(i), right.get_mut(j)) {
        let overlap = (a.stop.min(b.stop) - a.start.max(b.start)).max(0);
        a.overlap_ms += overlap;
        b.overlap_ms += overlap;
        if a.stop <= b.stop {
            i += 1;
        } else {
            j += 1;
        }
    }
}

#[cfg(test)]
mod tests;
