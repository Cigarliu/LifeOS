//! Bounded, read-snapshot projections for external assistants. The account
//! ledger and the keyed OCR index remain the only sources of truth.
use super::*;
use crate::archive::{evidence::Scope, window::Breaks};
use sha2::{Digest, Sha256};

impl Archive {
    // Covering-index walk. No OCR, images or extra background sampling.
    // A held frame is visible only up to the first break or newer frame.
    pub(crate) fn external_spans(
        &self,
        lane: i64,
        range: std::ops::Range<i64>,
        mut visit: impl FnMut(Frame) -> Res<()>,
    ) -> Res<bool> {
        const MAX: i64 = 65_536;
        let mut seen = 0;
        let mut upper = range.end;
        let mut breaks = Breaks::default();
        let lower = self.ask_lower(lane, range.start)?;
        self.db.query(
            "SELECT t,stop,app FROM frames INDEXED BY moments
             WHERE m=? AND t>=? AND t<? ORDER BY t DESC LIMIT ?",
            &[lane, lower, range.end, MAX + 1],
            |r| {
                seen += 1;
                let t = r.n(0);
                let start = t.max(range.start);
                let stop = breaks.stop(&self.db, t, r.n(1).min(upper))?;
                upper = t;
                if seen <= MAX && t > 0 && stop > start {
                    visit(Frame {
                        start,
                        stop,
                        app: r.n(2),
                    })?;
                }
                Ok(())
            },
        )?;
        Ok(seen > MAX)
    }

    // Filter on the actual authorized app IDs before opening any hit text.
    // Use the same search index and literal comparator as the native UI.
    pub(crate) fn external_matches(
        &mut self,
        lane: i64,
        range: std::ops::Range<i64>,
        apps: &HashMap<i64, bool>,
        keyword: &str,
        limit: usize,
        cancelled: impl Fn() -> bool,
    ) -> Res<(Vec<(i64, i64, i64, String)>, bool)> {
        self.memory = memory::read_key(&self.db).ok().flatten();
        let scope = Scope {
            lane,
            from: range.start,
            until: range.end,
            before: None,
        };
        let (hits, next) =
            self.evidence(scope, &keyword.to_lowercase(), apps, limit, &cancelled)?;
        if cancelled() {
            return Err("请缩短检索范围".into());
        }
        Ok((
            hits.into_iter()
                .map(|h| (h.key.lane, h.key.at, h.stop.min(range.end), h.hit.0))
                .collect(),
            next.is_some(),
        ))
    }

    pub(crate) fn external_stars(&self, from: i64, until: i64) -> Res<Vec<(i64, i64)>> {
        self.visible_stars(from, until, 129)
    }

    // Pin the sealed frame as well as the app identity. An imported archive
    // can reuse both integer keys. Growth of a still frame's stop is harmless.
    pub(crate) fn external_stamp(&self, lane: i64, start: i64, app: i64) -> Res<[u8; 32]> {
        let key = self.app_identity(app)?;
        if key.is_empty() {
            return Err("应用记录已变更".into());
        }
        let mut stamp = None;
        self.db.query(
            "SELECT g,w,h,hv,payload FROM frames WHERE m=? AND t=? AND app=?
              AND typeof(payload)='blob' AND length(payload) BETWEEN 1 AND 16777216",
            &[lane, start, app],
            |r| {
                let mut digest = Sha256::new();
                digest.update(key.as_bytes());
                for i in 0..4 {
                    digest.update(r.n(i).to_le_bytes());
                }
                digest.update(r.bytes(4));
                stamp = Some(digest.finalize().into());
                Ok(())
            },
        )?;
        stamp.ok_or_else(|| "画面不可用".into())
    }
}
