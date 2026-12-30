//! Ask filters bookmark instants, not the physical starts of held frames.
//! An explicitly single-screen lookup never inspects a dual bookmark.
use super::{Breaks, BOOKMARKS};
use crate::archive::{crypt, locate, Archive};
use lifeos::Res;
use serde_json::{json, Value};

impl Archive {
    // Called both on discovery and on final citation. Reuse the timeline's
    // visibility checks for both pictures of the originally selected pair.
    pub(crate) fn live_bookmark(&self, lane: i64, at: i64, bookmark: i64) -> Res<bool> {
        if !(0..=1).contains(&lane)
            || (bookmark != 2 && bookmark != lane)
            || at < 0
            || at == i64::MAX
        {
            return Ok(false);
        }
        let mut valid = false;
        self.db
            .query(BOOKMARKS, &[at, bookmark + 1, at, at + 1, 1], |r| {
                valid = r.n(0) == bookmark && Breaks::default().bookmark(&self.db, r)?;
                Ok(())
            })?;
        Ok(valid)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn ask_bookmarks(
        &self,
        term: &str,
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
            || term.len() > 4096
            || app.len() > 512
        {
            return Err("无效的检索范围".into());
        }
        let q = term.trim().to_lowercase();
        let fold = q.chars().any(char::is_lowercase);
        let mut cursor = before.unwrap_or([until; 2]).map(|t| t.clamp(from, until));
        if lane >= 0 {
            cursor[1 - lane as usize] = from;
        }
        // Up to two bookmark kinds can share (lane, at). Group those before
        // slicing pages, preferring a single-display star if it exists.
        let mut keys = vec![];
        for (m, end) in cursor.iter().copied().enumerate() {
            if end <= from {
                continue;
            }
            for kind in [m as i64, 2] {
                if kind == 2 && lane >= 0 {
                    continue;
                }
                self.db.query(
                    "SELECT t FROM stars WHERE m=?1 AND t>=?2 AND t<?3 ORDER BY t DESC LIMIT 129",
                    &[kind, from, end],
                    |r| {
                        keys.push((r.n(0), m, kind));
                        Ok(())
                    },
                )?;
            }
        }
        keys.sort_unstable_by_key(|&(at, m, k)| (std::cmp::Reverse(at), std::cmp::Reverse(m), k));
        keys.dedup_by_key(|row| (row.0, row.1));
        let mut items = Vec::new();
        let mut next = None;
        for (i, (at, m, bookmark)) in keys.into_iter().enumerate() {
            if cancel() {
                return Err("已停止检索".into());
            }
            if i == 128 || items.len() == limit.min(60) {
                next = Some(cursor);
                break;
            }
            cursor[m] = at;
            let lane = m as i64;
            if !self.live_bookmark(lane, at, bookmark)? {
                continue;
            }
            let (frame, _, _) = self.ask_frame_at(lane, at)?;
            if !self.matches_app(frame.app, app) {
                continue;
            }
            let mut row = if q.is_empty() {
                self.moment(lane, at)?
            } else {
                // Keep the original line and highlights, even far beyond
                // the optional preview. Do not return unrelated OCR.
                let mut hit = None;
                self.db.query("SELECT body FROM words WHERE m=? AND t=? AND length(body) BETWEEN 1 AND 1048576",
                    &[lane,frame.start],|r|{
                        hit=locate(&crypt(r.bytes(0),false)?,lane,&q,fold);
                        Ok(())
                    })?;
                let Some((line, marks)) = hit else { continue };
                json!({"id":format!("{}:{}",lane,frame.start),"m":lane,"t":frame.start,
                    "app":self.ask_app(frame.app),"product":self.product_title(frame.app),
                    "text":line,"marks":marks,"count":1})
            };
            row["stop"] = json!(self.ask_stop(frame.start, frame.stop)?.min(until));
            row["at"] = json!(at);
            row["oldest"] = json!(at);
            row["bookmark"] = json!(bookmark);
            items.push(row);
        }
        if cancel() {
            return Err("已停止检索".into());
        }
        Ok(json!({"items":items,"next":next}))
    }
}

#[cfg(test)]
mod tests {
    use crate::archive::tests::{db, frame};

    #[test]
    fn bookmark_query_honors_moment_grant_ties_and_deletion() {
        let mut a = db();
        for m in [0, 1] {
            frame(&mut a, m, 1000, 1000, None);
            a.annotate(
                m,
                1000,
                if m == 0 {
                    "Needle 主屏"
                } else {
                    "Needle 副屏"
                },
            )
            .unwrap();
        }
        for (m, t) in [
            (2, 1100),
            (0, 1150),
            (2, 1250),
            (2, 1300),
            (1, 1300),
            (1, 1400),
        ] {
            a.star(m, t, true).unwrap();
        }
        let find = |lane, limit, before| {
            a.ask_bookmarks("needle", "", lane, 1150, 1400, before, limit, || false)
                .unwrap()
        };
        let first = find(0, 10, None);
        assert_eq!(first["items"].as_array().unwrap().len(), 1);
        assert_eq!(first["items"][0]["at"], 1150);
        assert_eq!(first["items"][0]["t"], 1000);
        assert!(!first.to_string().contains("副屏"));
        let mut before = None;
        let mut actual = vec![];
        for _ in 0..8 {
            let page = find(-1, 1, before);
            if let Some(row) = page["items"].as_array().unwrap().first() {
                actual.push((row["m"].as_i64().unwrap(), row["at"].as_i64().unwrap()));
            }
            before = serde_json::from_value(page["next"].clone()).unwrap();
            if before.is_none() {
                break;
            }
        }
        assert_eq!(
            actual,
            [(1, 1300), (0, 1300), (1, 1250), (0, 1250), (0, 1150)]
        );
        assert!(a.live_bookmark(0, 1250, 2).unwrap());
        a.star(2, 1250, false).unwrap();
        assert!(!a.live_bookmark(0, 1250, 2).unwrap());
        assert!(a
            .ask_bookmarks("", "", 1, 1000, 1400, None, 10, || true)
            .is_err());
        a.test_break(1270, 1280).unwrap();
        assert!(!a.live_bookmark(0, 1300, 2).unwrap());
        assert!(a
            .ask_bookmarks("", "", -1, 1200, 1500, None, 10, || false)
            .unwrap()["items"]
            .as_array()
            .unwrap()
            .is_empty());
    }
}
