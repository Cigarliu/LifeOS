//! Per-request channels for Ask. No global registry, threads, UI imports or
//! per-token Win32 messages. The only callback enqueues a wake on the owner.
//! Confirmations, commits, cancellation and draft recovery never use lossy lanes.
pub(crate) mod background;
pub(crate) mod diagnostics;
mod focus;
pub(crate) use focus::Focus;
#[cfg(windows)]
pub(crate) use focus::Visit;
#[cfg(test)]
mod tests;
use diagnostics::{Phase, Recorder};
use serde_json::Value;
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc, Mutex,
};
use tokio::sync::{broadcast, watch};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Key {
    pub request: i64,
    pub cid: i64,
    pub mid: i64,
    pub revision: u64,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Stamp {
    pub key: Key,
    pub seq: u64,
    pub tool: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Meter {
    pub tokens: u64,
    pub estimated: bool,
    pub per_second: Option<f64>,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Camera {
    pub committed: Option<Focus>,
    pub candidate: Option<Focus>,
    pub confirmed_seq: u64,
    pub preview_seq: u64,
}
#[derive(Clone)]
pub(crate) struct Update<T> {
    pub stamp: Stamp,
    pub value: T,
}

// The visual subscriber and meter never need to parse a transcript. Only
// the text owner may consume chat data; the audit channel carries no payloads.
#[derive(Clone, Default)]
pub(crate) struct Snapshot {
    pub camera: Option<Update<Camera>>,
    pub meter: Option<Update<Meter>>,
    pub chat: Option<Update<Arc<Value>>>,
}
struct Segment {
    state: watch::Sender<Snapshot>,
    pending: Arc<AtomicBool>,
}
impl Default for Segment {
    fn default() -> Self {
        Self {
            state: watch::channel(Snapshot::default()).0,
            pending: Default::default(),
        }
    }
}
struct Writer {
    key: Key,
    seq: u64,
    tool: u64,
    closed: bool,
    recording: Option<broadcast::Receiver<(Stamp, Phase)>>,
    segment: Segment,
}
struct Bus {
    writer: Mutex<Writer>,
    epoch: Arc<AtomicU64>,
    wake: Box<dyn Fn(Subscription) + Send + Sync>,
    audit: std::sync::OnceLock<broadcast::Sender<(Stamp, Phase)>>,
    recorder: Option<Arc<Recorder>>,
}
#[derive(Clone)]
pub(crate) struct Hub(Arc<Bus>);

pub(crate) struct Subscription {
    key: Key,
    epoch: Arc<AtomicU64>,
    reader: watch::Receiver<Snapshot>,
    armed: Option<Arc<AtomicBool>>,
    pub recorder: Option<Arc<Recorder>>,
}
impl Drop for Subscription {
    fn drop(&mut self) {
        if let Some(armed) = self.armed.take() {
            armed.store(false, Ordering::Release);
        }
    }
}
impl Subscription {
    pub fn key(&self) -> Key {
        self.key
    }
    // Clear the wake before reading. A concurrent producer either contributes
    // to this snapshot or posts another wake. Sequence checks absorb duplicates.
    pub fn read(mut self) -> Option<Snapshot> {
        if let Some(armed) = self.armed.take() {
            armed.store(false, Ordering::Release);
        }
        if self.epoch.load(Ordering::Acquire) != self.key.revision {
            return None;
        }
        let value = self.reader.borrow_and_update().clone();
        Some(value)
    }
    #[cfg(test)]
    pub fn fork(&self) -> Self {
        Self {
            key: self.key,
            epoch: self.epoch.clone(),
            reader: watch::channel(self.reader.borrow().clone()).1,
            armed: None,
            recorder: self.recorder.clone(),
        }
    }
}
impl Hub {
    pub fn new(
        key: Key,
        epoch: Arc<AtomicU64>,
        wake: impl Fn(Subscription) + Send + Sync + 'static,
        recorder: Option<Arc<Recorder>>,
    ) -> Self {
        let bus = Self(Arc::new(Bus {
            writer: Mutex::new(Writer {
                key,
                seq: 0,
                tool: 0,
                closed: false,
                recording: None,
                segment: Segment::default(),
            }),
            epoch,
            wake: Box::new(wake),
            audit: Default::default(),
            recorder,
        }));
        if bus.0.recorder.is_some() {
            let observer = bus.subscribe();
            bus.0.writer.lock().unwrap().recording = Some(observer);
        }
        bus.note(Phase::Started);
        bus
    }
    pub fn subscribe(&self) -> broadcast::Receiver<(Stamp, Phase)> {
        self.0
            .audit
            .get_or_init(|| broadcast::channel(32).0)
            .subscribe()
    }
    fn step(&self, w: &mut Writer, phase: Phase) -> Stamp {
        w.seq += 1;
        if matches!(phase, Phase::ToolStarted) {
            w.tool += 1;
        }
        let stamp = Stamp {
            key: w.key,
            seq: w.seq,
            tool: w.tool,
        };
        // Lag here is observable and cannot delay recording/confirmation.
        // No ring buffer or receiver task in an unobserved production turn.
        if let Some(audit) = self.0.audit.get() {
            let _ = audit.send((stamp, phase));
            if let (Some(r), Some(rx)) = (&self.0.recorder, &mut w.recording) {
                if let Ok((s, p)) = rx.try_recv() {
                    r.record(s, p);
                }
            }
        }
        stamp
    }
    pub fn note(&self, phase: Phase) {
        let mut w = self.0.writer.lock().unwrap_or_else(|p| p.into_inner());
        if !w.closed {
            self.step(&mut w, phase);
        }
    }
    fn update(&self, phase: Option<Phase>, change: impl FnOnce(&mut Snapshot, Stamp)) {
        let mut w = self.0.writer.lock().unwrap_or_else(|p| p.into_inner());
        if w.closed || self.0.epoch.load(Ordering::Acquire) != w.key.revision {
            return;
        }
        let stamp = match phase {
            Some(p) => self.step(&mut w, p),
            None => {
                w.seq += 1;
                Stamp {
                    key: w.key,
                    seq: w.seq,
                    tool: w.tool,
                }
            }
        };
        let seg = &w.segment;
        seg.state.send_modify(|snapshot| change(snapshot, stamp));
        if !seg.pending.swap(true, Ordering::AcqRel) {
            let subscription = Subscription {
                key: w.key,
                epoch: self.0.epoch.clone(),
                reader: seg.state.subscribe(),
                armed: Some(seg.pending.clone()),
                recorder: self.0.recorder.clone(),
            };
            drop(w);
            (self.0.wake)(subscription);
        }
    }
    pub fn camera(&self, value: Camera, phase: Phase) {
        self.update(Some(phase), |s, stamp| {
            s.camera = Some(Update { stamp, value })
        });
    }
    pub fn meter(&self, value: Meter) {
        self.update(Some(Phase::Usage), |s, stamp| {
            s.meter = Some(Update { stamp, value })
        });
    }
    pub fn chat(&self, value: Value) {
        self.update(None, |s, stamp| {
            s.chat = Some(Update {
                stamp,
                value: Arc::new(value),
            })
        });
    }
    pub fn latest(&self) -> Snapshot {
        let w = self.0.writer.lock().unwrap_or_else(|p| p.into_inner());
        if w.closed || self.0.epoch.load(Ordering::Acquire) != w.key.revision {
            return Snapshot::default();
        }
        let snapshot = w.segment.state.borrow().clone();
        snapshot
    }
    // Seal the prior wake before a non-coalescible boundary. Delayed receivers
    // cannot accidentally read data produced after that boundary.
    pub fn boundary(&self, mid: i64, terminal: Option<Phase>) {
        let mut w = self.0.writer.lock().unwrap_or_else(|p| p.into_inner());
        if w.closed {
            return;
        }
        let changed = mid > 0 && mid != w.key.mid;
        if changed {
            self.step(&mut w, Phase::Completed);
            w.key.mid = mid;
            w.tool = 0;
            self.step(&mut w, Phase::Started);
        }
        if let Some(end) = terminal {
            self.step(&mut w, end);
            w.closed = true;
        }
        let prior = std::mem::take(&mut w.segment);
        if !changed && !w.closed {
            // Confirmation is a delivery barrier inside the same turn. Never
            // restore a pending consent or stale working text over that barrier.
            let mut kept = prior.state.borrow().clone();
            kept.chat = None;
            if let Some(camera) = &mut kept.camera {
                camera.value.candidate = None;
            }
            w.segment.state.send_replace(kept);
        }
    }
}

// Idempotent per-lane reduction, also used by the native view. A newer
// telemetry sample never suppresses a camera jump with another sequence.
#[derive(Clone, Debug, Default)]
pub(crate) struct Cursor {
    bound: Option<Key>,
    camera: u64,
    meter: u64,
    chat: u64,
}
impl Cursor {
    pub fn accept(&mut self, key: Key, mut s: Snapshot) -> Snapshot {
        if self.bound.is_some_and(|k| k != key) {
            return Snapshot::default();
        }
        self.bound = Some(key);
        fn take<T>(key: Key, seen: &mut u64, update: &mut Option<Update<T>>) {
            if let Some(u) = update {
                if u.stamp.key != key || u.stamp.seq <= *seen {
                    *update = None;
                } else {
                    *seen = u.stamp.seq;
                }
            }
        }
        take(key, &mut self.camera, &mut s.camera);
        take(key, &mut self.meter, &mut s.meter);
        take(key, &mut self.chat, &mut s.chat);
        s
    }
}
