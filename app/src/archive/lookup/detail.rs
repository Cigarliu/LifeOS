//! Bounded on-demand OCR. No pixels, whole-screen payloads or decrypted cache.
//! The physical start and screen come from a checked frame on this snapshot.
use super::*;

impl Archive {
    pub(crate) fn ask_detail(
        &self,
        lane: i64,
        start: i64,
        query: &str,
        offset: Option<usize>,
    ) -> Res<Value> {
        let mut page = json!({"status":"unindexed","text":"","marks":[],"offset":0});
        self.db.query(
            "SELECT body FROM words WHERE m=? AND t=?",
            &[lane, start],
            |r| {
                let Ok(body) = crypt(r.bytes(0), false) else {
                    page["status"] = json!("unavailable");
                    return Ok(());
                };
                let plain = body.split(|&b| b == 0xff).next().unwrap_or_default();
                let Ok(text) = std::str::from_utf8(plain) else {
                    page["status"] = json!("unavailable");
                    return Ok(());
                };
                let term = query.trim().to_lowercase();
                let (focus, marks) = if term.is_empty() {
                    (0, vec![])
                } else {
                    let fold = term.chars().any(char::is_lowercase);
                    let (_, marks) =
                        locate(&body, lane, &term, fold).ok_or("来源已变化，请重新检索")?;
                    let lower = fold.then(|| text.to_lowercase());
                    let pos = lower
                        .as_deref()
                        .unwrap_or(text)
                        .find(&term)
                        .ok_or("来源已变化，请重新检索")?;
                    // Offsets are original Unicode scalars. A lowercased character
                    // may span several bytes or even several Unicode scalars.
                    let mut consumed = 0;
                    let focus = text
                        .chars()
                        .take_while(|ch| {
                            consumed += folded_bytes(*ch, fold);
                            consumed <= pos
                        })
                        .count();
                    (focus, marks)
                };
                let base = offset.unwrap_or_else(|| focus.saturating_sub(96));
                let mut chars = text.chars().skip(base);
                let excerpt: String = chars.by_ref().take(384).collect();
                let end = base + excerpt.chars().count();
                let contains_hit = !term.is_empty() && base <= focus && focus < end;
                page = json!({"status":if text.is_empty() {"empty"}else{"available"},
                  "text":excerpt, "offset":base,
                  "marks":if contains_hit {marks}else{vec![]}});
                if chars.next().is_some() {
                    page["next_offset"] = json!(end);
                }
                Ok(())
            },
        )?;
        if (!query.is_empty() && page["status"] != "available")
            || offset.is_some_and(|n| n > 0 && page["text"] == "")
        {
            return Err("该段文字不可用，请核对来源和偏移量".into());
        }
        Ok(page)
    }
    // A malformed overlapping recording must never extend a held frame
    // across a newer frame, even when the newer one was interrupted.
    pub(crate) fn ask_visible_until(&self, lane: i64, start: i64, stop: i64) -> Res<i64> {
        let end=self.db.one("SELECT COALESCE((SELECT t FROM frames INDEXED BY moments WHERE m=?1 AND t>?2 AND t<?3 ORDER BY t LIMIT 1),?3)", &[lane,start,stop])?;
        self.ask_stop(start, end)
    }
}

impl Archive {
    // Bounded newest-first probe. Neither the index bytes nor plaintext leave
    // this scan. A change in index bits is a lead, not proof of a pixel change.
    pub(crate) fn ask_changes(
        &self,
        lane: i64,
        time: std::ops::Range<i64>,
        cancel: &dyn Fn() -> bool,
        mut visit: impl FnMut(super::super::ask_read::Frame, &'static str),
    ) -> Res<Option<i64>> {
        use super::super::{activity, ask_read::Frame};
        let mut upper = time.end;
        let mut breaks = Breaks::default();
        let sql = activity::activity_sql(&self.db)?;
        let mut newer: Option<(Frame, bool)> = None;
        let mut last = Vec::new();
        let mut scanned = 0;
        let mut before = None;
        let low = self.lower(lane, time.start)?;
        self.db.query(&sql, &[lane, low, upper, 1025], |r| {
            if cancel() {
                return Err("已停止检索".into());
            }
            if scanned == 1024 {
                before = (upper > time.start).then_some(upper);
                return Ok(());
            }
            scanned += 1;
            let start = r.n(0);
            let stop = breaks.stop(&self.db, start, upper.min(r.n(1)))?;
            upper = start;
            if start.max(time.start) >= stop {
                return Ok(());
            }
            let app = r.n(2);
            let indexed = r.n(3) != 0;
            let bits = activity::evidence(r);
            if let Some((frame, was_indexed)) = newer.take() {
                let reason = if frame.start != stop {
                    "after_gap"
                } else if frame.app != app {
                    "app"
                } else if was_indexed != indexed {
                    "index_coverage"
                } else if !last.is_empty() && !bits.is_empty() && last != bits {
                    "text_index"
                } else {
                    "record"
                };
                visit(frame, reason);
            }
            last.clear();
            last.extend_from_slice(bits);
            newer = Some((Frame { start, stop, app }, indexed));
            Ok(())
        })?;
        if let Some((frame, _)) = newer {
            visit(frame, "record");
        }
        Ok(before)
    }
}
