//! A single user-sealed, bounded policy document. No table until first save.
//! Candidate lookup touches a bounded tail of one screen only.
use super::*;
impl Archive {
    pub(crate) fn watch_write(&self, body: &[u8]) -> Res<()> {
        if body.len() > 256 * 1024 {
            return Err("关注数据超限".into());
        }
        let sealed = crypt(body, true)?;
        self.db.exec("CREATE TABLE IF NOT EXISTS attention_v1(id INTEGER PRIMARY KEY CHECK(id=1),body BLOB NOT NULL)",&[])?;
        self.db.put(
            "INSERT OR REPLACE INTO attention_v1(id,body) VALUES(1,?)",
            &[],
            &sealed,
        )
    }
    pub(crate) fn watch_read(&self) -> Res<Option<Vec<u8>>> {
        if self.db.one(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='attention_v1')",
            &[],
        )? == 0
        {
            return Ok(None);
        }
        let mut out = None;
        self.db.query("SELECT length(body),CASE WHEN length(body)<=524288 THEN body END FROM attention_v1 WHERE id=1",&[],|r|{
       if !(1..=524288).contains(&r.n(0)) {return Err("关注数据过大".into())}
       out=Some(crypt(r.bytes(1),false)?); Ok(())
    })?;
        Ok(out)
    }
    pub(crate) fn watch_text(&self, lane: i64, t: i64) -> Res<Option<String>> {
        let mut text = None;
        self.db.query(
            "SELECT body FROM words WHERE m=? AND t=? AND length(body) BETWEEN 1 AND 1048576",
            &[lane, t],
            |r| {
                let plain = crypt(r.bytes(0), false)?;
                let bytes = plain.split(|b| *b == 0xff).next().unwrap_or_default();
                let s = std::str::from_utf8(bytes).map_err(|_| "文字索引无效")?;
                text = Some(s.chars().take(768).collect());
                Ok(())
            },
        )?;
        Ok(text)
    }
    // Don't jump backwards from a missing, unindexed or excluded latest app
    // to a previous window. At most one immediately preceding context frame.
    pub(crate) fn watch_pair(&self, lane: i64, from: i64, now: i64) -> Res<Vec<ask_read::Frame>> {
        let mut rows = Vec::new();
        self.ask_frames(lane, from..now.saturating_add(1), true, 2, |f| {
            rows.push(f);
            Ok(())
        })?;
        let Some(last) = rows.first() else {
            return Ok(rows);
        };
        if last.stop <= last.start || self.interrupted(last.start, now)? {
            return Ok(vec![]);
        }
        if let Some(prior) = rows.get(1) {
            if prior.app != last.app
                || prior.stop < last.start
                || self.interrupted(prior.start, last.start)?
            {
                rows.pop();
            }
        }
        let mut indexed = Vec::new();
        for row in rows {
            if self.db.one("SELECT EXISTS(SELECT 1 FROM words WHERE m=? AND t=? AND length(body) BETWEEN 1 AND 1048576)",&[lane,row.start])?!=0 {
             indexed.push(row);
         } else if indexed.is_empty(){break;}
        }
        Ok(indexed)
    }
}
#[cfg(test)]
#[test]
fn watch_latest_never_falls_back_across_scope_or_break() {
    let mut a = tests::db();
    tests::frame(&mut a, 0, 1000, 1000, None);
    tests::frame(&mut a, 0, 3000, 3000, None);
    a.annotate(0, 1000, "old").unwrap();
    assert!(a.watch_pair(0, 1, 4000).unwrap().is_empty());
    a.annotate(0, 3000, "new").unwrap();
    assert_eq!(a.watch_pair(0, 1, 4000).unwrap().len(), 2);
    assert_eq!(a.watch_pair(0, 2500, 4000).unwrap().len(), 1);
    assert!(a.watch_pair(1, 1, 4000).unwrap().is_empty());
    assert_eq!(a.watch_text(0, 3000).unwrap().as_deref(), Some("new"));
    a.interruption(3900, 3).unwrap();
    assert!(a.watch_pair(0, 1, 4000).unwrap().is_empty());
}
