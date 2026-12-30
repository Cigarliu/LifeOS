//! Owner-directed work and model replies are never broadcast. Only equivalent
//! updater progress on a single page can supersede an unread message.
use crate::watch::Draft;
use serde_json::Value;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// A revoked turn can only return editable text to its own local draft.
pub(crate) struct LockDraft {
    pub(crate) thread: Value,
    // These inputs belong to a single turn that could have been committed
    // between the in-memory snapshot and the archive worker taking over.
    pub(crate) current: Vec<Value>,
    pub(crate) pending: Vec<Value>,
}

impl std::fmt::Debug for LockDraft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LockDraft")
            .field("count", &(self.current.len() + self.pending.len()))
            .finish_non_exhaustive()
    }
}

pub(crate) struct Proposal {
    ticket: u64,
    draft: Box<Draft>,
}

impl std::fmt::Debug for Proposal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Proposal")
            .field("ticket", &self.ticket)
            .finish_non_exhaustive()
    }
}

impl Proposal {
    // Recheck at consumption. A lock, cancel or permissions change can occur
    // between the final answer and delivery on the serial owner.
    pub(crate) fn resolve(self, current: u64, locked: bool) -> Option<Draft> {
        if locked || self.ticket != current {
            return None;
        }
        Some(*self.draft)
    }
}

#[derive(Default)]
pub(crate) struct Proposals(Mutex<Vec<Draft>>);

impl Proposals {
    pub(crate) fn extract(
        &self,
        ticket: u64,
        reply: &mut Value,
        mut enqueue: impl FnMut(Proposal),
    ) {
        // Re-attaching can include completed turns in multiple snapshots.
        let mut accept = |turn: &mut Value| {
            let Some(raw) = turn.as_object_mut().and_then(|o| o.remove("watchDraft")) else {
                return;
            };
            if ticket == 0 || turn["state"] != "done" {
                return;
            }
            let Ok(draft) = serde_json::from_value::<Draft>(raw) else {
                return;
            };
            if draft.validate().is_err() {
                return;
            }
            {
                let mut seen = self.0.lock().unwrap_or_else(|e| e.into_inner());
                if seen.len() >= 32 || seen.contains(&draft) {
                    return;
                }
                seen.push(draft.clone());
            }
            enqueue(Proposal {
                ticket,
                draft: Box::new(draft),
            });
        };
        if let Some(prior) = reply.get_mut("priorTurns").and_then(Value::as_array_mut) {
            prior.iter_mut().for_each(&mut accept);
        }
        accept(reply)
    }
}

// The request is bound when dispatched, not when a possibly delayed
// network callback returns. The window owner separately checks its page.
#[derive(Clone, Copy)]
pub(crate) enum ModelRequest {
    Read,
    Save,
    Probe(u64),
}

impl ModelRequest {
    pub(crate) fn answer(self, message: Value) -> Option<Reply> {
        let kind = message["type"].as_str()?;
        let valid = match self {
            Self::Read => matches!(kind, "modelConfig" | "modelError"),
            Self::Save => matches!(kind, "modelSaved" | "modelError"),
            Self::Probe(id) => kind == "modelResult" && message["id"].as_u64() == Some(id),
        };
        // A reply contains hasKey, never the submitted credential.
        (valid && message.get("key").is_none()).then_some(Reply::Model(message))
    }
}

type Slot = Mutex<Option<Value>>;
pub(crate) enum Reply {
    Model(Value),
    DecisionProbe(u64, Result<String, String>),
    Update(Value),
    Progress(Arc<Slot>),
}
impl Reply {
    pub(crate) fn take(self) -> Option<Value> {
        match self {
            Self::Model(value) | Self::Update(value) => Some(value),
            Self::DecisionProbe(id, result) => {
                let error = result.is_err();
                let message = result.unwrap_or_else(|e| e);
                Some(
                    serde_json::json!({"type":"watch","probeId":id,"error":error,"message":message}),
                )
            }
            Self::Progress(slot) => slot.lock().unwrap_or_else(|e| e.into_inner()).take(),
        }
    }
}

