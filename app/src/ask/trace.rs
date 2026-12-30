//! Public events from successful, scoped reads. No model-generated coordinates,
//! task arguments, OCR text or pixels enter the follow stream.
use super::*;
use crate::events::{diagnostics::Phase, Camera, Focus, Hub};

#[derive(Default)]
pub(super) struct Trace {
    events: Option<Hub>,
    steps: Vec<Value>,
    notes: Vec<Value>,
    stages: Vec<String>,
    serial: u64,
    observations: u64,
    preview: Vec<Value>,
    preview_seq: u64,
}
impl Trace {
    pub(super) fn bind(&mut self, hub: Hub) {
        self.events = Some(hub);
    }
    pub(super) fn new_turn(&mut self) {
        let events = self.events.take();
        *self = Self {
            events,
            ..Self::default()
        };
    }
    fn publish(&mut self, phase: Phase) {
        if let Some(hub) = &self.events {
            hub.camera(
                Camera {
                    committed: self.steps.last().and_then(Focus::read),
                    candidate: self.preview.last().and_then(Focus::read),
                    confirmed_seq: self.observations,
                    preview_seq: self.preview_seq,
                },
                phase,
            );
        } else {
            self.serial = self.serial.wrapping_add(1);
        }
    }
    pub(super) fn note(&mut self, row: Value) {
        if self.notes.len() < 24
            && row["text"].is_string()
            && !self.notes.iter().any(|n| n["text"] == row["text"])
        {
            self.notes.push(row);
        }
    }
    fn position(r: &Value, kind: &str) -> Option<Value> {
        if !matches!(r["lane"].as_i64(), Some(0 | 1))
            || !(1..=r["at"].as_i64()?).contains(&r["start"].as_i64()?)
        {
            return None;
        }
        let mut step = json!({"kind":kind, "lane":r["lane"], "at":r["at"],"start":r["start"],"crop":r["crop"]==true,"bounds":[0,0,10000,10000]});
        if r["crop"] == true {
            region(r).ok()?;
            step["bounds"] = r["bounds"].clone();
        }
        Some(step)
    }
    // This transient local projection never enters steps, observations,
    // receipts or the completed answer. Keep the ends of large comparisons.
    pub(super) fn begin_preview(&mut self, images: &[Value]) -> Option<u64> {
        let kind = if images.len() > 1 {
            "compare"
        } else {
            "inspect"
        };
        let mut positions = Vec::new();
        for (i, row) in images.iter().enumerate() {
            if i < 3 || i + 1 == images.len() {
                positions.push(Self::position(row, kind)?);
            }
        }
        if positions.is_empty() {
            return None;
        }
        self.preview = positions;
        self.preview_seq += 1;
        self.publish(Phase::Preview);
        Some(self.preview_seq)
    }
    pub(super) fn end_preview(&mut self, seq: u64) {
        if seq == self.preview_seq && !self.preview.is_empty() {
            self.preview.clear();
            self.publish(Phase::Withdrawn);
        }
    }
    pub(super) fn observe(&mut self, r: &Value) {
        let kind = match r["kind"].as_str() {
            Some("match") => "match",
            Some("sample") => "sample",
            Some("text") => "text",
            Some("compare") => "compare",
            _ => "inspect",
        };
        let Some(step) = Self::position(r, kind) else {
            return;
        };
        let delivered = matches!(kind, "inspect" | "compare");
        if delivered {
            self.preview.clear();
        }
        if self.steps.last() == Some(&step) {
            if delivered {
                self.publish(Phase::Delivered);
            }
            return;
        }
        if self.steps.len() == 32 {
            self.steps.remove(0);
        }
        self.steps.push(step);
        self.observations += 1;
        self.publish(if delivered {
            Phase::Delivered
        } else {
            Phase::Selected
        });
    }
    pub(super) fn render(&self, out: &mut Value, done: bool) {
        if !self.stages.is_empty() {
            out["stages"] = json!(self.stages);
        }
        if !done && self.events.is_some() {
            return;
        }
        if !done && !self.preview.is_empty() {
            out["focusPreview"] = json!(self.preview);
            out["previewSeq"] = json!(self.preview_seq);
        }
        if done {
            if !self.steps.is_empty() {
                out["trail"] = json!(self.steps);
            }
        } else if let Some(last) = self.steps.last() {
            // Fast tools can finish together between two UI messages. Retain
            // the latest four host-issued positions, never pixels or OCR.
            out["focus"] = last.clone();
            out["focusSeq"] = json!(self.observations);
            if self.steps.len() > 1 {
                let n = self.steps.len();
                out["focusLead"] = json!(&self.steps[n.saturating_sub(4)..n - 1]);
            }
        }
    }
}
impl sight::Eyes {
    pub(super) fn public_stage(&self, raw: &str) {
        let clean = extract_links(raw, 0, true).0;
        let line: String = clean
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(360)
            .collect();
        if line.is_empty() {
            return;
        }
        if let Ok(mut t) = self.s.discovery.trace.lock() {
            if t.stages.last() == Some(&line) {
                return;
            }
            if t.stages.len() >= 12 {
                t.stages.remove(0);
            }
            t.stages.push(line);
            t.serial = t.serial.wrapping_add(1);
        }
    }
    pub(super) fn events(&self) -> Option<Hub> {
        self.s.discovery.trace.lock().ok()?.events.clone()
    }
    pub(super) fn revision(&self) -> u64 {
        self.s
            .discovery
            .trace
            .lock()
            .map(|t| t.serial)
            .unwrap_or_default()
    }
}

