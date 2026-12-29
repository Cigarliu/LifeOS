// Contract-only replacement. This test never calls yoagent, an endpoint,
// the desktop or a provider account. Production has one compiled engine.
struct Alternate;
impl runtime::Runtime for Alternate {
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
        events(json!({"state":"working","partial":"pending"}));
        events(json!({"state":"done","refs":[{"lane":1,"at":1}],"reveal":0}));
        Ok(runtime::Answer {
            text: "没有证据【来源:99】".into(),
            activity: vec![],
            truncated: false,
            used: 25,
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
        {"q":"最初的约束","answer":"确认","scope":"all","lane":0,"issued":3564,"base":"https://example.invalid","model":"alt","tools":true,"vision":false}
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
    assert_eq!(events.into_inner().unwrap().len(), 1);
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
       "issued":2600+n,"scope":"all","lane":0,"base":ep.profile.base,"model":ep.profile.model,"tools":false,"vision":false})).collect::<Vec<_>>();
    v["context"] = json!(old);
    f.0.scope = Scope::new(&v, 3999).unwrap();
    let done = run(&f.0, Some(ep), &v, |_| {}).unwrap();
    let req = server.join().unwrap();
    assert_eq!(req.len(), 1);
    assert_eq!(done["compacted"], true);
    assert!(req[0]["messages"].to_string().contains("RECENT-22"));
    // Native compaction can shorten old turns without reducing the message count.
    let bytes = req[0]["messages"].to_string().len();
    assert!(bytes < 4 * 7168, "outbound payload {bytes} bytes");
    assert!(bytes < v["context"].to_string().len() * 3 / 4);
    f.close();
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