#[derive(PartialEq, Eq)]
enum Phase {
    Checking,
    Downloading,
}
struct Pending {
    page: u32,
    phase: Phase,
    slot: Weak<Slot>,
}

// A single posted notification owns the latest value. Dropping that
// notification also drops its contents, so the next publish wakes the UI
// even when the previous window was destroyed before dispatch.
pub(crate) struct UpdateFeed(Mutex<Option<Pending>>);
impl UpdateFeed {
    pub(crate) const fn new() -> Self {
        Self(Mutex::new(None))
    }
    pub(crate) fn publish(&self, page: u32, value: Value) -> Option<Reply> {
        if value["type"] != "update" {
            return None;
        }
        let mut pending = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let phase = match value["update"]["status"].as_str() {
            Some("checking") => Phase::Checking,
            Some("downloading") => Phase::Downloading,
            _ => {
                *pending = None;
                return Some(Reply::Update(value));
            }
        };
        if let Some(slot) = pending
            .as_ref()
            .filter(|p| p.page == page && p.phase == phase)
            .and_then(|p| p.slot.upgrade())
        {
            let mut unread = slot.lock().unwrap_or_else(|e| e.into_inner());
            // If the receiver already took this item a fresh notification
            // is required, even though the old Arc is still alive.
            if unread.is_some() {
                *unread = Some(value);
                return None;
            }
        }
        let slot = Arc::new(Mutex::new(Some(value)));
        *pending = Some(Pending {
            page,
            phase,
            slot: Arc::downgrade(&slot),
        });
        Some(Reply::Progress(slot))
    }
}

// The SQLite queue owns durable jobs. This in-memory gate only controls
// cancellation across the interval between choosing work and registering it.
pub(crate) struct MemoryGate(Mutex<(u64, Option<CancellationToken>)>);
impl MemoryGate {
    pub(crate) const fn new() -> Self {
        Self(Mutex::new((0, None)))
    }
    pub(crate) fn revision(&self) -> u64 {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).0
    }
    pub(crate) fn register(&self, revision: u64) -> Option<CancellationToken> {
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if revision != state.0 {
            return None;
        }
        let token = CancellationToken::new();
        state.1 = Some(token.clone());
        Some(token)
    }
    pub(crate) fn revoke(&self) {
        let previous = {
            let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
            state.0 = state.0.wrapping_add(1);
            state.1.take()
        };
        if let Some(token) = previous {
            token.cancel()
        }
    }
}

