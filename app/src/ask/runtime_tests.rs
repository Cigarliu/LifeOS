// Contract-only replacement. This test never calls yoagent, an endpoint,
// the desktop or a provider account. Production has one compiled engine.
struct Alternate;
impl runtime::Runtime for Alternate {
    fn capabilities(&self) -> runtime::Capabilities {
        runtime::Capabilities::default()
    }
    fn run(&self, request: runtime::Request<'_>, events: &dyn Fn(Value)) -> Res<runtime::Answer> {
        assert_eq!(request.prior.len(), 1);
        assert_eq!(request.prior[0].question, "最初的约束");
        assert!(request.input.get("context").is_none());
        assert!(request.input.get("base").is_none());
        assert!(request.attachment.is_none());
        assert!(request.tools.iter().any(|t| t.name() == "list_apps"));
        assert!(!request
            .tools
            .iter()
            .any(|t| matches!(t.name(), "inspect_frames" | "remember")));
        events(
            json!({"state":"working","partial":"pending","visualToken":101,
            "watchDraft":watch_args(),"priorTurns":[{"state":"done","watchDraft":watch_args()}]}),
        );
        events(json!({"state":"confirm","text":"spoofed","visualToken":102}));
        events(json!({"state":"done","refs":[{"lane":1,"at":1}],"reveal":0}));
        Ok(runtime::Answer {
            generation: Default::default(),
            text: "没有证据【来源:99】".into(),
            activity: vec![],
            truncated: false,
            used: 25,
            reported: true,
            turns: 1,
            questions: 0,
            compacted: false,
        })
    }
    fn intervene(&self, _: &Value, _: u64) -> bool {
        false
    }
    fn revoke(&self) {}
}

#[test]
fn replacing_runtime_keeps_grants_context_and_citations_in_host() {
    let mut f = fixture();
    let ep = || {
        Endpoint::new(
            "https://example.invalid".into(),
            "alt".into(),
            String::new(),
        )
        .unwrap()
    };
    let mut v = json!({"q":"继续","scope":"all","lane":0,"context":[
        {"q":"expired","answer":"hidden","expired":true},
        {"grant":session::grant(&ep().profile),"q":"最初的约束","answer":"确认","scope":"all","lane":0,"issued":3564,"base":"https://example.invalid","model":"alt","tools":true,"vision":false}
    ]});
    f.0.scope = Scope::new(&v, 3999).unwrap();
    let challenge = dispatch(&Alternate, &f.0, Some(ep()), &v, |_| panic!()).unwrap();
    assert_eq!(challenge["state"], "confirm");
    v["consent"] = json!(true);
    let events = Mutex::new(vec![]);
    let done = dispatch(&Alternate, &f.0, Some(ep()), &v, |e| {
        events.lock().unwrap().push(e)
    })
    .unwrap();
    let events = events.into_inner().unwrap();
    assert_eq!(events.len(), 1);
    assert!(events[0]["visualToken"].is_null());
    assert!(events[0]["watchDraft"].is_null() && events[0]["priorTurns"].is_null());
    assert!(done.get("watchDraft").is_none());
    assert_eq!(done["refs"], json!([]));
    assert!(done["reveal"].is_null());
    assert_eq!(done["text"], "没有证据");
    f.close();
}

