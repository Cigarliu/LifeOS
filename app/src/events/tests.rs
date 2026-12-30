use super::*;
use std::sync::{mpsc, Barrier};
use tokio::sync::broadcast::error::TryRecvError;

const TURN: Key = Key {
    request: 7,
    cid: 8,
    mid: 9,
    revision: 10,
};

fn setup(key: Key, epoch: &Arc<AtomicU64>) -> (Hub, mpsc::Receiver<Subscription>) {
    let (tx, rx) = mpsc::channel();
    let hub = Hub::new(key, epoch.clone(), move |s| tx.send(s).unwrap(), None);
    (hub, rx)
}

fn channel() -> (Hub, mpsc::Receiver<Subscription>) {
    setup(TURN, &Arc::new(AtomicU64::new(TURN.revision)))
}

fn usage(tokens: u64) -> Meter {
    Meter {
        tokens,
        ..Meter::default()
    }
}

fn empty(s: Snapshot) {
    assert!(s.meter.is_none() && s.camera.is_none() && s.chat.is_none());
}

#[test]
fn ten_thousand_updates_one_wake_and_measurable_audit_loss() {
    let (hub, wakes) = channel();
    let mut slow = hub.subscribe();
    let mut fast = hub.subscribe();
    let mut last = 0;
    for n in 1..=10_000 {
        hub.meter(usage(n));
        let (stamp, phase) = fast.try_recv().unwrap();
        assert_eq!((stamp.key, phase), (TURN, Phase::Usage));
        if last != 0 {
            assert_eq!(stamp.seq, last + 1);
        }
        last = stamp.seq;
    }

    // Audit overflow is per observer. The pending watch still has the latest value.
    let Err(TryRecvError::Lagged(lost)) = slow.try_recv() else {
        panic!("expected broadcast loss")
    };
    assert!(lost > 0);
    let mut received = 0;
    while let Ok((stamp, phase)) = slow.try_recv() {
        assert_eq!(phase, Phase::Usage);
        assert_eq!(stamp.seq, last - 10_000 + lost + received + 1);
        received += 1;
    }
    assert_eq!(received + lost, 10_000);
    assert_eq!(received, 32);
    let message = wakes.try_recv().unwrap().read().unwrap().meter.unwrap();
    assert_eq!((message.value.tokens, message.stamp.seq), (10_000, last));
    assert!(wakes.try_recv().is_err());

    // Both reading and abandoning a wake re-arm the segment.
    hub.meter(usage(10_001));
    drop(wakes.try_recv().unwrap());
    hub.meter(usage(10_002));
    assert_eq!(
        wakes
            .try_recv()
            .unwrap()
            .read()
            .unwrap()
            .meter
            .unwrap()
            .value
            .tokens,
        10_002
    );
}

#[test]
fn cancellation_revokes_already_queued_wakes_and_reopen_is_independent() {
    let epoch = Arc::new(AtomicU64::new(TURN.revision));
    let (hub, wakes) = setup(TURN, &epoch);
    hub.chat(Value::from(1));
    let queued = wakes.try_recv().unwrap();
    let next = Key {
        revision: epoch.fetch_add(1, Ordering::AcqRel) + 1,
        ..TURN
    };
    assert!(queued.read().is_none());
    hub.camera(Camera::default(), Phase::Preview);
    assert!(wakes.try_recv().is_err());
    let (reopened, fresh) = setup(next, &epoch);
    reopened.chat(Value::from(2));
    hub.boundary(0, Some(Phase::Cancelled));
    let wake = fresh.try_recv().unwrap();
    assert_eq!(wake.key(), next);
    assert_eq!(*wake.read().unwrap().chat.unwrap().value, Value::from(2));
    empty(hub.latest());
}

#[test]
fn turn_change_seals_old_snapshot_resets_tool_and_closure_is_final() {
    let (hub, wakes) = channel();
    let mut audit = hub.subscribe();
    let next = Key {
        mid: TURN.mid + 1,
        ..TURN
    };
    hub.note(Phase::ToolStarted);
    hub.camera(Camera::default(), Phase::Selected);
    hub.boundary(next.mid, None);
    empty(hub.latest());
    hub.meter(usage(12));
    let old = wakes.try_recv().unwrap();
    let new = wakes.try_recv().unwrap();
    assert_eq!((old.key(), new.key()), (TURN, next));
    let mut cursor = Cursor::default();
    let current = cursor.accept(next, new.read().unwrap());
    assert_eq!(current.meter.unwrap().stamp.tool, 0);
    assert!(current.camera.is_none());
    let delayed = old.read().unwrap();
    assert!(delayed.meter.is_none());
    assert_eq!(delayed.camera.as_ref().unwrap().stamp.tool, 1);
    empty(cursor.accept(TURN, delayed));

    hub.boundary(0, Some(Phase::Completed));
    hub.chat(Value::from(3));
    hub.note(Phase::ToolStarted);
    hub.boundary(next.mid + 1, Some(Phase::Failed));
    hub.meter(usage(13));
    empty(hub.latest());
    assert!(wakes.try_recv().is_err());
    for (key, phase) in [
        (TURN, Phase::ToolStarted),
        (TURN, Phase::Selected),
        (TURN, Phase::Completed),
        (next, Phase::Started),
        (next, Phase::Usage),
        (next, Phase::Completed),
    ] {
        let (stamp, actual) = audit.try_recv().unwrap();
        assert_eq!((stamp.key, actual), (key, phase));
    }
    assert_eq!(audit.try_recv(), Err(TryRecvError::Empty));
}

