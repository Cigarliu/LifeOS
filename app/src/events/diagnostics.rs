//! Optional in-memory diagnostics. A trace describes event ordering, never
//! authority to replay a command, a permission or a request to a model.
#[cfg(any(test, feature = "acceptance"))]
use super::Key;
use super::Stamp;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
    time::Instant,
};

const LIMIT: usize = 2048;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(crate) enum Phase {
    Started,
    ToolStarted,
    ToolFinished,
    Selected,
    Preview,
    Withdrawn,
    Delivered,
    Usage,
    UiReceived,
    DecodeRequested,
    Decoded,
    Presented,
    Paused,
    Resumed,
    Denied,
    Cancelled,
    Failed,
    Completed,
}

struct Ring {
    entries: VecDeque<(u64, Stamp, Phase)>,
    overwritten: u64,
}

pub(crate) struct Recorder {
    start: Instant,
    capacity: usize,
    ring: Mutex<Ring>,
    dropped: AtomicU64,
}

impl std::fmt::Debug for Recorder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Recorder")
            .field("enabled", &(self.capacity > 0))
            .field("capacity", &self.capacity)
            .finish_non_exhaustive()
    }
}

impl Recorder {
    pub(crate) fn new(capacity: usize) -> Self {
        let capacity = capacity.min(LIMIT);
        Self {
            start: Instant::now(),
            capacity,
            ring: Mutex::new(Ring {
                entries: VecDeque::with_capacity(capacity),
                overwritten: 0,
            }),
            dropped: AtomicU64::new(0),
        }
    }

    pub(crate) fn record(&self, stamp: Stamp, phase: Phase) {
        if self.capacity == 0 {
            return;
        }
        // Never wait for another observer or for serialization. Allocate
        // neither JSON nor strings on the path from selection to display.
        let Ok(mut ring) = self.ring.try_lock() else {
            self.dropped.fetch_add(1, Ordering::Relaxed);
            return;
        };
        if ring.entries.len() == self.capacity {
            ring.entries.pop_front();
            ring.overwritten = ring.overwritten.saturating_add(1);
        }
        let us = self.start.elapsed().as_micros().min(u64::MAX as u128) as u64;
        ring.entries.push_back((us, stamp, phase));
    }

