//! Sparse, scope-bound timeline exploration. Read only the covering index
//! and application labels. The separate image tools authorize pixel access.
use super::*;
use crate::archive::sequence;
use std::collections::HashSet;

pub(super) struct SampleTimeline(pub(super) Search);

#[derive(Clone, Copy)]
struct Frame {
    lane: i64,
    t: i64, // Unclipped key, kept local for live verification.
    start: i64,
    stop: i64,
    app: i64,
    reason: &'static str,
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
    unfiltered: bool,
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
        for lane in 0..2 {
            if self.lane >= 0 && self.lane != lane {
                continue;
            }
            // The last interval starting *before* lo can still be visible.
            let mut min = if backward || at == self.lo {
                self.db.ask_lower(lane, self.lo)?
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
                let batch = if self.unfiltered { count + 1 } else { 128 };
                let mut read = 0;
                self.db.ask_frames(lane, min..max, backward, batch, |r| {
                    if matched >= count {
                        return Ok(());
                    }
                    let (t, app) = (r.start, r.app);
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
                    let mut stop = r.stop.min(self.hi);
                    if start >= stop {
                        return Ok(());
                    }
                    stop = self.db.ask_stop(t, stop)?;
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
                            reason: "record",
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

    fn changes(&mut self, count: usize) -> Res<Vec<Frame>> {
        let mut ranked = vec![];
        for lane in 0..=1 {
            if self.lane >= 0 && self.lane != lane {
                continue;
            }
            let mut per_screen = vec![];
            let before =
                self.db
                    .ask_changes(lane, self.lo..self.hi, self.cancel, |r, reason| {
                        // At most one unclassified fallback. A long static run
                        // must not fill the other change candidate slots.
                        if self.apps.contains(&r.app)
                            && (reason != "record" || per_screen.is_empty())
                            && per_screen.len() <= count
                        {
                            per_screen.push(Frame {
                                lane,
                                t: r.start,
                                start: r.start.max(self.lo),
                                stop: r.stop,
                                app: r.app,
                                reason,
                            });
                        }
                    })?;
            if let Some(until) = before {
                self.partial = true;
                self.resume.push(json!({"screen":lane+1,"until":until}));
            }
            // Prefer app and index transitions over captures whose index is
            // unchanged or missing. When only metadata exists keep a recent
            // frame as a fallback without claiming anything about its pixels.
            per_screen.sort_by_key(|row| row.reason == "record");
            for (rank, row) in per_screen.into_iter().take(count).enumerate() {
                ranked.push((rank, row));
            }
        }
        ranked.sort_by_key(|(rank, r)| {
            (
                r.reason == "record",
                *rank,
                std::cmp::Reverse(r.start),
                r.lane,
            )
        });
        let mut picked = ranked
            .into_iter()
            .take(count)
            .map(|(_, r)| r)
            .collect::<Vec<_>>();
        picked.sort_by_key(|r| (r.start, r.lane));
        Ok(picked)
    }
    fn choose(&mut self, strategy: &str, at: i64, count: usize) -> Res<Vec<Frame>> {
        // Identical scan limits for unknown apps and names that exist
        // only on an unauthorized screen or date.
        if strategy == "sequence" {
            let rules = crate::privacy::rules()?;
            let mut rows = self
                .db
                .operation_sequence(self.lane, self.lo..self.hi, at, |app| {
                    let name = self.db.ask_app(app).unwrap_or_default();
                    Ok(self.apps.contains(&app) && allowed(name, &rules))
                })?;
            // A nearly exhausted budget must not leave only two neighbors.
            // Reserve the actual center before issuing and ordering the rest.
            rows.sort_by_key(|r| r.role != "center");
            return Ok(rows
                .into_iter()
                .map(|r| Frame {
                    lane: self.lane,
                    t: r.key,
                    start: r.from,
                    stop: r.until,
                    app: r.app,
                    reason: r.role,
                })
                .collect());
        }
        if strategy == "changes" {
            return self.changes(count);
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
        search.take_lookup()?;
        let limit = search.discovery.limit();
        let fields = args.as_object().ok_or("请检查时间参数")?;
        if fields.iter().any(|(key, v)| match key.as_str() {
            "strategy" => !matches!(
                v.as_str(),
                Some(
                    "around"
                        | "earliest"
                        | "latest"
                        | "uniform"
                        | "diverse"
                        | "changes"
                        | "sequence"
                )
            ),
            "include_clues" => !v.is_boolean(),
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
        let sequence = strategy == "sequence";
        if !sequence && fields.contains_key("include_clues") {
            return Err("仅 sequence 支持查询操作线索".into());
        }
        let center = if sequence || strategy == "around" {
            Some(
                args["at"]
                    .as_i64()
                    .or(search.scope.focus)
                    .filter(|t| (lo..hi).contains(t))
                    .ok_or("around 或 sequence 需要授权范围内的 at 或当前选中的时刻")?,
            )
        } else {
            if fields.contains_key("at") {
                return Err("at 仅用于 around 或 sequence".into());
            }
            None
        };
        let count = args["count"].as_u64().unwrap_or(3) as usize;
        let app = string(args, "app").to_lowercase();
        let include = args["include_clues"] == true;
        if sequence && (lane < 0 || count != 3) {
            return Err("sequence 请指定一个屏幕，省略 count 或设为 3".into());
        }
        if include && (search.scope.lane != -1 || !app.is_empty()) {
            return Err("操作线索仅限双屏授权且不筛选应用，可省略 include_clues 查同屏记录".into());
        }
        let db = Archive::read_snapshot(&search.path).map_err(|_| "无法读取时间轴")?;
        let apps = db.ask_matching_apps(&app);
        let mut probe = Probe {
            db: &db,
            lo,
            hi,
            lane,
            apps,
            unfiltered: app.is_empty(),
            cancel: &stopped,
            rows: vec![],
            partial: false,
            resume: vec![],
        };
        let rows = probe.choose(strategy, center.unwrap_or(lo), count)?;
        let keys = rows
            .iter()
            .map(|row| foreground::identity(&db, row.app))
            .collect::<Res<Vec<_>>>()?;
        db.end_snapshot()?;
        let mut refs = search.ids.lock().map_err(|_| "无法保存来源")?;
        if stopped() {
            return Err("已停止浏览".into());
        }
        let mut items = vec![];
        let before_ids = refs.len();
        for (row, key) in rows.into_iter().zip(keys) {
            let at = center
                .filter(|t| (row.start..row.stop).contains(t))
                .unwrap_or(row.start);
            let title = foreground::label(db.ask_app(row.app).unwrap_or_default());
            let source = json!({"start":row.t,"at":at,"lane":row.lane,"app":title,"appKey":key,
                    "sampled":true,"text":"","keyword":"","marks":[]});
            let reused = refs.iter().any(|r| {
                r["pending"] != true && r["discarded"] != true && discovery::same_frame(r, &source)
            });
            let id = if let Some(i) = refs.iter().position(|r| {
                r["pending"] != true
                    && r["discarded"] != true
                    && r["at"] == at
                    && r["start"] == row.t
                    && r["lane"] == row.lane
                    && r["app"] == title
                    && r["appKey"] == key
            }) {
                i + 1
            } else if discovery::can_add(&refs, limit, &source) {
                refs.push(source);
                refs.len()
            } else {
                if sequence && row.reason == "center" {
                    return Err("来源已满，请使用现有来源".into());
                }
                probe.partial = true;
                continue;
            };
            let mut item = json!({"id":id,"screen":row.lane+1,"at":at,"time":Local::label(at),
                "from":row.start,"until":row.stop,"app":title,"product":db.product_title(row.app).map(foreground::label)});
            item["reused"] = json!(reused);
            if strategy == "changes" {
                item["candidate"] = json!(row.reason);
            } else if sequence {
                item["role"] = json!(row.reason);
            }
            if let Some(target) = center {
                item["coversAt"] = json!(at == target);
            }
            items.push(item);
        }
        let remaining = limit.saturating_sub(discovery::used(&refs));
        if items.is_empty() && remaining == 0 && probe.partial {
            return Err("来源已满，请使用现有来源".into());
        }
        if stopped() {
            refs.truncate(before_ids);
            return Err("已停止浏览".into());
        }
        search.completed.fetch_add(1, Ordering::Relaxed);
        search.observe_first("sample", &items, &refs);
        if sequence {
            items.sort_by_key(|item| item["from"].as_i64());
            let missing = sequence::missing(&items);
            return Ok(json!({
                "strategy":"sequence","from":lo,"until":hi,"items":items,"missing":missing,
                "evidence":"foreground_sample","coverage":search.scope.coverage(lo,hi,args,&items),
                "remaining":remaining,"partial":probe.partial,"note":sequence::NOTE,
                "include_clues":include
            }));
        }
        Ok(
            json!({"strategy":strategy,"from":lo,"until":hi,"items":items,
            "evidence":"foreground_sample","coverage":search.scope.coverage(lo,hi,args,&items),
            "note":"仅抽样，不是完整前台记录。没抽到不能判定未打开，请用 list_apps 核对时段。",
            "remaining":remaining,"partial":probe.partial,"resume":probe.resume}),
        )
    }
}

fn allowed(name: &str, rules: &[String]) -> bool {
    if foreground::label(name).is_empty() {
        return false;
    }
    if rules.is_empty() {
        return true;
    }
    let normalized = name.trim().to_lowercase();
    normalized != crate::archive::UNIDENTIFIED_APP
        && !rules
            .iter()
            .any(|e| e == &normalized || e.strip_suffix(".exe") == Some(normalized.as_str()))
}

// An explicit, local command at the start of the active question. Do not
// trigger on conversational text, memory, older questions or provider output.
pub(super) fn operation_request(v: &Value) -> Option<bool> {
    match v["q"].as_str()?.split_whitespace().next()? {
        "/经过" => Some(false),
        "/经过+" => Some(true),
        _ => None,
    }
}

impl Search {
    pub(super) fn operation_page(&self, v: &Value, clues: bool) -> Res<Value> {
        self.check()?;
        let lane = self.scope.cursor_lane;
        let at = self
            .scope
            .focus
            .filter(|&t| (0..=1).contains(&lane) && v["at"] == t)
            .ok_or("请先在回溯中选中授权范围内的单个屏幕和时刻")?;
        let args = json!({"strategy":"sequence","at":at,"screen":lane+1,
            "include_clues":clues && self.scope.lane == -1});
        let page = SampleTimeline(self.clone()).sample(&args, || false)?;
        let gone = "选中记录已变化或不可用，请重新选择";
        let center = page["items"]
            .as_array()
            .and_then(|rows| rows.iter().find(|r| r["role"] == "center"))
            .and_then(|r| r["id"].as_u64())
            .and_then(|id| id.checked_sub(1))
            .ok_or(gone)?;
        let ids = self.ids.lock().map_err(|_| gone)?;
        let src = ids.get(center as usize).ok_or(gone)?;
        if !v["cursorBindings"].as_array().is_some_and(|keys| {
            keys.iter().any(|k| {
                k["lane"] == lane
                    && k["at"] == at
                    && k["start"] == src["start"]
                    && k["appKey"] == src["appKey"]
            })
        }) {
            return Err(gone.into());
        }
        Ok(page)
    }

    pub(super) fn summarize_page(page: &Value) -> Value {
        sequence::digest(
            page["items"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default(),
            &page["clues"],
        )
    }

    // Reopen the current archive, checking the complete visible span and every
    // source. Add system observations only to this outgoing copy, never the
    // tool ledger, activity notebook, saved chat or later tool rounds.
    pub(super) fn project_sequence(&self, page: &mut Value) -> Res<bool> {
        const GONE: &str = "操作记录已变化，请重新核对";
        self.check()?;
        let rows = page["items"].as_array().ok_or(GONE)?;
        if rows.is_empty() {
            return Ok(false);
        }
        let rules = crate::privacy::rules()?;
        let sources = {
            let ids = self.ids.lock().map_err(|_| GONE)?;
            rows.iter()
                .map(|r| {
                    r["id"]
                        .as_u64()
                        .and_then(|i| i.checked_sub(1))
                        .and_then(|i| ids.get(i as usize))
                        .filter(|s| s["pending"] != true && s["discarded"] != true)
                        .cloned()
                        .ok_or_else(|| GONE.to_owned())
                })
                .collect::<Res<Vec<_>>>()?
        };
        let db = Archive::cursor_snapshot(&self.path)?;
        let (lane, _) = self.location(&sources[0])?;
        let from = rows[0]["from"].as_i64().ok_or(GONE)?;
        let mut until = from;
        for (source, row) in sources.iter().zip(rows) {
            let (m, at) = self.location(source)?;
            let end = row["until"].as_i64().ok_or(GONE)?;
            if m != lane
                || row["screen"] != lane + 1
                || row["from"] != until
                || row["at"] != at
                || !(until..end).contains(&at)
                || until < self.scope.from
                || end > self.scope.until
            {
                return Err(GONE.into());
            }
            let (frame, app, _) = db.ask_frame_at(lane, at)?;
            if frame.start > until
                || frame.stop < end
                || db.ask_visible_until(lane, frame.start, end)? != end
                || source["start"] != frame.start
                || source["appKey"] != foreground::identity(&db, frame.app)?
                || row["app"] != foreground::label(&app)
                || !allowed(&app, &rules)
            {
                return Err(GONE.into());
            }
            until = end;
        }
        db.end_snapshot()?;
        self.check()?;
        if rules != crate::privacy::rules()? {
            return Err(GONE.into());
        }
        if page["include_clues"] == true
            && self.scope.lane == -1
            && rules.is_empty()
            && page["partial"] == false
            && self.discovery.clue_generation == crate::continuity::generation()
        {
            page["clues"] =
                crate::continuity::clues(lane, from, until, false).unwrap_or(Value::Null);
            return Ok(!page["clues"].is_null());
        }
        Ok(false)
    }
}

#[async_trait::async_trait]
impl HostTool for SampleTimeline {
    fn name(&self) -> &str {
        "sample_timeline"
    }
    fn label(&self) -> &str {
        "探索时间轴"
    }
    fn description(&self) -> &str {
        "无需 OCR，按时间探索已记录的画面。仅返回来源 id、应用、屏幕、有效区间 [from,until)，时间均为 Unix 毫秒。app 为子串。默认均匀抽取 3 帧，diverse 优先不同应用和屏幕。changes 优先最近的应用、文字索引、索引覆盖和间断后变化候选，record 仅为画面记录，均未比较像素。around 取 at 或当前选中时刻附近，coversAt 标明是否正好覆盖该点。sequence 按 at 和一个 screen 取同屏前中后，固定最多三条，不跨缺口。需要操作经过时可加 include_clues=true，仅双屏授权且无 app 过滤时可用。向前查用 latest 且 until 设为上一帧的 from，向后用 earliest 且 from 设为上一帧的 until。partial 表示触及扫描或来源上限，可按 resume 缩小范围。抽样不能证明首次出现或完整覆盖。"
    }
    fn parameters_schema(&self) -> Value {
        json!({"type":"object","properties":{
            "strategy":{"type":"string","enum":["uniform","diverse","earliest","latest","around","changes","sequence"]},
            "include_clues":{"type":"boolean"},
            "count":{"type":"integer","minimum":1,"maximum":8},
            "app":{"type":"string","maxLength":96},"screen":{"type":"integer","enum":[1,2]},
            "at":{"type":"integer"},"from":{"type":"integer"},"until":{"type":"integer"}
        },"additionalProperties":false})
    }
    async fn execute(&self, args: Value, ctx: HostContext) -> Result<HostResult, HostError> {
        let result = self.sample(&args, || ctx.cancel.is_cancelled());
        self.0
            .discovery
            .notebook
            .observe("sample_timeline", &args, &result);
        let result = result.map_err(|e| {
            HostError(match e.as_str() {
                "已达到本轮检索上限"
                | "来源已满，请使用现有来源"
                | "屏幕超出授权范围"
                | "sequence 请指定一个屏幕，省略 count 或设为 3"
                | "操作线索仅限双屏授权且不筛选应用，可省略 include_clues 查同屏记录"
                | "around 或 sequence 需要授权范围内的 at 或当前选中的时刻" => e,
                _ => "无法探索，请检查时间和授权范围".into(),
            })
        })?;
        Ok(HostResult::rows(result))
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::archive::Sample;

    pub(in crate::ask) struct Fixture {
        pub(in crate::ask) tool: SampleTimeline,
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.tool.0.path);
        }
    }
    pub(in crate::ask) fn fixture(lane: i64) -> Fixture {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "lifeos-seek-{}-{}-{}.db",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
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
                    cursor_lane: lane,
                    focus: Some(433),
                },
                discovery: Default::default(),
                calls: Default::default(),
                completed: Default::default(),
                ids: Default::default(),
                epoch: Default::default(),
                ticket: 0,
                idle: Default::default(),
            }),
        }
    }

    #[test]
    fn timeline_follow_selects_one_real_sample_and_keeps_the_held_frame_key() {
        let f = fixture(-1);
        let tool = &f.tool;
        let page = tool.sample(&json!({"at":433,"count":2}), || false).unwrap();
        assert_eq!(page["items"].as_array().unwrap().len(), 2);
        let hit = &page["items"][0];
        let sample = tool
            .sample(&json!({"at":431,"screen":2}), || false)
            .unwrap();
        assert_eq!(sample["items"][0]["at"], 431);
        let gap = tool.sample(&json!({"app":"absent"}), || false).unwrap();
        assert_eq!(gap["items"], json!([]));
        let mut msg = json!({});
        tool.0
            .discovery
            .trace
            .lock()
            .unwrap()
            .render(&mut msg, true);
        let steps = msg["trail"].as_array().unwrap();
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[0]["at"], hit["at"]);
        assert_eq!(steps[0]["lane"].as_i64().unwrap() + 1, hit["screen"]);
        assert_eq!(steps[1]["lane"], 1);
        assert_eq!(steps[1]["at"], 431);
        assert_eq!(steps[1]["start"], 15);
        assert!(steps
            .iter()
            .all(|x| x["kind"] == "sample" && x["crop"] == false));
        assert!(!msg.to_string().contains("private-ocr"));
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
        let mut msg = json!({});
        tool.0
            .discovery
            .trace
            .lock()
            .unwrap()
            .render(&mut msg, false);
        assert!(msg["focus"].is_null());
    }

    #[test]
    fn sparse_filter_yields_a_cursor_without_walking_all_frames() {
        let mut f = fixture(0);
        let tool = &mut f.tool;
        tool.0.scope.until = 100_001;
        tool.0.scope.now = 100_000;
        let mut db = Archive::open(&tool.0.path).unwrap();
        let other = db.label("Other".into(), String::new).unwrap();
        db.test_dense_frames(2000, 30000, other).unwrap();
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
        for t in 401..401 + tool.0.discovery.limit() as i64 {
            let row = tool.sample(&json!({"at":t,"count":3}), || false);
            if tool.0.calls.load(Ordering::Relaxed) > tool.0.discovery.calls() {
                assert!(row.is_err());
                break;
            }
            assert!(row.is_ok());
        }
        let refs = tool.0.ids.lock().unwrap();
        assert!(discovery::used(&refs) <= tool.0.discovery.limit());
        assert!(refs.len() <= SOURCE_IDS);
        assert_eq!(discovery::used(&refs), 4);
        for at in 401..401 + tool.0.discovery.limit() as i64 {
            assert!(refs.iter().any(|r| r["at"] == at && r["start"] == 400));
        }
        assert_eq!(refs[0]["keyword"], "private-ocr");
    }

    #[test]
    fn changes_prioritize_transitions_not_pixels_or_hidden_metadata() {
        let f = fixture(0);
        let rows = f
            .tool
            .sample(&json!({"strategy":"changes","count":8}), || false)
            .unwrap();
        let items = rows["items"].as_array().unwrap();
        assert!(items
            .iter()
            .all(|row| row["screen"] == 1 && row["at"].as_i64().unwrap() >= 100));
        assert!(items
            .iter()
            .any(|row| row["candidate"] == "app" && row["at"] == 940));
        assert!(items
            .iter()
            .any(|row| row["candidate"] == "after_gap" && row["at"] == 400));
        assert!(!rows.to_string().contains("private-ocr"));
        let one = f
            .tool
            .sample(&json!({"strategy":"changes","count":1}), || false)
            .unwrap();
        assert_eq!(one["items"][0]["at"], 940);
        assert_eq!(one["items"][0]["reused"], true);
    }

    #[test]
    fn changes_use_index_transitions_and_do_not_fill_with_static_repeats() {
        let f = fixture(0);
        let db = Archive::open(&f.tool.0.path).unwrap();
        for (at, text) in [
            (400, "test 1"),
            (450, "test 1"),
            (500, "test 2"),
            (580, "test 2"),
            (651, "test 2"),
        ] {
            db.annotate(0, at, text).unwrap();
        }
        let args = json!({"strategy":"changes","from":400,"until":780,"count":8});
        let changed = f.tool.sample(&args, || false).unwrap();
        let items = changed["items"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0]["candidate"], "text_index");
        assert_eq!(items[0]["at"], 500);
        assert_eq!(items[1]["candidate"], "record");
        assert!(!changed.to_string().contains("test 2"));
        let still = f
            .tool
            .sample(
                &json!({"strategy":"changes","from":500,"until":780,"count":8}),
                || false,
            )
            .unwrap();
        assert_eq!(still["items"].as_array().unwrap().len(), 1);
        assert_eq!(still["items"][0]["candidate"], "record");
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

#[cfg(test)]
mod sequence_tests {
    use super::tests::fixture;
    use super::*;

    #[test]
    fn sequence_limits_candidates_and_rechecks_before_transport() {
        let f = fixture(-1);
        let ask = &f.tool;
        let mut page = ask.sample(&json!({"strategy":"sequence","screen":1,"at":511,"from":470,"until":600,"include_clues":true}), ||false).unwrap();
        let items = &page["items"];
        assert_eq!(items[0]["from"], 470);
        assert_eq!(items[1]["at"], 511);
        assert_eq!(items[2]["until"], 600);
        assert!(page.get("clues").is_none());
        assert!(!ask.0.project_sequence(&mut page).unwrap());
        assert!(!page.to_string().contains("private-ocr"));
        let db = Archive::open(&ask.0.path).unwrap();
        db.test_break(580, 600).unwrap();
        assert!(ask.0.project_sequence(&mut page).is_err());
        let args = json!({"strategy":"sequence","screen":1,"at":511});
        let mut changed = ask.sample(&args, || false).unwrap();
        assert_eq!(changed["missing"], json!(["after"]));
        ask.0.epoch.store(2, Ordering::Release);
        assert!(ask.0.project_sequence(&mut changed).is_err());
    }

    #[test]
    fn sequence_must_not_replace_a_missing_center_or_expand_old_permissions() {
        let f = fixture(0);
        let ask = &f.tool;
        for args in [
            json!({"strategy":"sequence","at":340}),
            json!({"strategy":"sequence","at":340,"app":"Canvas"}),
            json!({"strategy":"sequence","at":150,"app":"Canvas"}),
        ] {
            let result = ask.sample(&args, || false).unwrap();
            assert_eq!(result["items"], json!([]));
            assert_eq!(result["missing"], json!(["before", "center", "after"]));
        }
        for args in [
            json!({"strategy":"sequence","at":511,"screen":2}),
            json!({"strategy":"sequence","at":511,"count":2}),
            json!({"strategy":"sequence","at":511,"include_clues":true}),
            json!({"strategy":"around","at":511,"include_clues":true}),
        ] {
            assert!(ask.sample(&args, || false).is_err());
        }
        assert!(ask.0.ids.lock().unwrap().is_empty());
        let two = fixture(-1);
        assert!(two
            .tool
            .sample(&json!({"strategy":"sequence","at":511}), || false)
            .is_err());
        assert!(two.tool.sample(&json!({"strategy":"sequence","at":511,"screen":1,"app":"Canvas","include_clues":true}),||false).is_err());
        let held = two
            .tool
            .sample(&json!({"strategy":"sequence","at":511,"screen":2}), || {
                false
            })
            .unwrap();
        assert_eq!(held["items"].as_array().unwrap().len(), 1);
        assert_eq!(held["items"][0]["role"], "center");
        assert_eq!(held["missing"], json!(["before", "after"]));
    }
}
