//! Foreground observations belong to a screen and a recorded interval.
//! They are independent of OCR, and never assert launch or user activity.
use super::*;

pub(super) fn label(raw: &str) -> String {
    // The recorder supplies the executable stem only. Never forward a path
    // or a forged multiple-line label from an old or imported archive.
    if raw.contains(['/', '\\', ':', '@'])
        || raw.chars().any(|ch| {
            ch.is_control()
                || matches!(ch,
        '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{200b}'..='\u{200f}' | '\u{feff}')
        })
    {
        return String::new();
    }
    cut(raw.trim(), 80)
}

pub(super) fn identity(db: &Archive, app: i64) -> Res<String> {
    let key = db.app_identity(app)?;
    if key.is_empty() {
        return Err("无法核实应用身份".into());
    }
    Ok(key)
}

// Preserve the identities from the verified snapshot for the encrypted
// transcript. Do not look them up again when a turn is saved, since a row
// at the same position could already belong to another application.
pub(super) fn links(out: &mut Value, kind: &str, mut rows: Vec<Value>) -> Res<()> {
    if !rows.is_empty() {
        let mut keys = Vec::with_capacity(rows.len());
        for row in &mut rows {
            let key = row
                .as_object_mut()
                .and_then(|r| r.remove("appKey"))
                .filter(|v| v.as_str().is_some_and(|s| !s.is_empty()))
                .ok_or("无法核实应用身份")?;
            keys.push(key);
        }
        out["sourceGuards"][kind] = Value::Array(keys);
    }
    out[kind] = Value::Array(rows);
    Ok(())
}

// A follow-up can refer to the last actual view even if a full page of
// text matches displaced it. Never transfer a prior tool ID, pixel or app.
pub(super) fn last_view(row: &Value, old: &Scope) -> Option<Value> {
    let last = row["views"].as_array()?.last()?;
    let lane = last["lane"].as_i64()?;
    let at = last["at"].as_i64()?;
    let start = last["start"].as_i64()?;
    if !matches!(lane, 0 | 1)
        || (old.lane >= 0 && old.lane != lane)
        || !(old.from..old.until).contains(&at)
        || !(1..=at).contains(&start)
    {
        return None;
    }
    let mut hint = json!({"screen":lane+1,"at":at});
    if last["crop"] == true {
        let [x, y, w, h] = trace::selection(last, lane, at, start).ok()??;
        hint["region"] = json!({"x":x,"y":y,"width":w,"height":h});
    }
    Some(hint)
}

impl Scope {
    // A query can span the cursor and still omit its frame: different
    // screen, sampling, OCR/app filter, page limit or an actual recording gap.
    // Report only what was returned. Never read extra frames to fill a miss.
    pub(super) fn coverage(&self, lo: i64, hi: i64, args: &Value, items: &[Value]) -> Value {
        let mut cursor = vec![];
        if let Some(t) = self.focus {
            for m in 0..=1 {
                if (self.cursor_lane >= 0 && self.cursor_lane != m)
                    || (self.lane >= 0 && self.lane != m)
                {
                    continue;
                }
                let screen = m + 1;
                let status = if t < lo {
                    "before_range"
                } else if t >= hi {
                    "after_range"
                } else if args["screen"].as_i64().is_some_and(|n| n != screen) {
                    "other_screen"
                } else if items.iter().any(|row| {
                    row["screen"] == screen
                        && row["from"].as_i64().is_some_and(|a| a <= t)
                        && row["until"].as_i64().is_some_and(|b| t < b)
                }) {
                    "returned"
                } else {
                    "not_in_items"
                };
                cursor.push(json!({"screen":screen,"status":status}));
            }
        }
        json!({
            "local_from":Local::label(lo),"local_last":Local::label(hi-1),
            "clipped":args["from"].as_i64().is_some_and(|t|t!=lo) ||
                      args["until"].as_i64().is_some_and(|t|t!=hi),
            "cursor":cursor,
            "cursor_in_time_range":self.focus.map(|t| (lo..hi).contains(&t))
        })
    }
}