    pub(crate) fn snapshot(&self) -> Value {
        // Allocate outside the lock. Never serialize raw stamps: e.g. mid
        // and request may encode an absolute time. Ordinals are local to
        // this export, so a later export cannot restore evicted identifiers.
        let mut entries = Vec::with_capacity(self.capacity);
        let (overwritten, dropped) = {
            let ring = self.ring.lock().unwrap_or_else(|e| e.into_inner());
            entries.extend(ring.entries.iter().copied());
            (ring.overwritten, self.dropped.load(Ordering::Relaxed))
        };
        let mut aliases: [HashMap<u64, u64>; 5] = Default::default();
        let mut alias = |field: usize, value: u64| {
            if value == 0 {
                return 0;
            }
            let ids = &mut aliases[field];
            let next = ids.len() as u64 + 1;
            *ids.entry(value).or_insert(next)
        };
        let rows: Vec<_> = entries
            .into_iter()
            .map(|(us, s, phase)| Row {
                us,
                phase,
                seq: s.seq,
                request: alias(0, s.key.request as u64),
                cid: alias(1, s.key.cid as u64),
                mid: alias(2, s.key.mid as u64),
                revision: alias(3, s.key.revision),
                tool: alias(4, s.tool),
            })
            .collect();
        json!({"version":1,"capacity":self.capacity,"overwritten":overwritten,"dropped":dropped,
            "events":rows,"stats":statistics(&rows)})
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    us: u64,
    phase: Phase,
    request: u64,
    cid: u64,
    mid: u64,
    revision: u64,
    seq: u64,
    tool: u64,
}

fn latency(mut samples: Vec<u64>) -> Value {
    if samples.is_empty() {
        return json!({"samples":0});
    }
    samples.sort_unstable();
    let n = samples.len();
    json!({"samples":n, "p50_us":samples[(n-1)/2],
           "p95_us":samples[(n*95).div_ceil(100)-1],"max_us":samples[n-1]})
}

// All findings are descriptive. Omitted samples, a cache hit or a reopened
// view can legitimately leave an unmatched phase. Never guess its time.
fn statistics(rows: &[Row]) -> Value {
    use Phase::*;
    let mut seen = HashSet::new();
    let mut high = HashMap::new();
    let mut cancelled = HashSet::new();
    let mut denied = HashSet::new();
    let mut paused = HashSet::new();
    let mut resuming = HashSet::new();
    let mut redisplays = 0;
    let (mut repeats, mut reordered, mut late, mut during_pause, mut after_denial) =
        (0, 0, 0, 0, 0);
    let mut starts = HashMap::new();
    let mut decoding = HashMap::new();
    let mut ui = Vec::new();
    let mut decode = Vec::new();
    let mut presented = Vec::new();
    for row in rows {
        let key = (row.cid, row.request, row.mid, row.revision);
        let id = (key, row.seq, row.tool);
        if matches!(
            row.phase,
            Preview | Delivered | UiReceived | Decoded | Presented
        ) && cancelled.contains(&key)
        {
            late += 1;
        }
        if row.phase == Presented && paused.contains(&key) {
            during_pause += 1;
        }
        if matches!(row.phase, Preview | Delivered)
            && row.tool != 0
            && denied.contains(&(key, row.tool))
        {
            after_denial += 1;
        }
        match row.phase {
            Cancelled => {
                cancelled.insert(key);
            }
            Denied => {
                denied.insert((key, row.tool));
            }
            Paused => {
                paused.insert(key);
                resuming.remove(&key);
            }
            Resumed => {
                if paused.remove(&key) {
                    resuming.insert(key);
                }
            }
            _ => {}
        }
        if row.seq == 0
            || !matches!(
                row.phase,
                Selected | Preview | UiReceived | DecodeRequested | Decoded | Presented
            )
        {
            continue;
        }
        // A manual resume can legitimately present the same frame again.
        // It is neither a duplicate notification nor a new latency sample.
        let resumed = row.phase == Presented && resuming.remove(&key);
        if !seen.insert((id, row.phase)) {
            if resumed {
                redisplays += 1;
            } else {
                repeats += 1;
            }
            continue;
        }
        let highest = high.entry((key, row.phase)).or_insert(0);
        if row.seq < *highest {
            reordered += 1;
        }
        *highest = row.seq.max(*highest);
        match row.phase {
            Selected | Preview => {
                starts.entry(id).or_insert(row.us);
            }
            DecodeRequested => {
                decoding.insert(id, row.us);
            }
            Decoded => {
                if let Some(&t) = decoding.get(&id) {
                    decode.push(row.us - t);
                }
            }
            UiReceived | Presented => {
                if let Some(&t) = starts.get(&id) {
                    if row.phase == UiReceived {
                        ui.push(row.us - t);
                    } else {
                        presented.push(row.us - t);
                    }
                }
            }
            _ => {}
        }
    }
    json!({"resumed_presentations":redisplays, "repeated_phases": repeats, "out_of_order":reordered, "late_after_cancel":late,
        "view_after_denial":after_denial, "presented_while_paused":during_pause,
        "selection_to_ui":latency(ui), "decode":latency(decode), "selection_to_presented":latency(presented)})
}

// Deterministic, clock-free visitor for QA. Preserve arrival order, including
// duplicate stamps and equal timestamps. Validate the whole input before
// delivering even one event to the test reducer.
#[cfg(any(test, feature = "acceptance"))]
pub(crate) fn replay(report: &Value, mut visit: impl FnMut(u64, Stamp, Phase)) -> Option<Value> {
    let entries = report["events"].as_array()?;
    let capacity = report["capacity"].as_u64()?;
    if report["version"] != 1 || capacity > LIMIT as u64 || entries.len() as u64 > capacity {
        return None;
    }
    let mut rows = Vec::with_capacity(entries.len());
    let mut prev_us = 0;
    for item in entries {
        let r = Row::deserialize(item).ok()?;
        let aliases = [r.request, r.cid, r.mid, r.revision, r.tool];
        if r.us < prev_us || aliases.iter().any(|&id| id > entries.len() as u64) {
            return None;
        }
        prev_us = r.us;
        rows.push(r);
    }
    for r in &rows {
        let key = Key {
            request: r.request as i64,
            cid: r.cid as i64,
            mid: r.mid as i64,
            revision: r.revision,
        };
        visit(
            r.us,
            Stamp {
                key,
                seq: r.seq,
                tool: r.tool,
            },
            r.phase,
        );
    }
    Some(statistics(&rows))
}

#[cfg(test)]
mod tests {
    use super::{Phase::*, *};

    fn stamp(seq: u64) -> Stamp {
        Stamp {
            key: Key {
                cid: 1_818_123_456_789,
                mid: 1_818_123_456_800,
                request: 1_818_123_456_811,
                revision: 4_999_199,
            },
            seq,
            tool: 8_877_221,
        }
    }

