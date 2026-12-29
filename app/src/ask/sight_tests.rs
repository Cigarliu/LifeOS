#[test]
fn ask_visual_rejection_is_scoped_and_continues_text_without_reasking() {
    let _guard = CONSENT_TEST.lock().unwrap();
    let f = fixture();
    let (mut ep, server) = provider(
        true,
        vec![
            call("one", "inspect_frames", json!({"current":true})),
            call("two", "inspect_frames", json!({"current":true})),
            reply("仅文字"),
        ],
    );
    ep.profile.vision = true;
    ep.profile.visual = "ask".into();
    let prompts = AtomicU64::new(0);
    let result = run(
        &f.0,
        Some(ep),
        &json!({"q":"这里呢","consent":true,"at":2500}),
        |event| {
            if let Some(n) = event["visualToken"].as_u64() {
                prompts.fetch_add(1, Ordering::AcqRel);
                assert_eq!(event["state"], "confirm");
                assert!(!event.to_string().contains("ZX42"));
                sight::visual_decision(f.0.ticket + 1, &json!({"token":n,"allow":true}));
                sight::visual_decision(f.0.ticket, &json!({"token":n+1,"allow":true}));
                sight::visual_decision(f.0.ticket, &json!({"token":n,"allow":false}));
                sight::visual_decision(f.0.ticket, &json!({"token":n,"allow":true}));
            }
        },
    )
    .unwrap();
    assert_eq!(prompts.load(Ordering::Acquire), 1);
    assert_eq!(result["views"], json!([]));
    assert_eq!(result["text"], "仅文字");
    assert_eq!(result["searched"], false);
    assert!(
        f.0.verified("文字【来源:1】", "model", None).unwrap()["refs"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(ShowMoment {
        search: f.0.clone(),
        requested: Default::default()
    }
    .request(&json!({"id":1}))
    .is_err());
    let requests = server.join().unwrap();
    for r in &requests {
        assert!(!r.to_string().contains("data:image/"));
    }
    assert!(requests[1].to_string().contains("未授权图片"));
    f.close();
}

#[test]
fn visual_tools_follow_profile_and_attachment_without_keyword_routing() {
    for (mode, vision, tools, text_only, expose) in [
        ("off", true, true, false, false),
        ("always", false, true, false, false),
        ("always", true, false, false, false),
        ("ask", true, true, true, false),
        ("ask", true, true, false, true),
        ("always", true, true, false, true),
    ] {
        let f = fixture();
        let (mut ep, server) = provider(tools, vec![reply("ok")]);
        ep.profile.visual = mode.into();
        ep.profile.vision = vision;
        let result = run(
            &f.0,
            Some(ep),
            &json!({"q":"这是什么","at":2500,"textOnly":text_only,"consent":true}),
            |v| assert!(v["visualToken"].is_null()),
        )
        .unwrap();
        assert_eq!(result["views"], json!([]));
        assert_eq!(f.0.calls.load(Ordering::Acquire), 0);
        let r = &server.join().unwrap()[0];
        for name in ["inspect_region", "inspect_frames"] {
            assert_eq!(r["tools"].to_string().contains(name), expose);
        }
        assert_eq!(r["tools"].to_string().contains("sample_timeline"), tools);
        assert!(!r.to_string().contains("data:image"));
        f.close();
    }
}
#[test]
fn current_visual_pointer_never_falls_back_to_another_screen_or_gap() {
    let f = fixture();
    let (mut ep, server) = provider(
        true,
        vec![
            call("a", "inspect_frames", json!({"current":true,"screen":2})),
            call("b", "inspect_frames", json!({"source_ids":[1]})),
            call("c", "inspect_frames", json!({"current":true,"at":2500})),
            call(
                "d",
                "inspect_region",
                json!({"source_id":1,"region":{"x":0.9,"y":0.1,"width":0.8,"height":0.1}}),
            ),
            call("e", "inspect_frames", json!({"current":true})),
            reply("无可用画面"),
        ],
    );
    let mut s = f.0.clone();
    s.scope.focus = Some(3500);
    ep.profile.vision = true;
    let out = run(&s, Some(ep), &json!({"q":"这里","consent":true}), |v| {
        assert!(v["visualToken"].is_null())
    })
    .unwrap();
    assert_eq!(out["views"], json!([]));
    for req in server.join().unwrap() {
        assert!(!req.to_string().contains("data:image"));
    }
    assert!(s.ids.lock().unwrap().is_empty());
    f.close();
}

#[test]
fn visual_permission_cancel_does_not_start_next_request() {
    let _guard = CONSENT_TEST.lock().unwrap();
    let f = fixture();
    let (mut ep, server) = provider(
        true,
        vec![call("a", "inspect_frames", json!({"current":true}))],
    );
    ep.profile.vision = true;
    let s = &f.0;
    let r = run(
        s,
        Some(ep),
        &json!({"q":"这是什么","consent":true}),
        |e| {
            if let Some(n) = e["visualToken"].as_u64() {
                s.epoch.fetch_add(1, Ordering::AcqRel);
                sight::visual_decision(s.ticket, &json!({"token":n,"allow":true}));
            }
        },
    );
    assert!(s.stale() && r.is_err());
    assert_eq!(server.join().unwrap().len(), 1);
    f.close();
}
#[test]
fn visual_record_checks_interruptions_and_scope_clock() {
    let f = fixture();
    assert!(sight::record(&f.1, 0, 2500).is_ok());
    f.1.db
        .exec(
            "INSERT INTO breaks(a,b,reason) VALUES(2100,2200,1),(2400,2400,1)",
            &[],
        )
        .unwrap();
    assert!(sight::record(&f.1, 0, 2500).is_err());
    assert!(sight::record(&f.1, 0, 2000).is_ok());
    assert!(sight::record(&f.1, 0, 3200).is_err());
    for (t, want) in [(2500, Some(2500)), (5000, None)] {
        let s = Scope::new(&json!({"scope":"all","at":t,"lane":2}), 3999).unwrap();
        assert_eq!(s.focus, want);
    }
    f.close();
}
