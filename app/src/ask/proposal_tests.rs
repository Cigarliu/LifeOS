// Only synthetic turns and the existing loopback provider. No watch service
// or provider is needed to create, reject, or discard a proposed draft.
fn watch_args() -> Value {
    json!({"title":"待核对的变化","question":"目标界面是否发生变化？",
           "app":"Editor","cooldown_minutes":30})
}

#[tokio::test]
async fn watch_draft_strictly_rejects_commands_invalid_args_and_stale_calls() {
    let f = fixture();
    let tool = proposals::ProposeWatch(f.0.clone());
    let context = || HostContext {
        tool_call_id: "suggest".into(),
        cancel: Default::default(),
    };
    for (k, v) in [
        ("enabled", json!(true)),
        ("allowImages", json!(true)),
        ("direct", json!(true)),
        ("evidence", json!("yes")),
        ("id", json!(1)),
        ("title", json!("")),
        ("title", json!("x".repeat(41))),
        ("app", json!(null)),
        ("app", json!(r"C:\private\name")),
        ("question", json!("a\nb")),
        ("question", json!("字".repeat(241))),
        ("cooldown_minutes", json!(0)),
        ("cooldown_minutes", json!(1441)),
        ("cooldown_minutes", json!("1")),
    ] {
        let mut invalid = watch_args();
        invalid[k] = v;
        let Err(HostError(message)) = tool.execute(invalid, context()).await else {
            panic!("{k}")
        };
        assert!(!message.contains("private"));
    }
    let canceled = context();
    canceled.cancel.cancel();
    assert!(tool.execute(watch_args(), canceled).await.is_err());
    assert!(f.0.discovery.take_watch().is_none());
    let mut draft = watch_args();
    draft.as_object_mut().unwrap().remove("app");
    draft["evidence"] = json!("visual");
    let result = tool.execute(draft, context()).await.unwrap();
    let ack: Value = serde_json::from_str(&result.text).unwrap();
    for key in ["enabled", "external_actions", "reminders"] {
        assert_eq!(ack[key], false);
    }
    for key in ["requires_user_confirmation", "can_decline", "shadow_only"] {
        assert_eq!(ack[key], true);
    }
    assert!(!result.text.contains("待核对的变化"));
    assert!(tool.execute(watch_args(), context()).await.is_err());
    let draft = f.0.discovery.take_watch().unwrap();
    assert!(draft.app.is_empty());
    assert_eq!(json!(draft)["evidence"], "visual");
    f.0.epoch.fetch_add(1, Ordering::AcqRel);
    assert!(tool.execute(watch_args(), context()).await.is_err());
    assert!(f.0.discovery.take_watch().is_none());
    assert!(f.0.ids.lock().unwrap().is_empty());
    assert_eq!(f.0.calls.load(Ordering::Relaxed), 0);
    f.close();
}

#[test]
fn watch_draft_is_optional_and_only_a_native_tool_can_supply_it() {
    let f = fixture();
    for (tools, propose) in [(true, true), (true, false), (false, false)] {
        let mut replies = Vec::new();
        if propose {
            replies.push(call("suggest", "propose_watch", watch_args()));
        }
        replies.push(reply("请核对条件。"));
        let (ep, server) = provider(tools, replies);
        let v = json!({"q":"请持续关注我刚才说的情况","consent":true,"watchDraft":watch_args()});
        let out = run(&f.0, Some(ep), &v, |e| {
            assert!(e.get("watchDraft").is_none() && !e.to_string().contains("待核对的变化"));
        })
        .unwrap();
        let requests = server.join().unwrap();
        let schema = requests[0]["tools"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|v| v["function"]["name"] == "propose_watch");
        assert_eq!(schema.is_some(), tools);
        if let Some(tool) = schema {
            assert_eq!(
                tool["function"]["parameters"]["additionalProperties"],
                false
            );
        }
        assert!(!requests[0].to_string().contains("待核对的变化"));
        if propose {
            assert_eq!(out["watchDraft"], watch_args());
            assert!(requests[1]
                .to_string()
                .contains("requires_user_confirmation"));
        } else {
            assert!(out.get("watchDraft").is_none());
        }
        assert_eq!(out["state"], "done");
        assert_eq!(out["searched"], false);
        assert!(out["reveal"].is_null() && out["proposal"].is_null());
        assert_eq!(out["views"], json!([]));
        assert!(f.0.discovery.take_watch().is_none());
    }
    f.close();
}

