mod evidence;
use crate::db::Db;
#[cfg(windows)]
use lifeos::crypt;
use lifeos::Res;
#[cfg(all(test, not(windows)))]
fn crypt(data: &[u8], _: bool) -> Res<Vec<u8>> {
    Ok(data.to_vec())
}
use serde_json::{json, Value};
use std::{collections::HashMap, path::Path};

// words.body is one DPAPI payload. Preserve the original UTF-8 text first.
// 0xff cannot occur in a valid legacy row. Parse the position stream only
// after a text match. All coordinates are little-endian, in 1/10000 units.
const LINES: &[u8] = b"\xffLO1";
type Mark = [i64; 5];
type Hit = (String, Vec<Mark>);

fn valid_box([x, y, r, b]: [u16; 4]) -> bool {
    x < r && y < b && r <= 10000 && b <= 10000
}

// The two high bits of the first coordinate encode the line layout.
// 0: detector only. 1: contiguous x boundaries. 2: separate x intervals.
// 3: full rectangles for tilted or vertical text. Never infer missing spans.
fn pack_line(dst: &mut Vec<u8>, mut row: [u16; 4], line: &str, chars: &[[u16; 4]]) {
    let mode = if chars.is_empty()
        || chars.len() != line.chars().count()
        || !chars.iter().copied().all(valid_box)
    {
        0
    } else if chars.iter().any(|b| b[1] != row[1] || b[3] != row[3]) {
        3
    } else if chars.windows(2).all(|pair| pair[0][2] == pair[1][0]) {
        1
    } else {
        2
    };
    row[0] |= mode << 14;
    let mut write = |v: u16| dst.extend_from_slice(&v.to_le_bytes());
    row.into_iter().for_each(&mut write);
    match mode {
        1 => {
            write(chars[0][0]);
            for b in chars {
                write(b[2]);
            }
        }
        2 => {
            for b in chars {
                write(b[0]);
                write(b[2]);
            }
        }
        3 => chars.iter().flatten().copied().for_each(write),
        _ => {}
    }
}

fn folded_bytes(ch: char, fold: bool) -> usize {
    if !fold || ch.is_ascii() {
        ch.len_utf8()
    } else {
        ch.to_lowercase().map(char::len_utf8).sum()
    }
}

// A search may hit multiple words on one line or both screens of a star.
// Advance through original Unicode scalars, tracking byte positions in the
// folded text. A lowercase mapping may expand a scalar (e.g. capital İ).
fn positions(
    mut raw: &[u8],
    text: &str,
    hay: &str,
    q: &str,
    lane: i64,
    fold: bool,
) -> Option<Vec<Mark>> {
    let mut marks = Vec::new();
    let mut hits = hay.match_indices(q).map(|(i, _)| i);
    let mut hit = hits.next().unwrap_or(hay.len());
    let mut offset = 0;
    for line in text.split('\n') {
        let head = raw.get(..8)?;
        let mut row: [u16; 4] =
            std::array::from_fn(|n| u16::from_le_bytes([head[2 * n], head[2 * n + 1]]));
        let mode = row[0] >> 14;
        row[0] &= 0x3fff;
        if !valid_box(row) {
            return None;
        }
        let n = line.chars().count();
        let bytes = match mode {
            0 => 0,
            1 => 2 * (n + 1),
            2 => 4 * n,
            _ => 8 * n,
        };
        let spans = raw.get(8..8 + bytes)?;
        raw = &raw[8 + bytes..];
        let word = |i: usize| u16::from_le_bytes([spans[2 * i], spans[2 * i + 1]]);
        let mut bounds: Option<[u16; 4]> = None;
        for (i, ch) in line.chars().enumerate() {
            let end = offset + folded_bytes(ch, fold);
            if hit < end && hit + q.len() > offset {
                let b = match mode {
                    0 => row,
                    1 => [word(i), row[1], word(i + 1), row[3]],
                    2 => [word(2 * i), row[1], word(2 * i + 1), row[3]],
                    _ => std::array::from_fn(|j| word(4 * i + j)),
                };
                if !valid_box(b) {
                    return None;
                }
                bounds = Some(match bounds {
                    Some([l, t, r, d]) => [l.min(b[0]), t.min(b[1]), r.max(b[2]), d.max(b[3])],
                    None => b,
                });
            }
            offset = end;
            if hit + q.len() <= offset || i + 1 == n {
                if let Some([l, t, r, b]) = bounds.take() {
                    let mark = [lane, l.into(), t.into(), r.into(), b.into()];
                    if marks.last() != Some(&mark) && marks.len() < 16 {
                        marks.push(mark);
                    }
                }
                if hit + q.len() <= offset {
                    hit = hits.next().unwrap_or(hay.len());
                }
            }
        }
        offset += 1; // newline between detector results
        if hit + q.len() <= offset {
            hit = hits.next().unwrap_or(hay.len());
        }
    }
    raw.is_empty().then_some(marks)
}

fn locate(plain: &[u8], lane: i64, q: &str, fold: bool) -> Option<Hit> {
    let (old, extra) = plain.split_at(plain.iter().position(|&b| b == 0xff).unwrap_or(plain.len()));
    let text = std::str::from_utf8(old).ok()?;
    // Ordinary CJK queries need no case-conversion allocation.
    let lowered = fold.then(|| text.to_lowercase());
    let hay = lowered.as_deref().unwrap_or(text);
    let at = hay.find(q)?;
    let pos = if fold && !text.is_ascii() {
        let mut bytes = 0;
        text.char_indices()
            .find(|(_, ch)| {
                bytes += folded_bytes(*ch, true);
                bytes > at
            })
            .map(|(i, _)| i)
            .unwrap_or(0)
    } else {
        at
    };
    let count = q.chars().count();
    let limit = count.clamp(96, 256);
    let lead = 8.min(limit.saturating_sub(count));
    let begin = text[..pos]
        .char_indices()
        .rev()
        .take(lead)
        .take_while(|(_, c)| *c != '\n')
        .last()
        .map_or(pos, |(i, _)| i);
    let snippet = text[begin..]
        .chars()
        .take(limit)
        .take_while(|&c| c != '\n' || q.contains('\n'))
        .collect();
    let marks = extra
        .strip_prefix(LINES)
        .and_then(|raw| positions(raw, text, hay, q, lane, fold))
        .unwrap_or_default();
    Some((snippet, marks))
}

