//! A narrow read-only view over LifeOS. Only the resident can supply a grant
//! and resolve a returned source. No paths, raw ledger IDs, notes or credentials
//! cross the bridge. Tool results are data and have no authority of their own.
use crate::archive::Archive;
use lifeos::Res;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, VecDeque},
    path::Path,
    time::{Duration, Instant},
};

mod schema;
mod sequence;
pub use schema::tools;
// Validate calls in both processes without constructing the schema trees.
pub const NAMES: [&str; 8] = [
    "get_status",
    "search_history",
    "get_timeline",
    "list_apps",
    "list_bookmarks",
    "read_moment",
    "get_screenshot",
    "open_moment",
];
#[cfg(test)]
mod tests;

const BAD: &str = "参数无效，请核对工具说明、屏幕编号和毫秒时间范围。";
const DENIED: &str = "超出本次授权，请在 LifeOS 核对应用、屏幕、时间和读取权限。";
const GONE: &str = "来源不可用或已失效，请在当前连接重新查找。";
const BUSY: &str = "无法读取授权范围内的记录，请缩小范围或稍后重试。";
const MAX_REFS: usize = 128;
const TTL: Duration = Duration::from_secs(600);

#[derive(Clone, Debug)]
pub struct Scope {
    pub from: i64,
    pub until: i64,
    pub lane: i64,
    pub app: String,
    pub text: bool,
    pub bookmarks: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub lane: i64,
    pub at: i64,
    pub start: i64,
    pub app: String,
    stamp: [u8; 32],
    bookmark: Option<i64>,
}

struct Issued {
    id: String,
    source: Source,
    when: Instant,
}

impl Issued {
    fn valid(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.when) < TTL
    }
}

pub struct Session {
    prefix: String,
    serial: u64,
    issued: VecDeque<Issued>,
}

fn fields(args: &Value, keys: &[&str]) -> Res<()> {
    if args
        .as_object()
        .is_some_and(|a| a.keys().all(|k| keys.contains(&k.as_str())))
    {
        Ok(())
    } else {
        Err(BAD.into())
    }
}

fn int(args: &Value, key: &str, default: i64) -> Res<i64> {
    args.get(key)
        .map_or(Ok(default), |v| v.as_i64().ok_or_else(|| BAD.into()))
}

fn term<'a>(args: &'a Value, key: &str) -> Res<&'a str> {
    let v = args[key].as_str().ok_or(BAD)?;
    if v.trim().is_empty() || v.chars().count() > 128 || v.chars().any(char::is_control) {
        return Err(BAD.into());
    }
    Ok(v.trim())
}

fn validate_region(args: &Value) -> Res<()> {
    if let Some(region) = args.get("region") {
        let Some([x, y, w, h]) = region.as_array().map(Vec::as_slice) else {
            return Err(BAD.into());
        };
        let coord = |v: &Value| v.as_f64().filter(|x| (0.0..=1.0).contains(x)).ok_or(BAD);
        let (x, y, w, h) = (coord(x)?, coord(y)?, coord(w)?, coord(h)?);
        if w < 0.0001 || h < 0.0001 || x + w > 1.0 || y + h > 1.0 {
            return Err(BAD.into());
        }
    }
    Ok(())
}

struct View<'a> {
    scope: &'a Scope,
    from: i64,
    until: i64,
    lane: i64,
    granted_app: String,
    filter: String,
    excluded: Vec<String>,
    limit: usize,
}