// Freeze just the frame identities for the one-shot consent comparison.
// An empty list is meaningful: a new frame must not fill a gap after consent.
// Discard any keys supplied by the caller, even when tools are disabled.
pub(super) fn bind(s: &Search, ep: &crate::model_config::Config, v: &mut Value) {
    v["oldCursor"] = Value::Null;
    v["cursorBindings"] = Value::Null;
    if !ep.tools || s.expired() {
        return;
    }
    let Some(at) = s
        .scope
        .focus
        .filter(|&t| v["at"] == t && (s.scope.from..s.scope.until).contains(&t))
    else {
        return;
    };
    // Older clients may omit the cursor screen. Do not infer that they
    // selected both screens or admit a later unbound visual lookup.
    v["cursorBindings"] = json!([]);
    if s.scope.lane < 0 && v.get("cursorLane").is_none() {
        return;
    }
    let selected = s.scope.cursor_lane;
    let mut keys = vec![];
    if let Ok(db) = Archive::cursor_snapshot(&s.path) {
        for lane in 0..=1 {
            if selected >= 0 && lane != selected || s.scope.lane >= 0 && lane != s.scope.lane {
                continue;
            }
            if let Ok((frame, _, _)) = db.ask_frame_at(lane, at) {
                if let Ok(key) = db.app_identity(frame.app) {
                    if !key.is_empty() {
                        keys.push(json!({"lane":lane, "at":at, "start":frame.start, "appKey":key}));
                    }
                }
            }
        }
        if db.end_snapshot().is_err() {
            keys.clear();
        }
    }
    if selected >= 0 {
        if let Some(key) = keys.first() {
            v["oldCursor"] = json!({"at":at,"lane":selected,"start":key["start"]});
        }
    }
    v["cursorBindings"] = Value::Array(keys);
}

pub(super) fn bound(
    db: &Archive,
    keys: &Value,
    lane: i64,
    at: i64,
    frame: &crate::archive::ask_read::Frame,
) -> bool {
    keys.as_array().into_iter().flatten().any(|k| {
        k["lane"] == lane
            && k["at"] == at
            && k["start"] == frame.start
            && db
                .app_identity(frame.app)
                .is_ok_and(|key| !key.is_empty() && k["appKey"] == key)
    })
}

// Send only the current cursor, as untrusted user-role data. No automatic
// search, OCR, image attachment, source allocation or permission widening.
pub(super) fn prompt(
    s: &Search,
    ep: &crate::model_config::Config,
    v: &Value,
    eyes: &sight::Eyes,
) -> (String, bool) {
    let q = string(v, "q");
    let mut data = json!({"question":q});
    if ep.tools
        && ep.memories
        && ["summary", "recalled"].iter().any(|k| {
            v["memoryContext"][*k]
                .as_array()
                .is_some_and(|rows| !rows.is_empty())
        })
    {
        data["memoryContext"] = v["memoryContext"].clone();
    }
    if !ep.soul.is_empty() {
        data["soul"] = json!(ep.soul);
    }
    if ep.tools && !s.expired() {
        if let Some((selected, at)) = eyes
            .cursor()
            .filter(|&(_, t)| v["at"] == t && (s.scope.from..s.scope.until).contains(&t))
        {
            let mut observed = vec![];
            if let Ok(db) = Archive::cursor_snapshot(&s.path) {
                for lane in 0..=1 {
                    if selected >= 0 && selected != lane
                        || s.scope.lane >= 0 && s.scope.lane != lane
                    {
                        continue;
                    }
                    let Ok((frame, name, product)) = db.ask_frame_at(lane, at) else {
                        continue;
                    };
                    if !bound(&db, &v["cursorBindings"], lane, at, &frame) {
                        continue;
                    }
                    let Ok(stop) = db.ask_stop(frame.start, frame.stop.min(s.scope.until)) else {
                        continue;
                    };
                    if stop <= at {
                        continue;
                    }
                    observed.push(json!({"screen":lane+1,"app":label(&name),
                        "product":product.as_deref().map(label),"from":frame.start.max(s.scope.from),"until":stop}));
                }
                if db.end_snapshot().is_err() {
                    observed.clear();
                }
            }
            let unavailable: Vec<_> = (0..=1)
                .filter(|&m| {
                    (selected < 0 || m == selected)
                        && (s.scope.lane < 0 || m == s.scope.lane)
                        && !observed.iter().any(|row| row["screen"] == m + 1)
                })
                .map(|m| m + 1)
                .collect();
            data["cursor_foreground"] = json!({"at":at,"time":Local::label(at),
                "items":observed,"unavailable_screens":unavailable});
        }
    }
    let with_cursor = data["cursor_foreground"].is_object();
    if !with_cursor && ep.soul.is_empty() && !data["memoryContext"].is_object() {
        (q, false)
    } else {
        (data.to_string(), with_cursor)
    }
}