// Only the opt-in QA process records per-request timing. The archive and
// codec callbacks run serially on its history thread. Timers are exclusive.
#[cfg(all(windows, feature = "acceptance"))]
pub mod timing {
    use std::{cell::Cell, time::Instant};
    thread_local! {static METRICS:Cell<[f64;2]>=const{Cell::new([0.;2])};}
    pub fn reset() {
        METRICS.set([0.; 2]);
    }
    pub fn record(slot: usize, start: Instant) {
        let mut m = METRICS.get();
        m[slot] += start.elapsed().as_secs_f64() * 1000.;
        METRICS.set(m);
    }
    pub fn finish(start: Instant) {
        extern "C" {
            fn benchmark_frame(sql: f64, decrypt: f64, rest: f64);
        }
        let [sql, decrypt] = METRICS.get();
        unsafe {
            benchmark_frame(
                sql,
                decrypt,
                (start.elapsed().as_secs_f64() * 1000. - sql - decrypt).max(0.),
            );
        }
    }
}
pub type Size = (i32, i32);
#[derive(Clone, Debug)]
pub struct Sample {
    pub m: i64,
    pub t: i64,
    pub until: i64,
    pub app: i64,
    pub size: Size,
    pub hevc: bool,
}
pub struct Clip {
    pub key: i64,
    pub t: i64,
    pub size: Size,
    pub hevc: bool,
}
// A worker keeps only the prefix of the current compressed GOP on each
// screen. Adjacent seeks still decode from a real IDR, without re-reading
// and DPAPI-opening every preceding packet. Never cache a decoded CPU bitmap.
#[derive(Default)]
pub struct PacketWindow {
    group: Option<(i64, i64, Size, bool)>,
    data: Vec<(i64, Vec<u8>)>,
    bytes: usize,
}
impl PacketWindow {
    fn reset(&mut self) {
        for (_, pkt) in &mut self.data {
            pkt.fill(0);
            std::hint::black_box(pkt);
        }
        self.data.clear();
        self.bytes = 0;
        self.group = None;
    }
    pub fn stream(
        &mut self,
        db: &Archive,
        lane: i64,
        c: &Clip,
        mut consume: impl FnMut(&[u8], bool) -> Res<()>,
    ) -> Res<()> {
        let group = Some((lane, c.key, c.size, c.hevc));
        if self.group != group {
            self.reset();
            self.group = group;
        }
        let mut start = c.key;
        for (at, packet) in &self.data {
            if *at > c.t {
                return Err("目标时间与当前视频段不符".into());
            }
            consume(packet, *at == c.t)?;
            if *at == c.t {
                return Ok(());
            }
            start = at.saturating_add(1);
        }
        let mut cache = true;
        db.range(lane, c, start, |at, packet, last| {
            consume(&packet, last)?;
            if cache && self.data.len() < 32 && packet.len() + self.bytes <= 3 * 1024 * 1024 {
                self.bytes += packet.len();
                self.data.push((at, packet));
            } else {
                cache = false
            }
            Ok(())
        })
    }
}
impl Drop for PacketWindow {
    fn drop(&mut self) {
        self.reset();
    }
}
pub struct Archive {
    pub db: Db,
    pub apps: HashMap<i64, (String, String)>,
}
impl Archive {
    #[cfg(any(test, feature = "acceptance"))]
    pub fn reader(path: &Path) -> Res<Self> {
        let mut a = Self {
            db: Db::reader(path)?,
            apps: HashMap::new(),
        };
        a.reload()?;
        Ok(a)
    }
    pub fn open(path: &Path) -> Res<Self> {
        let db = Db::open(path)?;
        for sql in [
        "PRAGMA auto_vacuum=INCREMENTAL","PRAGMA journal_mode=WAL","PRAGMA synchronous=NORMAL",
        "PRAGMA busy_timeout=2500","PRAGMA cache_size=-2048","PRAGMA secure_delete=ON",
        "CREATE TABLE IF NOT EXISTS frames(m INTEGER,t INTEGER,stop INTEGER,g INTEGER,app INTEGER,w INTEGER,h INTEGER,hv INTEGER,n INTEGER,payload BLOB NOT NULL,PRIMARY KEY(m,t))",
        "CREATE INDEX IF NOT EXISTS moments ON frames(m,t,stop,app)",
        "CREATE INDEX IF NOT EXISTS recent_idx ON frames(t DESC,m DESC,app)",
        "CREATE INDEX IF NOT EXISTS groups_idx ON frames(m,g,stop,n)",
        "CREATE TABLE IF NOT EXISTS apps(id INTEGER PRIMARY KEY,body BLOB NOT NULL)",
        "CREATE TABLE IF NOT EXISTS words(m INTEGER,t INTEGER,body BLOB NOT NULL,PRIMARY KEY(m,t))",
        "CREATE TABLE IF NOT EXISTS stars(m INTEGER,t INTEGER,PRIMARY KEY(m,t))",
        "CREATE TABLE IF NOT EXISTS breaks(a INTEGER PRIMARY KEY,b INTEGER,reason INTEGER NOT NULL)",
        "CREATE INDEX IF NOT EXISTS open_break ON breaks(b)",
        "CREATE TABLE IF NOT EXISTS options(id INTEGER PRIMARY KEY,v INTEGER)"
    ]{db.exec(sql,&[])?}
        let mut s = Self {
            db,
            apps: HashMap::new(),
        };
        s.reload()?;
        Ok(s)
    }
    fn reload(&mut self) -> Res<()> {
        self.apps.clear();
        self.db.query("SELECT id,body FROM apps", &[], |r| {
            let label =
                serde_json::from_slice(&crypt(r.bytes(1), false)?).map_err(|e| e.to_string())?;
            self.apps.insert(r.n(0), label);
            Ok(())
        })
    }
    pub fn label(&mut self, name: String, icon: impl FnOnce() -> String) -> Res<i64> {
        if let Some((&id, _)) = self.apps.iter().find(|(_, v)| v.0 == name) {
            return Ok(id);
        }
        let pair = (name, icon());
        let data = serde_json::to_vec(&pair).map_err(|e| e.to_string())?;
        self.db.put(
            "INSERT INTO apps(body) VALUES(?)",
            &[],
            &crypt(&data, true)?,
        )?;
        let id = self.db.one("SELECT last_insert_rowid()", &[])?;
        self.apps.insert(id, pair);
        Ok(id)
    }
    pub fn store(&self, s: &Sample, key: i64, previous: Option<i64>, packet: &[u8]) -> Res<()> {
        if !(0..=1).contains(&s.m) || key > s.t || s.until <= s.t {
            return Err("异常时间索引".into());
        }
        // Db::put finalizes its SQLITE_STATIC statement inside this scope.
        #[cfg(windows)]
        let blob = lifeos::encrypted_packet(packet)?;
        #[cfg(not(windows))]
        let blob = crypt(packet, true)?;
        self.db.transaction(|| {
            if let Some(p) = previous {
                self.extend(s.m, p, s.t)?
            } else {
                // A gap ends only when the first frame is committed, not when
                // the user dismisses the UI or capture initialization starts.
                self.db
                    .exec("UPDATE breaks SET b=?1 WHERE b IS NULL AND a<=?1", &[s.t])?;
            }
            self.db.put(
                "INSERT INTO frames VALUES(?,?,?,?,?,?,?,?,?,?)",
                &[
                    s.m,
                    s.t,
                    s.until,
                    key,
                    s.app,
                    s.size.0 as _,
                    s.size.1 as _,
                    s.hevc as _,
                    blob.len() as _,
                ],
                &blob,
            )
        })
    }
    pub fn extend(&self, m: i64, p: i64, end: i64) -> Res<()> {
        self.db.exec(
            "UPDATE frames SET stop=? WHERE m=? AND t=? AND t<?",
            &[end, m, p, end],
        )
    }
    pub fn interruption(&self, t: i64, reason: i64) -> Res<()> {
        if self.db.one("SELECT EXISTS(SELECT 1 FROM frames)", &[])? == 0 {
            return Ok(());
        }
        // Repeat failures during e.g. a disconnected monitor are a single
        // interruption. Do not add a row for every reconnect attempt.
        if self.db.one(
            "SELECT EXISTS(SELECT 1 FROM breaks WHERE b IS NULL AND reason=? AND a<=?)",
            &[reason, t],
        )? != 0
        {
            return Ok(());
        }
        self.db.transaction(|| {
            self.db
                .exec("UPDATE breaks SET b=?1 WHERE b IS NULL AND a<=?1", &[t])?;
            self.db.exec(
                "INSERT OR REPLACE INTO breaks VALUES(?,NULL,?)",
                &[t, reason],
            )
        })
    }
    #[cfg(any(test, feature = "acceptance"))]
    pub fn annotate(&self, m: i64, t: i64, text: &str) -> Res<()> {
        self.write_words(m, t, text.as_bytes(), true)
    }
    #[cfg(test)]
    pub fn annotate_background(&self, m: i64, t: i64, text: &str) -> Res<()> {
        self.write_words(m, t, text.as_bytes(), false)
    }
    pub fn annotate_ocr(&self, m: i64, t: i64, out: &crate::ocr::Output, manual: bool) -> Res<()> {
        let text = &out.text;
        let boxes = &out.boxes;
        if text.is_empty()
            || boxes.len() != text.split('\n').count()
            || !boxes.iter().copied().all(valid_box)
        {
            return self.write_words(m, t, text.as_bytes(), manual);
        }
        let glyphs = out.chars.iter().map(Vec::len).sum::<usize>();
        let mut packed =
            Vec::with_capacity(text.len() + LINES.len() + 10 * boxes.len() + 2 * glyphs);
        packed.extend_from_slice(text.as_bytes());
        packed.extend_from_slice(LINES);
        for (i, (&row, line)) in boxes.iter().zip(text.split('\n')).enumerate() {
            pack_line(
                &mut packed,
                row,
                line,
                out.chars.get(i).map_or(&[], Vec::as_slice),
            );
        }
        self.write_words(m, t, &packed, manual)
    }
    fn write_words(&self, m: i64, t: i64, plain: &[u8], manual: bool) -> Res<()> {
        if plain.is_empty() {
            return Ok(());
        }
        // A late queued result cannot replace a manual extraction or restore erased history.
        let sql = if manual {
            "INSERT OR REPLACE INTO words SELECT ?1,?2,?3 WHERE EXISTS(SELECT 1 FROM frames WHERE m=?1 AND t=?2)"
        } else {
            "INSERT OR IGNORE INTO words SELECT ?1,?2,?3 WHERE EXISTS(SELECT 1 FROM frames WHERE m=?1 AND t=?2)"
        };
        self.db.put(sql, &[m, t], &crypt(plain, true)?)
    }
    pub fn clip(&self, m: i64, t: i64) -> Res<Clip> {
        #[cfg(all(windows, feature = "acceptance"))]
        let timer = std::time::Instant::now();
        let mut clip = None;
        self.db.query(
            "SELECT g,t,w,h,hv,stop FROM frames WHERE m=? AND t<=? ORDER BY t DESC LIMIT 1",
            &[m, t],
            |r| {
                if t < r.n(5) {
                    clip = Some(Clip {
                        key: r.n(0),
                        t: r.n(1),
                        size: (r.n(2) as _, r.n(3) as _),
                        hevc: r.n(4) != 0,
                    })
                }
                Ok(())
            },
        )?;
        #[cfg(all(windows, feature = "acceptance"))]
        timing::record(0, timer);
        clip.ok_or_else(|| "该屏幕此时没有有效画面".into())
    }
    pub fn packets(&self, m: i64, c: &Clip, mut f: impl FnMut(&[u8], bool) -> Res<()>) -> Res<()> {
        self.range(m, c, c.key, |_, p, last| f(&p, last))
    }
    fn range(
        &self,
        m: i64,
        c: &Clip,
        start: i64,
        mut f: impl FnMut(i64, Vec<u8>, bool) -> Res<()>,
    ) -> Res<()> {
        #[cfg(all(windows, feature = "acceptance"))]
        let mut timer = std::time::Instant::now();
        let mut first = start == c.key;
        let mut found = false;
        self.db.query(
            "SELECT t,payload FROM frames WHERE m=? AND t BETWEEN ? AND ? AND g=? ORDER BY t",
            &[m, start, c.t, c.key],
            |r| {
                #[cfg(all(windows, feature = "acceptance"))]
                timing::record(0, timer);
                #[cfg(all(windows, feature = "acceptance"))]
                let before = std::time::Instant::now();
                let pkt = crypt(r.bytes(1), false)?;
                #[cfg(all(windows, feature = "acceptance"))]
                timing::record(1, before);
                if first && (r.n(0) != c.key || !lifeos::is_idr(&pkt, c.hevc)) {
                    return Err("视频段缺少关键帧".into());
                }
                first = false;
                found = r.n(0) == c.t;
                let answer = f(r.n(0), pkt, found);
                #[cfg(all(windows, feature = "acceptance"))]
                {
                    timer = std::time::Instant::now();
                }
                answer
            },
        )?;
        #[cfg(all(windows, feature = "acceptance"))]
        timing::record(0, timer);
        if found {
            Ok(())
        } else {
            Err("视频段没有目标帧".into())
        }
    }
    pub fn stars(&self) -> Res<Vec<(i64, i64)>> {
        let mut out = vec![];
        self.db
            .query("SELECT m,t FROM stars ORDER BY t DESC", &[], |r| {
                out.push((r.n(0), r.n(1)));
                Ok(())
            })?;
        Ok(out)
    }
    pub fn star(&self, m: i64, t: i64, add: bool) -> Res<()> {
        if add {
            if m == 2 {
                self.clip(0, t)?;
                self.clip(1, t)?;
            } else {
                self.clip(m, t)?;
            }
            self.db
                .exec("INSERT OR IGNORE INTO stars VALUES(?,?)", &[m, t])
        } else {
            self.db.exec("DELETE FROM stars WHERE m=? AND t=?", &[m, t])
        }
    }
    pub fn timeline(&self) -> Res<Value> {
        let mut runs: Vec<(i64, i64, i64, String)> = vec![];
        let mut times: [Vec<i64>; 2] = [vec![], vec![]];
        self.db
            .query("SELECT m,t,stop,app FROM frames ORDER BY m,t", &[], |r| {
                let (m, t, end) = (r.n(0), r.n(1), r.n(2));
                let name = &self.apps.get(&r.n(3)).ok_or("应用索引损坏")?.0;
                times.get_mut(m as usize).ok_or("无效屏幕")?.push(t);
                if let Some(last) = runs.last_mut() {
                    if last.2 == m && last.1 == t && last.3 == *name {
                        last.1 = end;
                        return Ok(());
                    }
                }
                runs.push((t, end, m, name.clone()));
                Ok(())
            })?;
        let icons: HashMap<_, _> = self.apps.values().map(|(s, i)| (s, i)).collect();
        let mut gaps = Vec::new();
        self.db.query(
            "SELECT a,COALESCE(b,0),reason FROM breaks WHERE b IS NULL OR b>a ORDER BY a",
            &[],
            |r| {
                gaps.push([r.n(0), r.n(1), r.n(2)]);
                Ok(())
            },
        )?;
        Ok(
            json!({"type":"timeline","gaps":gaps,"icons":icons,"runs":runs,"times":times,"stars":self.stars()?}),
        )
    }
    #[cfg(test)]
    fn search(&self, q: &str, filter: &str, aliases: &Value) -> Res<Value> {
        self.find(q, filter, aliases, "", || false)
    }
    pub fn find(
        &self,
        q: &str,
        filter: &str,
        aliases: &Value,
        selected: &str,
        cancel: impl Fn() -> bool,
    ) -> Res<Value> {
        let mut rows = vec![];
        let query = q.to_lowercase();
        let q = query.as_str();
        let fold = q.chars().any(char::is_lowercase);
        // Filter the real process identity before OCR or the 60-result limit.
        // Precompute case folding only once per app, never per captured frame.
        let candidates: HashMap<_, _> = self
            .apps
            .iter()
            .filter_map(|(&id, (name, _))| {
                let lower = name.to_lowercase();
                if !selected.is_empty() && selected != lower {
                    return None;
                }
                let named = lower.contains(q)
                    || aliases.as_array().is_some_and(|list| {
                        list.iter()
                            .any(|a| a.as_str().is_some_and(|s| s.eq_ignore_ascii_case(name)))
                    });
                Some((id, named))
            })
            .collect();
        if candidates.is_empty() {
            return Ok(json!([]));
        }
        // The common "browse recent frames" and application-only paths
        // should not page in any encrypted text or position data.
        let app_only = candidates.values().all(|&named| named);
        let excerpt = |r: &crate::db::Row, col, lane| -> Res<Option<Hit>> {
            match candidates.get(&r.n(col)) {
                None => Ok(None),
                Some(true) => Ok(Some((String::new(), Vec::new()))),
                Some(false) => {
                    let bytes = r.bytes(col + 1);
                    if bytes.is_empty() {
                        return Ok(None);
                    }
                    let decoded = crypt(bytes, false)?;
                    Ok(locate(&decoded, lane, q, fold))
                }
            }
        };
        if filter == "star" {
            let sql = if app_only {
                "SELECT app FROM frames WHERE m=? AND t=?"
            } else {
                "SELECT f.app,w.body FROM frames f LEFT JOIN words w ON f.m=w.m AND f.t=w.t WHERE f.m=? AND f.t=?"
            };
            for (m, t) in self.stars()? {
                if cancel() {
                    return Ok(json!([]));
                }
                // A dual bookmark matches either monitor. Keep all actual line
                // hits, preferring a located result for the preview and text.
                let mut best = None;
                let mut marks = vec![];
                for lane in 0..2 {
                    if m != 2 && m != lane {
                        continue;
                    }
                    let Ok(c) = self.clip(lane, t) else { continue };
                    let mut matched = None;
                    self.db.query(sql, &[lane, c.t], |r| {
                        matched = excerpt(r, 0, lane)?;
                        Ok(())
                    })?;
                    if let Some((text, found)) = matched {
                        if best.is_none() || (marks.is_empty() && !found.is_empty()) {
                            best = Some((text, lane));
                        }
                        marks.extend(found);
                        if app_only {
                            break;
                        }
                    }
                }
                if let Some((text, lane)) = best {
                    rows.push((m, t, text, lane, marks));
                }
                if rows.len() == 60 {
                    break;
                }
            }
        } else if !candidates.values().any(|&named| named) {
            let scope = evidence::Scope::recent(filter.parse::<i64>().unwrap_or(-1));
            let (hits, _) = self.evidence(scope, q, &candidates, 60, &cancel)?;
            for hit in hits {
                let m = hit.key.lane;
                debug_assert!(hit.stop > hit.key.at);
                rows.push((m, hit.key.at, hit.hit.0, m, hit.hit.1));
            }
        } else {
            let lane = filter.parse::<i64>().unwrap_or(-1);
            let mut last = [i64::MAX; 2];
            // Bounded result count. Decrypt only sampled OCR when a term is supplied.
            let sql = if app_only {
                "SELECT m,t,app FROM frames INDEXED BY recent_idx
                 WHERE (t,m)<(?2,?3) AND (?1=-1 OR m=?1)
                 ORDER BY t DESC,m DESC LIMIT 128"
            } else {
                "SELECT f.m,f.t,f.app,w.body FROM frames f INDEXED BY recent_idx
                LEFT JOIN words w ON f.m=w.m AND f.t=w.t
                WHERE (f.t,f.m)<(?2,?3) AND (?1=-1 OR f.m=?1)
                ORDER BY f.t DESC, f.m DESC LIMIT 128"
            };
            let (mut cursor, mut screen) = (i64::MAX, 2);
            while rows.len() < 60 {
                let mut count = 0;
                if cancel() {
                    return Ok(json!([]));
                }
                self.db.query(sql, &[lane, cursor, screen], |r| {
                    count += 1;
                    let (m, t) = (r.n(0), r.n(1));
                    cursor = t;
                    screen = m;
                    if !(0..=1).contains(&m)
                        || rows.len() >= 60
                        || (candidates.get(&r.n(2)) == Some(&true)
                            && last[m as usize].saturating_sub(t) < 10000)
                        || cancel()
                    {
                        return Ok(());
                    }
                    if let Some((text, marks)) = excerpt(r, 2, m)? {
                        last[m as usize] = t;
                        rows.push((m, t, text, m, marks));
                    }
                    Ok(())
                })?;
                if count < 128 {
                    break;
                }
            }
        }
        if cancel() {
            return Ok(json!([]));
        }
        Ok(json!(rows))
    }
    pub fn bytes(&self) -> Res<i64> {
        self.db.one("SELECT (page_count-(SELECT freelist_count FROM pragma_freelist_count))*(SELECT page_size FROM pragma_page_size) FROM pragma_page_count",&[])
    }
    pub fn erase(&mut self, cut: i64) -> Res<()> {
        self.db.transaction(|| {
            self.db.exec("DELETE FROM breaks WHERE a>=?", &[cut])?;
            self.db
                .exec("UPDATE breaks SET b=?1 WHERE b IS NULL OR b>?1", &[cut])?;
            self.db.exec("DELETE FROM stars WHERE t>=?", &[cut])?;
            self.db.exec("DELETE FROM frames WHERE t>=?", &[cut])?;
            self.db
                .exec("UPDATE frames SET stop=? WHERE stop>?", &[cut, cut])?;
            self.sweep()
        })?;
        self.db.exec("PRAGMA wal_checkpoint(TRUNCATE)", &[])?;
        self.db.exec("PRAGMA incremental_vacuum", &[])?;
        self.reload()
    }
    fn sweep(&self) -> Res<()> {
        self.db.exec("DELETE FROM words WHERE NOT EXISTS(SELECT 1 FROM frames f WHERE f.m=words.m AND f.t=words.t)",&[])?;
        self.db.exec(
            "DELETE FROM apps WHERE id NOT IN(SELECT app FROM frames)",
            &[],
        )
    }
    pub fn prune(&mut self, now: i64, days: i64, gib: i64) -> Res<()> {
        let cutoff = now - days * 86400000;
        let limit = gib * 1073741824;
        self.db.exec("DELETE FROM breaks WHERE b<?", &[cutoff])?;
        let mut excess = self.bytes()? - limit;
        if excess <= 0
            && self.db.one(
                "SELECT EXISTS(SELECT 1 FROM frames WHERE stop<?)",
                &[cutoff],
            )? == 0
        {
            return Ok(());
        }
        let mut remove = vec![];
        self.db.query(
            "SELECT m,g,MAX(stop),SUM(n) FROM frames GROUP BY m,g ORDER BY MAX(stop)",
            &[],
            |r| {
                let (m, g, end) = (r.n(0), r.n(1), r.n(2));
                if end >= now - 65000 || end >= cutoff && excess <= 0 {
                    return Ok(());
                }
                if self.db.one(
                    "SELECT EXISTS(SELECT 1 FROM stars WHERE m IN (?,2) AND t>=? AND t<?)",
                    &[m, g, end],
                )? == 0
                {
                    remove.push((m, g));
                    excess -= r.n(3);
                }
                Ok(())
            },
        )?;
        if remove.is_empty() {
            return Ok(());
        }
        self.db.transaction(|| {
            for (m, g) in remove {
                self.db
                    .exec("DELETE FROM frames WHERE m=? AND g=?", &[m, g])?
            }
            self.sweep()
        })?;
        self.db.exec("PRAGMA incremental_vacuum(1024)", &[])?;
        self.reload()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn db() -> Archive {
        Archive::open(Path::new(":memory:")).unwrap()
    }
    fn sample(db: &mut Archive, m: i64, t: i64) -> Sample {
        Sample {
            m,
            t,
            until: t + 2000,
            app: db.label("Code".into(), String::new).unwrap(),
            size: (128, 96),
            hevc: false,
        }
    }
    fn frame(db: &mut Archive, m: i64, t: i64, key: i64, previous: Option<i64>) {
        let s = sample(db, m, t);
        db.store(
            &s,
            key,
            previous,
            &[0, 0, 1, if t == key { 101 } else { 65 }, 1],
        )
        .unwrap()
    }
    fn recognized(text: &str, boxes: Vec<[u16; 4]>) -> crate::ocr::Output {
        crate::ocr::Output {
            chars: vec![],
            text: text.into(),
            boxes,
            kind: "全屏",
            retried: 0,
            improved: 0,
            ms: 0,
        }
    }
    #[test]
    fn mixed_unicode_and_nonuniform_glyphs_survive_all_position_encodings() {
        let mut db = db();
        frame(&mut db, 1, 1000, 1000, None);
        let mut output = recognized(
            "首İIDid文\n甲乙\n文甲\n文乙",
            vec![
                [0, 100, 500, 240],
                [200, 300, 550, 500],
                [300, 500, 800, 800],
                [500, 950, 750, 1300],
            ],
        );
        output.chars = vec![
            [0, 100, 120, 150, 270, 300, 380, 500]
                .windows(2)
                .map(|w| [w[0], 100, w[1], 240])
                .collect(),
            vec![[200, 300, 290, 500], [320, 300, 550, 500]],
            vec![[300, 500, 500, 750], [530, 550, 800, 800]],
            vec![], // detector only
        ];
        db.annotate_ocr(1, 1000, &output, false).unwrap();
        let marks = |q| db.search(q, "all", &Value::Null).unwrap()[0][4].clone();
        assert_eq!(
            marks("id"),
            json!([[1, 120, 100, 270, 240], [1, 270, 100, 380, 240]])
        );
        assert_eq!(
            marks("甲"),
            json!([[1, 200, 300, 290, 500], [1, 530, 550, 800, 800]])
        );
        assert_eq!(marks("文甲"), json!([[1, 300, 500, 800, 800]]));
        assert_eq!(
            marks("乙"),
            json!([[1, 320, 300, 550, 500], [1, 500, 950, 750, 1300]])
        );
        db.db
            .query("SELECT body FROM words", &[], |r| {
                let plain = crypt(r.bytes(0), false)?;
                assert_eq!(
                    plain.len(),
                    output.text.len() + 4 + 4 * 8 + 8 * 2 + 2 * 4 + 2 * 8
                );
                for n in output.text.len()..plain.len() {
                    assert!(locate(&plain[..n], 1, "甲", false).unwrap().1.is_empty());
                }
                Ok(())
            })
            .unwrap();
    }
    #[test]
    fn late_keyword_stays_intact_and_many_hits_remain_bounded() {
        let word = "验收Report".repeat(16);
        let source = format!("{}{}", "其他".repeat(200), word);
        let (snippet, marks) = locate(source.as_bytes(), 0, &word.to_lowercase(), true).unwrap();
        assert_eq!(snippet, word);
        assert!(marks.is_empty());
        let text = "A".repeat(100);
        let mut packed = text.as_bytes().to_owned();
        packed.extend_from_slice(LINES);
        let chars = (0..100).map(|i| [i, 0, i + 1, 10]).collect::<Vec<_>>();
        pack_line(&mut packed, [0, 0, 100, 10], &text, &chars);
        let (_, marks) = locate(&packed, 0, "a", true).unwrap();
        assert_eq!(marks.len(), 16);
        assert_eq!(marks[15], [0, 15, 0, 16, 10]);
    }
    #[test]
    fn archive_line_search_preserves_source_ranges_and_real_geometry() {
        let mut db = db();
        frame(&mut db, 0, 100, 100, None);
        let source = format!(
            "unrelated\n{}İ验收RepoRT Report\nREPORT\nend",
            "前".repeat(200)
        );
        let coords = vec![
            [0, 0, 200, 200],
            [120, 500, 7000, 1800],
            [900, 3000, 9200, 3500],
            [0, 4700, 10000, 10000],
        ];
        let result = recognized(&source, coords.clone());
        db.annotate_ocr(0, 100, &result, false).unwrap();
        let hits = db.search("Report", "all", &Value::Null).unwrap();
        assert_eq!(
            hits[0][4],
            json!([[0, 120, 500, 7000, 1800], [0, 900, 3000, 9200, 3500]])
        );
        let excerpt = hits[0][2].as_str().unwrap();
        assert!(
            source.contains(excerpt)
                && excerpt.contains("RepoRT")
                && !excerpt.contains("unrelated")
        );
        assert_eq!(
            db.search("验收", "all", &Value::Null).unwrap()[0][4],
            json!([[0, 120, 500, 7000, 1800]])
        );
        assert_eq!(
            db.search("report\nreport", "all", &Value::Null).unwrap()[0][4],
            hits[0][4]
        );
        assert_eq!(
            db.search("code", "all", &Value::Null).unwrap()[0][4],
            json!([])
        );
        assert_eq!(db.search("lo1", "all", &Value::Null).unwrap(), json!([]));
        let mut plain = vec![];
        db.db
            .query("SELECT body FROM words", &[], |r| {
                let blob = r.bytes(0);
                #[cfg(windows)]
                {
                    assert!(!blob.windows(6).any(|s| s == b"RepoRT"));
                    let mut altered = blob.to_vec();
                    *altered.last_mut().unwrap() ^= 1;
                    assert!(crypt(&altered, false).is_err());
                }
                plain = crypt(blob, false)?;
                Ok(())
            })
            .unwrap();
        assert_eq!(plain.len(), source.len() + 4 + 8 * coords.len());
        assert!(plain.starts_with(source.as_bytes()));
        plain.pop();
        assert!(locate(&plain, 0, "验收", false).unwrap().1.is_empty());
        assert_eq!(
            locate(b"abc\xffLO1invalid!", 1, "abc", true),
            Some(("abc".into(), vec![]))
        );
        // A late sample cannot overwrite the result of a manual extraction.
        db.annotate_ocr(0, 100, &recognized("manual", vec![[1, 2, 3, 4]]), true)
            .unwrap();
        db.annotate_ocr(0, 100, &result, false).unwrap();
        assert_eq!(db.search("report", "all", &Value::Null).unwrap(), json!([]));
        assert_eq!(
            db.search("manual", "all", &Value::Null).unwrap()[0][4],
            json!([[0, 1, 2, 3, 4]])
        );
        db.erase(0).unwrap();
        db.annotate_ocr(0, 100, &result, false).unwrap();
        assert_eq!(db.db.one("SELECT COUNT(*) FROM words", &[]).unwrap(), 0);
    }
    #[test]
    fn dual_star_locates_each_screen_or_prefers_its_single_positioned_hit() {
        let mut db = db();
        frame(&mut db, 0, 200, 200, None);
        frame(&mut db, 1, 400, 400, None);
        db.star(2, 510, true).unwrap();
        db.annotate(0, 200, "验收，旧版").unwrap();
        db.annotate_ocr(
            1,
            400,
            &recognized("验收，副屏", vec![[50, 60, 70, 80]]),
            false,
        )
        .unwrap();
        let search = |db: &Archive| db.search("验收", "star", &Value::Null).unwrap();
        assert_eq!(
            search(&db),
            json!([[2, 510, "验收，副屏", 1, [[1, 50, 60, 70, 80]]]])
        );
        db.annotate_ocr(
            0,
            200,
            &recognized("验收，主屏", vec![[10, 20, 30, 40]]),
            true,
        )
        .unwrap();
        assert_eq!(
            search(&db),
            json!([[
                2,
                510,
                "验收，主屏",
                0,
                [[0, 10, 20, 30, 40], [1, 50, 60, 70, 80]]
            ]])
        );
        db.prune(10 * 86400000, 7, 2).unwrap();
        assert_eq!(search(&db)[0][4].as_array().unwrap().len(), 2);
        db.star(2, 510, false).unwrap();
        db.prune(10 * 86400000, 7, 2).unwrap();
        assert_eq!(db.db.one("SELECT COUNT(*) FROM words", &[]).unwrap(), 0);
    }
    #[test]
    fn moving_archive_keeps_legacy_text_and_positioned_lines_together() {
        let root = std::env::temp_dir().join(format!("lifeos-lines-{}", std::process::id()));
        let target = root.join("new");
        std::fs::create_dir(&root).unwrap();
        std::fs::create_dir(&target).unwrap();
        let mut path = crate::storage::resolve(&root).unwrap();
        let mut db = Archive::open(&path).unwrap();
        frame(&mut db, 0, 1000, 1000, None);
        frame(&mut db, 1, 1000, 1000, None);
        db.annotate(0, 1000, "legacy").unwrap();
        db.annotate_ocr(
            1,
            1000,
            &recognized("检索", vec![[5, 6, 9999, 10000]]),
            false,
        )
        .unwrap();
        assert!(crate::storage::relocate(&root, &mut path, &mut db, &target).unwrap());
        drop(db);
        let db = Archive::reader(&crate::storage::resolve(&root).unwrap()).unwrap();
        assert_eq!(
            db.search("legacy", "all", &Value::Null).unwrap(),
            json!([[0, 1000, "legacy", 0, []]])
        );
        assert_eq!(
            db.search("检索", "all", &Value::Null).unwrap(),
            json!([[1, 1000, "检索", 1, [[1, 5, 6, 9999, 10000]]]])
        );
        drop(db);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn packet_window_replays_idr_and_handles_cancellation_boundaries() {
        let mut db = db();
        let mut c = PacketWindow::default();
        for m in [0, 1] {
            for t in [2000, 4000, 6000, 8000] {
                frame(&mut db, m, t, if t == 8000 { 8000 } else { 2000 }, None);
            }
        }
        let run = |c: &mut PacketWindow, m, t| {
            let mut head = vec![];
            c.stream(&db, m, &db.clip(m, t).unwrap(), |packet, last| {
                head.push((packet[3], last));
                Ok(())
            })
            .unwrap();
            head
        };
        assert!(c
            .stream(&db, 0, &db.clip(0, 6000).unwrap(), |p, _| if p[3] == 65 {
                Err("cancel".into())
            } else {
                Ok(())
            })
            .is_err());
        assert_eq!(c.data.len(), 1);
        assert_eq!(
            run(&mut c, 0, 6000),
            vec![(101, false), (65, false), (65, true)]
        );
        assert_eq!(run(&mut c, 0, 4000), vec![(101, false), (65, true)]);
        assert_eq!(run(&mut c, 1, 2000), vec![(101, true)]);
        assert_eq!(c.data.len(), 1);
        assert_eq!(run(&mut c, 1, 8000), vec![(101, true)]);
        assert_eq!(c.data[0].0, 8000);
        c.reset();
        assert_eq!(c.bytes, 0);
        assert!(c.data.is_empty());
    }
    #[test]
    fn acceptance_does_not_create_modify_or_prune_existing_frames() {
        let name = std::env::temp_dir().join(format!("lifeos-readonly-{}.db", std::process::id()));
        assert!(!name.exists());
        assert!(Archive::reader(&name).is_err());
        assert!(!name.exists());
        let mut db = Archive::open(&name).unwrap();
        frame(&mut db, 0, 2000, 2000, None);
        let read = Archive::reader(&name).unwrap();
        assert_eq!(read.timeline().unwrap()["times"][0][0], 2000);
        assert!(read.db.exec("DELETE FROM frames", &[]).is_err());
        assert!(read.star(0, 2000, true).is_err());
        drop(read);
        assert_eq!(db.db.one("SELECT COUNT(*) FROM frames", &[]).unwrap(), 1);
        drop(db);
        std::fs::remove_file(name).unwrap();
    }
    #[test]
    fn two_monitors_reference_intervals_and_pause() {
        let mut a = db();
        frame(&mut a, 0, 1000, 1000, None);
        frame(&mut a, 1, 1000, 1000, None);
        a.extend(0, 1000, 14000).unwrap();
        frame(&mut a, 1, 3000, 1000, Some(1000));
        frame(&mut a, 0, 18000, 18000, None);
        assert_eq!(a.clip(0, 4100).unwrap().t, 1000);
        let c = a.clip(1, 4100).unwrap();
        assert_eq!(c.t, 3000);
        let mut stream = vec![];
        a.packets(1, &c, |p, last| {
            stream.push((p[3], last));
            Ok(())
        })
        .unwrap();
        assert_eq!(stream, vec![(101, false), (65, true)]);
        assert!(a.clip(0, 14000).is_err() && a.clip(1, 5010).is_err());
        assert_eq!(a.timeline().unwrap()["runs"].as_array().unwrap().len(), 3);
        assert!(a.star(2, 15100, true).is_err())
    }
    #[test]
    fn gap_reasons_never_fill_missing_pixels() {
        let mut a = db();
        frame(&mut a, 0, 1000, 1000, None);
        a.extend(0, 1000, 1500).unwrap();
        a.interruption(1500, 1).unwrap();
        a.interruption(1700, 1).unwrap();
        a.interruption(2000, 3).unwrap();
        a.interruption(3500, 3).unwrap();
        frame(&mut a, 0, 5000, 5000, None);
        assert_eq!(
            a.timeline().unwrap()["gaps"],
            json!([[1500, 2000, 1], [2000, 5000, 3]])
        );
        assert!(a.clip(0, 1499).is_ok());
        for t in [1500, 1999, 2000, 4999] {
            assert!(a.clip(0, t).is_err())
        }
        assert_eq!(a.clip(0, 5000).unwrap().t, 5000);
        a.erase(0).unwrap();
        assert_eq!(a.timeline().unwrap()["gaps"], json!([]));
    }
    #[test]
    fn temporary_history_keeps_static_coverage_and_drops_on_close() {
        let mut a = Archive::open(Path::new("")).unwrap();
        frame(&mut a, 0, 1000, 1000, None);
        a.extend(0, 1000, 31000).unwrap();
        frame(&mut a, 0, 31000, 1000, Some(1000));
        assert_eq!(a.clip(0, 30999).unwrap().t, 1000);
        assert_eq!(a.clip(0, 31000).unwrap().t, 31000);
        assert_eq!(a.timeline().unwrap()["gaps"], json!([]));
        drop(a);
        let b = Archive::open(Path::new("")).unwrap();
        assert!(b.timeline().unwrap()["runs"].as_array().unwrap().is_empty());
    }
    #[test]
    fn dual_bookmarks_retention_and_manual_delete() {
        let mut a = db();
        for m in 0..2 {
            frame(&mut a, m, 1, 1, None);
            frame(&mut a, m, 2001, 1, Some(1));
            frame(&mut a, m, 9001, 9001, None)
        }
        a.star(2, 2600, true).unwrap();
        a.prune(10 * 86400000, 7, 2).unwrap();
        for m in 0..2 {
            assert!(a.clip(m, 100).is_ok() && a.clip(m, 2500).is_ok() && a.clip(m, 9100).is_err())
        }
        a.erase(2100).unwrap();
        assert!(a.stars().unwrap().is_empty());
        assert!(a.clip(0, 2100).is_err());
        a.erase(0).unwrap();
        assert!(a.apps.is_empty());
        assert!(a.clip(0, 1).is_err())
    }
    #[test]
    fn searchable_text_and_late_ocr_cannot_undo_erasure() {
        let mut a = db();
        frame(&mut a, 0, 200, 200, None);
        a.annotate(0, 200, "双屏 Capture 文字").unwrap();
        for q in ["双屏", "code", "capture"] {
            assert_eq!(a.search(q, "all", &Value::Null).unwrap()[0][1], 200)
        }
        assert_eq!(a.search("双屏", "1", &Value::Null).unwrap(), json!([]));
        a.erase(0).unwrap();
        a.annotate(0, 200, "迟到").unwrap();
        assert_eq!(a.db.one("SELECT COUNT(*) FROM words", &[]).unwrap(), 0)
    }
    #[test]
    fn app_intersects_text_screen_dual_bookmark_and_limit() {
        let mut a = db();
        frame(&mut a, 0, 100, 100, None);
        frame(&mut a, 1, 100, 100, None);
        let app = a.label("WeChat".into(), String::new).unwrap();
        a.db.exec("UPDATE frames SET app=? WHERE m=1", &[app])
            .unwrap();
        for m in 0..2 {
            a.annotate(m, 100, "needle").unwrap()
        }
        a.star(2, 150, true).unwrap();
        for i in 1..80 {
            frame(&mut a, 0, i * 15000, i * 15000, None)
        }
        let by = |q, filter, app| a.find(q, filter, &Value::Null, app, || false).unwrap();
        assert_eq!(by("", "all", "wechat"), json!([[1, 100, "", 1, []]]));
        assert_eq!(by("needle", "0", "wechat"), json!([]));
        assert_eq!(
            by("needle", "1", "wechat"),
            json!([[1, 100, "needle", 1, []]])
        );
        assert_eq!(
            by("needle", "star", "wechat"),
            json!([[2, 150, "needle", 1, []]])
        );
        assert_eq!(by("other", "star", "wechat"), json!([]));
        assert_eq!(by("", "all", "absent"), json!([]));
        assert_eq!(by("", "all", "").as_array().unwrap().len(), 60)
    }
    #[test]
    fn exact_evidence_keeps_short_events_and_does_not_mix_screens() {
        let mut a = db();
        for (i, line) in ["RTK 正常", "RTK 链路中断 TX-27", "RTK 恢复"]
            .iter()
            .enumerate()
        {
            let t = 1 + 2000 * i as i64;
            frame(&mut a, 0, t, t, None);
            a.annotate(0, t, line).unwrap();
        }
        frame(&mut a, 1, 2001, 2001, None);
        a.annotate(1, 2001, "RTK 链路中断 TX-28").unwrap();
        let hits = a.search("RTK", "0", &Value::Null).unwrap();
        assert_eq!(hits.as_array().unwrap().len(), 3);
        assert_eq!(hits[1][2], "RTK 链路中断 TX-27");
        let apps = a.apps.keys().map(|k| (*k, false)).collect();
        let mut scope = evidence::Scope::recent(-1);
        scope.from = 1000;
        scope.until = 4001;
        let (page, next) = a.evidence(scope, "rtk", &apps, 1, || false).unwrap();
        assert_eq!((page[0].key.at, page[0].key.lane), (2001, 1));
        scope.before = next;
        let (page, _) = a.evidence(scope, "rtk", &apps, 1, || false).unwrap();
        assert_eq!((page[0].key.at, page[0].key.lane), (2001, 0));
        a.erase(0).unwrap();
        assert!(a
            .evidence(scope, "rtk", &apps, 1, || false)
            .unwrap()
            .0
            .is_empty());
    }
    #[test]
    fn positioned_groups_finish_across_pages_and_keep_newest_geometry() {
        let mut a = db();
        // At limit one, the other screen's first hit appears before
        // any older row can join the open group. Span SQL batches too.
        for n in 0..=130 {
            let t = 1 + n * 2_000;
            for m in 0..2 {
                frame(&mut a, m, t, t, None);
                let top = (100 + m * 500 + n) as u16;
                let code = if n == 0 { "RTK 1" } else { "RTK 2" };
                let mut out = recognized(
                    &format!("窗口 {n}\n{code}"),
                    vec![[20, 10, 80, 40], [10, top, 160, top + 20]],
                );
                out.chars = vec![
                    vec![],
                    (0..5)
                        .map(|i| [10 + 30 * i, top, 40 + 30 * i, top + 20])
                        .collect(),
                ];
                a.annotate_ocr(m, t, &out, false).unwrap();
            }
        }
        let apps = a.apps.keys().map(|k| (*k, false)).collect();
        let mut scope = evidence::Scope::recent(-1);
        for (m, at, count, code) in [
            (1, 260001, 130, "RTK 2"),
            (0, 260001, 130, "RTK 2"),
            (1, 1, 1, "RTK 1"),
            (0, 1, 1, "RTK 1"),
        ] {
            let (page, next) = a.evidence(scope, "rtk", &apps, 1, || false).unwrap();
            assert_eq!(page.len(), 1);
            let hit = &page[0];
            let top = 100 + m * 500 + (at - 1) / 2000;
            assert_eq!((hit.key.lane, hit.key.at, hit.count), (m, at, count));
            assert_eq!(hit.oldest, if at == 1 { 1 } else { 2001 });
            assert_eq!(hit.hit.0, code);
            assert_eq!(hit.hit.1, vec![[m, 10, top, 100, top + 20]]);
            assert_eq!(next.is_none(), m == 0 && at == 1);
            scope.before = next;
        }
        let all = a.search("RTK", "all", &Value::Null).unwrap();
        assert_eq!(all.as_array().unwrap().len(), 4);
        assert_eq!(all[0][4], json!([[1, 10, 730, 100, 750]]));
    }

    #[test]
    fn evidence_groups_per_screen_and_stops_at_gaps() {
        let mut a = db();
        for n in 0..90 {
            let t = 1 + n * 2000;
            for m in 0..2 {
                frame(&mut a, m, t, t, None);
                a.annotate(m, t, if n == 0 { "RTK 1" } else { "RTK 2" })
                    .unwrap();
            }
        }
        let search = || {
            a.search("RTK", "all", &Value::Null)
                .unwrap()
                .as_array()
                .unwrap()
                .len()
        };
        assert_eq!(search(), 4);
        a.db.exec("INSERT INTO breaks VALUES(4001,4100,1)", &[])
            .unwrap();
        assert_eq!(search(), 8);
        a.db.exec("DELETE FROM words WHERE m=0 AND t=12001", &[])
            .unwrap();
        assert_eq!(search(), 9);
        assert_eq!(a.db.one("SELECT COUNT(*) FROM frames", &[]).unwrap(), 180);
    }
    #[test]
    fn groups_before_limit_and_preserves_originals() {
        let mut a = db();
        for i in 0..=90 {
            let t = 1 + i * 2000;
            frame(&mut a, 0, t, t, None);
            a.annotate(0, t, if i == 0 { "RTK 中断" } else { "RTK 正常" })
                .unwrap()
        }
        let hits = a.search("RTK", "all", &Value::Null).unwrap();
        assert_eq!(hits.as_array().unwrap().len(), 2);
        assert_eq!(hits[1][2], "RTK 中断");
        assert_eq!(a.db.one("SELECT COUNT(*) FROM frames", &[]).unwrap(), 91);
        let apps = a.apps.keys().map(|k| (*k, false)).collect();
        let scope = evidence::Scope::recent(-1);
        let (g, c) = a.evidence(scope, "rtk", &apps, 1, || false).unwrap();
        assert_eq!((g[0].count, g[0].oldest), (90, 2001));
        let (g, c) = a
            .evidence(
                evidence::Scope { before: c, ..scope },
                "rtk",
                &apps,
                1,
                || false,
            )
            .unwrap();
        assert_eq!(g[0].key.at, 1);
        assert_eq!(c, None);
        for i in 0..=90 {
            a.annotate(0, 1 + i * 2000, &format!("RTK {} {i}", "x".repeat(200)))
                .unwrap()
        }
        let (g, c) = a.evidence(scope, "rtk", &apps, 60, || false).unwrap();
        assert_eq!(g.len(), 60);
        let (g, c) = a
            .evidence(
                evidence::Scope { before: c, ..scope },
                "rtk",
                &apps,
                60,
                || false,
            )
            .unwrap();
        assert_eq!(g.len(), 31);
        assert_eq!(c, None);
        assert_eq!(g.last().unwrap().key.at, 1);
        for word in [
            "C#",
            "4G",
            "E6",
            "返航",
            "链路",
            "--max-model-len",
            "0x80004005",
        ] {
            a.annotate(0, 1, word).unwrap();
            assert_eq!(a.search(word, "0", &Value::Null).unwrap()[0][1], 1);
        }
    }
    #[test]
    fn dependency_missing_never_decodes_stale_frame() {
        let mut a = db();
        frame(&mut a, 1, 3000, 1000, None);
        let c = a.clip(1, 3100).unwrap();
        assert!(a.packets(1, &c, |_, _| Ok(())).is_err());
    }
    #[test]
    fn search_pages_include_both_sides_of_a_shared_millisecond() {
        let mut a = db();
        // Odd number of later rows puts the boundary between monitors.
        frame(&mut a, 0, 100, 100, None);
        frame(&mut a, 1, 100, 100, None);
        a.annotate(0, 100, "needle").unwrap();
        for n in 1..128 {
            let t = 100 + n * 2000;
            frame(&mut a, 1, t, t, None);
        }
        assert_eq!(a.search("needle", "all", &Value::Null).unwrap()[0][1], 100);
        assert_eq!(
            a.find("needle", "all", &Value::Null, "", || true).unwrap(),
            json!([])
        );
    }
    #[test]
    fn file_reopens_and_rollback_preserves_interval() {
        let p = std::env::temp_dir().join(format!(
            "rewind-qa-{}-{}.db",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut a = Archive::open(&p).unwrap();
        frame(&mut a, 0, 5000, 5000, None);
        frame(&mut a, 0, 12000, 12000, None);
        let s = sample(&mut a, 0, 12000);
        assert!(a.store(&s, 12000, Some(5000), &[0, 0, 1, 101, 2]).is_err());
        assert!(a.clip(0, 8000).is_err());
        drop(a);
        let a = Archive::open(&p).unwrap();
        assert_eq!(a.clip(0, 12400).unwrap().key, 12000);
        assert_eq!(a.apps[&s.app].0, "Code");
        drop(a);
        std::fs::remove_file(p).unwrap();
    }
}
