//! Exclusive per-word, per-display continuations. The model gets a one-shot
//! handle, not raw timestamps, filters or authority to change the query.
//! No decrypted results are cached. An interleaved page that still contains
//! undispatched rows is re-read and filtered by its delivered anchors.
use super::*;
use std::collections::{HashMap, HashSet};

const INVALID: &str = "续查位置无效，请重新检索";
const FULL: &str = "来源已满，请使用现有来源";
static NEXT: AtomicU64 = AtomicU64::new(1);
#[derive(Clone, Default)]
struct Word {
    before: Option<[i64; 2]>,
    done: bool,
}
#[derive(Default)]
struct Continuation {
    words: Vec<Word>,
    seen: HashSet<(i64, i64)>,
    witnesses: Vec<usize>,
}
#[derive(Default)]
pub(super) struct Ledger {
    generation: u64,
    cursors: HashMap<u64, (Value, [i64; 3], Continuation)>,
}
impl Ledger {
    pub(super) fn clear(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.cursors.clear();
    }
}

struct Hit {
    word: usize,
    lane: i64,
    start: i64,
    at: i64,
    row: Value,
}

impl Search {
    // One representative per successful page. Use the locally issued frame
    // key, never a search argument, inventory suggestion or model timestamp.
    pub(in crate::ask) fn observe_first(&self, kind: &str, items: &[Value], refs: &[Value]) {
        let Some(first) = items.first() else { return };
        let Some(row) = first["id"]
            .as_u64()
            .and_then(|id| id.checked_sub(1))
            .and_then(|index| refs.get(index as usize))
            .filter(|r| r["pending"] != true && r["discarded"] != true)
        else {
            return;
        };
        let Ok((lane, at)) = self.location(row) else {
            return;
        };
        if first["screen"] != lane + 1 || first["at"] != at || self.expired() {
            return;
        }
        self.discovery
            .observe(&json!({"kind":kind,"lane":lane,"at":at,"start":row["start"]}));
    }

