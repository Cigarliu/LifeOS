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

// A short projection for clients with small context windows. Every string
// stays in a data field. In particular, never interpolate an app into a
// system message, or attach an event outside its owning half-open interval.
pub(crate) fn digest(items: &[serde_json::Value], clues: &serde_json::Value) -> serde_json::Value {
    use serde_json::{json, Value};
    let mut frames = Vec::new();
    for item in items {
        let label = match item["role"].as_str() {
            Some("before") => "前一帧",
            Some("center") => "中心画面",
            Some("after") => "后一帧",
            _ => continue,
        };
        let mut row = json!({"位置":label,"应用":item["app"],"来源":item["id"]});
        if let (Some(start), Some(end), Some(events)) = (
            item["from"].as_i64(),
            item["until"].as_i64(),
            clues["foreground"].as_array(),
        ) {
            let switches: Vec<_> = events
                .iter()
                .filter(|e| {
                    e["at"].as_i64().is_some_and(|t| (start..end).contains(&t))
                        && e["app"].is_string()
                })
                .map(|e| &e["app"])
                .collect();
            if !switches.is_empty() {
                row["期间前台切换（从早到晚）"] = json!(switches);
            }
        }
        frames.push(row);
    }
    let mut out =
        json!({"屏幕":items.first().map(|item| &item["screen"]), "相邻画面（从早到晚）":frames});
    if clues["partial"] == true {
        out["线索有缺失"] = Value::Bool(true);
    }
    out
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