struct App {
    id: i64,
    at: i64,
    from: i64,
    until: i64,
    runs: usize,
    duration: i64,
    indexed: bool,
}

// Newest continuous run for each distinct app plus aggregate coverage over
// scanned, valid intervals. Do not bridge gaps, other apps or interruptions.
// An empty OCR result can request a smaller version in the same snapshot.
pub(super) fn summary(
    db: &Archive,
    selected: i64,
    range: std::ops::Range<i64>,
    cap: usize,
    budget: usize,
    stopped: impl Fn() -> bool,
) -> Res<Value> {
    let (lo, hi) = (range.start, range.end);
    let mut items = vec![];
    let mut resume = vec![];
    let mut screens = vec![];
    for lane in 0..=1 {
        if selected >= 0 && lane != selected {
            continue;
        }
        let mut groups: Vec<App> = vec![];
        let (mut count, mut recorded, mut indexed) = (0, 0, 0);
        let (mut cursor, mut boundary, mut previous) = (hi, hi, None);
        let mut more = false;
        db.ask_recent(lane, lo, hi, budget + 1, |row, has_ocr| {
            if stopped() {
                return Err("已停止检索".into());
            }
            if more || count == budget {
                more = true;
                return Ok(());
            }
            let at = row.start;
            let stop = row.stop.min(boundary);
            let id = row.app;
            if at < stop && db.ask_app(id).is_some() {
                let duration = stop - at;
                if let Some(g) = groups.iter_mut().find(|g| g.id == id) {
                    if previous != Some(id) || stop != boundary {
                        g.runs += 1;
                    } else if g.runs == 1 {
                        g.from = at;
                    }
                    g.duration += duration;
                    g.indexed |= has_ocr;
                } else if groups.len() >= cap {
                    more = true;
                    return Ok(());
                } else {
                    groups.push(App {
                        id,
                        at,
                        from: at,
                        until: stop,
                        runs: 1,
                        duration,
                        indexed: has_ocr,
                    });
                }
                previous = Some(id);
                recorded += duration;
                if has_ocr {
                    indexed += duration
                }
            } else {
                previous = None;
            }
            boundary = at;
            count += 1;
            cursor = at;
            Ok(())
        })?;
        for app in groups {
            items.push(json!({
                "screen":lane+1,"app":label(db.ask_app(app.id).unwrap_or_default()),
                "product":db.product_title(app.id).map(label),"at":app.at,"time":Local::label(app.at),"from":app.from,"until":app.until,
                "runs":app.runs,"observed_ms":app.duration,"has_ocr":app.indexed
            }));
        }
        if more && cursor > lo {
            resume.push(json!({"screen":lane+1,"from":lo,"until":cursor}));
        }
        screens.push(
            json!({"screen":lane+1,"scanned_from":if more {cursor}else{lo},
            "recorded_ms":recorded,"with_ocr_ms":indexed,"frames_scanned":count}),
        );
    }
    Ok(json!({"items":items,"partial":!resume.is_empty(),"resume":resume,"screens":screens}))
}
