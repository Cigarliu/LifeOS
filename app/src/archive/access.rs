//! The ledger is the single authority for a frame's half-open lifetime.
//! Callers hold a snapshot for multi-step reads. Dropping a reader rolls
//! back an unfinished transaction, including a failed decode.
use super::*;

fn interrupted(db: &Db, start: i64, at: i64) -> Res<bool> {
    Ok(db.one(
        "SELECT EXISTS(SELECT 1 FROM breaks
         WHERE a=(SELECT max(a) FROM breaks WHERE a<=?1 AND (b IS NULL OR b>a))
           AND (b IS NULL OR b>?2))",
        &[at, start],
    )? != 0)
}
// A reused integer primary key must not make a deleted app look live.
// Hash only the two sealed rows, without DPAPI-opening icons or titles on
// chat restore. The caller already holds the archive's read snapshot.
pub(super) fn app_identity(db: &Db, app: i64) -> Res<String> {
    use sha2::{Digest, Sha256};
    use std::fmt::Write;
    let mut key = String::with_capacity(64);
    let mut read = |r: &crate::db::Row| {
        let mut h = Sha256::new();
        h.update(app.to_le_bytes());
        for i in 0..=1 {
            let blob = r.bytes(i);
            h.update((blob.len() as u64).to_le_bytes());
            h.update(blob);
        }
        for b in h.finalize().iter() {
            write!(key, "{b:02x}").expect("writing to a String");
        }
        Ok(())
    };
    let sql = "SELECT a.body,t.body FROM apps a LEFT JOIN app_titles t ON t.id=a.id
        WHERE a.id=? AND typeof(a.body)='blob' AND length(a.body) BETWEEN 1 AND 32768
          AND (t.id IS NULL OR (typeof(t.body)='blob' AND length(t.body) BETWEEN 1 AND 4096))";
    if let Err(e) = db.query(sql, &[app], &mut read) {
        // Read-only access to an unmigrated 0.7.1 archive.
        if db.one(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='app_titles')",
            &[],
        )? != 0
        {
            return Err(e);
        }
        db.query(
            "SELECT body,NULL FROM apps WHERE id=? AND typeof(body)='blob' AND length(body) BETWEEN 1 AND 32768",
            &[app],
            &mut read,
        )?;
    }
    Ok(key)
}

pub(crate) fn visible_source(
    db: &Db,
    lane: i64,
    start: i64,
    at: i64,
    expected: Option<&str>,
) -> Res<bool> {
    if !(0..=1).contains(&lane) || start <= 0 || start > at {
        return Ok(false);
    }
    let app = db.one(
        "SELECT CASE WHEN ?4 THEN app ELSE 1 END FROM frames WHERE m=?1 AND t=?2 AND stop>?3
                   AND t=(SELECT max(t) FROM frames WHERE m=?1 AND t<=?3)
                   AND NOT EXISTS(SELECT 1 FROM breaks
                       WHERE a=(SELECT max(a) FROM breaks WHERE a<=?3 AND (b IS NULL OR b>a))
                       AND (b IS NULL OR b>?2))",
        &[lane, start, at, expected.is_some() as i64],
    )?;
    Ok(app > 0
        && match expected {
            Some(key) => !key.is_empty() && app_identity(db, app)? == key,
            None => true,
        })
}

impl Archive {
    pub(crate) fn app_identity(&self, app: i64) -> Res<String> {
        app_identity(&self.db, app)
    }
    pub fn begin_snapshot(&self) -> Res<()> {
        self.db.exec("BEGIN", &[])
    }
    pub fn end_snapshot(&self) -> Res<()> {
        self.db.exec("COMMIT", &[])
    }
    pub fn commit_batch(&self, write: impl FnOnce() -> Res<()>) -> Res<()> {
        self.db.transaction(write)
    }
    pub fn interrupted(&self, start: i64, at: i64) -> Res<bool> {
        interrupted(&self.db, start, at)
    }
    pub fn option(&self, id: i64, fallback: i64) -> Res<i64> {
        self.db.one(
            "SELECT COALESCE((SELECT v FROM options WHERE id=?),?)",
            &[id, fallback],
        )
    }
    pub fn set_option(&self, id: i64, value: i64) -> Res<()> {
        if id == 1 && value == 0 {
            return self.db.exec(
                "INSERT OR REPLACE INTO options(id,v) VALUES(1,0),(9,0)",
                &[],
            );
        }
        self.db
            .exec("INSERT OR REPLACE INTO options VALUES(?,?)", &[id, value])
    }
    pub fn dual_trial_rows(&self) -> Res<i64> {
        if self.db.one("SELECT COUNT(DISTINCT m) FROM frames",&[])?!=2
        || self.db.one("SELECT EXISTS(SELECT 1 FROM frames f JOIN frames p ON p.m=f.m AND p.t=(SELECT MAX(t) FROM frames WHERE m=f.m AND t<f.t) WHERE p.stop<>f.t)",&[])?!=0{
          return Err("两屏入库帧数或相邻区间校验失败".into())
        }
        self.db.one("SELECT COUNT(*) FROM frames", &[])
    }
}

// Keep a bounded pointer to the exact original snippet, not another copy
// of OCR. Only checked, live UI references may be hydrated. Private history
// used to build a model prompt never receives previews.
pub(crate) fn ocr_preview(
    db: &Db,
    link: &serde_json::Value,
    source: Option<&str>,
) -> Option<serde_json::Value> {
    use serde_json::json;
    use sha2::{Digest, Sha256};
    let lane = link["lane"].as_i64()?;
    let start = link["start"].as_i64()?;
    let mut result = None;
    db.query(
        "SELECT body FROM words WHERE m=? AND t=? AND length(body)<=1048576",
        &[lane, start],
        |r| {
            let Ok(raw) = crypt(r.bytes(0), false) else {
                return Ok(());
            };
            let Ok(plain) =
                std::str::from_utf8(raw.split(|b| *b == 0xff).next().unwrap_or_default())
            else {
                return Ok(());
            };
            if let Some(excerpt) = source {
                if let Some(offset) = plain.find(excerpt) {
                    let text: String = excerpt.chars().take(100).collect();
                    result = Some(json!([
                        offset,
                        text.len(),
                        Sha256::digest(text.as_bytes())
                            .iter()
                            .map(|b| format!("{b:02x}"))
                            .collect::<String>()
                    ]));
                }
            } else if let (Some(offset), Some(len)) =
                (link["preview"][0].as_u64(), link["preview"][1].as_u64())
            {
                if offset <= 1048576 && len <= 400 {
                    if let Some(text) = plain.get(offset as usize..(offset + len) as usize) {
                        if link["preview"][2]
                            == Sha256::digest(text.as_bytes())
                                .iter()
                                .map(|b| format!("{b:02x}"))
                                .collect::<String>()
                        {
                            result = Some(json!(text));
                        }
                    }
                }
            }
            Ok(())
        },
    )
    .ok()?;
    result
}
