use super::*;

const BAD: &str = "请指定授权范围内的时刻和屏幕";
const CHANGED: &str = "来源已变化，请重新检索";
const INVALID_ID: &str = "请使用本轮有效来源 id";

impl Search {
    // Same proof on drill-down and answer commit. A sampled ID authorizes
    // locating its frame only. Any expanded text gets its own checked link.
    pub(crate) fn recheck(&self, db: &Archive, r: &Value) -> Res<(i64, i64)> {
        self.check()?;
        let (lane, at) = self.location(r)?;
        let row = sight::record(db, lane, at)?;
        if r["pending"] == true
            || row["t"] != r["start"]
            || row["app"] != r["app"]
            || row["appKey"] != r["appKey"]
        {
            return Err(CHANGED.into());
        }
        if let Some(mark) = r["bookmark"].as_i64() {
            if (mark == 2 && self.scope.lane != -1) || !db.live_bookmark(lane, at, mark)? {
                return Err(CHANGED.into());
            }
        }
        let term = string(r, "keyword");
        if let Some(offset) = r["page"].as_u64() {
            let detail = db.ask_detail(
                lane,
                r["start"].as_i64().ok_or(CHANGED)?,
                &term,
                Some(offset as usize),
            )?;
            if detail["status"] != r["ocr_status"]
                || detail["text"] != r["text"]
                || detail["marks"] != r["marks"]
            {
                return Err(CHANGED.into());
            }
        } else if term.is_empty() {
            if r["sampled"] != true && cut(&string(&db.moment(lane, at)?, "text"), 200) != r["text"]
            {
                return Err(CHANGED.into());
            }
        } else {
            let live = db.ask(&term, "", lane, at, at + 1, None, 1, || self.expired())?;
            let hit = &live["items"][0];
            if hit["t"] != r["start"]
                || cut(&string(hit, "text"), 200) != r["text"]
                || hit["marks"] != r["marks"]
            {
                return Err(CHANGED.into());
            }
        }
        Ok((lane, at))
    }

