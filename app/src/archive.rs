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
        let blob = crypt(packet, true)?;
        if !(0..=1).contains(&s.m) || key > s.t || s.until <= s.t {
            return Err("异常时间索引".into());
        }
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
    pub fn annotate(&self, m: i64, t: i64, text: &str) -> Res<()> {
        if text.is_empty() {
            return Ok(());
        }
        self.db.put("INSERT OR REPLACE INTO words SELECT ?1,?2,?3 WHERE EXISTS(SELECT 1 FROM frames WHERE m=?1 AND t=?2)",&[m,t],&crypt(text.as_bytes(),true)?)
    }
    pub fn annotate_background(&self, m: i64, t: i64, text: &str) -> Res<()> {
        if text.is_empty() {
            return Ok(());
        }
        // A late queued result cannot replace a manual extraction or restore erased history.
        self.db.put("INSERT OR IGNORE INTO words SELECT ?1,?2,?3 WHERE EXISTS(SELECT 1 FROM frames WHERE m=?1 AND t=?2)",&[m,t],&crypt(text.as_bytes(),true)?)
    }
    pub fn clip(&self, m: i64, t: i64) -> Res<Clip> {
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
        let mut first = start == c.key;
        let mut found = false;
        self.db.query(
            "SELECT t,payload FROM frames WHERE m=? AND t BETWEEN ? AND ? AND g=? ORDER BY t",
            &[m, start, c.t, c.key],
            |r| {
                let pkt = crypt(r.bytes(1), false)?;
                if first && (r.n(0) != c.key || !lifeos::is_idr(&pkt, c.hevc)) {
                    return Err("视频段缺少关键帧".into());
                }
                first = false;
                found = r.n(0) == c.t;
                f(r.n(0), pkt, found)
            },
        )?;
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
        let excerpt = |r: &crate::db::Row, col| -> Res<Option<String>> {
            match candidates.get(&r.n(col)) {
                None => Ok(None),
                Some(true) => Ok(Some(String::new())),
                Some(false) => {
                    let bytes = r.bytes(col + 1);
                    if bytes.is_empty() {
                        return Ok(None);
                    }
                    let decoded = crypt(bytes, false)?;
                    let text = String::from_utf8_lossy(&decoded);
                    Ok(text
                        .to_lowercase()
                        .contains(q)
                        .then(|| text.chars().take(96).collect()))
                }
            }
        };
        if filter == "star" {
            for (m, t) in self.stars()? {
                if cancel() {
                    return Ok(json!([]));
                }
                // A dual bookmark matches either monitor. Keep the bookmark dual,
                // but show the actual matching monitor in the thumbnail.
                for lane in 0..2 {
                    if m != 2 && m != lane {
                        continue;
                    }
                    let Ok(c) = self.clip(lane, t) else { continue };
                    let mut matched = None;
                    self.db.query("SELECT f.app,w.body FROM frames f LEFT JOIN words w ON f.m=w.m AND f.t=w.t WHERE f.m=? AND f.t=?",&[lane,c.t],|r|{matched=excerpt(r,0)?;Ok(())})?;
                    if let Some(text) = matched {
                        rows.push((m, t, text, lane));
                        break;
                    }
                }
                if rows.len() == 60 {
                    break;
                }
            }
        } else {
            let lane = filter.parse::<i64>().unwrap_or(-1);
            let mut last = [i64::MAX; 2];
            // Bounded result count. Decrypt only sampled OCR when a term is supplied.
            let sql = "SELECT f.m,f.t,f.app,w.body FROM frames f INDEXED BY recent_idx
                LEFT JOIN words w ON f.m=w.m AND f.t=w.t
                WHERE (f.t,f.m)<(?2,?3) AND (?1=-1 OR f.m=?1)
                ORDER BY f.t DESC, f.m DESC LIMIT 128";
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
                        || last[m as usize].saturating_sub(t) < 10000
                    {
                        return Ok(());
                    }
                    if let Some(text) = excerpt(r, 2)? {
                        last[m as usize] = t;
                        rows.push((m, t, text, m));
                    }
                    Ok(())
                })?;
                if count < 128 {
                    break;
                }
            }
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
        assert_eq!(by("", "all", "wechat"), json!([[1, 100, "", 1]]));
        assert_eq!(by("needle", "0", "wechat"), json!([]));
        assert_eq!(by("needle", "1", "wechat"), json!([[1, 100, "needle", 1]]));
        assert_eq!(
            by("needle", "star", "wechat"),
            json!([[2, 150, "needle", 1]])
        );
        assert_eq!(by("other", "star", "wechat"), json!([]));
        assert_eq!(by("", "all", "absent"), json!([]));
        assert_eq!(by("", "all", "").as_array().unwrap().len(), 60)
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
