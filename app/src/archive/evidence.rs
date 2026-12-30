//! Read-only frame evidence. Selection is evaluated on demand against the
//! current archive only. No sidecar text index or decrypted cross-query cache.
use super::window::Breaks;
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct FrameKey {
    pub at: i64,
    pub lane: i64,
}
// Exclusive per-display timestamps, with no text or positions retained.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Cursor(pub(super) [i64; 2]);
#[derive(Clone, Copy)]
pub(super) struct Scope {
    pub lane: i64,
    pub from: i64,
    pub until: i64,
    pub before: Option<Cursor>,
}
impl Scope {
    pub fn recent(lane: i64) -> Self {
        Self {
            lane,
            from: 0,
            until: i64::MAX,
            before: None,
        }
    }
}

pub(super) struct Evidence {
    pub key: FrameKey,
    pub stop: i64,
    pub hit: Hit,
    pub oldest: i64,
    pub count: usize,
    pub line: String,
    pub app: i64,
}
// Exact comparison is deliberately conservative. Never merge different
// amounts, codes or punctuation, multiline hits or snippets cut to UI width.
pub(super) fn unique_line(plain: &[u8], q: &str, fold: bool) -> Option<String> {
    if q.is_empty() || q.contains('\n') {
        return None;
    }
    let body = plain.split(|b| *b == 0xff).next()?;
    let mut lines = std::str::from_utf8(body).ok()?.lines().filter(|s| {
        if fold {
            s.to_lowercase().contains(q)
        } else {
            s.contains(q)
        }
    });
    let first = lines.next()?;
    (first.len() <= 4096 && lines.next().is_none()).then(|| first.to_owned())
}

impl Archive {
    pub(super) fn evidence(
        &self,
        scope: Scope,
        q: &str,
        apps: &HashMap<i64, bool>,
        limit: usize,
        cancel: impl Fn() -> bool,
    ) -> Res<(Vec<Evidence>, Option<Cursor>)> {
        let mut hits: Vec<Evidence> = Vec::new();
        if scope.from >= scope.until
            || !(-1..=1).contains(&scope.lane)
            || limit == 0
            || q.is_empty()
        {
            return Ok((hits, None));
        }
        let mut cursor = scope.before.unwrap_or(Cursor([scope.until; 2]));
        for (m, at) in cursor.0.iter_mut().enumerate() {
            *at = if scope.lane == -1 || scope.lane == m as i64 {
                (*at).min(scope.until)
            } else {
                i64::MIN
            };
        }
        let fold = q.chars().any(char::is_lowercase);
        let mut last: [Option<(i64, String, usize)>; 2] = [None, None];
        let mut blocked = [false; 2];
        let mut finished = false;
        // Merge candidate keys per display. Legacy rows below the committed
        // watermark come directly from the OCR primary key, with no filter.
        // Read the frame's covering metadata and OCR only on candidate hits.
        // Each display advances only through consumed rows. At the page
        // limit a distinct hit blocks its display, while the other display
        // may still extend a group already returned on this page.
        let codes = self.codes(q);
        let lower = [self.lower(0, scope.from)?, self.lower(1, scope.from)?];
        let floors = self.floors()?;
        let mut sql = String::new();
        for m in 0..2 {
            let mut push = |source: &str, field: &str, extra: &str| {
                if !sql.is_empty() {
                    sql.push_str(" UNION ALL ");
                }
                sql.push_str(&format!(
                    "SELECT m,t,{field} FROM {source} WHERE m={m} AND t<?{} AND t>=?{} {extra}",
                    m + 1,
                    m + 3
                ));
            };
            let checkpoint = floors[m];
            if self.memory.is_some() {
                push("memory_v1", "bits", &format!("AND t>={checkpoint}"));
            }
            if checkpoint > lower[m] {
                push("words", "NULL", &format!("AND t<{checkpoint}"));
            }
        }
        sql.push_str(" ORDER BY 2 DESC,1 DESC LIMIT 1024");
        let mut breaks = Breaks::default();
        loop {
            if cancel() {
                return Ok((vec![], None));
            }
            let mut scanned = 0;
            let before = |m: usize| if blocked[m] { i64::MIN } else { cursor.0[m] };
            let params = [before(0), before(1), lower[0], lower[1]];
            self.db.query(&sql, &params, |r| {
                if blocked.contains(&true) && last.iter().all(Option::is_none) {
                    finished = true;
                }
                if finished || cancel() {
                    return Ok(());
                }
                scanned += 1;
                let key = FrameKey {
                    lane: r.n(0),
                    at: r.n(1),
                };
                let m = key.lane as usize;
                if blocked[m] {
                    return Ok(());
                }
                let previous = std::mem::replace(&mut cursor.0[m], key.at);
                // Missing OCR, a different application, an interruption,
                // or a non-match terminates the group on this display only.
                let prior = last[m].take();
                if !memory::possible(r.bytes(2), &codes) {
                    return Ok(());
                }
                let mut source = None;
                self.db.query(
                    "SELECT f.app,f.stop,w.body FROM frames f INDEXED BY moments
                 JOIN words w ON f.m=w.m AND f.t=w.t WHERE f.m=? AND f.t=?",
                    &[key.lane, key.at],
                    |row| {
                        let app = row.n(0);
                        let stop = breaks.stop(&self.db, key.at, row.n(1))?;
                        if apps.contains_key(&app) && stop > key.at && stop > scope.from {
                            source = Some((app, stop, crypt(row.bytes(2), false)?));
                        }
                        Ok(())
                    },
                )?;
                let Some((app, stop, decoded)) = source else {
                    return Ok(());
                };
                let Some(hit) = locate(&decoded, key.lane, q, fold) else {
                    return Ok(());
                };
                let line = unique_line(&decoded, q, fold);
                if let Some((_, _, idx)) =
                    prior.filter(|(a, s, _)| *a == app && Some(s) == line.as_ref())
                {
                    let group = &mut hits[idx];
                    // Both endpoints are live and the prior sample has
                    // already been cut at the first interruption.
                    if stop == group.oldest && stop.saturating_sub(key.at) <= 20_000 {
                        group.oldest = key.at;
                        group.count += 1;
                        last[m] = line.map(|s| (app, s, idx));
                        return Ok(());
                    }
                }
                if hits.len() == limit {
                    cursor.0[m] = previous;
                    blocked[m] = true;
                } else {
                    let copy = line.clone().unwrap_or_default();
                    last[m] = line.map(|s| (app, s, hits.len()));
                    hits.push(Evidence {
                        key,
                        stop,
                        hit,
                        oldest: key.at,
                        count: 1,
                        line: copy,
                        app,
                    });
                }
                Ok(())
            })?;
            if cancel() {
                return Ok((vec![], None));
            }
            if scanned < 1024 || finished {
                break;
            }
        }
        Ok((hits, blocked.contains(&true).then_some(cursor)))
    }
}