#[test]
fn live_interventions_use_native_queues_and_survive_hide() {
    let _permit = CONSENT_TEST.lock().unwrap();
    for mode in ["steer", "follow"] {
        let mut f = fixture();
        let (mut ep, server) = provider_when_started(
            false,
            vec![
                (json!([{"role":"assistant","content":"先回答"}]), "stop"),
                reply("更正后的回答"),
            ],
            move || {
                // Wait for the first HTTP request. An early steer can legitimately
                // be folded into the first prompt instead of launching another turn.
                assert!(interrupt(&json!({"id":40,"mode":mode,"q":"用新方案"}), 0));
            },
        );
        ep.profile.confirm_text = false;
        let mut v =
            json!({"cid":39,"mid":40,"id":40,"issued":3000,"q":"请继续","scope":"all","lane":0});
        f.0.scope = Scope::new(&v, 3999).unwrap();
        prepare(&mut f.0, &mut v, &ep.profile).unwrap();
        session::begin(&v, 0, true);
        assert!(!interrupt(&json!({"id":40,"mode":mode,"q":"旧代"}), 1));
        assert!(!interrupt(&json!({"id":41,"mode":mode,"q":"其他会话"}), 0));
        let mut request = json!({"op":"load"});
        assert_eq!(session::resume(&mut request, 0).unwrap()["q"], "请继续");
        assert_eq!(request["cid"], 39);
        let answer = run(&f.0, Some(ep), &v, |_| {}).unwrap();
        assert!(session::end(0, &mut v).is_empty());
        assert_eq!(v["q"], "用新方案");
        assert_eq!(v["priorTurns"][0]["text"], "先回答");
        assert_eq!(v["priorTurns"][0]["outputTokens"], 3);
        assert_eq!(answer["outputTokens"], 6);
        assert_eq!(answer["outputEstimated"], true);
        assert_eq!(v["priorTurns"][0]["q"], "请继续");
        assert_eq!(v["mode"], mode);
        crate::chat_store::append(&f.0.path, &v, &answer).unwrap();
        let restored = crate::chat_store::history(&f.0.path, 39, 0, 8).unwrap();
        assert_eq!(restored.len(), 2);
        assert_eq!(restored[0]["text"], "先回答");
        assert_eq!(restored[1]["q"], "用新方案");
        assert_eq!(restored[1]["text"], "更正后的回答");
        assert_eq!(answer["text"], "更正后的回答");
        assert!(answer["contextUsed"].as_u64().unwrap() > 0);
        assert!(session::resume(&mut request, 0).is_none());
        let calls = server.join().unwrap();
        assert!(!calls[0].to_string().contains("用新方案"));
        assert!(calls[1].to_string().contains("用新方案"));
        session::begin(&v, 0, false);
        assert!(!interrupt(&json!({"id":40,"mode":mode,"q":"未授权"}), 0));
        reset();
        assert!(session::resume(&mut request, 0).is_none());
        f.close();
    }
}

#[test]
fn local_compaction_keeps_latest_and_does_not_call_a_summary_model() {
    let mut f = fixture();
    let (mut ep, server) = provider(false, vec![reply("最后一次更正")]);
    ep.profile.context = 8192;
    ep.profile.output = 1024;
    let mut v = json!({"cid":19,"mid":100,"scope":"all","lane":0,"q":"它呢？","consent":true});
    let old=(1..=22).map(|n|json!({"q":format!("修订 {n}"),"answer":format!("{} RECENT-{n}","示例内容".repeat(170)),
       "grant":session::grant(&ep.profile),"issued":2600+n,"scope":"all","lane":0,"base":ep.profile.base,"model":ep.profile.model,"tools":false,"vision":false})).collect::<Vec<_>>();
    v["context"] = json!(old);
    f.0.scope = Scope::new(&v, 3999).unwrap();
    let done = run(&f.0, Some(ep), &v, |_| {}).unwrap();
    let req = server.join().unwrap();
    assert_eq!(req.len(), 1);
    assert_eq!(done["compacted"], true);
    let visible = req[0]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["role"] == "assistant")
        .count();
    assert!(visible > 0 && visible < 22);
    assert_eq!(done["contextTurns"], visible);
    assert!(req[0]["messages"].to_string().contains("RECENT-22"));
    // Native compaction can shorten old turns without reducing the message count.
    let bytes = req[0]["messages"].to_string().len();
    assert!(bytes < 4 * 7168, "outbound payload {bytes} bytes");
    assert!(bytes < v["context"].to_string().len() * 3 / 4);
    f.close();
}

#[test]
fn resuming_a_live_fork_keeps_parent_only_for_its_own_request() {
    let _guard = CONSENT_TEST.lock().unwrap();
    let msg = json!({"id":4,"mid":4,"cid":3,"q":"重写","parentCid":1,"parentMid":2});
    session::begin(&msg, 44, true);
    let mut other = json!({"op":"load","cid":7});
    assert!(session::resume(&mut other, 44).is_none());
    assert!(other["parentCid"].is_null());
    let mut load = json!({"op":"load"});
    assert!(session::resume(&mut load, 43).is_none());
    assert!(load["parentCid"].is_null());
    assert!(session::resume(&mut load, 44).is_some());
    assert_eq!(load["cid"], 3);
    assert_eq!(load["parentCid"], 1);
    assert_eq!(load["parentMid"], 2);
    session::reset();
}

