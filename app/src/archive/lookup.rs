//! Both interfaces resolve the live source frame at read time. Candidate
//! filters never supply text, frame positions, process names or permissions.
use super::evidence::{Cursor, Scope};
use super::window::{Breaks, BOOKMARKS};
use super::*;
use lifeos_core::search::{Hit as SearchHit, Page, Query};
mod detail;

// No app-leading index is required in a legacy archive. Bound the total
// examined frames even when a filter never matches the authorized history.
const BROWSE_SCAN_LIMIT: usize = 8192;

fn optional_excerpt(blob: &[u8]) -> Option<String> {
    if blob.is_empty() {
        return None;
    }
    let body = crypt(blob, false).ok()?;
    let plain = body.split(|b| *b == 0xff).next()?;
    let text = std::str::from_utf8(plain).ok()?;
    Some(text.chars().take(256).collect())
}

impl Archive {
    // A static screen can be on screen at the left edge of a time filter.
    // Only the immediately preceding interval can cross it.
    pub(super) fn lower(&self, m: i64, from: i64) -> Res<i64> {
        if from <= 0 {
            return Ok(0);
        }
        self.db.one("SELECT COALESCE((SELECT t FROM frames INDEXED BY moments WHERE m=?1 AND t<=?2 ORDER BY t DESC LIMIT 1),?2)",&[m,from])
    }
    fn app_name(&self, app: i64) -> &str {
        self.apps.get(&app).map_or("", |s| s.0.as_str())
    }
    #[cfg(test)]
    pub(crate) fn test_corrupt_ocr(&self, lane: i64, t: i64) -> Res<()> {
        // Invalid DPAPI on Windows and invalid UTF-8 in plaintext test builds.
        self.db
            .exec("UPDATE words SET body=x'80' WHERE m=? AND t=?", &[lane, t])
    }
    pub fn moment(&self, m: i64, t: i64) -> Res<Value> {
        if !(0..=1).contains(&m) || t < 0 {
            return Err("时间或屏幕无效".into());
        }
        let mut out = None;
        const MOMENT: &str = "SELECT f.t,f.stop,f.app,w.body,w.t IS NOT NULL
            FROM frames f INDEXED BY moments LEFT JOIN words w ON w.m=f.m AND w.t=f.t
            WHERE f.m=? AND f.t<=? ORDER BY f.t DESC LIMIT 1";
        self.db.query(MOMENT, &[m, t], |r| {
            let at = r.n(0);
            let stop = self.ask_stop(at, r.n(1))?;
            if t >= stop {
                return Ok(());
            }
            // A damaged annotation cannot erase a foreground observation.
            // Literal searches still require live, decodable text evidence.
            let text = optional_excerpt(r.bytes(3));
            let unavailable = r.n(4) != 0 && text.is_none();
            out = Some(json!({
                "id":format!("{m}:{at}"),"m":m,"t":at,"stop":stop,
                "app":self.app_name(r.n(2)),"product":self.product_title(r.n(2)),
                "text":text.unwrap_or_default(),"ocr_unavailable":unavailable,"ocr_indexed":r.n(4)!=0,
                "marks":[],"count":1,"oldest":at
            }));
            Ok(())
        })?;
        out.ok_or_else(|| "该来源已删除、过期或不在记录范围".into())
    }
    #[allow(clippy::too_many_arguments)]
    pub fn ask(
        &self,
        q: &str,
        app: &str,
        lane: i64,
        from: i64,
        until: i64,
        before: Option<[i64; 2]>,
        limit: usize,
        cancel: impl Fn() -> bool,
    ) -> Res<Value> {
        if !(-1..=1).contains(&lane)
            || from < 0
            || until <= from
            || limit == 0
            || q.len() > 4096
            || app.len() > 512
        {
            return Err("无效的检索范围".into());
        }
        let limit = limit.min(60);
        let term = q.trim().to_lowercase();
        let app = app.trim().to_lowercase();
        let empty = || json!({"items":[],"next":null});
        if cancel() {
            return Ok(empty());
        }
        if term.is_empty() {
            // Resolve names only for encountered, authorized rows. In particular,
            // don't fast-return if a name is absent from the global catalog.
            let mut names = HashMap::new();
            let mut breaks = Breaks::default();
            let mut keys = vec![];
            let mut more = false;
            let mut scanned = 0;
            let mut cursor = before.unwrap_or([until; 2]);
            let mut lo = [until; 2];
            for m in 0..2 {
                if lane < 0 || lane == m as i64 {
                    lo[m] = self.lower(m as i64, from)?;
                }
                cursor[m] = cursor[m].min(until);
            }
            const BROWSE: &str = "SELECT m,t,app,stop FROM frames INDEXED BY moments
                WHERE m=0 AND t<?1 AND t>=?3
                UNION ALL SELECT m,t,app,stop FROM frames INDEXED BY moments
                WHERE m=1 AND t<?2 AND t>=?4 ORDER BY 2 DESC,1 DESC LIMIT 128";
            loop {
                let mut n = 0;
                self.db
                    .query(BROWSE, &[cursor[0], cursor[1], lo[0], lo[1]], |r| {
                        if more || cancel() {
                            return Ok(());
                        }
                        let (m, t, id) = (r.n(0), r.n(1), r.n(2));
                        let stop = r.n(3).min(until);
                        if stop > from.max(t)
                            && *names
                                .entry(id)
                                .or_insert_with(|| self.matches_app(id, &app))
                            && breaks.stop(&self.db, t, stop)? > from.max(t)
                        {
                            if keys.len() == limit {
                                more = true;
                                return Ok(());
                            }
                            keys.push((m, t));
                        }
                        cursor[m as usize] = t;
                        n += 1;
                        Ok(())
                    })?;
                if cancel() {
                    return Ok(empty());
                }
                scanned += n;
                if more || n < 128 || scanned >= BROWSE_SCAN_LIMIT {
                    break;
                }
            }
            let mut items = vec![];
            for (m, t) in keys {
                if cancel() {
                    return Ok(empty());
                }
                let item = self.moment(m, t)?;
                if item["t"] == t {
                    items.push(item);
                }
            }
            // Exclusive, per-screen upper bounds preserve ties on dual displays.
            // A held frame's physical start can precede the grant. Never export
            // that timestamp or offer a continuation for a finished screen.
            let mut resume = Vec::new();
            if more || scanned >= BROWSE_SCAN_LIMIT {
                for m in 0..2 {
                    if cursor[m] > from
                        && cursor[m] > lo[m]
                        && self.db.one(
                            "SELECT stop>?4 FROM frames INDEXED BY moments
                             WHERE m=?1 AND t>=?2 AND t<?3 ORDER BY t DESC LIMIT 1",
                            &[m as i64, lo[m], cursor[m], from],
                        )? != 0
                    {
                        resume.push(json!({"screen":m+1,"from":from,"until":cursor[m]}));
                    }
                }
            }
            let next = (!resume.is_empty()).then_some(cursor);
            return Ok(json!({"items":items,"next":next,"resume":resume}));
        }
        let apps = self
            .apps
            .iter()
            .filter(|(id, _)| self.matches_app(**id, &app))
            .map(|(&id, _)| (id, false))
            .collect::<HashMap<_, _>>();
        let scope = Scope {
            lane,
            from,
            until,
            before: before.map(Cursor),
        };
        let (hits, more) = self.evidence(scope, &term, &apps, limit, &cancel)?;
        if cancel() {
            return Ok(empty());
        }
        let items = hits
            .into_iter()
            .map(|r| {
                let (m, t) = (r.key.lane, r.key.at);
                json!({"id":format!("{m}:{t}"),"m":m,"t":t,"stop":r.stop,"app":self.app_name(r.app),"product":self.product_title(r.app),
                "text":r.hit.0,"marks":r.hit.1,"count":r.count,"oldest":r.oldest})
            })
            .collect::<Vec<_>>();
        Ok(json!({"items":items,"next":more.map(|v|v.0)}))
    }
    pub fn find(
        &self,
        q: &str,
        filter: &str,
        aliases: &Value,
        selected: &str,
        cancel: impl Fn() -> bool,
    ) -> Res<Value> {
        self.find_range(q, filter, aliases, selected, 0, i64::MAX, cancel)
    }
    pub fn find_range(
        &self,
        q: &str,
        filter: &str,
        aliases: &Value,
        selected: &str,
        from: i64,
        until: i64,
        cancel: impl Fn() -> bool,
    ) -> Res<Value> {
        let mut page = self.find_page(q, filter, aliases, selected, from, until, None, cancel)?;
        let mut rows = page["rows"].take();
        for row in rows.as_array_mut().unwrap() {
            row.as_array_mut().unwrap().truncate(5);
        }
        Ok(rows)
    }
    #[allow(clippy::too_many_arguments)]
    pub fn find_page(
        &self,
        q: &str,
        filter: &str,
        aliases: &Value,
        selected: &str,
        from: i64,
        until: i64,
        before: Option<[i64; 2]>,
        cancel: impl Fn() -> bool,
    ) -> Res<Value> {
        let page = self.search_page(
            &Query {
                text: q.into(),
                filter: filter.into(),
                app: selected.into(),
                aliases: aliases
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect(),
                from,
                until,
                before,
                id: 0,
            },
            cancel,
        )?;
        // Compatibility for the coverage kit and historical fixtures only.
        let rows = page
            .rows
            .into_iter()
            .map(|r| {
                json!([
                    r.lane,
                    r.at,
                    r.text,
                    r.thumbnail,
                    r.boxes,
                    r.line,
                    r.count,
                    r.oldest,
                    r.app
                ])
            })
            .collect::<Vec<_>>();
        Ok(json!({"rows":rows,"next":page.next}))
    }
    pub fn search_page(&self, query: &Query, cancel: impl Fn() -> bool) -> Res<Page> {
        let (q, filter, selected) = (&query.text, query.filter.as_str(), &query.app);
        let (from, until, before) = (query.from, query.until, query.before);
        let empty = Page::default;
        if until <= from || cancel() {
            return Ok(empty());
        }
        let text_only = filter.starts_with("text") && !q.is_empty();
        let filter = filter.strip_prefix("text").unwrap_or(filter);
        let star = filter.starts_with("star");
        let filter = filter.strip_prefix("star").unwrap_or(filter);
        let q = q.to_lowercase();
        let selected = selected.to_lowercase();
        let fold = q.chars().any(char::is_lowercase);
        let candidates = self
            .apps
            .iter()
            .filter_map(|(&id, (name, _))| {
                let lower = name.to_lowercase();
                if !selected.is_empty() && selected != lower {
                    return None;
                }
                let named = self.matches_app(id, &q)
                    || query.aliases.iter().any(|a| a.eq_ignore_ascii_case(name));
                Some((id, named && !text_only))
            })
            .collect::<HashMap<_, _>>();
        if candidates.is_empty() {
            return Ok(empty());
        }
        let lane = filter.parse::<i64>().unwrap_or(-1);
        let mut rows = vec![];

        if !star && !candidates.values().any(|&named| named) {
            let scope = Scope {
                lane,
                from,
                until,
                before: before.map(Cursor),
            };
            let (hits, more) = self.evidence(scope, &q, &candidates, 60, &cancel)?;
            for r in hits {
                let m = r.key.lane;
                rows.push(SearchHit {
                    lane: m,
                    at: r.key.at,
                    text: r.hit.0,
                    thumbnail: m,
                    boxes: r.hit.1,
                    line: r.line,
                    count: r.count,
                    oldest: r.oldest,
                    app: self.app_name(r.app).into(),
                });
            }
            return Ok(Page {
                rows,
                next: more.map(|v| v.0),
            });
        }
        // For date, application and bookmark expansions the continuation is a
        // lexicographic (timestamp, screen) cursor, including dual bookmarks.
        let mut current = before.unwrap_or([until, 3]);
        let mut next = None;
        let mut last = [i64::MAX; 2];
        // A query that also matches an application or bookmark previously
        // opened every unrelated OCR payload. Consult the same candidate bits
        // as literal search, but keep the exact mixed ordering and pagination.
        let codes = self.codes(&q);
        let floors = self.floors()?;
        let mut source = self
            .db
            .lookup_pair(if self.memory.is_some() && !codes.is_empty() {
                "SELECT w.body,x.bits FROM words w LEFT JOIN memory_v1 x
             ON x.m=w.m AND x.t=w.t WHERE w.m=? AND w.t=?"
            } else {
                "SELECT body,NULL FROM words WHERE m=? AND t=?"
            })?;
        let mut matched = |m: i64, t: i64, app: i64| -> Res<Option<(String, Vec<Mark>, String)>> {
            match candidates.get(&app) {
                None => Ok(None),
                Some(true) => Ok(Some((String::new(), vec![], String::new()))),
                Some(false) => {
                    let mut row = None;
                    source.query(m, t, |r| {
                        if t >= floors[m as usize] && !memory::possible(r.bytes(1), &codes) {
                            return Ok(());
                        }
                        let plain = crypt(r.bytes(0), false)?;
                        row = locate(&plain, m, &q, fold).map(|(text, marks)| {
                            (
                                text,
                                marks,
                                super::evidence::unique_line(&plain, &q, fold).unwrap_or_default(),
                            )
                        });
                        Ok(())
                    })?;
                    Ok(row)
                }
            }
        };
        let lo = [self.lower(0, from)?, self.lower(1, from)?];
        let mut breaks = Breaks::default();
        let sql = if star {
            BOOKMARKS
        } else {
            // Seek per screen so a long interval on one display never causes
            // an unbounded scan on the other before the requested date.
            "SELECT m,t,app,stop FROM frames INDEXED BY moments WHERE m=0 AND (t,m)<(?1,?2)
             AND t>=?5 AND t<?4 AND stop>?3 AND ?7 IN (-1,0)
             UNION ALL SELECT m,t,app,stop FROM frames INDEXED BY moments WHERE m=1 AND (t,m)<(?1,?2)
             AND t>=?6 AND t<?4 AND stop>?3 AND ?7 IN (-1,1)
             ORDER BY 2 DESC,1 DESC LIMIT 128"
        };
        loop {
            let mut scanned = 0;
            let bounds = [current[0], current[1], from, until, lo[0], lo[1], lane];
            let bookmarks = [current[0], current[1], from, until, 128];
            let args = if star {
                bookmarks.as_slice()
            } else {
                bounds.as_slice()
            };
            self.db.query(sql, args, |r| {
                if next.is_some() || cancel() {
                    return Ok(());
                }
                scanned += 1;
                let (m, t) = (r.n(0), r.n(1));
                let prior = current;
                current = [t, m];
                // Consume invalid rows for pagination but never count them
                // against the result limit or use them for date thinning.
                if star {
                    if !breaks.bookmark(&self.db, r)? {
                        return Ok(());
                    }
                } else if breaks.stop(&self.db, t, r.n(3))? <= t.max(from) {
                    return Ok(());
                }
                let note = if star && !text_only {
                    self.raw_note(m, t).unwrap_or_default()
                } else {
                    String::new()
                };
                let mut best = None;
                let mut marks = vec![];
                for which in 0..2 {
                    if (which != m && !(star && m == 2)) || (lane >= 0 && lane != which) {
                        continue;
                    }
                    let (at, app) = if star {
                        let col = if which == 0 { 2 } else { 5 };
                        (r.n(col), r.n(col + 2))
                    } else {
                        if q.is_empty() && last[m as usize].saturating_sub(t) < 10000 {
                            continue;
                        }
                        (t, r.n(2))
                    };
                    if !note.is_empty()
                        && candidates.contains_key(&app)
                        && note.to_lowercase().contains(&q)
                    {
                        best = Some((format!("备注 · {note}"), which, String::new(), app));
                        break;
                    }
                    if let Some((text, found, line)) = matched(which, at, app)? {
                        if best.is_none() || (marks.is_empty() && !found.is_empty()) {
                            best = Some((text, which, line, app));
                        }
                        marks.extend(found);
                    }
                }
                if let Some((text, which, line, app)) = best {
                    if rows.len() == 60 {
                        next = Some(prior);
                        return Ok(());
                    }
                    if !star {
                        last[m as usize] = t;
                    }
                    rows.push(SearchHit {
                        lane: m,
                        at: t,
                        text,
                        thumbnail: which,
                        boxes: marks,
                        line,
                        count: 1,
                        oldest: t,
                        app: self.app_name(app).into(),
                    });
                }
                Ok(())
            })?;
            if cancel() {
                return Ok(empty());
            }
            if next.is_some() || scanned < 128 {
                break;
            }
        }
        Ok(Page { rows, next })
    }
}
