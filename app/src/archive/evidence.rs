//! Read-only frame evidence. Selection is evaluated on demand against the
//! current archive only. No sidecar text index or decrypted cross-query cache.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct FrameKey {
    pub at: i64,
    pub lane: i64,
}
// Exclusive per-display timestamps, with no text or positions retained.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Cursor([i64; 2]);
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
}
// Exact comparison is deliberately conservative. Never merge different
// amounts, codes or punctuation, multiline hits or snippets cut to UI width.
fn unique_line(plain: &[u8], q: &str, fold: bool) -> Option<String> {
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
        // Merge two descending, covering index scans. Reading stop from
        // moments avoids a seek into the video table on every frame.
        // Each display advances only through consumed rows. At the page
        // limit a distinct hit blocks its display, while the other display
        // may still extend a group already returned on this page.
        const SQL: &str = "SELECT f.m,f.t,f.app,f.stop,w.body
            FROM frames f INDEXED BY moments
            LEFT JOIN words w ON f.m=w.m AND f.t=w.t
            WHERE f.m=0 AND f.t<?1 AND f.stop>?3
            UNION ALL
            SELECT f.m,f.t,f.app,f.stop,w.body
            FROM frames f INDEXED BY moments
            LEFT JOIN words w ON f.m=w.m AND f.t=w.t
            WHERE f.m=1 AND f.t<?2 AND f.stop>?3
            ORDER BY 2 DESC,1 DESC LIMIT 128";
        const GAP: &str = "SELECT EXISTS(SELECT 1 FROM breaks
            WHERE a<=?2 AND (b IS NULL OR (b>?1 AND b>a)))";
        loop {
            if cancel() {
                return Ok((vec![], None));
            }
            let mut scanned = 0;
            let before = |m: usize| if blocked[m] { i64::MIN } else { cursor.0[m] };
            let params = [before(0), before(1), scope.from];
            self.db.query(SQL, &params, |r| {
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
                let app = r.n(2);
                let stop = r.n(3);
                if !apps.contains_key(&app) || stop <= key.at {
                    return Ok(());
                }
                let bytes = r.bytes(4);
                if bytes.is_empty() {
                    return Ok(());
                }
                let decoded = crypt(bytes, false)?;
                let Some(hit) = locate(&decoded, key.lane, q, fold) else {
                    return Ok(());
                };
                let line = unique_line(&decoded, q, fold);
                if let Some((_, _, idx)) =
                    prior.filter(|(a, s, _)| *a == app && Some(s) == line.as_ref())
                {
                    let group = &mut hits[idx];
                    if stop == group.oldest
                        && stop.saturating_sub(key.at) <= 20_000
                        && self.db.one(GAP, &[key.at, stop])? == 0
                    {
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
                    last[m] = line.map(|s| (app, s, hits.len()));
                    hits.push(Evidence {
                        key,
                        stop,
                        hit,
                        oldest: key.at,
                        count: 1,
                    });
                }
                Ok(())
            })?;
            if cancel() {
                return Ok((vec![], None));
            }
            if scanned < 128 || finished {
                break;
            }
        }
        Ok((hits, blocked.contains(&true).then_some(cursor)))
    }
}