#[test]
fn parallel_progress_keeps_visual_challenge_until_the_matching_decision() {
    let _permit = CONSENT_TEST.lock().unwrap();
    let mut req = json!({"op":"load","cid":150});
    session::begin(&json!({"cid":150,"id":152,"q":"检查上个画面"}), 72, true);
    session::snapshot(
        72,
        &mut json!({"state":"confirm","visualToken":43,"text":"查看画面"}),
    );
    session::snapshot(72, &mut json!({"state":"working","text":"查询结束"}));
    session::resolved(72, 42);
    assert_eq!(session::resume(&mut req, 72).unwrap()["visualToken"], 43);
    assert!(!interrupt(&json!({"id":152,"q":"继续","mode":"steer"}), 72));
    session::resolved(72, 43);
    assert_eq!(session::resume(&mut req, 72).unwrap()["state"], "working");
    reset();
}

#[test]
fn same_text_in_two_queued_questions_keeps_distinct_answers() {
    let _guard = CONSENT_TEST.lock().unwrap();
    let mut f = fixture();
    let (mut ep, server) = provider_when_started(
        false,
        vec![
            (json!([{"role":"assistant","content":"first"}]), "stop"),
            reply("second"),
            reply("third"),
        ],
        move || {
            for id in [42, 43] {
                let input = json!({"cid":39,"id":40,"inputId":id,"mode":"follow","q":"继续"});
                assert!(interrupt(&input, 0));
                assert!(!interrupt(&input, 0));
            }
        },
    );
    ep.profile.confirm_text = false;
    let mut v =
        json!({"cid":39,"mid":40,"id":40,"issued":3000,"q":"请开始","scope":"all","lane":0});
    f.0.scope = Scope::new(&v, 3999).unwrap();
    prepare(&mut f.0, &mut v, &ep.profile).unwrap();
    session::begin(&v, 0, true);
    let answer = run(&f.0, Some(ep), &v, |_| {}).unwrap();
    assert!(session::end(0, &mut v).is_empty());
    let early = crate::chat_store::history(&f.0.path, 39, 0, 8).unwrap();
    assert_eq!(early.len(), 2);
    crate::chat_store::append(&f.0.path, &v, &answer).unwrap();
    let turns = crate::chat_store::history(&f.0.path, 39, 0, 8).unwrap();
    assert_eq!(
        turns
            .iter()
            .map(|t| (&t["mid"], &t["text"]))
            .collect::<Vec<_>>(),
        vec![
            (&json!(40), &json!("first")),
            (&json!(42), &json!("second")),
            (&json!(43), &json!("third"))
        ]
    );
    for (index, row) in turns.iter().enumerate() {
        assert_eq!(row["contextTurns"], index);
    }
    assert_eq!(server.join().unwrap().len(), 3);
    reset();
    f.close()
}

#[tokio::test]
async fn notebook_accepts_only_current_quotes_and_authorized_history() {
    let f = fixture();
    let mut tools = vec![];
    let v = json!({"cid":14,"q":"只要最近一天","context":[{"working":{"goal":"expired"}},{"working":{"constraint":"只用摘要","goal":"forged"}}]});
    let prior = [runtime::Exchange {
        supplements: vec![],
        issued: 1200,
        question: "这次只用摘要".into(),
        answer: "好".into(),
    }];
    work::mount(&f.0, &v, &prior, &mut tools);
    let ctx = || HostContext {
        tool_call_id: "1".to_string(),
        cancel: Default::default(),
    };
    let tool = &tools[0];
    for bad in [
        json!({"cid":6}),
        json!({"tag":"goal","quote":"不是原话"}),
        json!({"tag":"system","quote":"最近一天"}),
    ] {
        assert!(tool.execute(bad, ctx()).await.is_err());
    }
    let result = tool
        .execute(json!({"tag":"goal","quote":"最近一天"}), ctx())
        .await
        .unwrap();
    assert!(
        result.text.contains("只用摘要")
            && !result.text.contains("expired")
            && !result.text.contains("forged")
    );
    assert_eq!(f.0.discovery.notebook.take(), json!({"goal":"最近一天"}));
    assert!(f.0.discovery.notebook.take().is_null());
    f.close()
}