fn region(r: &Value) -> Res<[f64; 4]> {
    let bad = "选区已失效，请重新框选";
    if r["bounds"].as_array().map(Vec::len) != Some(4) {
        return Err(bad.into());
    }
    let [Some(x), Some(y), Some(u), Some(v)] = [0usize, 1, 2, 3].map(|i| r["bounds"][i].as_i64())
    else {
        return Err(bad.into());
    };
    if x < 0 || y < 0 || u > 10000 || v > 10000 || u <= x || v <= y {
        return Err(bad.into());
    }
    Ok([x, y, u - x, v - y].map(|n| n as f64 / 10000.0))
}
pub(super) fn selection(r: &Value, lane: i64, t: i64, start: i64) -> Res<Option<[f64; 4]>> {
    if r.is_null() {
        return Ok(None);
    }
    if r["lane"] != lane || r["at"] != t || r["start"] != start {
        return Err("所选画面已变化，请重新框选".into());
    }
    region(r).map(Some)
}

pub(super) fn hints(out: &mut Value, v: &Value, s: &Search) {
    if v["memoryEnabled"] == true {
        if let Ok(mut t) = s.discovery.trace.lock() {
            for row in ["recalled", "summary"]
                .into_iter()
                .flat_map(|k| v["memoryContext"][k].as_array().into_iter().flatten())
            {
                t.note(row.clone());
            }
            if !t.notes.is_empty() {
                out["memoryUsed"] = json!(t.notes.len());
                out["memoryHints"] = json!(t.notes);
            }
        }
    }
    if s.discovery.pictures.sent() {
        out["decisionImage"] = json!(true);
    }
}

#[test]
fn selection_is_bound_to_one_visible_frame() {
    let mut r = json!({"lane":1,"at":32,"start":18,"bounds":[2500,0,10000,5000]});
    assert_eq!(
        selection(&r, 1, 32, 18).unwrap(),
        Some([0.25, 0.0, 0.75, 0.5])
    );
    assert!(selection(&r, 0, 32, 18).is_err());
    assert!(selection(&r, 1, 31, 18).is_err());
    assert!(selection(&r, 1, 32, 19).is_err());
    r["bounds"] = json!([0, 4, 11000, 400]);
    assert!(selection(&r, 1, 32, 18).is_err());
}
