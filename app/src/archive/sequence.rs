//! Two bounded seeks on one screen. Never skip a missing, interrupted or
//! filtered record to make an apparent transition across unavailable time.
use super::{Archive, Res};
use std::ops::Range;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Step {
    pub key: i64, // Unclipped key for local verification only.
    pub from: i64,
    pub until: i64,
    pub at: i64,
    pub app: i64,
    pub role: &'static str,
}

pub(crate) const NOTE: &str = "同屏相邻记录，边界已按授权裁切。missing 表示无可用相邻证据。采样间隔内可能另有操作。前台切换和重绘只作线索，不能证明点击、命令、完成或因果。";
pub(crate) fn missing(items: &[serde_json::Value]) -> Vec<&'static str> {
    ["before", "center", "after"]
        .into_iter()
        .filter(|&part| !items.iter().any(|item| item["role"] == part))
        .collect()
}

impl Archive {
    pub(crate) fn operation_sequence(
        &self,
        lane: i64,
        range: Range<i64>,
        at: i64,
        mut allow: impl FnMut(i64) -> Res<bool>,
    ) -> Res<Vec<Step>> {
        if !(0..=1).contains(&lane) || range.start < 0 || !range.contains(&at) {
            return Err("操作经过需要指定授权范围内的时刻和单个屏幕".into());
        }
        // Keep one extra guard on each edge. Even a corrupt overlapping
        // sample must not inherit its neighbor's contents or identity.
        let mut left = Vec::with_capacity(3);
        let mut right = Vec::with_capacity(2);
        self.ask_frames(lane, 0..at + 1, true, 3, |r| {
            left.push(r);
            Ok(())
        })?;
        self.ask_frames(lane, at + 1..range.end, false, 2, |r| {
            right.push(r);
            Ok(())
        })?;
        let mut out = Vec::with_capacity(3);
        let Some(center) = left.first() else {
            return Ok(out);
        };
        let project = |f: &super::ask_read::Frame, role: &'static str| -> Res<Step> {
            let from = f.start.max(range.start);
            Ok(Step {
                key: f.start,
                from,
                until: self.ask_stop(f.start, f.stop.min(range.end))?,
                at: if role == "center" { at } else { from },
                app: f.app,
                role,
            })
        };
        let c = project(center, "center")?;
        if !(c.from..c.until).contains(&at)
            || left.get(1).is_some_and(|r| r.stop > c.from)
            || right.first().is_some_and(|r| r.start < c.until)
            || !allow(c.app)?
        {
            return Ok(out);
        }
        if let Some(f) = left.get(1).filter(|_| c.from > range.start) {
            let p = project(f, "before")?;
            if p.from < p.until
                && p.until == c.from
                && !left.get(2).is_some_and(|r| r.stop > p.from)
                && allow(p.app)?
            {
                out.push(p);
            }
        }
        out.push(c);
        if let Some(f) = right.first().filter(|r| r.start == c.until) {
            let n = project(f, "after")?;
            if n.from < n.until && !right.get(1).is_some_and(|r| r.start < n.until) && allow(n.app)?
            {
                out.push(n);
            }
        }
        Ok(out)
    }
}