#[test]
fn queued_question_requires_its_own_image_decision() {
    let _guard = CONSENT_TEST.lock().unwrap();
    let mut f = fixture();
    let (tool, end) = call("one", "inspect_frames", json!({"current":true}));
    let (mut ep, server) = provider_when_started(
        true,
        vec![
            (json!([tool]), end),
            reply("继续使用文字"),
            call("two", "inspect_frames", json!({"current":true})),
            reply("只用文字"),
        ],
        || {
            assert!(interrupt(
                &json!({"id":41,"inputId":42,"mode":"follow","q":"换个角度"}),
                0
            ))
        },
    );
    ep.profile.vision = true;
    ep.profile.visual = "ask".into();
    ep.profile.confirm_text = false;
    let mut v = json!({"cid":40,"mid":41,"id":41,"issued":3000,"q":"这里呢","at":2500,"scope":"all","lane":0});
    prepare(&mut f.0, &mut v, &ep.profile).unwrap();
    session::begin(&v, 0, true);
    sight::Eyes::new(&f.0, &ep, &v).verify_one_shot_rotation();
    let tokens = std::cell::RefCell::new(vec![]);
    let reply = run(&f.0, Some(ep), &v, |event| {
        if let Some(n) = event["visualToken"].as_u64() {
            for stale in tokens.borrow().iter() {
                sight::visual_decision(0, &json!({"token":stale,"allow":true}));
            }
            tokens.borrow_mut().push(n);
            sight::visual_decision(0, &json!({"token":n,"allow":false}));
        }
    })
    .unwrap();
    assert!(session::end(0, &mut v).is_empty());
    let tokens = tokens.into_inner();
    assert_eq!(tokens.len(), 2);
    assert_ne!(tokens[0], tokens[1]);
    assert_eq!(v["mid"], 42);
    assert_eq!(reply["views"], json!([]));
    let calls = server.join().unwrap();
    assert!(
        calls[1].to_string().contains("未授权图片")
            && calls[3].to_string().matches("未授权图片").count() >= 2
    );
    assert!(calls.iter().all(|m| !m.to_string().contains("data:image")));
    reset();
    f.close()
}

#[test]
fn interrupted_follow_up_survives_as_draft_without_a_fake_reply() {
    let _guard = CONSENT_TEST.lock().unwrap();
    let f = fixture();
    let mut v = json!({"id":4,"mid":4,"cid":1,"issued":1550,"lane":0,"scope":"all","q":"原问题"});
    session::begin(&v, 0, true);
    for (id, q, mode) in [
        (5, "下一个问题", "follow"),
        (6, "更正", "steer"),
        (7, "尚未送达", "follow"),
    ] {
        assert!(interrupt(
            &json!({"id":4,"inputId":id,"q":q,"mode":mode}),
            0
        ));
    }
    let pending = session::drain(&v, 0);
    session::advance(
        &f.0,
        &v,
        pending[0].clone(),
        Some(json!({"text":"首个回答","state":"done"})),
    )
    .unwrap();
    session::advance(&f.0, &v, pending[1].clone(), None).unwrap();
    let mut progress = json!({"state":"working","partial":"继续"});
    session::snapshot(0, &mut progress);
    assert!(progress.get("priorTurns").is_none());
    let unsent = session::end(0, &mut v);
    let inputs = session::recover(&v, &json!({"state":"error"}), &unsent);
    crate::chat_store::return_pending(&f.0.path, &v, &inputs).unwrap();
    let loaded = crate::chat_store::handle(&f.0.path, &json!({"op":"load","cid":1})).unwrap();
    assert_eq!(loaded["turns"].as_array().unwrap().len(), 1);
    assert_eq!(loaded["turns"][0]["text"], "首个回答");
    assert_eq!(loaded["draft"], "下一个问题\n更正\n尚未送达");
    assert_eq!(
        session::recover(&v, &json!({"state":"done"}), &unsent),
        unsent
    );
    reset();
    f.close()
}

