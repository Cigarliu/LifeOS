//! Replay lookahead reads timestamps only, without opening future payloads.
use super::{Archive, Clip, Res};

impl Archive {
    /// Read up to one timestamp beyond the decoder budget so a delayed
    /// picture can be distinguished from a group that is safe to drain.
    pub(crate) fn following_in_group(&self, lane: i64, c: &Clip, limit: usize) -> Res<Vec<i64>> {
        if !(0..=1).contains(&lane) || limit > 16 {
            return Err("预读范围无效".into());
        }
        let mut following = Vec::with_capacity(limit + 1);
        let mut ended = false;
        self.db.query(
            "SELECT t,g,w,h,hv FROM frames WHERE m=? AND t>? ORDER BY t LIMIT ?",
            &[lane, c.t, (limit + 1) as i64],
            |row| {
                ended |= row.n(1) != c.key;
                if !ended {
                    if row.n(2) != i64::from(c.size.0)
                        || row.n(3) != i64::from(c.size.1)
                        || row.n(4) != i64::from(c.hevc)
                    {
                        return Err("预读画面参数不一致".into());
                    }
                    following.push(row.n(0));
                }
                Ok(())
            },
        )?;
        Ok(following)
    }

    #[cfg(test)]
    pub(crate) fn corrupt_packet_for_test(&self, lane: i64, t: i64) -> Res<()> {
        self.db.exec(
            "UPDATE frames SET payload=x'00' WHERE m=? AND t=?",
            &[lane, t],
        )
    }
}

#[test]
fn lookahead_limits_reads_to_one_group_on_one_lane() {
    use super::Sample;
    let mut db = Archive::open(std::path::Path::new(":memory:")).unwrap();
    let app = db.label("QA".into(), String::new).unwrap();
    for (m, t, key) in [
        (0, 1, 1),
        (1, 2, 2),
        (0, 3, 1),
        (0, 4, 1),
        (0, 5, 1),
        (0, 6, 6),
        (0, 7, 6),
    ] {
        db.store(
            &Sample {
                m,
                t,
                until: t + 1,
                app,
                size: (128, 96),
                hevc: false,
            },
            key,
            None,
            &[1, 2, 3],
        )
        .unwrap();
    }
    let first = db.clip(0, 1).unwrap();
    assert_eq!(db.following_in_group(0, &first, 1).unwrap(), [3, 4]);
    assert_eq!(db.following_in_group(0, &first, 16).unwrap(), [3, 4, 5]);
    db.db
        .exec("UPDATE frames SET hv=1 WHERE m=0 AND t=4", &[])
        .unwrap();
    assert!(db.following_in_group(0, &first, 16).is_err());
}