#[test]
fn live_followups_get_separate_drafts_without_replaying_them_from_chat() {
    let _guard = CONSENT_TEST.lock().unwrap();
    let mut f = fixture();
    let mut next = watch_args();
    next["question"] = json!("另一个界面是否可见？");
    let (first, reason) = call("first", "propose_watch", watch_args());
    let (mut ep, server) = provider_when_started(
        true,
        vec![
            (json!([first]), reason),
            reply("请确认第一份草稿。"),
            call("second", "propose_watch", next.clone()),
            reply("请确认第二份草稿。"),
        ],
        || {
            assert!(interrupt(
                &json!({"id":41,"inputId":42,"mode":"follow","q":"还有另一件事"}),
                0
            ))
        },
    );
    ep.profile.confirm_text = false;
    let mut v =
        json!({"cid":40,"mid":41,"id":41,"issued":3000,"q":"持续关注","lane":0,"scope":"all"});
    prepare(&mut f.0, &mut v, &ep.profile).unwrap();
    session::begin(&v, 0, true);
    let drafts = std::cell::RefCell::new(Vec::new());
    let answer = run(&f.0, Some(ep), &v, |event| {
        for turn in event["priorTurns"].as_array().into_iter().flatten() {
            if let Some(draft) = turn.get("watchDraft") {
                assert_eq!(turn["state"], "done");
                drafts.borrow_mut().push(draft.clone());
            }
        }
    })
    .unwrap();
    assert!(session::end(0, &mut v).is_empty());
    assert_eq!(server.join().unwrap().len(), 4);
    assert_eq!(v["priorTurns"][0]["state"], "done");
    assert_eq!(drafts.into_inner(), [watch_args()]);
    assert!(v["priorTurns"][0].get("watchDraft").is_none());
    assert_eq!(answer["watchDraft"], next);
    crate::chat_store::append(&f.0.path, &v, &answer).unwrap();
    let prior = crate::chat_store::history(&f.0.path, 40, 0, 10).unwrap();
    assert_eq!(prior.len(), 2);
    for turn in prior {
        assert!(turn.get("watchDraft").is_none());
        assert!(!turn.to_string().contains("待核对的变化"));
    }
    reset();
    f.close();
}

#[test]
fn steering_discards_a_watch_draft_before_completion() {
    let _guard = CONSENT_TEST.lock().unwrap();
    let mut f = fixture();
    let (first, reason) = call("candidate", "propose_watch", watch_args());
    let (mut ep, server) = provider_when_started(
        true,
        vec![(json!([first]), reason), reply("好的。")],
        || {
            assert!(interrupt(
                &json!({"id":51,"inputId":52,"mode":"steer","q":"先不要关注"}),
                0
            ))
        },
    );
    ep.profile.confirm_text = false;
    let mut v = json!({"cid":50,"mid":51,"id":51,"q":"继续关注","lane":0,"scope":"all"});
    prepare(&mut f.0, &mut v, &ep.profile).unwrap();
    session::begin(&v, 0, true);
    let answer = run(&f.0, Some(ep), &v, |e| {
        assert!(!e.to_string().contains("watchDraft"))
    })
    .unwrap();
    assert!(session::end(0, &mut v).is_empty());
    let wire = server.join().unwrap();
    assert!(wire[1]["messages"].to_string().contains("先不要关注"));
    assert!(answer.get("watchDraft").is_none());
    assert!(v.get("priorTurns").is_none());
    reset();
    f.close();
}
