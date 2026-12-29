//! Sparse, scope-bound timeline exploration. Read only the covering index
//! and application labels. The separate image tools authorize pixel access.
use super::*;
use std::collections::HashSet;

pub(super) struct SampleTimeline(pub(super) Search);

#[derive(Clone, Copy)]
struct Frame {
    lane: i64,
    t: i64, // Unclipped key, kept local for live verification.
    start: i64,
    stop: i64,
    app: i64,
}
impl Frame {
    fn distance(self, at: i64) -> u64 {
        at.abs_diff(at.clamp(self.start, self.stop - 1))
    }
}

struct Probe<'a> {
    db: &'a Archive,
    lo: i64,
    hi: i64,
    lane: i64,
    apps: HashSet<i64>,
    cancel: &'a dyn Fn() -> bool,
    rows: Vec<Frame>,
    partial: bool,
    resume: Vec<Value>,
}

impl Probe<'_> {
    // Two small seeks per display and sample point, even for multi-year
    // histories. There's no app-leading index in legacy databases. Bound
    // sparse app probes and explicitly report any unsearched remainder.
    fn seek(&mut self, at: i64, backward: bool, count: usize, edge: bool) -> Res<()> {
        let sql = if backward {
            "SELECT t,stop,app FROM frames INDEXED BY moments WHERE m=? AND t>=? AND t<? ORDER BY t DESC LIMIT ?"
        } else {
            "SELECT t,stop,app FROM frames INDEXED BY moments WHERE m=? AND t>=? AND t<? ORDER BY t LIMIT ?"
        };
        for lane in 0..2 {
            if self.lane >= 0 && self.lane != lane {
                continue;
            }
            // The last interval starting *before* lo can still be visible.
            let mut min = if backward || at == self.lo {
                self.db.db.one(
                    "SELECT COALESCE((SELECT t FROM frames INDEXED BY moments
                        WHERE m=?1 AND t<=?2 ORDER BY t DESC LIMIT 1),?2)",
                    &[lane, self.lo],
                )?
            } else {
                at
            };
            let mut max = if backward { at + 1 } else { self.hi };
            let mut matched = 0;
            let mut scanned = 0;
            let budget = if edge { 8192 } else { 1024 };
            while min < max && matched < count {
                if (self.cancel)() {
                    return Err("已停止浏览".into());
                }
                let batch = if self.apps.len() == self.db.apps.len() {
                    count + 1
                } else {
                    128
                };
                let mut read = 0;
                self.db
                    .db
                    .query(sql, &[lane, min, max, batch as i64], |r| {
                        if matched >= count {
                            return Ok(());
                        }
                        let (t, app) = (r.n(0), r.n(2));
                        read += 1;
                        if backward {
                            max = t
                        } else {
                            min = t + 1
                        }
                        if !self.apps.contains(&app) || t < 0 {
                            return Ok(());
                        }
                        let start = t.max(self.lo);
                        let mut stop = r.n(1).min(self.hi);
                        if start >= stop {
                            return Ok(());
                        }
                        // Don't carry a held picture through an interruption,
                        // even if a legacy frame has an untrimmed end time.
                        const BREAKS: &str = "SELECT a,COALESCE(b,?3) FROM breaks
                        WHERE a=(SELECT max(a) FROM breaks WHERE a<=?1)
                        OR a=(SELECT min(a) FROM breaks WHERE a>?1 AND a<?2 AND (b IS NULL OR b>a))";
                        self.db.db.query(BREAKS, &[t, stop, self.hi], |b| {
                            if b.n(1) > b.n(0) && b.n(1) > t {
                                stop = stop.min(b.n(0));
                            }
                            Ok(())
                        })?;
                        if start >= stop {
                            return Ok(());
                        }
                        if !self.rows.iter().any(|row| row.lane == lane && row.t == t) {
                            self.rows.push(Frame {
                                lane,
                                t,
                                start,
                                stop,
                                app,
                            });
                        }
                        matched += 1;
                        Ok(())
                    })?;
                scanned += read;
                if read < batch || matched >= count {
                    break;
                }
                if scanned >= budget && min < max {
                    self.partial = true;
                    if edge {
                        self.resume.push(if backward {
                            json!({"screen":lane+1,"until":max})
                        } else {
                            json!({"screen":lane+1,"from":min})
                        });
                    }
                    break;
                }
            }
        }
        Ok(())
    }

    fn choose(&mut self, strategy: &str, at: i64, count: usize) -> Res<Vec<Frame>> {
        if self.apps.is_empty() {
            return Ok(vec![]);
        }
        if strategy == "around" {
            self.seek(at, true, count, true)?;
            self.seek(at + 1, false, count, true)?;
            self.rows.sort_by_key(|r| (r.distance(at), r.start, r.lane));
        } else if strategy == "latest" {
            self.seek(self.hi - 1, true, count, true)?;
            self.rows.sort_by_key(|r| {
                (
                    std::cmp::Reverse(r.stop),
                    std::cmp::Reverse(r.start),
                    r.lane,
                )
            });
        } else if strategy == "earliest" {
            self.seek(self.lo, false, count, true)?;
            self.rows.sort_by_key(|r| (r.start, r.lane));
        } else {
            self.seek(self.lo, false, count, true)?;
            self.seek(self.hi - 1, true, count, true)?;
            let mut first = self.rows.iter().map(|r| r.start).min().unwrap_or(self.lo);
            let mut last = self
                .rows
                .iter()
                .map(|r| r.stop - 1)
                .max()
                .unwrap_or(self.hi - 1);
            if self.partial {
                // Missing either edge is not proof that the range was empty.
                first = self.lo;
                last = self.hi - 1;
            }
            let point = |i: usize, n: usize| {
                if n == 1 {
                    first + (last - first) / 2
                } else {
                    first + (((last - first) as i128 * i as i128) / (n - 1) as i128) as i64
                }
            };
            let diverse = strategy == "diverse";
            let n = if diverse { count * 2 + 1 } else { count };
            for i in 0..n {
                let p = point(i, n);
                self.seek(p, true, 1, false)?;
                self.seek(p + 1, false, 1, false)?;
            }
            let mut picked = Vec::<Frame>::new();
            for i in 0..count {
                let p = point(i, count);
                let Some((index, _)) = self.rows.iter().enumerate().min_by_key(|(_, row)| {
                    let repeated = diverse
                        && picked
                            .iter()
                            .any(|r| r.app == row.app && r.lane == row.lane);
                    (repeated, row.distance(p), row.start, row.lane)
                }) else {
                    break;
                };
                picked.push(self.rows.swap_remove(index));
            }
            picked.sort_by_key(|r| (r.start, r.lane));
            return Ok(picked);
        }
        self.rows.truncate(count);
        Ok(std::mem::take(&mut self.rows))
    }
}

