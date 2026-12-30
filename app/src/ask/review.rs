//! On-demand review. The archive supplies disjoint, aligned pages from one
//! snapshot. No OCR text/pixels are loaded, no raw identities leave the host,
//! and a statistic alone never creates a citation.
use super::*;
use lifeos_core::activity::review::Visibility;
use std::{cmp::Reverse, collections::HashMap, ops::Range};

// Covers one busy day at two-second sampling on both displays. Even an
// all-history query is bounded. Pages also bound the number of distinct apps.
const MAX_PAGES: usize = 96;
const SEGMENTS: usize = 128;
const MAX_APPS: usize = 256;

#[derive(Default)]
struct Group {
    identity: String,
    stats: Visibility,
}

fn coverage(stats: &Visibility, scanned: Range<i64>) -> Value {
    let gap = stats.largest_gap(scanned.clone());
    let width = scanned.end - scanned.start;
    // Round down: incomplete evidence never appears to be 100% coverage.
    json!({
        "recorded_ms":stats.visible_ms,
        "uncovered_ms": width - stats.visible_ms,
        "coverage_pct": (stats.visible_ms as i128 * 10000 / width as i128) as f64 / 100.,
        "largest_gap":gap.map(|g| json!({"from":g.start,"until":g.end}))
    })
}

impl Search {
    pub(super) fn review(
        &self,
        args: &Value,
        bounds: (i64, i64, i64),
        filter: &str,
        stopped: impl Fn() -> bool,
    ) -> Res<Value> {
        self.review_pages(args, bounds, filter, stopped, MAX_PAGES)
    }

    pub(super) fn review_pages(
        &self,
        args: &Value,
        (lo, hi, lane): (i64, i64, i64),
        filter: &str,
        stopped: impl Fn() -> bool,
        max_pages: usize,
    ) -> Res<Value> {
        let db = Archive::cursor_snapshot(&self.path)?;
        let mut until = hi;
        let mut all = Visibility::default();
        let mut screens = [Visibility::default(), Visibility::default()];
        let mut groups = HashMap::<i64, Group>::new();
        let mut checks = Vec::new();
        for _ in 0..max_pages {
            let page = db.activity_page(lane, lo..until, 1024, SEGMENTS, &stopped)?;
            for s in &page.segments {
                if stopped() {
                    return Err("已停止检索".into());
                }
                all.add(*s)?;
                screens[s.screen as usize].add(*s)?;
                let group = groups.entry(s.app).or_default();
                group.stats.add(*s)?;
                // Preserve the same expiry semantics as list_activities.
                // Once over the guard budget, keep the local answer only.
                if checks.first() != Some(&Value::Null) {
                    if group.identity.is_empty() {
                        group.identity = db.app_identity(s.app)?;
                    }
                    let key = page.activity_key(s, &group.identity);
                    let check = if key.is_empty() {
                        Value::Null
                    } else {
                        json!([s.screen, s.start, s.stop, s.frames, key])
                    };
                    activities::merge(&mut checks, [check]);
                }
            }
            let next = page.before.unwrap_or(lo);
            if next >= until {
                return Err("活动分页未推进".into());
            }
            until = next;
            if until == lo || groups.len() > MAX_APPS - SEGMENTS {
                break;
            }
        }
        if stopped() || until == hi {
            return Err("已停止检索".into());
        }
        let mut ordered: Vec<_> = groups.into_iter().collect();
        ordered.sort_unstable_by_key(|(id, g)| (Reverse(g.stats.visible_ms), *id));
        let mut items = vec![];
        let mut omitted = 0;
        let mut unidentified = false;
        for (id, g) in ordered {
            if stopped() {
                return Err("已停止检索".into());
            }
            let (raw, title) = db.activity_app(id)?;
            let name = foreground::label(&raw);
            let product = title.as_deref().map(foreground::label).unwrap_or_default();
            if name.is_empty() && product.is_empty() {
                unidentified = true;
                continue;
            }
            if !filter.is_empty()
                && !name.to_lowercase().contains(filter)
                && !product.to_lowercase().contains(filter)
            {
                continue;
            }
            if items.len() >= self.discovery.limit().min(12) {
                omitted += 1;
                continue;
            }
            let peak = g.stats.longest.ok_or("无效的活动区间")?;
            let s = peak.sample;
            // Only [from,until) is a single-screen interval. The aggregate
            // longest span is not a claim about where to find a source.
            items.push(json!({
                "app":name,"product":product,"visible_ms":g.stats.visible_ms,
                "runs":g.stats.runs,"same_app_overlap_ms":(lane==-1).then_some(g.stats.overlap_ms),
                "longest":{"from":peak.start,"until":peak.stop,"ms":peak.duration()},
                "from":s.start,"until":s.stop,"screen":s.screen+1,"at":s.representative,
                "time":Local::label(s.representative),"has_index":s.ocr_frames!=0
            }));
        }
        db.end_snapshot()?;
        if stopped() {
            return Err("已停止检索".into());
        }
        let mut guards = self
            .discovery
            .activity_guards
            .lock()
            .map_err(|_| "活动已中止")?;
        activities::merge(&mut guards, checks);
        drop(guards);
        let scanned = until..hi;
        let per_screen: Vec<_> = screens
            .iter()
            .enumerate()
            .filter(|(i, _)| lane == -1 || lane == *i as i64)
            .map(|(i, v)| {
                let mut out = coverage(v, scanned.clone());
                out["screen"] = json!(i + 1);
                out
            })
            .collect();
        let resume = (until > lo).then(|| {
            let mut obj = args.clone();
            obj["from"] = json!(lo);
            obj["until"] = json!(until);
            obj
        });
        self.completed.fetch_add(1, Ordering::Relaxed);
        Ok(json!({
            "from":lo,"until":hi,"scanned_from":until,
            "partial":resume.is_some(),"resume":resume,
            "coverage":self.scope.coverage(lo,hi,args,&items),
            "any_screen":coverage(&all,scanned),"screens":per_screen,
            "both_screens_ms":(lane==-1).then_some(all.overlap_ms),
            "items":items,"omitted_apps":omitted,"unidentified":unidentified,
            "note":"仅统计已扫描区间，覆盖率按全部应用计算。visible_ms 已按同一应用跨屏去重，longest 是最长连续可见区间，可能跨屏。各应用可能同时可见，不可相加推断工时。仅用 at 和 screen 复查代表帧后引用。缺口、未列应用或未扫描时段不能证明没有活动。"
        }))
    }
}