#[test]
fn duplicate_reordered_and_wrong_owner_updates_are_filtered_per_lane() {
    let (hub, wakes) = channel();
    hub.camera(Camera::default(), Phase::Preview);
    hub.chat(Value::from(1));
    let first = wakes.try_recv().unwrap();
    let delayed = first.fork();
    hub.chat(Value::from(2));
    hub.meter(usage(3));
    let mut recent = first.read().unwrap();
    // Deliver text and meter first. They must not advance the camera watermark.
    recent.camera = None;
    let mut cursor = Cursor::default();
    let snapshot = cursor.accept(TURN, recent.clone());
    assert_eq!(*snapshot.chat.unwrap().value, Value::from(2));
    assert_eq!(snapshot.meter.unwrap().value, usage(3));
    empty(cursor.accept(TURN, recent));
    let older = delayed.read().unwrap();
    let accepted = cursor.accept(TURN, older.clone());
    assert!(accepted.camera.is_some() && accepted.chat.is_none());
    empty(cursor.accept(TURN, older));

    hub.camera(Camera::default(), Phase::Selected);
    let final_view = wakes.try_recv().unwrap().read().unwrap();
    for other in [
        Key { request: 0, ..TURN },
        Key { cid: 0, ..TURN },
        Key { mid: 0, ..TURN },
        Key {
            revision: 0,
            ..TURN
        },
    ] {
        empty(cursor.accept(other, final_view.clone()));
        let mut forged = final_view.clone();
        forged.camera.as_mut().unwrap().stamp.key = other;
        empty(cursor.accept(TURN, forged));
    }
    assert!(cursor.accept(TURN, final_view).camera.is_some());
}

#[test]
fn racing_producers_and_consumer_cannot_strand_a_lane_without_a_wake() {
    const ROUNDS: u64 = 128;
    let (hub, wakes) = channel();
    let barrier = Barrier::new(3);
    let mut observed = Vec::new();
    std::thread::scope(|scope| {
        // Each round starts with a pending wake. Race its read against both
        // writers, then drain at quiescence without polling Hub::latest().
        for meter in [true, false] {
            let hub = hub.clone();
            let barrier = &barrier;
            scope.spawn(move || {
                for n in 1..=ROUNDS {
                    barrier.wait();
                    if meter {
                        hub.meter(usage(n));
                    } else {
                        hub.chat(Value::from(n));
                    }
                    barrier.wait();
                }
            });
        }
        let mut cursor = Cursor::default();
        for _ in 1..=ROUNDS {
            hub.camera(Camera::default(), Phase::Selected);
            let first = wakes.try_recv();
            barrier.wait();
            let early = first.ok().and_then(Subscription::read);
            barrier.wait();
            let mut result = (None, None, 0);
            let later = wakes.try_iter().filter_map(Subscription::read);
            for s in early.into_iter().chain(later) {
                let s = cursor.accept(TURN, s);
                if let Some(u) = s.chat {
                    result.0 = u.value.as_u64();
                }
                if let Some(u) = s.meter {
                    result.1 = Some(u.value.tokens);
                }
                if s.camera.is_some() {
                    result.2 += 1;
                }
            }
            observed.push(result);
        }
    });
    // Perform assertions only after both producers have left the barriers.
    for (n, result) in (1..=ROUNDS).zip(observed) {
        assert_eq!(result, (Some(n), Some(n), 1));
    }
}

#[test]
fn confirmation_preserves_same_turn_receipts_and_usage_but_never_stale_chat_or_preview() {
    let (hub, wakes) = channel();
    let f = Focus::read(&serde_json::json!({"lane":1,"start":7,"at":8})).unwrap();
    hub.camera(
        Camera {
            committed: Some(f),
            candidate: Some(f),
            confirmed_seq: 4,
            preview_seq: 6,
        },
        Phase::Preview,
    );
    hub.chat(Value::from("stale"));
    hub.meter(usage(42));
    let old = wakes.try_recv().unwrap();
    hub.boundary(TURN.mid, None);
    let state = hub.latest();
    let camera = state.camera.unwrap().value;
    assert_eq!(camera.committed, Some(f));
    assert!(camera.candidate.is_none() && state.chat.is_none());
    assert_eq!(state.meter.unwrap().value.tokens, 42);
    hub.chat(Value::from("new"));
    assert_eq!(*old.read().unwrap().chat.unwrap().value, "stale");
    assert_eq!(
        *wakes
            .try_recv()
            .unwrap()
            .read()
            .unwrap()
            .chat
            .unwrap()
            .value,
        "new"
    );
}
