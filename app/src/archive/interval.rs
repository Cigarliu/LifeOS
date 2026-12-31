//! A half-open erasure preserves the prefix before the user's start. A predictive
//! tail cannot survive removal of a reference, so preview both lane ends.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Cut {
    pub from: i64,
    pub until: i64,
    pub end: [i64; 2],
    pub frames: i64,
    pub shortened: i64,
    pub stars: i64,
}

impl Archive {
    // The first frame after an interruption can start before the previous
    // packet's nominal stop. A tail must never consume that new keyframe.
    fn packet_end(&self, m: i64, t: i64, stop: i64) -> Res<i64> {
        Ok(self
            .db
            .one(
                "SELECT COALESCE(MIN(t),?3) FROM frames WHERE m=?1 AND t>?2",
                &[m, t, stop],
            )?
            .min(stop)
            .max(t.saturating_add(1)))
    }
    pub(crate) fn preview_cut(&self, from: i64, until: i64) -> Res<Cut> {
        if from <= 0 || until <= from {
            return Err("请检查起止时间".into());
        }
        let mut plan = Cut {
            from,
            until,
            end: [until; 2],
            frames: 0,
            shortened: 0,
            stars: 0,
        };
        for m in 0..2 {
            // An unchanged desktop can span both endpoints. Truncate its
            // visibility, never synthesize an independently decodable image.
            let mut tail = until;
            plan.shortened += self.db.one(
                "SELECT COUNT(*) FROM frames INDEXED BY moments WHERE m=?1 AND t<?2 AND stop>?2",
                &[m, from],
            )?;
            self.db.query(
                "SELECT t,stop FROM frames INDEXED BY moments WHERE m=? AND t<? ORDER BY t DESC LIMIT 1",
                &[m,from],
                |r|{tail=tail.max(self.packet_end(m,r.n(0),r.n(1))?);Ok(())},
            )?;
            self.db.query(
                "SELECT t,stop FROM frames INDEXED BY groups_idx
                 WHERE m=?1 AND g=(SELECT g FROM frames WHERE m=?1 AND t>=?2 AND t<?3 ORDER BY t DESC LIMIT 1)
                 ORDER BY t DESC LIMIT 1",
                &[m,from,until],
                |r|{tail=tail.max(self.packet_end(m,r.n(0),r.n(1))?);Ok(())},
            )?;
            if self.db.one(
                "SELECT EXISTS(SELECT 1 FROM (SELECT g FROM frames WHERE m=?1 AND t>=?3 ORDER BY t LIMIT 1)
                 WHERE g>=?2 AND g<?3)", &[m,from,tail],
            )?!=0{return Err("视频依赖异常，请选择更长的时段".into())}
            plan.end[m as usize] = tail;
            plan.frames += self.db.one(
                "SELECT COUNT(*) FROM frames INDEXED BY moments WHERE m=? AND t>=? AND t<?",
                &[m, from, tail],
            )?;
        }
        plan.stars=self.db.one(
            "SELECT COUNT(*) FROM stars WHERE t>=? AND t<CASE m WHEN 0 THEN ? WHEN 1 THEN ? ELSE ? END",
            &[from,plan.end[0],plan.end[1],plan.end[0].max(plan.end[1])],
        )?;
        Ok(plan)
    }
    pub(crate) fn apply_cut(
        &mut self,
        plan: Cut,
        related: impl FnOnce(&Archive) -> Res<()>,
    ) -> Res<()> {
        self.db.transaction(|| {
            if self.preview_cut(plan.from, plan.until)? != plan {
                return Err("范围已变化，请重新预览".into());
            }
            related(self)?;
            for (lane, end) in plan.end.iter().enumerate() {
                let args = [lane as i64, plan.from, *end];
                self.db.exec(
                    "DELETE FROM stars WHERE m IN (?1,2) AND t>=?2 AND t<?3",
                    &args,
                )?;
                self.db
                    .exec("DELETE FROM frames WHERE m=? AND t>=? AND t<?", &args)?;
                self.db.exec(
                    "UPDATE frames SET stop=?2 WHERE m=?1 AND t<?2 AND stop>?2",
                    &args[..2],
                )?;
            }
            // Existing breaks must continue to suppress held frames elsewhere.
            self.sweep()
        })?;
        self.prune_after = None;
        self.reload()
            .map_err(|_| "历史已删除，应用列表需重启后刷新".to_owned())?;
        // Readers can still own snapshots. Failure to release pages is not a
        // reason to retry an already committed destructive operation.
        let _ = self.db.exec("PRAGMA incremental_vacuum(256)", &[]);
        let _ = self.db.exec("PRAGMA wal_checkpoint(TRUNCATE)", &[]);
        Ok(())
    }
    pub(crate) fn missing_ocr(&self, from: i64, until: i64) -> Res<Vec<(i64, i64)>> {
        if from <= 0 || until <= from {
            return Err("请检查起止时间".into());
        }
        let mut out = vec![];
        for m in 0..2 {
            let mut next = from;
            loop {
                let mut count = 0;
                self.db.query(
                    "SELECT f.t FROM frames f INDEXED BY moments
                     WHERE f.m=?1 AND f.t>=?2 AND f.t<?3
                     AND NOT EXISTS(SELECT 1 FROM words w WHERE w.m=f.m AND w.t=f.t)
                     ORDER BY f.t LIMIT 501",
                    &[m, next, until],
                    |r| {
                        let t = r.n(0);
                        count += 1;
                        next = t + 1;
                        if !self.interrupted(t, t)? {
                            out.push((m, t));
                            if out.len() > 500 {
                                return Err("待补建超过 500 帧，请缩短时间范围".into());
                            }
                        }
                        Ok(())
                    },
                )?;
                if count < 501 {
                    break;
                }
            }
        }
        out.sort_unstable_by_key(|&(m, t)| (t, m));

        out.reverse();
        Ok(out)
    }
    pub(crate) fn write_backfill(&self, m: i64, t: i64, out: &crate::ocr::Output) -> Res<bool> {
        if out.text.is_empty()
            || self.interrupted(t, t)?
            || self.db.one(
                "SELECT EXISTS(SELECT 1 FROM frames WHERE m=?1 AND t=?2)
             AND NOT EXISTS(SELECT 1 FROM words WHERE m=?1 AND t=?2)",
                &[m, t],
            )? == 0
        {
            return Ok(false);
        }
        self.annotate_ocr(m, t, out, false)?;
        Ok(true)
    }
    pub(crate) fn note(&self, m: i64, t: i64) -> Res<String> {
        if !self.live_bookmark(m.min(1), t, m)? {
            return Err("此收藏已失效".into());
        }
        self.raw_note(m, t)
    }
    pub(super) fn raw_note(&self, m: i64, t: i64) -> Res<String> {
        let mut note = String::new();
        if self.db.one(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='star_notes')",
            &[],
        )? != 0
        {
            self.db.query(
                "SELECT body FROM star_notes WHERE m=? AND t=?",
                &[m, t],
                |r| {
                    note =
                        String::from_utf8(crypt(r.bytes(0), false)?).map_err(|_| "备注无法读取")?;
                    Ok(())
                },
            )?;
        }
        Ok(note)
    }
    pub(crate) fn save_note(&self, m: i64, t: i64, text: &str) -> Res<()> {
        if text.encode_utf16().count() > 120 || text.chars().any(char::is_control) {
            return Err("备注过长或包含无效字符".into());
        }
        self.db.transaction(||{
            if !self.live_bookmark(m.min(1),t,m)? {return Err("请先收藏此刻".into())}
            self.db.exec("CREATE TABLE IF NOT EXISTS star_notes(m INTEGER,t INTEGER,body BLOB NOT NULL,PRIMARY KEY(m,t))",&[])?;
            self.db.exec("CREATE TRIGGER IF NOT EXISTS drop_star_note AFTER DELETE ON stars BEGIN DELETE FROM star_notes WHERE m=old.m AND t=old.t; END",&[])?;
            if text.trim().is_empty() {return self.db.exec("DELETE FROM star_notes WHERE m=? AND t=?",&[m,t])}
            self.db.put("INSERT OR REPLACE INTO star_notes VALUES(?,?,?)",&[m,t],&crypt(text.trim().as_bytes(),true)?)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{db, frame};
    #[test]
    fn asymmetric_gops_and_static_tail_do_not_erase_the_next_idr() {
        let mut a = db();
        for t in [1000, 3000, 5000, 7000, 9000] {
            frame(&mut a, 0, t, if t < 7000 { 1000 } else { t }, None);
            a.annotate(0, t, "indexed").unwrap();
        }
        frame(&mut a, 1, 1000, 1000, None);
        a.extend(1, 1000, 9000).unwrap();
        frame(&mut a, 1, 9000, 9000, None);
        a.star(0, 1200, true).unwrap();
        a.star(2, 5100, true).unwrap();
        a.save_note(2, 5100, "private").unwrap();
        a.star(0, 7500, true).unwrap();
        a.star(1, 7500, true).unwrap();
        let p = a.preview_cut(2500, 3500).unwrap();
        assert_eq!(
            (p.end, p.frames, p.shortened, p.stars),
            ([7000, 9000], 2, 2, 2)
        );
        assert!(a.apply_cut(p, |_| Err("aborted".into())).is_err());
        assert_eq!(a.preview_cut(2500, 3500).unwrap(), p);
        a.star(0, 5500, true).unwrap();
        assert!(a.apply_cut(p, |_| Ok(())).is_err());
        let p = a.preview_cut(2500, 3500).unwrap();
        a.apply_cut(p, |_| Ok(())).unwrap();
        for m in 0..2 {
            assert!(a.clip(m, 2499).is_ok());
            assert!(a.clip(m, 2500).is_err());
            assert!(a.clip(m, p.end[m as usize] - 1).is_err());
            let c = a.clip(m, p.end[m as usize]).unwrap();
            a.packets(m, &c, |_, _| Ok(())).unwrap();
        }
        assert_eq!(a.stars().unwrap(), [(0, 7500), (0, 1200)]);
        for (name, n) in [("words", 3), ("memory_v1", 3), ("star_notes", 0)] {
            assert_eq!(
                a.db.one(&format!("SELECT COUNT(*) FROM {name}"), &[])
                    .unwrap(),
                n
            );
        }
    }
    #[test]
    fn real_avc_packets_survive_per_lane_cuts_byte_for_byte() {
        let mut a = db();
        let app = a.label("Sample".into(), String::new).unwrap();
        for m in 0..2 {
            let packets = crate::fixtures::stress_packets(m).unwrap();
            for i in 0..2 * packets.len() {
                let t = 10000 + i as i64 * 2000;
                let index = i % packets.len();
                let key = t - index as i64 * 2000;
                a.store(
                    &crate::archive::Sample {
                        m: m as i64,
                        t,
                        until: t + 2000,
                        app,
                        size: (1920, 1080),
                        hevc: false,
                    },
                    key,
                    None,
                    packets[index],
                )
                .unwrap();
            }
        }
        let plan = a.preview_cut(15200, 18700).unwrap();
        assert_eq!(plan.end, [36000, 32000]);
        a.apply_cut(plan, |_| Ok(())).unwrap();
        for m in 0..2 {
            let packets = crate::fixtures::stress_packets(m).unwrap();
            let end = plan.end[m];
            let m = m as i64;
            assert!(a.clip(m, 15200).is_err());
            assert!(a.clip(m, end - 1).is_err());
            for (at, count) in [
                (15199, 3),
                (end + (packets.len() as i64 - 1) * 2000, packets.len()),
            ] {
                let mut i = 0;
                a.packets(m, &a.clip(m, at).unwrap(), |bytes, final_packet| {
                    assert_eq!(bytes, packets[i]);
                    i += 1;
                    assert_eq!(final_packet, i == count);
                    Ok(())
                })
                .unwrap();
                assert_eq!(i, count);
            }
        }
    }
    #[test]
    fn overlapping_stops_cannot_remove_an_unrelated_keyframe() {
        let mut a = db();
        for (t, key) in [(1000, 1000), (2000, 1000), (2500, 2500), (3100, 2500)] {
            frame(&mut a, 0, t, key, None);
        }
        let p = a.preview_cut(1700, 2300).unwrap();
        assert_eq!((p.frames, p.end[0]), (1, 2500));
        a.apply_cut(p, |_| Ok(())).unwrap();
        assert!(a.clip(0, 2450).is_err());
        let c = a.clip(0, 3200).unwrap();
        assert_eq!(c.key, 2500);
        a.packets(0, &c, |_, _| Ok(())).unwrap();
    }
    #[test]
    fn bounded_backfill_does_not_silently_truncate_or_infer_inside_a_break() {
        let mut a = db();
        for i in 1..=501 {
            let t = i * 2000;
            frame(&mut a, 0, t, t, None);
        }
        assert!(a.missing_ocr(1, 1004000).is_err());
        assert_eq!(a.missing_ocr(1, 1002000).unwrap().len(), 500);
        a.interruption(1002000, 1).unwrap();
        assert!(a.missing_ocr(1002000, 1004000).unwrap().is_empty());
    }
    #[test]
    fn missing_only_and_encrypted_notes_follow_bookmarks() {
        let mut a = db();
        for m in 0..2 {
            for t in [1000, 3000, 5000] {
                frame(&mut a, m, t, t, None)
            }
        }
        a.annotate(0, 3000, "keep").unwrap();
        assert_eq!(
            a.missing_ocr(1000, 5000).unwrap(),
            [(1, 3000), (1, 1000), (0, 1000)]
        );
        assert!(a.preview_cut(5000, 5000).is_err());
        assert!(a.preview_cut(-1, 5000).is_err());
        assert!(a.save_note(0, 1200, "test").is_err());
        a.star(0, 1200, true).unwrap();
        a.save_note(0, 1200, "会议备注").unwrap();
        assert_eq!(a.note(0, 1200).unwrap(), "会议备注");
        #[cfg(windows)]
        a.db.query(
            "SELECT body FROM star_notes WHERE m=0 AND t=1200",
            &[],
            |r| {
                let secret = "会议备注".as_bytes();
                assert!(!r.bytes(0).windows(secret.len()).any(|w| w == secret));
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(
            a.search("会议备注", "star", &serde_json::json!({}))
                .unwrap()[0][1],
            1200
        );
        a.star(0, 1200, false).unwrap();
        assert_eq!(a.raw_note(0, 1200).unwrap(), "");
    }
}