impl SampleTimeline {
    pub(super) fn sample(&self, args: &Value, cancel: impl Fn() -> bool) -> Res<Value> {
        let search = &self.0;
        let stopped = || search.expired() || cancel();
        if stopped() {
            return Err("已停止浏览".into());
        }
        if search.calls.fetch_add(1, Ordering::Relaxed) >= 8 {
            return Err("已达到本轮检索上限".into());
        }
        let fields = args.as_object().ok_or("请检查时间参数")?;
        if fields.iter().any(|(key, v)| match key.as_str() {
            "strategy" => !matches!(
                v.as_str(),
                Some("around" | "earliest" | "latest" | "uniform" | "diverse")
            ),
            "app" => v.as_str().is_none_or(|s| s.chars().count() > 96),
            "screen" => !matches!(v.as_i64(), Some(1 | 2)),
            "count" => !matches!(v.as_i64(), Some(1..=8)),
            "from" | "until" | "at" => !v.is_i64(),
            _ => true,
        }) {
            return Err("请检查时间、屏幕、采样策略及数量".into());
        }
        let (lo, hi) = search.scope.range(args)?;
        let lane = args["screen"].as_i64().map_or(search.scope.lane, |m| m - 1);
        if search.scope.lane >= 0 && lane != search.scope.lane {
            return Err("屏幕超出授权范围".into());
        }
        let strategy = args["strategy"]
            .as_str()
            .unwrap_or(if fields.contains_key("at") {
                "around"
            } else {
                "uniform"
            });
        let center = if strategy == "around" {
            Some(
                args["at"]
                    .as_i64()
                    .or(search.scope.focus)
                    .filter(|t| (lo..hi).contains(t))
                    .ok_or("around 需要授权范围内的 at 或当前选中的时刻")?,
            )
        } else {
            if fields.contains_key("at") {
                return Err("at 仅用于 around".into());
            }
            None
        };
        let count = args["count"].as_u64().unwrap_or(3) as usize;
        let app = string(args, "app").to_lowercase();
        let db = Archive::reader(&search.path).map_err(|_| "无法读取时间轴")?;
        db.db.exec("BEGIN", &[])?;
        let apps = db
            .apps
            .iter()
            .filter(|(_, pair)| pair.0.to_lowercase().contains(&app))
            .map(|(&id, _)| id)
            .collect();
        let mut probe = Probe {
            db: &db,
            lo,
            hi,
            lane,
            apps,
            cancel: &stopped,
            rows: vec![],
            partial: false,
            resume: vec![],
        };
        let rows = probe.choose(strategy, center.unwrap_or(lo), count)?;
        db.db.exec("COMMIT", &[])?;
        let mut refs = search.ids.lock().map_err(|_| "无法保存来源")?;
        if stopped() {
            return Err("已停止浏览".into());
        }
        let mut items = vec![];
        for row in rows {
            let at = center
                .filter(|t| (row.start..row.stop).contains(t))
                .unwrap_or(row.start);
            let title = cut(db.apps[&row.app].0.trim(), 80);
            let id = if let Some(i) = refs.iter().position(|r| {
                r["pending"] != true
                    && r["at"] == at
                    && r["start"] == row.t
                    && r["lane"] == row.lane
                    && r["app"] == title
            }) {
                i + 1
            } else if refs.len() < LIMIT {
                refs.push(json!({"start":row.t,"at":at,"lane":row.lane,"app":title,
                    "sampled":true,"text":"","keyword":"","marks":[]}));
                refs.len()
            } else {
                probe.partial = true;
                continue;
            };
            let mut item = json!({"id":id,"screen":row.lane+1,"at":at,"time":Local::label(at),
                "from":row.start,"until":row.stop,"app":title});
            if let Some(target) = center {
                item["coversAt"] = json!(at == target);
            }
            items.push(item);
        }
        if items.is_empty() && refs.len() >= LIMIT {
            return Err("来源已满，请使用现有来源".into());
        }
        search.completed.fetch_add(1, Ordering::Relaxed);
        Ok(
            json!({"strategy":strategy,"from":lo,"until":hi,"items":items,
            "remaining":LIMIT-refs.len(),"partial":probe.partial,"resume":probe.resume}),
        )
    }
}

