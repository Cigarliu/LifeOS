//! Adversarial fixtures only. No mutation API is compiled into Ask.
use super::*;

impl Archive {
    pub(crate) fn test_break(&self, a: i64, b: i64) -> Res<()> {
        self.db
            .exec("INSERT INTO breaks(a,b,reason) VALUES(?,?,1)", &[a, b])
    }

    pub(crate) fn test_replace_frame(&self) -> Res<()> {
        self.db.exec("DELETE FROM breaks", &[])?;
        self.db
            .exec("DELETE FROM frames WHERE m=0 AND t=2000", &[])?;
        self.db
            .exec("UPDATE frames SET stop=2600 WHERE m=0 AND t=100", &[])
    }

    pub(crate) fn test_dense_frames(&self, start: i64, end: i64, app: i64) -> Res<()> {
        self.db.exec(
            "WITH RECURSIVE ticks(t) AS (VALUES(?1) UNION ALL SELECT t+2 FROM ticks WHERE t<?2)
            INSERT INTO frames SELECT 0,t,t+2,t,?3,128,96,0,1,X'00' FROM ticks",
            &[start, end, app],
        )
    }

    #[cfg(windows)]
    pub(crate) fn test_word_count(&self, from: i64) -> Res<i64> {
        self.db
            .one("SELECT count(*) FROM words WHERE t>=?", &[from])
    }
}
