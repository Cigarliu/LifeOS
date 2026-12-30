use serde_json::{json, Value};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Visit {
    Match,
    Sample,
    Text,
    Inspect,
    Compare,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Focus {
    pub lane: i32,
    pub at: i64,
    pub start: i64,
    pub bounds: [i64; 4],
    pub kind: Visit,
}

impl Focus {
    pub(crate) fn read(j: &Value) -> Option<Self> {
        let lane = j["lane"].as_i64()?;
        let at = j["at"].as_i64()?;
        let start = j["start"].as_i64()?;
        if !(0..=1).contains(&lane) || !(1..=at).contains(&start) {
            return None;
        }
        let mut bounds = [0, 0, 10000, 10000];
        if !j["bounds"].is_null() {
            let values = j["bounds"].as_array()?;
            if values.len() != 4 {
                return None;
            }
            for (out, value) in bounds.iter_mut().zip(values) {
                *out = value.as_i64()?;
                if !(0..=10000).contains(out) {
                    return None;
                }
            }
            if bounds[2] <= bounds[0] || bounds[3] <= bounds[1] {
                return None;
            }
        } else if j["crop"] == true {
            return None;
        }
        let kind = match j["kind"].as_str() {
            Some("match") => Visit::Match,
            Some("sample") => Visit::Sample,
            Some("text") => Visit::Text,
            Some("compare") => Visit::Compare,
            Some("inspect") | None => Visit::Inspect,
            _ => return None,
        };
        Some(Self {
            lane: lane as i32,
            at,
            start,
            bounds,
            kind,
        })
    }
}
impl Focus {
    pub(crate) fn location(self) -> Value {
        let kind = match self.kind {
            Visit::Match => "match",
            Visit::Sample => "sample",
            Visit::Text => "text",
            Visit::Compare => "compare",
            Visit::Inspect => "inspect",
        };
        json!({"kind":kind,"lane":self.lane,"at":self.at,"start":self.start,
               "bounds":self.bounds,"crop": self.bounds != [0,0,10000,10000]})
    }
}