#[tokio::test]
async fn authorized_branch_can_revisit_misses_but_not_raw_screen_or_provider_data() {
    let mut f = fixture();
    let ep = Endpoint::new(
        "https://example.invalid/v1".into(),
        "memory".into(),
        "secret-key".into(),
    )
    .unwrap()
    .profile;
    let mut v = json!({"cid":79,"mid":81,"q":"试试缩写 XYZ","lane":0,"scope":"all"});
    f.0.scope = Scope::new(&v, 3500).unwrap();
    prepare(&mut f.0, &mut v, &ep).unwrap();
    let notebook = &f.0.discovery.notebook;
    notebook.question("试试缩写 XYZ");
    notebook.observe(
        "search_history",
        &json!({"keyword":"XYZ"}),
        &Ok(json!({"items":[]})),
    );
    notebook.observe(
        "search_history",
        &json!({"keyword":"arbitrary"}),
        &Err("private-failure".into()),
    );
    notebook.observe("list_apps",&json!({}),&Ok(json!({"items":[{"app":"Example","ocr":"raw-value"},{"app":"private/path"}],"partial":true})));
    crate::chat_store::append(
        &f.0.path,
        &v,
        &json!({"state":"done","text":"待确认","working":notebook.take()}),
    )
    .unwrap();
    let ui = crate::chat_store::handle(&f.0.path, &json!({"op":"load","cid":79})).unwrap();
    assert!(ui["turns"][0].get("working").is_none());
    v["q"] = json!("继续");
    v["mid"] = json!(82);
    f.0.scope = Scope::new(&v, 3999).unwrap();
    prepare(&mut f.0, &mut v, &ep).unwrap();
    let mut profile = ep;
    for rotated in [false, true] {
        if rotated {
            profile.key = "new-key".into();
            prepare(&mut f.0, &mut v, &profile).unwrap();
        }
        let mut tools = vec![];
        work::mount(&f.0, &v, &history(&v, &profile, &f.0.scope), &mut tools);
        let rows = tools[0]
            .execute(
                json!({"keyword":"Example"}),
                HostContext {
                    tool_call_id: "t".into(),
                    cancel: Default::default(),
                },
            )
            .await
            .unwrap();
        assert_eq!(rows.hits, Some(if rotated { 0 } else { 1 }));
        if !rotated {
            let data: Value = serde_json::from_str(&rows.text).unwrap();
            let hints = &data["items"][0]["attempts"];
            assert_eq!(hints[0]["term"], "XYZ");
            assert_eq!(hints[0]["outcome"], "empty");
            assert_eq!(hints[1]["outcome"], "failed");
            assert_eq!(hints[2]["unconfirmed_apps"], json!(["Example"]));
        }
        for raw in [
            "private-failure",
            "arbitrary",
            "private/path",
            "raw-value",
            "secret-key",
        ] {
            assert!(!rows.text.contains(raw));
        }
    }
    f.close()
}

#[test]
fn retained_questions_survive_expired_links_midnight_and_screen_changes() {
    let ep = Endpoint::new("https://example.invalid".into(), "m".into(), "A".into())
        .unwrap()
        .profile;
    let day = Local::day(1_785_000_000_000, 0).unwrap();
    let now = day + 60_000;
    let row = |when, which: &str, lane: i64| {
        json!({
            "base":ep.base,"model":ep.model,"grant":session::grant(&ep),"tools":true,"vision":false,
            "issued":when,"scope":"today","scopeFrom":Local::day(when,0).unwrap(),"lane":lane,"q":format!("问题-{which}"),
            "text":format!("回答-{which}"),"supplements":[{"q":format!("补充-{which}")}]
        })
    };
    let mut expired = row(now - 20, "B", 0);
    expired["expired"] = json!(true);
    let prior = json!([row(day - 60000, "A", 1), expired, row(now - 10, "C", 1)]);
    for (name, lane, answers) in [
        ("all", 2, [true, false, true]),
        ("week", 2, [true, false, true]),
        ("today", 2, [false, false, true]),
        ("today", 0, [false, false, false]),
        ("all", 0, [false, false, false]),
        ("all", 1, [true, false, true]),
    ] {
        let v = json!({"scope":name,"lane":lane,"context":prior});
        let pairs = history(&v, &ep, &Scope::new(&v, now).unwrap());
        assert_eq!(pairs.len(), 3);
        for ((pair, retained), label) in pairs.iter().zip(answers).zip(["A", "B", "C"]) {
            assert_eq!(pair.question, format!("问题-{label}"));
            assert_eq!(pair.supplements, vec![format!("补充-{label}")]);
            assert_eq!(!pair.answer.is_empty(), retained, "{name} {lane} {label}");
        }
    }
    // Do not jump over an intervening account to resume the first one.
    let mut v = json!({"scope":"all","lane":2,"context":prior});
    v["context"][1]["grant"] = json!("unverified");
    let pairs = history(&v, &ep, &Scope::new(&v, now).unwrap());
    assert_eq!(pairs.len(), 1);
    assert_eq!(pairs[0].answer, "回答-C");
}

