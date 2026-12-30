use super::*;
use crate::archive::Sample;
use evaluate::Review;
use std::path::Path;
pub(super) fn draft() -> Draft {
    Draft {
        title: "condition".into(),
        question: "Did the selected value change?".into(),
        app: "Editor".into(),
        cooldown_minutes: 2,
    }
}
pub(super) fn setup() -> Book {
    let mut b = Book::default();
    b.propose(draft()).unwrap();
    b.edit(&json!({"action":"save","base":"http://127.0.0.1:8000/v1/systemone","model":"local","allowText":true,"allowImages":true}),100).unwrap();
    b.edit(&json!({"action":"enable","id":1,"images":true}), 1000)
        .unwrap();
    b
}
fn hit(at: i64) -> Review {
    Review {
        lane: 0,
        at,
        app: "Editor".into(),
        answers: vec![(1, Some(true), true)],
        digest: [0; 32],
        image_failed: false,
    }
}
#[test]
fn agent_suggestions_never_authorize_an_action_or_endpoint() {
    let mut b = Book::default();
    assert!(!b.can_run(100));
    let mut raw = json!(draft());
    raw["state"] = json!("enabled");
    assert!(serde_json::from_value::<Draft>(raw).is_err());
    for s in ["", "\n", "\u{202E}override", "\u{2028}x"] {
        assert!(Draft {
            question: s.into(),
            ..draft()
        }
        .validate()
        .is_err());
    }
    b.propose(draft()).unwrap();
    assert!(b.propose(draft()).is_err());
    assert!(b.edit(&json!({"action":"enable","id":1}), 250).is_err());
    assert!(!b.can_run(1000));
    let b = setup();
    assert!(!b.can_run(999));
    assert!(!b.can_run(1000 + LEASE));
    assert!(!b.policies[0].eligible(0, 1300, "Editor Preview"));
}
#[test]
fn provider_change_clears_grants_and_does_not_inherit_a_secret() {
    let mut b = setup();
    let mut request = json!({"action":"save","base":"https://first.invalid/check","key":"unpublished-test-value","model":"test","allowText":true});
    b.edit(&request, 2000).unwrap();
    assert!(!b.can_run(2001));
    assert!(!b.view("").to_string().contains("unpublished-test-value"));
    assert!(b
        .edit(&json!({"action":"enable","id":1,"images":true}), 2010)
        .is_err());
    request["key"] = json!("");
    request["base"] = json!("https://second.invalid/check");
    assert!(b.edit(&request, 2300).is_err());
    request["allowText"] = json!(false);
    b.edit(&request, 2500).unwrap();
    assert!(b.service.key.is_empty());
}
#[test]
fn shadow_store_roundtrip_cooldown_expiry_and_erasure() {
    let db = Archive::open(Path::new(":memory:")).unwrap();
    assert!(db.watch_read().unwrap().is_none());
    let mut b = setup();
    b.apply(hit(2000), 2001);
    b.apply(hit(3000), 3001);
    assert_eq!(b.hits.len(), 1);
    b.edit(
        &json!({"action":"feedback","id":2,"feedback":"correct"}),
        3100,
    )
    .unwrap();
    b.store(&db).unwrap();
    let b = Book::load(&db).unwrap();
    assert_eq!(b.hits[0].feedback, "correct");
    let _ = Watch::open(&db, 8 * DAY);
    let mut b = Book::load(&db).unwrap();
    assert!(b.hits.is_empty());
    b.apply(hit(9 * DAY), 9 * DAY);
    b.store(&db).unwrap();
    let mut w = Watch::open(&db, 9 * DAY);
    w.forget(&db, 8 * DAY).unwrap();
    assert!(Book::load(&db).unwrap().hits.is_empty());
    w.forget(&db, 0).unwrap();
    assert!(!Book::load(&db).unwrap().can_run(10 * DAY));
    db.watch_write(b"bad").unwrap();
    assert_eq!(
        Watch::open(&db, 10 * DAY).command(&db, &json!({"action":"list"}), 10 * DAY)["error"],
        true
    );
}
#[test]
fn preparation_respects_process_screen_time_and_batch_limit() {
    let mut b = setup();
    let mut db = Archive::open(Path::new(":memory:")).unwrap();
    let app = db.label("Editor".into(), String::new).unwrap();
    for t in [500, 2500, 4500] {
        db.store(
            &Sample {
                m: 1,
                t,
                until: t + 2000,
                app,
                size: (128, 96),
                hevc: false,
            },
            t,
            None,
            &[0, 0, 1, 101, 1],
        )
        .unwrap();
        db.annotate(1, t, "index").unwrap();
    }
    assert!(b.prepare(&db, 0, 7000, 100, 0, None).unwrap().is_none());
    assert_eq!(
        b.prepare(&db, 1, 7000, 100, 0, None)
            .unwrap()
            .unwrap()
            .times,
        [2500]
    );
    assert_eq!(
        b.prepare(&db, 1, 8800, 100, 0, None)
            .unwrap()
            .unwrap()
            .times,
        [2500, 4500]
    );
    assert!(b.prepare(&db, 1, 8800, 4900, 0, None).unwrap().is_none());
    assert!(b.prepare(&db, 1, 8800, 100, 4500, None).unwrap().is_none());
    for id in 2..=11 {
        b.propose(Draft {
            question: format!("condition {id}"),
            ..draft()
        })
        .unwrap();
        assert_eq!(
            b.edit(&json!({"action":"enable","id":id}), 1100).is_ok(),
            id <= 10
        )
    }
    assert_eq!(
        b.prepare(&db, 1, 8800, 100, 0, None)
            .unwrap()
            .unwrap()
            .rules
            .len(),
        10
    );
    b.edit(&json!({"action":"delete","id":1}), 9000).unwrap();
    assert!(b.policies.iter().all(|p| p.id != 1));
}
