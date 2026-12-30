//! Candidate screening, not a second source of truth. Only keyed Bloom
//! filters live in SQLite. Equality/frequency and document size classes
//! are observable. The per-library key and source text use user DPAPI.
//! Every surviving candidate is re-opened and compared against OCR bytes.
//! NULL, legacy, malformed and oversized entries pass through to that check.
use super::*;

pub(super) struct Key([u8; 32]);
impl Drop for Key {
    fn drop(&mut self) {
        self.0.fill(0);
        std::hint::black_box(&self.0);
    }
}
#[cfg(windows)]
#[link(name = "bcrypt")]
extern "system" {
    fn BCryptGenRandom(alg: usize, buf: *mut u8, len: u32, flags: u32) -> i32;
    fn BCryptHash(
        alg: usize,
        key: *const u8,
        keylen: u32,
        src: *const u8,
        n: u32,
        dst: *mut u8,
        m: u32,
    ) -> i32;
}
impl Key {
    fn new() -> Res<Self> {
        #[cfg(windows)]
        {
            let mut key = Key([0; 32]);
            // BCRYPT_USE_SYSTEM_PREFERRED_RNG
            if unsafe { BCryptGenRandom(0, key.0.as_mut_ptr(), 32, 2) } < 0 {
                return Err("无法初始化本地候选索引".into());
            }
            Ok(key)
        }
        #[cfg(not(windows))]
        {
            Ok(Key([12; 32]))
        }
    }
    fn hash(&self, a: u32, b: u32) -> Res<[u16; 3]> {
        let pair = [a, b];
        #[cfg(windows)]
        {
            let mut mac = [0u8; 32];
            // Win10+ BCRYPT_HMAC_SHA256_ALG_HANDLE. Pseudo-handle owned by CNG.
            if unsafe {
                BCryptHash(
                    0xb1,
                    self.0.as_ptr(),
                    32,
                    pair.as_ptr().cast(),
                    8,
                    mac.as_mut_ptr(),
                    32,
                )
            } < 0
            {
                return Err("候选索引不可用".into());
            }
            Ok(std::array::from_fn(|n| {
                u16::from_le_bytes([mac[n * 2], mac[n * 2 + 1]])
            }))
        }
        #[cfg(not(windows))]
        {
            // Test-only Linux archive, like its plaintext DPAPI stub.
            use std::hash::{DefaultHasher, Hash, Hasher};
            let mut h = DefaultHasher::new();
            pair.hash(&mut h);
            let code = h.finish();
            Ok(std::array::from_fn(|n| (code >> (n * 16)) as u16))
        }
    }
    fn tokens(text: &str) -> impl Iterator<Item = (u32, u32)> + '_ {
        let mut last = None;
        text.chars().flat_map(move |c| {
            let b = c as u32;
            last.replace(b)
                .map(|a| (a, b))
                .into_iter()
                .chain((!c.is_ascii()).then_some((b, u32::MAX)))
        })
    }
    fn codes(&self, text: &str) -> Res<Vec<[u16; 3]>> {
        Self::tokens(text).map(|(a, b)| self.hash(a, b)).collect()
    }
    fn distinct_codes(&self, text: &str) -> Res<Vec<[u16; 3]>> {
        // A screen full of repeated labels otherwise calls CNG for every
        // occurrence. Keep no cross-frame cache of plaintext tokens.
        if text.len() < 128 {
            return self.codes(text);
        }
        let mut tokens = Self::tokens(text).collect::<Vec<_>>();
        tokens.sort_unstable();
        tokens.dedup();
        tokens.into_iter().map(|(a, b)| self.hash(a, b)).collect()
    }
    fn build(&self, plain: &[u8]) -> Res<Vec<u8>> {
        let text = std::str::from_utf8(plain.split(|v| *v == 255).next().unwrap_or_default())
            .map_err(|e| e.to_string())?;
        if text.len() > 32_768 {
            return Ok(vec![0]);
        }
        let mut codes = self.distinct_codes(&text.to_lowercase())?;
        // Keep the format's original code-level deduplication and sizing.
        codes.sort_unstable();
        codes.dedup();
        let len = codes.len().next_power_of_two().clamp(32, 1024);
        let mut bits = vec![0u8; len];
        for v in codes.iter().flatten() {
            bits[(*v >> 3) as usize & (len - 1)] |= 1 << (*v & 7);
        }
        Ok(bits)
    }
}