pub(crate) enum MemoryReply {
    Drained,
    Pending,
    Offline,
    Failed,
}
impl MemoryReply {
    pub(crate) fn retry(self) -> Option<Duration> {
        Some(Duration::from_secs(match self {
            Self::Drained => return None,
            Self::Pending => 3,
            Self::Offline => 30,
            Self::Failed => 60,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn turn() -> Value {
        json!({"state":"done","watchDraft":{"title":"审批状态","question":"是否已通过？","app":"fixture.exe","cooldown_minutes":10}})
    }

    #[test]
    fn drafts_are_private_validated_and_deduplicated_per_request() {
        let proposals = Proposals::default();
        let mut events = Vec::new();
        let mut snapshot = turn();
        snapshot["priorTurns"] = json!([turn(), turn()]);
        proposals.extract(7, &mut snapshot, |p| events.push(p));
        assert!(!snapshot.to_string().contains("watchDraft"));
        proposals.extract(7, &mut turn(), |p| events.push(p));
        assert_eq!(events.len(), 1);
        assert!(!format!("{:?}", events[0]).contains("fixture.exe"));
        let rejected = |mut value: Value, ticket| {
            Proposals::default().extract(ticket, &mut value, |_| panic!("invalid proposal"));
            assert!(value.get("watchDraft").is_none());
        };
        let mut early = turn();
        early["state"] = json!("working");
        rejected(early, 7);
        let mut invalid = turn();
        invalid["watchDraft"]["approved"] = json!(true);
        rejected(invalid, 7);
        rejected(turn(), 0);
    }

    #[test]
    fn proposals_recheck_permissions_after_the_owner_queue() {
        let issue = || {
            let mut out = None;
            Proposals::default().extract(9, &mut turn(), |p| out = Some(p));
            out.unwrap()
        };
        assert!(issue().resolve(9, true).is_none());
        assert!(issue().resolve(10, false).is_none());
        assert_eq!(
            json!(issue().resolve(9, false).unwrap()),
            turn()["watchDraft"]
        );
    }

    #[test]
    fn replies_must_match_the_request_and_never_return_the_key() {
        let config = json!({"type":"modelConfig","hasKey":true});
        assert_eq!(
            ModelRequest::Read.answer(config.clone()).unwrap().take(),
            Some(config.clone())
        );
        assert!(ModelRequest::Save.answer(config).is_none());
        assert!(ModelRequest::Save
            .answer(json!({"type":"modelError"}))
            .is_some());
        assert!(ModelRequest::Read
            .answer(json!({"type":"modelConfig","key":"secret"}))
            .is_none());
        let value = json!({"type":"modelResult","id":5});
        assert!(ModelRequest::Probe(4).answer(value.clone()).is_none());
        assert!(ModelRequest::Probe(5).answer(value).is_some());
        let result = Reply::DecisionProbe(6, Err("超时".into()));
        assert_eq!(
            result.take(),
            Some(json!({"type":"watch","probeId":6,"error":true,"message":"超时"}))
        );
    }

    fn update(status: &str, progress: u8) -> Value {
        json!({"type":"update","update":{"status":status,"progress":progress}})
    }

    #[test]
    fn updater_replaces_unread_progress_but_preserves_page_and_terminal_boundaries() {
        let feed = UpdateFeed::new();
        let send = |p, s, i| feed.publish(p, update(s, i));
        let checking = send(1, "checking", 0).unwrap();
        let first = send(1, "downloading", 1).unwrap();
        for i in 2..=99 {
            assert!(send(1, "downloading", i).is_none());
        }
        let other = send(2, "downloading", 100).unwrap();
        let ready = send(2, "ready", 100).unwrap();
        let next = send(2, "downloading", 1).unwrap();
        assert_eq!(checking.take(), Some(update("checking", 0)));
        assert_eq!(first.take(), Some(update("downloading", 99)));
        assert_eq!(other.take(), Some(update("downloading", 100)));
        assert_eq!(ready.take(), Some(update("ready", 100)));
        assert_eq!(next.take(), Some(update("downloading", 1)));
        // A failed post or a closed window must not keep the wake armed.
        drop(send(2, "downloading", 2).unwrap());
        assert_eq!(
            send(2, "downloading", 3).unwrap().take(),
            Some(update("downloading", 3))
        );
    }

    #[test]
    fn reading_and_rearming_progress_never_loses_the_last_sample() {
        let feed = UpdateFeed::new();
        let (tx, rx) = std::sync::mpsc::channel::<Reply>();
        let reader = std::thread::spawn(move || {
            let mut last = 0;
            for reply in rx {
                let sequence = reply.take().unwrap()["sequence"].as_u64().unwrap();
                assert!(sequence > last);
                last = sequence;
            }
            last
        });
        for i in 1..=2_000 {
            let mut sample = update("downloading", (i / 20) as u8);
            sample["sequence"] = json!(i);
            if let Some(reply) = feed.publish(1, sample) {
                tx.send(reply).unwrap();
            }
        }
        drop(tx);
        assert_eq!(reader.join().unwrap(), 2_000);
    }

    #[test]
    fn memory_revocation_covers_both_selection_and_inflight_work() {
        let gate = MemoryGate::new();
        let selected = gate.revision();
        gate.revoke();
        assert!(gate.register(selected).is_none());
        let task = gate.register(gate.revision()).unwrap();
        gate.revoke();
        assert!(task.is_cancelled());
        assert!(!gate.register(gate.revision()).unwrap().is_cancelled());
        assert_eq!(MemoryReply::Drained.retry(), None);
        for (state, seconds) in [
            (MemoryReply::Pending, 3),
            (MemoryReply::Offline, 30),
            (MemoryReply::Failed, 60),
        ] {
            assert_eq!(state.retry(), Some(Duration::from_secs(seconds)));
        }
    }
}