    #[test]
    fn missing_observer_and_a_busy_reader_cannot_block_or_grow_the_buffer() {
        let off = Recorder::new(0);
        off.record(stamp(1), Started);
        assert_eq!(off.snapshot()["events"], json!([]));
        let slow = Recorder::new(3);
        {
            // Holding the lock across this call proves record() never waits.
            let _reader = slow.ring.lock().unwrap();
            slow.record(stamp(1), Selected);
        }
        for seq in 1..=10_000 {
            slow.record(stamp(seq), Selected);
        }
        let report = slow.snapshot();
        assert_eq!(report["overwritten"], 9_997);
        assert_eq!(report["dropped"], 1);
        assert_eq!(report["events"][0]["seq"], 9_998);
        let mut seen = vec![];
        let stats = replay(&report, |_, s, _| seen.push(s.seq)).unwrap();
        assert_eq!(seen, [9998, 9999, 10000]);
        assert_eq!(stats, report["stats"]);
        assert_eq!(stats["selection_to_presented"], json!({"samples":0}));
    }

    #[test]
    fn explicit_resume_is_one_expected_redraw_and_does_not_skew_latency() {
        use Phase::*;
        let recorder = Recorder::new(16);
        for p in [
            Preview, UiReceived, Presented, Paused, Resumed, Presented, Presented,
        ] {
            recorder.record(stamp(1), p);
        }
        let report = recorder.snapshot();
        let stats = &report["stats"];
        assert_eq!(stats["resumed_presentations"], 1);
        assert_eq!(stats["repeated_phases"], 1);
        assert_eq!(stats["selection_to_presented"]["samples"], 1);
        assert_eq!(replay(&report, |_, _, _| {}).unwrap(), *stats);
    }
    #[test]
    fn ordered_replay_is_redacted_isolates_turns_and_exposes_late_arrivals() {
        let recorder = Recorder::new(32);
        let old = stamp(3);
        let mut next = old;
        next.key.mid += 1;
        let mut reopened = next;
        reopened.key.revision += 1;
        for (s, p) in [
            (old, Started),
            (old, Selected),
            (old, UiReceived),
            (old, UiReceived),
            (stamp(2), UiReceived),
            (old, Denied),
            (old, Preview),
            (old, Cancelled),
            (old, Decoded),
            (old, Presented),
            (next, Preview),
            (next, Paused),
            (next, Presented),
            (next, Resumed),
            (next, Completed),
            (reopened, Selected),
            (reopened, UiReceived),
            (reopened, Presented),
        ] {
            recorder.record(s, p);
        }
        assert_eq!(
            format!("{recorder:?}"),
            "Recorder { enabled: true, capacity: 32, .. }"
        );
        let report = recorder.snapshot();
        let compact = report.to_string();
        for value in ["1818123456", "4999199", "8877221"] {
            assert!(!compact.contains(value));
        }
        assert_eq!(report["events"][10]["mid"], 2);
        assert_eq!(report["events"][15]["revision"], 2);
        let stats = &report["stats"];
        assert_eq!(stats["repeated_phases"], 1);
        assert_eq!(stats["out_of_order"], 1);
        assert_eq!(stats["view_after_denial"], 1);
        assert_eq!(stats["late_after_cancel"], 2);
        assert_eq!(stats["presented_while_paused"], 1);
        let mut first = Vec::new();
        let capture =
            |buffer: &mut Vec<_>| replay(&report, |t, s, p| buffer.push((t, s, p))).unwrap();
        assert_eq!(capture(&mut first), *stats);
        let mut second = Vec::new();
        assert_eq!(capture(&mut second), *stats);
        assert_eq!(first, second);
        assert_eq!(first.len(), 18);
        assert_eq!(first[3].1.seq, 3);
        assert_eq!(first[4].1.seq, 2);
    }

    #[test]
    fn decoding_and_selection_must_correlate_by_the_same_stamp() {
        let recorder = Recorder::new(8);
        for (n, p) in [
            (7, Selected),
            (7, UiReceived),
            (7, DecodeRequested),
            (8, Decoded),
            (7, Decoded),
            (7, Presented),
        ] {
            recorder.record(stamp(n), p);
        }
        let mut report = recorder.snapshot();
        for (i, t) in [1, 3, 5, 6, 12, 19].into_iter().enumerate() {
            report["events"][i]["us"] = json!(t);
        }
        let stats = replay(&report, |_, _, _| {}).unwrap();
        for (key, delta) in [
            ("selection_to_ui", 2),
            ("decode", 7),
            ("selection_to_presented", 18),
        ] {
            assert_eq!(stats[key]["samples"], 1);
            assert_eq!(stats[key]["p95_us"], delta);
        }
        // One invalid tail row must not partially replay earlier rows.
        for (k, v) in [
            ("us", json!(11)),
            ("unknown", json!(1)),
            ("phase", json!("Grant")),
        ] {
            let mut invalid = report.clone();
            invalid["events"][5][k] = v;
            assert!(replay(&invalid, |_, _, _| panic!("unexpected callback")).is_none());
        }
    }
}