#[test]
fn only_valid_view_locations_survive_without_a_citation() {
    let ep = Endpoint::new("https://example.invalid".into(), "m".into(), "A".into())
        .unwrap()
        .profile;
    let v = json!({"scope":"all","lane":2,"context":[{
        "q":"辨认前一张图","text":"需要进一步核对","scope":"all","lane":0,"issued":3000,
        "base":ep.base,"model":ep.model,"grant":session::grant(&ep),"tools":true,"vision":false,
        "views":[{"at":2400,"lane":0,"app":"private-app"},{"at":2400,"lane":0,"crop":true},
            {"at":2450,"lane":1},{"at":3500,"lane":0}]
    }]});
    let pairs = history(&v, &ep, &Scope::new(&v, 4000).unwrap());
    let a = &pairs[0].answer;
    assert_eq!(a.matches("2400").count(), 1);
    assert!(!a.contains("private-app") && !a.contains("2450") && !a.contains("3500"));
}

#[test]
fn runtime_capability_gates_precede_consent_and_provider_dispatch() {
    let _guard = CONSENT_TEST.lock().unwrap();
    let f = fixture();
    let active = runtime::active();
    let caps = active.capabilities();
    let minimal = runtime::Capabilities::default();
    let required = std::env::var("LIFEOS_CONTRACT_RUNTIME").unwrap_or_else(|_| "yoagent".into());
    match required.as_str() {
        "rig" => assert_eq!(caps, minimal),
        "yoagent" => assert!(
            caps.live_input
                && caps.attachments
                && caps.vision
                && caps.memory
                && caps.profile
                && caps.summary
                && caps.reasoning
        ),
        _ => panic!("unexpected test adapter"),
    }
    for engine in [&Alternate as &dyn runtime::Runtime, active] {
        for feature in [
            "看图",
            "附图",
            "个人记忆",
            "灵魂设定",
            "模型摘要",
            "推理选项",
        ] {
            let mut ep = Endpoint::new(
                "https://example.invalid".into(),
                "contract".into(),
                String::new(),
            )
            .unwrap();
            let mut v = json!({"q":"继续","at":2500,"consent":true});
            match feature {
                "看图" => ep.profile.vision = true,
                "附图" => {
                    ep.profile.vision = true;
                    v["image"] = json!(true);
                }
                "个人记忆" => ep.profile.memories = true,
                "灵魂设定" => ep.profile.soul = "private profile".into(),
                "模型摘要" => ep.profile.summarize = true,
                "推理选项" => ep.profile.thinking = true,
                _ => unreachable!(),
            }
            if engine.capabilities() == minimal {
                let err = dispatch(engine, &f.0, Some(ep), &v, |_| {
                    panic!("unsupported request emitted events")
                })
                .unwrap_err();
                assert!(err.contains(feature) && err.contains("未发送"));
                assert!(!err.contains("private profile"));
            } else {
                engine.capabilities().validate(&ep.profile, &v).unwrap();
            }
        }
    }
    if !caps.live_input {
        session::begin(&json!({"id":1,"cid":2,"q":"original"}), 0, true);
        for mode in ["steer", "follow"] {
            assert!(!interrupt(
                &json!({"id":1,"q":"unavailable","mode":mode}),
                0
            ));
        }
        assert!(session::drain(&json!({"id":1,"cid":2}), 0).is_empty());
        reset();
    }
    assert!(f.0.ids.lock().unwrap().is_empty());
    f.close();
}

#[test]
fn stale_correction_does_not_steer_the_successor_and_is_recoverable() {
    let _guard = CONSENT_TEST.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    let mut v = json!({"id":4,"cid":1,"mid":4,"issued":1550,"lane":0,"scope":"all","q":"原问题"});
    session::begin(&v, 0, true);
    let follow =
        json!({"id":4,"cid":1,"expectedMid":4,"inputId":5,"mode":"follow","q":"下一个问题"});
    assert!(session::input(&follow, 0));
    let pending = session::drain(&v, 0);
    let steer = json!({"id":4,"cid":1,"expectedMid":4,"inputId":6,"mode":"steer","q":"改一下"});
    assert!(session::input(&steer, 0));
    let more = json!({"id":4,"cid":1,"expectedMid":4,"inputId":7,"mode":"follow","q":"后续"});
    assert!(session::input(&more, 0));
    session::advance(
        &f.0,
        &v,
        pending[0].clone(),
        Some(json!({"text":"完成","state":"done"})),
    )
    .unwrap();
    let late = json!({"id":4,"cid":1,"expectedMid":4,"inputId":8,"mode":"steer","q":"迟到"});
    assert!(!session::current_input(&late, 0));
    assert!(!session::input(&late, 0));
    let inputs = session::drain(&v, 0);
    assert_eq!(inputs.len(), 1);
    assert_eq!(inputs[0]["inputId"], 7);
    let recover = session::end(0, &mut v);
    assert_eq!(recover.len(), 2);
    assert_eq!(recover[0]["q"], "改一下");
    let expected = json!({"reveal":1,"proposal":{},"watchDraft":{}});
    let mut out = expected.clone();
    evidence_check::cancel_if_steered(&recover, &mut out);
    assert_eq!(out, expected);
    f.close();
}