#[async_trait::async_trait]
impl AgentTool for SampleTimeline {
    fn name(&self) -> &str {
        "sample_timeline"
    }
    fn label(&self) -> &str {
        "探索时间轴"
    }
    fn description(&self) -> &str {
        "无需 OCR，按时间探索已记录的画面。仅返回来源 id、应用、屏幕、有效区间 [from,until)，时间均为 Unix 毫秒。app 为子串。默认均匀抽取 3 帧，diverse 优先不同应用和屏幕，不比较像素。around 取 at 或当前选中时刻附近，coversAt 标明是否正好覆盖该点。向前查用 latest 且 until 设为上一帧的 from，向后用 earliest 且 from 设为上一帧的 until。partial 表示触及扫描或来源上限，可按 resume 缩小范围。抽样不能证明首次出现或完整覆盖。"
    }
    fn parameters_schema(&self) -> Value {
        json!({"type":"object","properties":{
            "strategy":{"type":"string","enum":["uniform","diverse","earliest","latest","around"]},
            "count":{"type":"integer","minimum":1,"maximum":8},
            "app":{"type":"string","maxLength":96},"screen":{"type":"integer","enum":[1,2]},
            "at":{"type":"integer"},"from":{"type":"integer"},"until":{"type":"integer"}
        },"additionalProperties":false})
    }
    async fn execute(&self, args: Value, ctx: ToolContext) -> Result<ToolResult, ToolError> {
        let result = self
            .sample(&args, || ctx.cancel.is_cancelled())
            .map_err(|e| {
                ToolError::Failed(match e.as_str() {
                    "已达到本轮检索上限"
                    | "来源已满，请使用现有来源"
                    | "屏幕超出授权范围"
                    | "around 需要授权范围内的 at 或当前选中的时刻" => e,
                    _ => "无法探索，请检查时间和授权范围".into(),
                })
            })?;
        Ok(ToolResult {
            content: vec![Content::Text {
                text: result.to_string(),
            }],
            details: json!({"hits":result["items"].as_array().map(Vec::len)}),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::Sample;

    struct Fixture {
        tool: SampleTimeline,
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.tool.0.path);
        }
    }
    fn fixture(lane: i64) -> Fixture {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "lifeos-seek-{}-{}.db",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        assert!(!path.exists());
        let mut db = Archive::open(&path).unwrap();
        let one = db.label("Canvas".into(), String::new).unwrap();
        let two = db.label("Editor".into(), String::new).unwrap();
        for (m, t, until, app) in [
            (0, 50, 150, one),
            (0, 150, 320, two),
            (0, 400, 450, one),
            (0, 450, 500, one),
            (0, 500, 580, one),
            (0, 580, 651, one),
            (0, 651, 780, one),
            (0, 780, 940, one),
            (0, 940, 1600, two),
            (1, 15, 1800, two),
        ] {
            db.store(
                &Sample {
                    m,
                    t,
                    until,
                    app,
                    size: (128, 96),
                    hevc: false,
                },
                t,
                None,
                &[1],
            )
            .unwrap();
        }
        db.annotate(0, 150, "private-ocr").unwrap();
        Fixture {
            tool: SampleTimeline(Search {
                path,
                scope: Scope {
                    from: 100,
                    until: 1000,
                    now: 999,
                    lane,
                    focus: Some(433),
                },
                calls: Default::default(),
                completed: Default::default(),
                ids: Default::default(),
                epoch: Default::default(),
                ticket: 0,
                deadline: Instant::now() + TIMEOUT,
            }),
        }
    }

    #[test]
    fn held_and_unindexed_sources_keep_exact_focus_and_grant_bounds() {
        let f = fixture(-1);
        let tool = &f.tool;
        let current = tool
            .sample(&json!({"strategy":"around","count":2}), || false)
            .unwrap();
        let rows = current["items"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert_ne!(rows[0]["screen"], rows[1]["screen"]);
        for row in rows {
            assert_eq!(row["at"], 433);
            assert_eq!(row["coversAt"], true);
            assert!(row["ocr"].is_null());
        }
        let row = rows.iter().find(|r| r["screen"] == 2).unwrap();
        assert_eq!(row["from"], 100);
        assert_eq!(row["until"], 1000);
        let repeated = tool
            .sample(&json!({"screen":2,"at":433,"count":1}), || false)
            .unwrap();
        assert_eq!(repeated["items"][0]["id"], row["id"]);
        assert_eq!(tool.0.ids.lock().unwrap().len(), 2);
        let gap = tool
            .sample(&json!({"screen":1,"at":340}), || false)
            .unwrap();
        for r in gap["items"].as_array().unwrap() {
            assert_eq!(r["coversAt"], false)
        }
        let exact = tool
            .sample(&json!({"screen":1,"from":320,"until":400}), || false)
            .unwrap();
        assert_eq!(exact["items"], json!([]));
    }

    #[test]
    fn step_back_until_first_observation_and_verify_sources_live() {
        let f = fixture(0);
        let tool = &f.tool;
        let mut until = 433;
        for (i, expected) in [400, 150, 100].into_iter().enumerate() {
            let result = tool
                .sample(
                    &json!({"strategy":"latest","count":1,"until":until}),
                    || false,
                )
                .unwrap();
            assert!(!result.to_string().contains("private-ocr"));
            let hit = &result["items"][0];
            assert_eq!(hit["id"], i + 1);
            assert_eq!(hit["from"], expected);
            until = expected;
        }
        let earliest = tool
            .sample(&json!({"strategy":"earliest","from":0,"screen":1}), || {
                false
            })
            .unwrap();
        assert_eq!(earliest["from"], 100);
        assert_eq!(earliest["items"][0]["id"], 3);
        assert_eq!(earliest["items"][2]["id"], 1);
        let next = tool
            .sample(&json!({"strategy":"earliest","from":450,"count":1}), || {
                false
            })
            .unwrap();
        assert_eq!(next["items"][0]["from"], 450);
        assert!(tool
            .0
            .verified("观察【来源:1,2,3】", "test", Some(1))
            .is_ok());
        let mut db = Archive::open(&tool.0.path).unwrap();
        db.erase(150).unwrap();
        assert!(tool.0.verified("观察【来源:2】", "test", None).is_err());
    }

    #[test]
    fn sample_strategies_do_not_read_pixels_and_follow_app_filters() {
        let f = fixture(-1);
        let tool = &f.tool;
        let uni = tool
            .sample(&json!({"app":"aNva","count":3}), || false)
            .unwrap();
        assert_eq!(uni["items"][0]["from"], 100);
        assert_eq!(uni["items"][1]["from"], 500);
        assert_eq!(uni["items"][2]["from"], 780);
        let diverse = tool
            .sample(&json!({"strategy":"diverse"}), || false)
            .unwrap();
        let labels = diverse["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| (r["app"].as_str().unwrap(), r["screen"].as_u64().unwrap()))
            .collect::<HashSet<_>>();
        assert_eq!(
            labels,
            HashSet::from([("Canvas", 1), ("Editor", 1), ("Editor", 2)])
        );
        let gap = tool
            .sample(&json!({"strategy":"latest","app":"absent"}), || false)
            .unwrap();
        assert_eq!(gap["items"], json!([]));
    }

    #[test]
    fn invalid_requests_and_revocation_do_not_mint_ids() {
        let f = fixture(0);
        let tool = &f.tool;
        for invalid in [
            json!({"screen":2}),
            json!({"at":1}),
            json!({"from":1000}),
            json!({"count":9}),
            json!({"strategy":"all"}),
            json!({"path":"not allowed"}),
        ] {
            assert!(tool.sample(&invalid, || false).is_err());
        }
        assert!(tool.sample(&json!({}), || true).is_err());
        tool.0.epoch.store(1, Ordering::Release);
        assert!(tool.sample(&json!({}), || false).is_err());
        assert!(tool.0.ids.lock().unwrap().is_empty());
    }

    #[test]
    fn sparse_filter_yields_a_cursor_without_walking_all_frames() {
        let mut f = fixture(0);
        let tool = &mut f.tool;
        tool.0.scope.until = 100_001;
        tool.0.scope.now = 100_000;
        let mut db = Archive::open(&tool.0.path).unwrap();
        let other = db.label("Other".into(), String::new).unwrap();
        db.db.exec("WITH RECURSIVE ticks(t) AS (VALUES(2000) UNION ALL SELECT t+2 FROM ticks WHERE t<30000)
            INSERT INTO frames SELECT 0,t,t+2,t,?1,128,96,0,1,X'00' FROM ticks",&[other]).unwrap();
        let mut args = json!({"strategy":"latest","count":1,"app":"Editor"});
        let first = tool.sample(&args, || false).unwrap();
        assert_eq!(first["partial"], true);
        assert_eq!(first["items"], json!([]));
        assert_eq!(first["resume"][0]["screen"], 1);
        args["until"] = first["resume"][0]["until"].clone();
        let second = tool.sample(&args, || false).unwrap();
        assert_eq!(second["items"][0]["from"], 940);
        assert_eq!(second["partial"], false);
    }

    #[test]
    fn slots_are_shared_with_search_and_never_rebound() {
        let f = fixture(0);
        let tool = &f.tool;
        let original = tool
            .0
            .lookup(&json!({"keyword":"private-ocr"}), || false)
            .unwrap();
        assert_eq!(original[0]["id"], 1);
        for t in 401..401 + LIMIT as i64 {
            let row = tool.sample(&json!({"at":t,"count":3}), || false);
            if tool.0.calls.load(Ordering::Relaxed) > 8 {
                assert!(row.is_err());
                break;
            }
            assert!(row.is_ok());
        }
        let refs = tool.0.ids.lock().unwrap();
        assert!(refs.len() <= LIMIT);
        assert_eq!(refs[0]["keyword"], "private-ocr");
    }

    #[test]
    fn break_overrides_held_interval() {
        let f = fixture(1);
        let db = Archive::open(&f.tool.0.path).unwrap();
        db.interruption(500, 1).unwrap();
        let check = f.tool.sample(&json!({"at":600}), || false).unwrap();
        assert_eq!(check["items"][0]["until"], 500);
        assert_eq!(check["items"][0]["coversAt"], false);
        let after = f.tool.sample(&json!({"from":500}), || false).unwrap();
        assert_eq!(after["items"], json!([]));
    }
}