pub(super) fn possible(bits: &[u8], codes: &[[u16; 3]]) -> bool {
    let len = bits.len();
    !(32..=1024).contains(&len)
        || !len.is_power_of_two()
        || codes
            .iter()
            .flatten()
            .all(|&v| bits[(v >> 3) as usize & (len - 1)] & (1 << (v & 7)) != 0)
}
pub(super) fn guarded(db: &Db) -> Res<bool> {
    // A missing guard could mean that a legacy writer inserted OCR during
    // an interruption. Treat the whole filter as untrusted and rebuild.
    Ok(db.one(
        "SELECT count(*) FROM sqlite_master WHERE
         (type='table' AND name IN ('memory_v1','memory_key')) OR
         (type='trigger' AND name IN ('memory_add','memory_del','memory_change','memory_repair'))",
        &[],
    )? == 6)
}
pub(super) fn read_key(db: &Db) -> Res<Option<Key>> {
    if !guarded(db)? {
        return Ok(None);
    }
    let mut key = None;
    db.query("SELECT secret FROM memory_key WHERE id=1", &[], |r| {
        let mut plain = crypt(r.bytes(0), false)?;
        let parsed = plain.as_slice().try_into();
        plain.fill(0);
        std::hint::black_box(&plain);
        key = Some(Key(parsed.map_err(|_| "索引密钥损坏")?));
        Ok(())
    })?;
    Ok(key)
}