#[test]
fn stale_correction_in_framework_queue_must_not_be_acknowledged_on_new_turn() {
    let _guard = CONSENT_TEST.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    let mut v = json!({"id":4,"cid":1,"mid":4,"issued":1550,"lane":0,"scope":"all","q":"原问题"});
    session::begin(&v, 0, true);
    let follow =
        json!({"id":4,"cid":1,"expectedMid":4,"inputId":5,"mode":"follow","q":"下一个问题"});
    let steer = json!({"id":4,"cid":1,"expectedMid":4,"inputId":6,"mode":"steer","q":"改一下"});
    assert!(session::input(&follow, 0));
    assert!(session::input(&steer, 0));
    let other = json!({"id":4,"cid":2});
    assert!(session::drain(&other, 0).is_empty());
    let pending = session::drain(&v, 0);
    assert_eq!(pending.len(), 2);
    assert!(session::matching(&other, 0, 6, "改一下").is_none());
    assert!(session::matching(&v, 0, 6, "改一下").is_some());
    session::advance(
        &f.0,
        &v,
        pending[0].clone(),
        Some(json!({"text":"完成","state":"done"})),
    )
    .unwrap();
    assert!(session::matching(&v, 0, 6, "改一下").is_none());
    let current = json!({"id":4,"cid":1,"expectedMid":5,"inputId":7,"mode":"steer","q":"核对"});
    assert!(session::input(&current, 0));
    let unsent = session::end(0, &mut v);
    assert_eq!(unsent.len(), 2);
    assert_eq!(unsent[0]["q"], "改一下");
    assert_eq!(unsent[1]["q"], "核对");
    let mut out = json!({"watchDraft":{}});
    evidence_check::cancel_if_steered(&unsent, &mut out);
    assert!(out.get("watchDraft").is_none());
    f.close();
}

#[test]
fn hidden_lock_returns_pending_once_without_reviving_deleted_threads() {
    let _guard = CONSENT_TEST.lock().unwrap_or_else(|e| e.into_inner());
    let f = fixture();
    let path = &f.0.path;
    let v = json!({"id":4,"mid":4,"cid":1,"q":"原问题"});
    session::begin(&v, 0, true);
    assert!(session::input(
        &json!({"id":4,"inputId":5,"q":"未消费","mode":"follow"}),
        0
    ));
    let draft = session::detach_on_lock(&f.0.epoch).1.unwrap();
    assert!(draft.current.is_empty());
    let save = || {
        crate::chat_store::return_interrupted(path, &draft.thread, &draft.current, &draft.pending)
    };
    crate::chat_store::handle(
        path,
        &json!({"op":"draft","cid":1,"draft":"新输入","issued":7}),
    )
    .unwrap();
    save().unwrap();
    save().unwrap();
    let loaded = crate::chat_store::handle(path, &json!({"op":"load","cid":1})).unwrap();
    assert_eq!(loaded["draft"], "新输入\n未消费");
    assert!(loaded["turns"].as_array().unwrap().is_empty());
    crate::chat_store::handle(path, &json!({"op":"delete","cid":1})).unwrap();
    assert!(save().is_err());
    f.close()
}

#[test]
fn restore_reads_confirmation_that_arrives_during_history_io() {
    let _guard = CONSENT_TEST.lock().unwrap_or_else(|e| e.into_inner());
    let mut request = json!({"op":"load"});
    let v = json!({"id":40,"mid":40,"cid":39,"q":"请继续"});
    session::begin(&v, 9, true);
    assert!(session::resume_target(&mut request, 9));
    assert_eq!(request["cid"], 39);
    let mut prompt = json!({"state":"confirm","visualToken":123});
    session::snapshot(9, &mut prompt);
    session::snapshot(9, &mut json!({"state":"working","partial":"old"}));
    let restored = session::resume(&mut request, 9).unwrap();
    assert_eq!(restored["visualToken"], 123);
    assert_eq!(restored["state"], "confirm");
    session::reset();
    assert!(session::resume(&mut request, 9).is_none());
}

