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
pub(crate) fn visible_source(db: &Db, lane: i64, start: i64, at: i64) -> Res<bool> {
    Ok((0..=1).contains(&lane)
        && start > 0
        && start <= at
        && db.one(
            "SELECT 1 FROM frames WHERE m=?1 AND t=?2 AND stop>?3
                       AND t=(SELECT max(t) FROM frames WHERE m=?1 AND t<=?3)",
            &[lane, start, at],
        )? != 0
        && !interrupted(db, start, at)?)
}

impl Archive {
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
