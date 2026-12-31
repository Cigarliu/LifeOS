//! Read-only SQLite operations for Ask. Covering-index probes never fetch
//! pixels, paths, icons or OCR payloads. The caller supplies the authorized
//! screen and half-open time bounds and owns the read transaction.
use super::*;
mod external;

#[cfg(test)]
pub(crate) mod fixture;

pub(crate) struct Frame {
    pub start: i64,
    pub stop: i64,
    pub app: i64,
}

impl Archive {
    pub(crate) fn ask_app(&self, id: i64) -> Option<&str> {
        self.apps.get(&id).map(|a| a.0.trim())
    }

    pub(crate) fn ask_matching_apps(&self, query: &str) -> std::collections::HashSet<i64> {
        self.apps
            .iter()
            .filter(|(id, _)| self.matches_app(**id, query))
            .map(|(&id, _)| id)
            .collect()
    }

    pub(crate) fn ask_lower(&self, lane: i64, from: i64) -> Res<i64> {
        self.lower(lane, from)
    }

    pub(crate) fn ask_frames(
        &self,
        lane: i64,
        range: std::ops::Range<i64>,
        backward: bool,
        batch: usize,
        mut visit: impl FnMut(Frame) -> Res<()>,
    ) -> Res<()> {
        let sql = if backward {
            "SELECT t,stop,app FROM frames INDEXED BY moments WHERE m=? AND t>=? AND t<? ORDER BY t DESC LIMIT ?"
        } else {
            "SELECT t,stop,app FROM frames INDEXED BY moments WHERE m=? AND t>=? AND t<? ORDER BY t LIMIT ?"
        };
        self.db.query(
            sql,
            &[lane, range.start, range.end, batch.min(128) as i64],
            |row| {
                visit(Frame {
                    start: row.n(0),
                    stop: row.n(1),
                    app: row.n(2),
                })
            },
        )
    }

    // A retained image cannot survive an interruption. Ignore zero-length
    // markers even when one immediately precedes the target.
    pub(crate) fn ask_stop(&self, t: i64, stop: i64) -> Res<i64> {
        if self.interrupted(t, t)? {
            return Ok(t);
        }
        self.db.one(
            "SELECT COALESCE(min(a),?2) FROM breaks WHERE a>?1 AND a<?2 AND (b IS NULL OR b>a)",
            &[t, stop],
        )
    }

    pub(crate) fn cursor_snapshot(path: &Path) -> Res<Self> {
        let db = Self::media_reader(path)?;
        db.begin_snapshot()?;
        Ok(db)
    }
    pub(crate) fn ask_frame_at(&self, lane: i64, at: i64) -> Res<(Frame, String, Option<String>)> {
        if !(0..=1).contains(&lane) || at < 0 {
            return Err("时间或屏幕无效".into());
        }
        let mut frame = None;
        self.ask_frames(lane, 0..at.saturating_add(1), true, 1, |row| {
            if at < row.stop {
                frame = Some(row);
            }
            Ok(())
        })?;
        let row = frame.ok_or("此刻没有画面")?;
        if self.interrupted(row.start, at)? {
            return Err("此刻有录制中断".into());
        }
        if let Some(name) = self.ask_app(row.app) {
            return Ok((
                Frame {
                    start: row.start,
                    stop: row.stop,
                    app: row.app,
                },
                name.into(),
                self.product_title(row.app).map(str::to_owned),
            ));
        }
        // A cursor-only snapshot never opens the entire icon catalog.
        let mut name = None;
        self.db
            .query("SELECT body FROM apps WHERE id=?", &[row.app], |r| {
                let pair: (String, String) = serde_json::from_slice(&crypt(r.bytes(0), false)?)
                    .map_err(|_| "无效的应用信息")?;
                name = Some(pair.0);
                Ok(())
            })?;
        let mut title = None;
        let _ = self
            .db
            .query("SELECT body FROM app_titles WHERE id=?", &[row.app], |r| {
                title = crypt(r.bytes(0), false)
                    .ok()
                    .and_then(|x| String::from_utf8(x).ok())
                    .filter(|v| v.len() <= 480);
                Ok(())
            });
        Ok((row, name.ok_or("应用记录不存在")?, title))
    }

    // One statement per screen. Clip to the first non-empty interruption,
    // including legacy frames whose stored stop passed a recording pause.
    // Return empty intervals too, so callers bound work by *scanned* rows.
    pub(crate) fn ask_recent(
        &self,
        lane: i64,
        from: i64,
        until: i64,
        limit: usize,
        mut visit: impl FnMut(Frame, bool) -> Res<()>,
    ) -> Res<()> {
        const RECENT: &str = "
            SELECT max(f.t,?4),
                CASE WHEN EXISTS(SELECT 1 FROM breaks
                    WHERE a=(SELECT max(a) FROM breaks WHERE a<=f.t AND (b IS NULL OR b>a))
                    AND (b IS NULL OR b>f.t)) THEN f.t
                ELSE min(f.stop,COALESCE((
                    SELECT min(a) FROM breaks WHERE a>f.t AND a<min(f.stop,?3)
                    AND (b IS NULL OR b>a)),?3)) END,
                f.app, EXISTS(SELECT 1 FROM words w WHERE w.m=f.m AND w.t=f.t)
            FROM frames AS f INDEXED BY moments
            WHERE m=?1 AND t>=?2 AND t<?3 ORDER BY t DESC LIMIT ?5";
        let min = self.lower(lane, from)?;
        self.db.query(
            RECENT,
            &[lane, min, until, from, limit.min(2049) as i64],
            |row| {
                visit(
                    Frame {
                        start: row.n(0),
                        stop: row.n(1),
                        app: row.n(2),
                    },
                    row.n(3) != 0,
                )
            },
        )
    }
}