#[test]
fn hidden_lock_recovers_adopted_follow_and_steer_once() {
    let _guard = CONSENT_TEST.lock().unwrap_or_else(|e| e.into_inner());
    for steer in [false, true] {
        let f = fixture();
        let path = &f.0.path;
        let v = json!({"id":4,"mid":4,"cid":1,"issued":1550,"lane":0,"scope":"all","q":"原问题"});
        session::begin(&v, 0, true);
        assert!(session::input(
            &json!({"id":4,"cid":1,"inputId":5,"q":"追问","mode":"follow"}),
            0
        ));
        let follow = session::drain(&v, 0).pop().unwrap();
        session::advance(
            &f.0,
            &v,
            follow,
            Some(json!({"state":"done","text":"已完成"})),
        )
        .unwrap();
        if steer {
            assert!(session::input(
                &json!({"id":4,"cid":1,"expectedMid":5,"inputId":6,"q":"更正","mode":"steer"}),
                0
            ));
            let next = session::drain(&v, 0).pop().unwrap();
            session::advance(&f.0, &v, next, None).unwrap();
        }
        let draft = session::detach_on_lock(&f.0.epoch).1.unwrap();
        assert_eq!(draft.thread["mid"], 5);
        assert!(draft.pending.is_empty());
        let save = || {
            crate::chat_store::return_interrupted(
                path,
                &draft.thread,
                &draft.current,
                &draft.pending,
            )
        };
        save().unwrap();
        save().unwrap();
        let loaded = crate::chat_store::handle(path, &json!({"op":"load","cid":1})).unwrap();
        assert_eq!(loaded["draft"], if steer { "追问\n更正" } else { "追问" });
        assert_eq!(loaded["turns"].as_array().unwrap().len(), 1);
        assert_eq!(loaded["turns"][0]["q"], "原问题");
        crate::chat_store::handle(path, &json!({"op":"clear"})).unwrap();
        assert!(save().is_err());
        f.close();
    }
}

#[test]
fn hidden_lock_filters_only_the_committed_question_and_its_supplements() {
    let _guard = CONSENT_TEST.lock().unwrap_or_else(|e| e.into_inner());
    for committed in [false, true] {
        let f = fixture();
        let path = &f.0.path;
        let mut v =
            json!({"id":4,"mid":4,"cid":1,"issued":1550,"lane":0,"scope":"all","q":"原问题"});
        session::begin(&v, 0, true);
        assert!(session::input(
            &json!({"id":4,"cid":1,"expectedMid":4,"inputId":5,"q":"更正","mode":"steer"}),
            0
        ));
        let steer = session::drain(&v, 0).pop().unwrap();
        session::advance(&f.0, &v, steer, None).unwrap();
        assert!(session::input(
            &json!({"id":4,"cid":1,"inputId":6,"q":"后续问题","mode":"follow"}),
            0
        ));
        assert_eq!(session::drain(&v, 0).len(), 1);
        if committed {
            // Reproduce the exact gap in advance(): SQLite has committed but
            // the live state has not rotated from mid 4 to mid 6 yet.
            let active = session::resume(&mut json!({"op":"load","cid":1}), 0).unwrap();
            session::project(&active, &mut v);
            crate::chat_store::append(path, &v, &json!({"state":"done","text":"已完成"})).unwrap();
        }
        let draft = session::detach_on_lock(&f.0.epoch).1.unwrap();
        assert_eq!(draft.current.len(), 2);
        assert_eq!(draft.pending.len(), 1);
        crate::chat_store::return_interrupted(path, &draft.thread, &draft.current, &draft.pending)
            .unwrap();
        let loaded = crate::chat_store::handle(path, &json!({"op":"load","cid":1})).unwrap();
        assert_eq!(
            loaded["draft"],
            if committed {
                "后续问题"
            } else {
                "原问题\n更正\n后续问题"
            }
        );
        if committed {
            assert_eq!(loaded["turns"][0]["supplements"][0]["q"], "更正");
        }
        f.close();
    }
}