    pub(crate) fn discover(&self, request: &Value, cancel: impl Fn() -> bool) -> Res<Value> {
        let grant = [self.scope.lane, self.scope.from, self.scope.until];
        let (query, mut state, generation) = {
            let mut ledger = self.discovery.pages.lock().map_err(|_| INVALID)?;
            if let Some(id) = request.get("cursor") {
                if request.as_object().is_none_or(|v| v.len() != 1) {
                    return Err(INVALID.into());
                }
                let (query, _, state) = ledger
                    .cursors
                    .remove(&id.as_u64().ok_or(INVALID)?)
                    .filter(|(_, scope, _)| *scope == grant)
                    .ok_or(INVALID)?;
                (query, state, ledger.generation)
            } else {
                self.bounds(request, true)?;
                (request.clone(), Continuation::default(), ledger.generation)
            }
        };
        let args = &query;
        let (lo, hi, selected) = self.bounds(args, true)?;
        let words = terms(args)?;
        let browse = words[0].is_empty();
        let bookmarks = args["bookmarks"] == true;
        let paged = !browse || bookmarks;
        let app = string(args, "app");
        let priority = self.scope.focus.filter(|&t| {
            (lo..hi).contains(&t)
                && (selected < 0
                    || self.scope.cursor_lane < 0
                    || self.scope.cursor_lane == selected)
                && !paged
                && app.is_empty()
                && args.get("from").is_none()
                && args.get("until").is_none()
        });
        let stopped = || self.expired() || cancel();
        self.take_lookup()?;
        if stopped() {
            return Err("已停止检索".into());
        }
        let limit = self.discovery.limit();
        let db = Archive::read_snapshot(&self.path)?;
        // Revoke stale continuations instead of resuming on another recording.
        if !state.witnesses.is_empty() {
            let refs = self.ids.lock().map_err(|_| INVALID)?;
            for index in &state.witnesses {
                if stopped() {
                    return Err("已停止检索".into());
                }
                self.recheck(&db, refs.get(*index).ok_or(INVALID)?)
                    .map_err(|_| INVALID)?;
            }
        }
        state.words.resize(words.len(), Word::default());
        let mut partial = false;
        let mut resume = Vec::new();
        let mut hits = Vec::new();
        let mut next = vec![None; words.len()];
        for (i, word) in words.iter().enumerate() {
            if state.words[i].done {
                continue;
            }
            let before = state.words[i].before;
            let mut page = if bookmarks {
                db.ask_bookmarks(word, &app, selected, lo, hi, before, 6, stopped)?
            } else {
                db.ask(word, &app, selected, lo, hi, before, 6, stopped)?
            };
            if stopped() {
                return Err("已停止检索".into());
            }
            if !page["next"].is_null() {
                next[i] = Some([
                    page["next"][0].as_i64().ok_or(INVALID)?,
                    page["next"][1].as_i64().ok_or(INVALID)?,
                ]);
                partial = true;
            }
            if !paged && priority.is_none() {
                for bounds in page["resume"].as_array().into_iter().flatten() {
                    let mut more = bounds.clone();
                    if app.is_empty() {
                        more["keyword"] = json!("");
                    } else {
                        more["app"] = json!(app);
                    }
                    resume.push(more);
                }
            }
            let mut rows = std::mem::take(page["items"].as_array_mut().ok_or("来源不可用")?);
            if let Some(t) = priority {
                for m in 0..=1 {
                    if (selected < 0 || m == selected)
                        && (self.scope.cursor_lane < 0 || m == self.scope.cursor_lane)
                    {
                        if let Ok(row) = db.moment(m, t) {
                            rows.retain(|r| r["id"] != row["id"]);
                            rows.insert(0, row)
                        }
                    }
                }
            }
            // Compress out already-delivered alternatives before interleaving.
            let mut rank = 0;
            for mut row in rows {
                let lane = row["m"].as_i64().ok_or(INVALID)?;
                let start = row["t"].as_i64().ok_or(INVALID)?;
                let at = if bookmarks {
                    row["at"].as_i64().ok_or(INVALID)?
                } else {
                    start.max(lo)
                };
                if !(0..=1).contains(&lane)
                    || selected >= 0 && lane != selected
                    || !(lo..hi).contains(&at)
                    || state.seen.contains(&(lane, at))
                {
                    continue;
                }
                let stop = db.ask_visible_until(
                    lane,
                    start,
                    row["stop"].as_i64().ok_or(INVALID)?.min(hi),
                )?;
                if at >= stop {
                    continue;
                }
                row["stop"] = json!(stop);
                let point = priority
                    .filter(|t| {
                        (at..stop).contains(t)
                            && (self.scope.cursor_lane < 0 || self.scope.cursor_lane == lane)
                    })
                    .unwrap_or(at);
                hits.push((
                    rank,
                    Hit {
                        word: i,
                        lane,
                        start,
                        at: point,
                        row,
                    },
                ));
                rank += 1;
            }
        }
        hits.sort_by_key(|(rank, _)| *rank);
        let mut anchors = HashSet::new();
        let mut unique = vec![];
        let mut pending = vec![];
        for (_, hit) in hits {
            if anchors.insert((hit.lane, hit.at)) && unique.len() < 6 {
                unique.push(hit);
            } else {
                pending.push((hit.word, hit.lane, hit.at));
            }
        }
        // A miss in one filter is no evidence of what was visible. Keep
        // bookmark lookups and continuation pages strictly scoped. Transport
        // deduplicates inventories only while the earlier reply is present.
        let inventory = !bookmarks
            && unique.is_empty()
            && (!browse || !app.is_empty())
            && state.seen.is_empty()
            && (browse || !partial);
        let candidates = if inventory {
            Some(foreground::summary(&db, selected, lo..hi, 4, 512, stopped)?)
        } else {
            None
        };
        for hit in &mut unique {
            let (frame, _, _) = db.ask_frame_at(hit.lane, hit.at)?;
            if frame.start != hit.start {
                return Err("来源已变化，请重新检索".into());
            }
            hit.row["appKey"] = json!(foreground::identity(&db, frame.app)?);
        }
        db.end_snapshot()?;
        let mut refs = self.ids.lock().map_err(|_| "无法保存来源")?;
        let mut ledger = self.discovery.pages.lock().map_err(|_| INVALID)?;
        if stopped() {
            return Err("已停止检索".into());
        }
        if generation != ledger.generation {
            return Err(INVALID.into());
        }
        let mut items = vec![];

        let mut blocked = false;
        let before_ids = refs.len();
        for Hit {
            word,
            lane,
            start,
            at,
            row,
        } in unique
        {
            let label = foreground::label(&string(&row, "app"));
            let excerpt = cut(&string(&row, "text"), 200);
            let mut source = json!({"start":start,"at":at,"lane":lane,"marks":row["marks"],
                "app":label,"appKey":row["appKey"],"text":excerpt,"keyword":words[word]});
            if bookmarks {
                source["bookmark"] = row["bookmark"].clone();
            }
            let Some((id, reused)) = issue(&mut refs, limit, source) else {
                blocked = true;
                partial = true;
                pending.push((word, lane, at));
                continue;
            };
            state.seen.insert((lane, at));
            state.witnesses.push(id - 1);
            let mut item = json!({"id":id,"at":at,"time":Local::label(at),"screen":lane+1,
                "app":label,"product":row["product"].as_str().map(foreground::label),
                "from":start.max(lo),"until":row["stop"],"ocr":excerpt,"keyword":words[word],"reused":reused});
            if browse {
                item["ocr_status"] = json!(if row["ocr_unavailable"] == true {
                    "unavailable"
                } else if row["ocr_indexed"] != true {
                    "unindexed"
                } else if excerpt.is_empty() {
                    "empty"
                } else {
                    "available"
                });
                if string(&row, "text").chars().nth(200).is_some() {
                    item["truncated"] = json!(true);
                }
            }
            if bookmarks {
                item["bookmarked"] = json!(true);
            }
            if !browse {
                item["oldest"] = json!(row["oldest"].as_i64().unwrap_or(at).clamp(lo, at));
                item["count"] = row["count"].clone();
            }
            if row["ocr_unavailable"] == true {
                item["ocr_unavailable"] = json!(true);
            }
            items.push(item);
        }
        // Keep a term's previous cursor when ANY of its hits was displaced.
        // Each per-display cursor is exclusive. A single UNTIL loses ties.
        let mut displaced = vec![false; words.len()];
        for (i, lane, at) in pending {
            if !state.seen.contains(&(lane, at)) {
                displaced[i] = true;
                partial = true;
            }
        }
        let remaining = limit.saturating_sub(used(&refs));
        if partial && remaining == 0 && refs.len() == before_ids && (blocked || !bookmarks) {
            return Err(FULL.into());
        }
        if stopped() {
            refs.truncate(before_ids);
            return Err("已停止检索".into());
        }
        // More bookmarks may point to different times on the same held frame.
        if paged && partial && !blocked && (remaining > 0 || bookmarks) {
            for (i, word) in state.words.iter_mut().enumerate() {
                if !displaced[i] {
                    word.before = next[i];
                    word.done = next[i].is_none();
                }
            }
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            ledger.cursors.insert(id, (query.clone(), grant, state));
            resume.push(json!({"cursor":id}));
        }
        let status = if !items.is_empty() {
            "matched"
        } else if partial {
            "incomplete"
        } else if browse {
            "no_matching_record"
        } else {
            "no_literal_match"
        };
        let mut page = json!({"from":lo,"until":hi,"items":items,"remaining":remaining,
            "coverage":self.scope.coverage(lo,hi,args,&items),
            "evidence":if browse {"foreground_and_optional_ocr"} else {"literal_ocr"},
            "status":status,"partial":partial});
        if partial && remaining == 0 && resume.is_empty() {
            page["note"] = json!("新画面已达上限。可用 read_moment 继续核实已有来源。");
        } else if !resume.is_empty() {
            page["resume"] = json!(resume);
            page["note"] =
                json!("尚未查完。可将 resume 中每一项分别作为 search_history 的参数续查。");
        }
        if let Some(mut candidates) = candidates {
            candidates["note"] = json!("同一时段的前台候选，独立于检索条件，非文字命中。用 list_apps 或按应用复查。文字未命中不能判断未打开。");
            page["foreground"] = candidates;
        }
        self.completed.fetch_add(1, Ordering::Relaxed);
        self.observe_first("match", &items, &refs);
        Ok(page)
    }
}