pub(super) fn prepare(db: &Db) -> Res<Key> {
    // No full OCR scan on upgrade. Triggers also run when a 0.5.3 client
    // writes to this database, including its INSERT OR REPLACE path.
    let mut selected = None;
    db.transaction(|| {
        if let Some(key)=read_key(db)? {
            selected=Some(key);
            return Ok(());
        }
        let mut floors=[0;2];
        for (m, floor) in floors.iter_mut().enumerate(){
            *floor=db.one("SELECT COALESCE(MAX(t),-1) FROM words WHERE m=?", &[m as i64])?.saturating_add(1);
        }
        let key=Key::new()?;
        for stmt in [
            "DROP TRIGGER IF EXISTS memory_add",
            "DROP TRIGGER IF EXISTS memory_del",
            "DROP TRIGGER IF EXISTS memory_change",
            "DROP TABLE IF EXISTS memory_v1",
            "DROP TABLE IF EXISTS memory_key",
            "CREATE TABLE memory_v1(m INTEGER,t INTEGER,bits BLOB, PRIMARY KEY(m,t)) WITHOUT ROWID",
            "CREATE INDEX memory_todo ON memory_v1(m,t) WHERE bits IS NULL",
            "CREATE TABLE memory_key(id INTEGER PRIMARY KEY, floor0 INTEGER, floor1 INTEGER, secret BLOB NOT NULL)",
            "CREATE TRIGGER memory_add AFTER INSERT ON words BEGIN
                INSERT INTO memory_v1 VALUES(NEW.m,NEW.t,NULL)
                ON CONFLICT(m,t) DO UPDATE SET bits=NULL; END",
            "CREATE TRIGGER memory_del AFTER DELETE ON words BEGIN
                DELETE FROM memory_v1 WHERE m=OLD.m AND t=OLD.t; END",
            "CREATE TRIGGER memory_change AFTER UPDATE ON words BEGIN
                DELETE FROM memory_v1 WHERE m=OLD.m AND t=OLD.t AND (OLD.m<>NEW.m OR OLD.t<>NEW.t);
                INSERT INTO memory_v1 VALUES(NEW.m,NEW.t,NULL)
                ON CONFLICT(m,t) DO UPDATE SET bits=NULL; END",
            "CREATE TRIGGER memory_repair AFTER DELETE ON memory_v1
                WHEN EXISTS(SELECT 1 FROM words WHERE m=OLD.m AND t=OLD.t) BEGIN
                INSERT INTO memory_v1 VALUES(OLD.m,OLD.t,NULL); END",
        ] {
            db.exec(stmt,&[])?;
        }
        db.put("INSERT INTO memory_key VALUES(1,?,?,?)",&floors,&crypt(&key.0,true)?)?;
        selected=Some(key);
        Ok(())
    })?;
    selected.ok_or_else(|| "索引初始化失败".into())
}
impl Archive {
    pub(super) fn index_text(&self, m: i64, t: i64, plain: &[u8]) -> Res<()> {
        let Some(key) = &self.memory else {
            return Ok(());
        };
        let bits = key.build(plain)?;
        self.db.put(
            "UPDATE memory_v1 SET bits=?3 WHERE m=?1 AND t=?2 AND bits IS NULL",
            &[m, t],
            &bits,
        )
    }
    pub(super) fn floors(&self) -> Res<[i64; 2]> {
        let mut floors = [i64::MAX; 2];
        if self.memory.is_some() {
            self.db.query(
                "SELECT floor0,floor1 FROM memory_key WHERE id=1",
                &[],
                |r| {
                    floors = [r.n(0), r.n(1)];
                    Ok(())
                },
            )?;
        }
        Ok(floors)
    }
    pub fn memory_state(&self) -> Res<Value> {
        let floor = self.floors()?;
        let pending = self.memory.is_some()
            && self.db.one(
                "SELECT EXISTS(SELECT 1 FROM memory_v1 WHERE bits IS NULL)",
                &[],
            )? != 0;
        Ok(
            json!({"enabled":self.memory.is_some(),"pending":pending||(self.memory.is_some() && floor!=[0;2]),"v":1}),
        )
    }
    // Bounded idle slice. Update filters + coverage watermark atomically.
    // Until this commits, the read path scans any uncovered OCR by key.
    pub fn backfill(&self, limit: usize) -> Res<usize> {
        let Some(key) = &self.memory else {
            return Ok(0);
        };
        if limit == 0 {
            return Ok(0);
        }
        let limit = limit.min(64);
        let mut n = 0;
        if self.memory_state()?["pending"] != true {
            return Ok(0);
        }
        self.db.transaction(|| {
            let floors=self.floors()?;
            for (m,before) in floors.into_iter().enumerate() {
                if n>=limit {break;}
                let remaining=limit-n;
                let mut rows=Vec::new();
                let sql=if before>0 {
                    "SELECT t,body FROM words WHERE m=?1 AND t<?2 ORDER BY t DESC LIMIT ?3"
                }else{
                    "SELECT x.t,w.body FROM memory_v1 x INDEXED BY memory_todo
                     JOIN words w ON x.m=w.m AND x.t=w.t
                     WHERE x.m=?1 AND x.bits IS NULL AND x.t>=?2 ORDER BY x.t DESC LIMIT ?3"
                };
                self.db.query(sql,&[m as i64,before,remaining as i64],|r|{
                    let bits=crypt(r.bytes(1),false).and_then(|b|key.build(&b)).unwrap_or_else(|_|vec![0]);
                    rows.push((r.n(0),bits));
                    Ok(())
                })?;
                for (t,bits) in &rows{
                    self.db.put(
                        "INSERT INTO memory_v1 VALUES(?,?,?) ON CONFLICT(m,t) DO UPDATE SET bits=excluded.bits",
                        &[m as i64,*t],bits)?;
                }
                if before>0{
                    let next=if rows.len()<remaining {0} else {rows.last().unwrap().0};
                    let sql=if m==0 {"UPDATE memory_key SET floor0=? WHERE id=1"}
                            else {"UPDATE memory_key SET floor1=? WHERE id=1"};
                    self.db.exec(sql,&[next])?;
                }
                n+=rows.len();
            }
            Ok(())
        })?;
        Ok(n)
    }
    pub(super) fn codes(&self, q: &str) -> Vec<[u16; 3]> {
        self.memory
            .as_ref()
            .and_then(|k| k.codes(q).ok())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_tokens_build_the_same_bits_as_092() {
        let key = Key::new().unwrap();
        for input in [
            String::new(),
            "A".repeat(127),
            "A".repeat(128),
            "AA bb Z0\n中文 🛰️ İΣ".repeat(120),
            "12041,构建 0005,测试 0001,测试 report\n".repeat(256),
            "aBcDE123  ".repeat(3199),
        ] {
            let text = input.to_lowercase();
            let mut old = Vec::new();
            let mut last = None;
            for c in text.chars() {
                if let Some(a) = last {
                    old.push(key.hash(a, c as u32).unwrap());
                }
                if !c.is_ascii() {
                    old.push(key.hash(c as u32, u32::MAX).unwrap());
                }
                last = Some(c as u32);
            }
            assert_eq!(old, key.codes(&text).unwrap());
            if text.len() >= 128 {
                assert!(key.distinct_codes(&text).unwrap().len() < old.len());
            }
            old.sort_unstable();
            old.dedup();
            let n = old.len().next_power_of_two().clamp(32, 1024);
            let mut expected = vec![0u8; n];
            for v in old.iter().flatten() {
                expected[(*v >> 3) as usize & (n - 1)] |= 1 << (*v & 7);
            }
            let mut bytes = input.into_bytes();
            bytes.extend_from_slice(b"\xffLO1");
            assert_eq!(key.build(&bytes).unwrap(), expected);
        }
        assert_eq!(key.build(&vec![b'X'; 32769]).unwrap(), [0]);
    }
}
