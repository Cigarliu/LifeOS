//! Private chat dependencies. Bind the exact visible frame keys and the
//! evidence used by the summary without retaining raw filters or labels.
use super::{activity_sql, evidence, Breaks, Page, Res, Segment};
use crate::{
    archive::access::app_identity,
    db::{Db, Row},
};
use sha2::{Digest, Sha256};

pub(super) struct Witness {
    screen: i64,
    stop: i64,
    digest: [u8; 32],
}

impl Witness {
    // The raw timestamp identifies the source even if the scope clipped it.
    // The visible start is max(raw, segment.start). Only bind the clipped
    // end so extending a static frame after the grant cannot expire a turn.
    pub(super) fn new(screen: i64, stop: i64, row: &Row, bits: &[u8]) -> Self {
        let mut h = Sha256::new();
        for v in [row.n(0), stop, row.n(2), row.n(3)] {
            h.update(v.to_le_bytes());
        }
        h.update(bits);
        Self {
            screen,
            stop,
            digest: h.finalize().into(),
        }
    }
}

fn header(lane: i64, from: i64, until: i64, count: i64) -> Sha256 {
    let mut h = Sha256::new();
    h.update(b"LifeOS activity v1");
    for v in [lane, from, until, count] {
        h.update(v.to_le_bytes());
    }
    h
}

fn finish(mut h: Sha256, app: &str) -> String {
    use std::fmt::Write;
    if app.len() != 64 {
        return String::new();
    }
    h.update(app.as_bytes());
    let mut key = String::with_capacity(64);
    for b in h.finalize().iter() {
        write!(key, "{b:02x}").expect("writing to a String");
    }
    key
}

impl Page {
    /// The caller already holds the sealed app identity in its snapshot.
    /// Bind each segment separately, including the final shared page cut.
    pub(crate) fn activity_key(&self, s: &Segment, app: &str) -> String {
        let mut h = header(s.screen, s.start, s.stop, s.frames as i64);
        let mut seen = 0;
        for w in &self.witnesses {
            if w.screen == s.screen && w.stop > s.start && w.stop <= s.stop {
                h.update(w.digest);
                seen += 1;
            }
        }
        if seen != s.frames {
            return String::new();
        }
        finish(h, app)
    }
}

/// Never share across snapshots. Cache only the covering break span, the
/// SQL variant for this schema and bounded sealed app identities.
#[derive(Default)]
pub(crate) struct Verifier {
    sql: String,
    breaks: Breaks,
    apps: std::collections::HashMap<i64, String>,
}
impl Verifier {
    /// Revalidate one dependency in the chat reader's snapshot. Walk backwards
    /// at most the original count. A missing or extra row, gap, interruption,
    /// changed app or changed effective OCR evidence invalidates the interval.
    pub(crate) fn retained(
        &mut self,
        db: &Db,
        lane: i64,
        from: i64,
        until: i64,
        count: i64,
        key: &str,
    ) -> Res<bool> {
        if !(0..=1).contains(&lane)
            || from < 0
            || until <= from
            || !(1..=1024).contains(&count)
            || key.len() != 64
        {
            return Ok(false);
        }
        let low = db.one(
            "SELECT COALESCE(max(t),?2) FROM frames INDEXED BY moments WHERE m=?1 AND t<=?2",
            &[lane, from],
        )?;
        let mut h = header(lane, from, until, count);
        let (mut upper, mut seen, mut app, mut valid) = (until, 0, 0, true);
        if self.sql.is_empty() {
            self.sql = activity_sql(db)?;
        }
        db.query(&self.sql, &[lane, low, until, count], |r| {
            let t = r.n(0);
            valid &= t >= 0
                && t < upper
                && r.n(1) >= upper
                && r.n(2) > 0
                && (seen == 0 || r.n(2) == app);
            app = r.n(2);
            h.update(Witness::new(lane, upper, r, evidence(r)).digest);
            upper = t;
            seen += 1;
            Ok(())
        })?;
        // A break before the clipped start can invalidate a retained still.
        if !valid || seen != count || upper > from || self.breaks.stop(db, upper, until)? != until {
            return Ok(false);
        }
        if self.apps.len() >= 64 {
            self.apps.clear();
        }
        let id = match self.apps.entry(app) {
            std::collections::hash_map::Entry::Occupied(o) => o.into_mut(),
            std::collections::hash_map::Entry::Vacant(v) => v.insert(app_identity(db, app)?),
        };
        Ok(finish(h, id) == key)
    }
}
