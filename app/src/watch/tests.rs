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
        evidence: None,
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
fn scores_never_create_hits_or_grant_unknowns_an_image_retry() {
    use std::{sync::atomic::AtomicBool, time::SystemTime};
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap();
    let now = stamp.as_millis() as i64;
    let dir = std::env::temp_dir().join(format!(
        "lifeos-choice-{}-{}",
        std::process::id(),
        stamp.as_nanos()
    ));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("history.db");
    let mut db = Archive::open(&path).unwrap();
    let app = db.label("Editor".into(), String::new).unwrap();
    let at = now - 6000;
    // Deliberately unavailable pixels: even on Windows geometry fails before
    // decode. image_failed then records exactly whether a retry was attempted.
    db.store(
        &Sample {
            m: 0,
            t: at,
            until: at + 2000,
            app,
            size: (1, 1),
            hevc: false,
        },
        at,
        None,
        &[1],
    )
    .unwrap();
    db.annotate(0, at, "合成观察").unwrap();

    for model in [provider::DEFAULT_MODEL, "d1-2b"] {
        for score in [0.0, 1.0] {
            for grant in [false, true] {
                let answer = |choice: &str| {
                    json!({
                        "type":"choice","choice":choice,"confidence":score,
                        "probabilities":{"yes":score,"no":1.0-score,"unknown":0.0}
                    })
                };
                let (base, request) = provider::tests::local_reply(
                    false,
                    json!({
                        "answers":{"q1":answer("unknown"),"q2":answer("yes"),"q3":answer("no")}
                    }),
                );
                let mut b = Book::default();
                b.edit(
                    &json!({"action":"save","base":base,"model":model,
                    "allowText":true,"allowImages":true}),
                    now - 12000,
                )
                .unwrap();
                for id in 1..=3 {
                    b.propose(Draft {
                        question: format!("命题 {id}"),
                        ..draft()
                    })
                    .unwrap();
                    // Rules are sent newest first. Both definite answers may
                    // use images but must never retry.
                    b.edit(
                        &json!({"action":"enable","id":id,"images":id != 3 || grant}),
                        now - 10000,
                    )
                    .unwrap();
                }
                assert_eq!(b.policies[0].images, grant, "first rule is 3");
                let job = b
                    .prepare(&db, 0, now, now - 12000, 0, None)
                    .unwrap()
                    .unwrap();
                let review = job.run(&path, &b.service, &AtomicBool::new(false)).unwrap();
                let (_, body) = request.join().unwrap();
                assert_eq!(body["model"], model);
                assert!(body["questions"]["q1"]["instructions"]
                    .as_str()
                    .unwrap()
                    .ends_with("命题 3"));
                assert!(body.get("assets").is_none());
                assert_eq!(review.image_failed, grant);
                assert_eq!(
                    review.answers,
                    [
                        (3, None, false),
                        (2, Some(true), false),
                        (1, Some(false), false)
                    ]
                );
                b.apply(review, now);
                assert_eq!((b.checks, b.unknown, b.hits.len()), (3, 1, 1));
                assert_eq!(b.hits[0].policy_id, 2);
                assert!(!b.hits[0].visual);
                let saved = serde_json::to_string(&b).unwrap();
                assert!(!saved.contains("confidence") && !saved.contains("probabilities"));
            }
        }
    }
    drop(db);
    std::fs::remove_dir_all(dir).unwrap();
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
fn failed_interval_commit_rolls_back_attention_hits_and_cooldown() {
    let mut db = Archive::open(Path::new(":memory:")).unwrap();
    let mut b = setup();
    b.apply(hit(2000), 2001);
    b.store(&db).unwrap();
    let app = db.label("Editor".into(), String::new).unwrap();
    db.store(
        &Sample {
            m: 0,
            t: 2000,
            until: 3000,
            app,
            size: (128, 96),
            hevc: false,
        },
        2000,
        None,
        &[1, 2, 3],
    )
    .unwrap();
    let mut w = Watch::open(&db, 2500);
    let plan = db.preview_cut(2000, 2200).unwrap();
    db.db.exec("CREATE TRIGGER reject_cut BEFORE DELETE ON frames BEGIN SELECT RAISE(ABORT,'error'); END",&[]).unwrap();
    assert!(w.erase_interval(&mut db, plan).is_err());
    assert_eq!(Book::load(&db).unwrap().hits.len(), 1);
    assert!(db.clip(0, 2300).is_ok());
    db.db.exec("DROP TRIGGER reject_cut", &[]).unwrap();
    w.erase_interval(&mut db, plan).unwrap();
    let b = Book::load(&db).unwrap();
    assert!(b.hits.is_empty());
    assert_eq!(b.policies[0].last_hit[0], 0);
    assert!(db.clip(0, 2300).is_err());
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

#[test]
fn direct_is_a_new_grant_and_never_inherited_from_a_hint_or_old_record() {
    let mut raw = json!(setup());
    raw["service"].as_object_mut().unwrap().remove("direct");
    let rule = raw["policies"][0].as_object_mut().unwrap();
    rule.remove("direct");
    rule.remove("evidence");
    let mut book: Book = serde_json::from_value(raw).unwrap();
    assert!(book.policies[0].images);
    assert!(!book.policies[0].direct && !book.service.direct);
    assert!(book.policies[0].draft.evidence.is_none());
    book.policies[0].draft.evidence = Some(Evidence::Visual);
    let grant = json!({"action":"enable","id":1,"images":true,"direct":true});
    assert!(book.edit(&grant, 1200).is_err());
    assert!(!book.policies[0].direct);
    let save = json!({"action":"save","allowText":true,"allowImages":true,"allowDirect":true,
        "model":"d1-2b","base":"http://localhost/v1/systemone"});
    book.edit(&save, 1300).unwrap();
    assert!(!book.policies[0].images && !book.can_run(1400));
    assert!(book
        .edit(&json!({"action":"enable","id":1,"direct":true}), 1450)
        .is_err());
    book.edit(&grant, 1500).unwrap();
    assert_eq!(book.view("")["policies"][0]["direct"], true);
    let mut book: Book = serde_json::from_value(json!(book)).unwrap();
    assert!(book.policies[0].direct && book.service.direct);
    book.clean(1500 + LEASE);
    assert!(!book.policies[0].direct && !book.policies[0].images);
    book.edit(&grant, 1600 + LEASE).unwrap();
    let mut revoke = save;
    revoke["allowDirect"] = false.into();
    book.edit(&revoke, 1700 + LEASE).unwrap();
    assert!(!book.can_run(1800 + LEASE) && !book.policies[0].direct);
}

#[test]
fn decision_permissions_are_separate_and_do_not_follow_a_changed_account() {
    let db = Archive::open(Path::new(":memory:")).unwrap();
    let old = setup();
    let mut legacy = json!(&old);
    for key in ["ask", "ask_images", "memory_remote"] {
        legacy["service"].as_object_mut().unwrap().remove(key);
    }
    db.watch_write(&serde_json::to_vec(&legacy).unwrap())
        .unwrap();
    assert!(decision_service(&db).unwrap().is_none());
    let mut watch = Watch::open(&db, 1100);
    assert!(watch.memory_service().is_none());
    let mut request = json!({"action":"save","base":old.service.base,"model":old.service.model,"allowText":true,"allowImages":true,
        "allowAsk":true,"allowAskImages":true,"allowMemory":true});
    let out = watch.command(&db, &request, 1150);
    assert_eq!(out["watch"]["policies"][0]["state"], "enabled");
    assert!(decision_service(&db).unwrap().unwrap().images);
    let visible = watch.ask_access(&json!({"textOnly":false,"image":false}));
    assert_eq!(
        visible,
        json!({"origin":"http://127.0.0.1:8000","model":"local","text":true,"images":true})
    );
    for turn in [
        json!({"textOnly":true}),
        json!({"image":true}),
        json!({"selection":{}}),
    ] {
        assert_eq!(watch.ask_access(&turn)["images"], false);
    }
    let signature = watch.memory_id().unwrap();
    assert_eq!(Watch::open(&db, 1160).memory_id().unwrap(), signature);
    request["allowText"] = json!(false);
    let saved = watch.command(&db, &request, 1170);
    assert_eq!(saved["watch"]["allowText"], false);
    assert_eq!(saved["watch"]["allowImages"], false);
    assert!(decision_service(&db).unwrap().unwrap().images);
    request["allowAsk"] = json!(false);
    let saved = watch.command(&db, &request, 1180);
    assert_eq!(saved["watch"]["allowAskImages"], false);
    assert!(decision_service(&db).unwrap().is_none());
    assert!(watch.memory_service().is_some());
    request["allowAsk"] = json!(true);
    for (field, value) in [
        ("model", "d1-2b"),
        ("key", "private-decision-account"),
        ("base", "http://127.0.0.1:1234/test"),
    ] {
        request[field] = json!(value);
        let saved = watch.command(&db, &request, 1190);
        assert_ne!(saved["error"], true);
        assert!(!saved.to_string().contains("private-decision-account"));
        assert!(decision_service(&db).unwrap().is_none());
        assert!(watch.memory_id().is_none());
        if field == "key" {
            request["key"] = json!("");
        }
        let saved = watch.command(&db, &request, 1191);
        assert_eq!(saved["watch"]["allowAskImages"], true);
        assert!(decision_service(&db).unwrap().unwrap().images);
        assert_ne!(watch.memory_id().unwrap(), signature);
    }
    pause_restored(&db).unwrap();
    assert!(decision_service(&db).unwrap().is_none());
    assert!(Watch::open(&db, 1200).memory_service().is_none());
}

#[test]
fn draft_probe_uses_the_saved_key_only_for_the_same_destination_and_never_saves() {
    let db = Archive::open(Path::new(":memory:")).unwrap();
    let mut w = Watch::open(&db, 0);
    let mut cfg = json!({"action":"save","base":"https://example.invalid/decide","model":"jev-1.16.0",
        "key":"unpublished-test-key","allowText":false});
    assert_ne!(w.command(&db, &cfg, 1)["error"], true);
    let original = db.watch_read().unwrap();
    cfg["key"] = json!("");
    let original_client = w.probe_client(&cfg).unwrap();
    assert!(original_client.same_target(&w.probe_client(&cfg).unwrap()));
    cfg["clearKey"] = json!(true);
    assert!(w.probe_client(&cfg).is_err());
    cfg["clearKey"] = json!(false);
    cfg["base"] = json!("https://other.invalid/decide");
    assert!(w.probe_client(&cfg).is_err());
    cfg["key"] = json!("new-test-key");
    assert!(!original_client.same_target(&w.probe_client(&cfg).unwrap()));
    assert_eq!(db.watch_read().unwrap(), original);
}