    pub(crate) fn read_moments(&self, args: &Value, cancel: impl Fn() -> bool) -> Res<Value> {
        let fields = args.as_object().ok_or(BAD)?;
        if fields.iter().any(|(k, v)| match k.as_str() {
            "id" => !matches!(v.as_u64(),Some(n) if n>0 && n<=SOURCE_IDS as u64),
            "at" => !v.is_i64(),
            "ats" => !v
                .as_array()
                .is_some_and(|a| (1..=3).contains(&a.len()) && a.iter().all(Value::is_i64)),
            "offset" => !fields.contains_key("id") || !matches!(v.as_u64(), Some(0..=1048576)),
            "screen" => !matches!(v.as_i64(), Some(1 | 2)),
            _ => true,
        }) {
            return Err(BAD.into());
        }
        let mut selected = args["screen"].as_i64().map_or(self.scope.lane, |m| m - 1);
        if self.scope.lane >= 0 && selected != self.scope.lane {
            return Err("屏幕超出授权范围".into());
        }
        let source = if let Some(id) = args["id"].as_u64() {
            Some(
                self.ids
                    .lock()
                    .map_err(|_| INVALID_ID)?
                    .get(id as usize - 1)
                    .filter(|r| r["pending"] != true)
                    .cloned()
                    .ok_or(INVALID_ID)?,
            )
        } else {
            None
        };
        let mut times = vec![];
        if let Some(list) = args["ats"].as_array() {
            if args.get("at").is_some() || source.is_some() {
                return Err(BAD.into());
            }
            for t in list.iter().filter_map(Value::as_i64) {
                if !times.contains(&t) {
                    times.push(t);
                }
            }
        } else if let Some(r) = &source {
            let (lane, t) = self.location(r)?;
            if (selected >= 0 && lane != selected) || args["at"].as_i64().is_some_and(|at| at != t)
            {
                return Err(BAD.into());
            }
            selected = lane;
            times.push(t);
        } else {
            times.push(args["at"].as_i64().ok_or(BAD)?);
        }
        if !times
            .iter()
            .all(|t| (self.scope.from..self.scope.until).contains(t))
        {
            return Err(BAD.into());
        }
        let stopped = || self.expired() || cancel();
        self.take_read(source.is_some())?;
        if stopped() {
            return Err("已停止检索".into());
        }
        let db = Archive::read_snapshot(&self.path)?;
        if let Some(r) = &source {
            self.recheck(&db, r)?;
        }
        let term = source
            .as_ref()
            .map(|r| string(r, "keyword"))
            .unwrap_or_default();
        let offset = args["offset"].as_u64().map(|n| n as usize);
        let mut pending = vec![];
        let mut gaps = vec![];
        for at in times {
            for lane in 0..=1 {
                if selected >= 0 && lane != selected {
                    continue;
                }
                if stopped() {
                    return Err("已停止检索".into());
                }
                let (frame, name, product) = match db.ask_frame_at(lane, at) {
                    Ok(r) => r,
                    Err(e) if e == "此刻没有画面" || e == "此刻有录制中断" => {
                        gaps.push(json!({"at":at,"screen":lane+1,"status":"no_record"}));
                        continue;
                    }
                    Err(e) => return Err(e),
                };
                let until =
                    db.ask_visible_until(lane, frame.start, frame.stop.min(self.scope.until))?;
                if until <= at {
                    return Err(CHANGED.into());
                }
                let label = foreground::label(&name);
                let detail = db.ask_detail(lane, frame.start, &term, offset)?;
                let mut r = json!({"start":frame.start,"lane":lane,"at":at,"app":label,
                    "appKey":foreground::identity(&db,frame.app)?,
                    "keyword":term,"page":detail["offset"],"text":detail["text"],
                    "ocr_status":detail["status"],"marks":detail["marks"]});
                if let Some(bookmark) = source.as_ref().and_then(|r| r["bookmark"].as_i64()) {
                    r["bookmark"] = json!(bookmark);
                }
                let mut item = json!({"at":at,"time":Local::label(at),"screen":lane+1,
                    "from":frame.start.max(self.scope.from),"until":until,
                    "app":label,"product":product.as_deref().map(foreground::label),
                    "ocr":detail["text"],"ocr_status":detail["status"],"offset":detail["offset"]});
                if detail["offset"] != 0 || detail.get("next_offset").is_some() {
                    item["truncated"] = json!(true);
                }
                if let Some(next) = detail.get("next_offset") {
                    item["next_offset"] = next.clone();
                }
                if detail["status"] == "unavailable" {
                    item["ocr_unavailable"] = json!(true);
                }
                pending.push((r, item));
            }
        }
        db.end_snapshot()?;
        let mut refs = self.ids.lock().map_err(|_| "无法保存来源")?;
        if stopped() {
            return Err("已停止检索".into());
        }
        let mut partial = false;
        let mut items = vec![];
        for (r, mut item) in pending {
            if let Some((id, reused)) = issue(&mut refs, self.discovery.limit(), r) {
                let mut focus = refs[id - 1].clone();
                focus["kind"] = json!("text");
                self.discovery.observe(&focus);
                item["id"] = json!(id);
                item["reused"] = json!(reused);
                items.push(item);
            } else {
                partial = true;
                gaps.push(json!({"at":item["at"],"screen":item["screen"],"status":"source_limit"}));
            }
        }
        if partial && items.is_empty() {
            return Err("来源已满，请使用现有来源".into());
        }
        let remaining = self.discovery.limit().saturating_sub(used(&refs));
        self.completed.fetch_add(1, Ordering::Relaxed);
        Ok(
            json!({"items":items,"gaps":gaps,"remaining":remaining,"evidence":"foreground_and_optional_ocr",
            "status":if items.is_empty() {"no_matching_record"}else{"matched"},"partial":partial}),
        )
    }
}