impl<'a> View<'a> {
    fn new(scope: &'a Scope) -> Res<Self> {
        if scope.from < 0
            || scope.until <= scope.from
            || !(-1..=1).contains(&scope.lane)
            || (!scope.app.is_empty() && scope.app.trim().is_empty())
        {
            return Err(DENIED.into());
        }
        let name = scope.app.trim().to_lowercase();
        Ok(Self {
            scope,
            from: scope.from,
            until: scope.until,
            lane: scope.lane,
            granted_app: name.strip_suffix(".exe").unwrap_or(&name).into(),
            filter: String::new(),
            excluded: crate::privacy::rules().map_err(|_| DENIED)?,
            limit: 8,
        })
    }
    fn range(mut self, args: &Value) -> Res<Self> {
        self.from = int(args, "from", self.from)?;
        self.until = int(args, "until", self.until)?;
        self.lane = self.screen(args)?;
        if self.from >= self.until {
            return Err(BAD.into());
        }
        if self.from < self.scope.from || self.until > self.scope.until {
            return Err(DENIED.into());
        }
        if args.get("app").is_some() {
            let app = term(args, "app")?.to_lowercase();
            self.filter = app.strip_suffix(".exe").unwrap_or(&app).to_owned();
            if self.filter.is_empty() {
                return Err(BAD.into());
            }
        }
        let limit = int(args, "limit", 8)?;
        if !(1..=20).contains(&limit) {
            return Err(BAD.into());
        }
        self.limit = limit as usize;
        Ok(self)
    }
    fn screen(&self, args: &Value) -> Res<i64> {
        if args.get("screen").is_none() {
            return Ok(self.lane);
        }
        let screen = int(args, "screen", 0)?;
        if !(1..=2).contains(&screen) {
            return Err(BAD.into());
        }
        if self.lane >= 0 && self.lane != screen - 1 {
            return Err(DENIED.into());
        }
        Ok(screen - 1)
    }
    fn allows(&self, name: &str) -> bool {
        if name.is_empty()
            || name.trim() != name
            || name.len() > 512
            || name.chars().any(|ch| {
                ch.is_control() || matches!(ch,'\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            })
            || name.contains(['/', '\\', ':'])
        {
            return false;
        }
        if name == crate::archive::UNIDENTIFIED_APP && !self.scope.app.is_empty() {
            return false;
        }
        let stem = name.to_lowercase();
        let allowed =
            self.scope.app.is_empty() || (!self.granted_app.is_empty() && stem == self.granted_app);
        allowed
            && stem.contains(&self.filter)
            && (self.excluded.is_empty()
                || (name != crate::archive::UNIDENTIFIED_APP
                    && !self
                        .excluded
                        .iter()
                        .any(|e| e == &stem || e.strip_suffix(".exe") == Some(stem.as_str()))))
    }
    // Only cite an actual in-range instant. For a held frame at the
    // moving left edge, the most recent visible tick stays usable after
    // the network round-trip. Never move an explicitly supplied time.
    fn anchor(&self, start: i64, stop: i64) -> i64 {
        if start <= self.scope.from {
            stop - 1
        } else {
            start.max(self.from)
        }
    }
    fn allows_lane(&self, lane: i64) -> bool {
        self.lane == -1 || self.lane == lane
    }
    fn check(&self) -> Res<()> {
        if crate::privacy::rules().map_err(|_| DENIED)? != self.excluded {
            return Err(DENIED.into());
        }
        Ok(())
    }
    fn source(&self, db: &Archive, lane: i64, at: i64, bookmark: Option<i64>) -> Res<Source> {
        if !self.allows_lane(lane) || !(self.from..self.until).contains(&at) {
            return Err(DENIED.into());
        }
        if let Some(kind) = bookmark {
            if !self.scope.bookmarks
                || (kind == 2 && self.lane != -1)
                || !db.live_bookmark(lane, at, kind).map_err(|_| GONE)?
            {
                return Err(GONE.into());
            }
        }
        let (frame, app, _) = db.ask_frame_at(lane, at).map_err(|_| GONE)?;
        if frame.start <= 0 || !self.allows(&app) {
            return Err(GONE.into());
        }
        let stamp = db
            .external_stamp(lane, frame.start, frame.app)
            .map_err(|_| GONE)?;
        Ok(Source {
            lane,
            at,
            start: frame.start,
            app,
            stamp,
            bookmark,
        })
    }
}

impl Session {
    pub fn new(prefix: String) -> Self {
        Self {
            prefix,
            serial: 0,
            issued: VecDeque::new(),
        }
    }

    // Never echo the session prefix, client credential or a database key.
    fn issue(&mut self, source: Source) -> Value {
        let mut digest = Sha256::new();
        digest.update(self.prefix.as_bytes());
        digest.update(self.serial.to_le_bytes());
        digest.update(source.lane.to_le_bytes());
        digest.update(source.at.to_le_bytes());
        digest.update(source.stamp);
        self.serial = self.serial.wrapping_add(1);
        let id = format!(
            "s{:032x}",
            u128::from_le_bytes(digest.finalize()[..16].try_into().unwrap())
        );
        let value = json!({"id":id,"screen":source.lane+1,"at":source.at,"app":source.app});
        if self.issued.len() >= MAX_REFS {
            self.issued.pop_front();
        }
        self.issued.push_back(Issued {
            id,
            source,
            when: Instant::now(),
        });
        value
    }

    fn lookup(&self, db: &Archive, v: &View, id: &str) -> Res<Source> {
        let now = Instant::now();
        let old = &self
            .issued
            .iter()
            .find(|entry| entry.id == id && entry.valid(now))
            .ok_or(GONE)?
            .source;
        let current = v.source(db, old.lane, old.at, old.bookmark)?;
        if current != *old {
            return Err(GONE.into());
        }
        Ok(current)
    }

    pub fn resolve(&self, path: &Path, scope: &Scope, name: &str, args: &Value) -> Res<Source> {
        match name {
            "get_screenshot" => {
                fields(args, &["id", "region"])?;
                validate_region(args)?;
            }
            "open_moment" => fields(args, &["id"])?,
            _ => return Err(BAD.into()),
        }
        let id = term(args, "id")?;
        let v = View::new(scope)?;
        let db = Archive::cursor_snapshot(path).map_err(|_| BUSY)?;
        let result = self.lookup(&db, &v, id)?;
        v.check()?;
        Ok(result)
    }

    pub fn call(&mut self, path: &Path, scope: &Scope, name: &str, args: &Value) -> Res<Value> {
        if name == "get_timeline" && args["strategy"] == "sequence" {
            if args["include_clues"] == true {
                return Err(DENIED.into());
            }
            return self.sequence(
                path,
                scope,
                args,
                |_, _, _| Err(DENIED.into()),
                || Err(DENIED.into()),
            );
        }
        let view = View::new(scope)?;
        let v = match name {
            "get_status" => {
                fields(args, &[])?;
                view
            }
            "read_moment" => {
                fields(args, &["id", "at", "screen"])?;
                if !scope.text {
                    return Err(DENIED.into());
                }
                view
            }
            "search_history" => {
                fields(
                    args,
                    &["from", "until", "screen", "app", "limit", "keyword"],
                )?;
                if !scope.text {
                    return Err(DENIED.into());
                }
                term(args, "keyword")?;
                view.range(args)?
            }
            "get_timeline" | "list_apps" | "list_bookmarks" => {
                fields(args, &["from", "until", "screen", "app", "limit"])?;
                if name == "list_bookmarks" && !scope.bookmarks {
                    return Err(DENIED.into());
                }
                view.range(args)?
            }
            _ => return Err(BAD.into()),
        };
        let mut db = Archive::cursor_snapshot(path).map_err(|_| BUSY)?;
        let value = match name {
            "read_moment" => {
                let source = if args.get("id").is_some() {
                    fields(args, &["id"])?;
                    self.lookup(&db, &v, term(args, "id")?)?
                } else {
                    if args.get("screen").is_none() || args.get("at").is_none() {
                        return Err(BAD.into());
                    }
                    v.source(&db, v.screen(args)?, int(args, "at", -1)?, None)?
                };
                let text = db.watch_text(source.lane, source.start).map_err(|_| BUSY)?;
                let mut row = self.issue(source);
                row["possibly_truncated"] =
                    json!(text.as_ref().is_some_and(|s| s.chars().count() >= 768));
                row["text"] = json!(text);
                row
            }
            "list_bookmarks" => self.bookmarks(&db, &v)?,
            _ => self.scan(&mut db, &v, name, args)?,
        };
        v.check()?;
        Ok(value)
    }
}

// All spans are clipped to the caller's half-open range. Track only a bounded
// prefix of runs on each display. Per-app totals are explicitly per screen.
#[derive(Clone, Copy)]
struct Span {
    lane: i64,
    app: i64,
    from: i64,
    at: i64,
    until: i64,
    duration: i64,
}

fn page(items: Vec<Value>, partial: bool) -> Value {
    json!({"items":items,"partial":partial})
}

impl Session {
    fn scan(&mut self, db: &mut Archive, v: &View, name: &str, args: &Value) -> Res<Value> {
        let began = Instant::now();
        let timeout = || began.elapsed() >= Duration::from_secs(4);
        let mut apps: HashMap<i64, bool> = HashMap::new();
        let mut totals: HashMap<(i64, i64), Span> = HashMap::new();
        let mut spans = Vec::<Span>::new();
        let mut oldest = v.until;
        let mut latest = v.from;
        let mut partial = false;
        for lane in 0..2 {
            if !v.allows_lane(lane) {
                continue;
            }
            let mut runs = 0;
            partial |= db
                .external_spans(lane, v.from..v.until, |frame| {
                    if timeout() || apps.len() > 512 {
                        return Err(BUSY.into());
                    }
                    let allowed = match apps.get(&frame.app) {
                        Some(flag) => *flag,
                        None => {
                            let (app, _) = db.activity_app(frame.app).map_err(|_| BUSY)?;
                            let flag = v.allows(&app);
                            apps.insert(frame.app, flag);
                            flag
                        }
                    };
                    if !allowed {
                        return Ok(());
                    }
                    oldest = oldest.min(frame.start);
                    latest = latest.max(frame.stop);
                    let span = Span {
                        lane,
                        app: frame.app,
                        from: frame.start,
                        at: v.anchor(frame.start, frame.stop),
                        until: frame.stop,
                        duration: frame.stop - frame.start,
                    };
                    if name == "list_apps" {
                        totals
                            .entry((lane, span.app))
                            .and_modify(|s| s.duration += span.duration)
                            .or_insert(span);
                    }
                    if name == "get_timeline" {
                        if let Some(last) = spans.last_mut().filter(|s| {
                            s.lane == lane && s.app == frame.app && s.from == frame.stop
                        }) {
                            last.from = frame.start;
                        } else if runs < v.limit {
                            spans.push(span);
                            runs += 1;
                        } else {
                            partial = true;
                        }
                    }
                    Ok(())
                })
                .map_err(|_| BUSY)?;
        }
        if name == "get_status" {
            let available = (oldest < latest).then(|| json!({"from":oldest,"until":latest}));
            let indexing = if v.scope.text {
                Some(db.option(2, 0).map_err(|_| BUSY)? == 0)
            } else {
                None
            };
            return Ok(json!({
                "from":v.from,"until":v.until,"screens":if v.lane<0{vec![1,2]}else{vec![v.lane+1]},
                "available":available,"partial":partial,"text":v.scope.text,
                "indexing_enabled":indexing,"bookmarks":v.scope.bookmarks,
            }));
        }
        let mut items = vec![];
        if name == "search_history" {
            apps.retain(|_, allowed| *allowed);
            if apps.is_empty() {
                return Ok(page(items, partial));
            }
            let (hits, more) = db
                .external_matches(
                    v.lane,
                    v.from..v.until,
                    &apps,
                    term(args, "keyword")?,
                    v.limit,
                    timeout,
                )
                .map_err(|_| BUSY)?;
            for (lane, start, stop, text) in hits {
                let at = v.anchor(start, stop);
                let source = v.source(db, lane, at, None)?;
                // A later overlapping sample must never acquire another
                // source's OCR, even in a legacy or damaged archive.
                if source.start != start || at >= stop {
                    return Err(GONE.into());
                }
                let mut row = self.issue(source);
                row["from"] = json!(start.max(v.from));
                row["until"] = json!(stop);
                row["text"] = json!(text);
                items.push(row);
            }
            return Ok(page(items, partial || more));
        }
        spans.extend(totals.into_values());
        spans.sort_unstable_by_key(|s| (std::cmp::Reverse(s.until), s.lane));
        partial |= spans.len() > v.limit;
        for span in spans.into_iter().take(v.limit) {
            let source = v.source(db, span.lane, span.at, None)?;
            let mut row = self.issue(source);
            row["until"] = json!(span.until);
            if name == "list_apps" {
                row["visible_ms"] = json!(span.duration);
            } else {
                row["from"] = json!(span.from);
            }
            items.push(row);
        }
        Ok(page(items, partial))
    }

    fn bookmarks(&mut self, db: &Archive, v: &View) -> Res<Value> {
        let points = db.external_stars(v.from, v.until).map_err(|_| BUSY)?;
        let mut partial = points.len() > 128;
        let mut items = vec![];
        for (kind, at) in points.into_iter().take(128) {
            if kind == 2 && v.lane != -1 {
                continue;
            }
            for lane in 0..2 {
                if !v.allows_lane(lane) || (kind != 2 && lane != kind) {
                    continue;
                }
                let Ok(source) = v.source(db, lane, at, Some(kind)) else {
                    continue;
                };
                if items.len() == v.limit {
                    partial = true;
                    break;
                }
                let mut row = self.issue(source);
                row["until"] = json!(at + 1);
                items.push(row);
            }
            if partial && items.len() == v.limit {
                break;
            }
        }
        Ok(page(items, partial))
    }
}
