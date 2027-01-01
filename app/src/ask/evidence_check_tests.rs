// Exercise the real adapter against scripted local HTTP. A passing test checks
// the application contract, never a provider's factual accuracy.
#[test]
fn withdrawn_proposals_do_not_survive_a_steer_or_a_racing_final_message() {
    let _guard = CONSENT_TEST.lock().unwrap_or_else(|e| e.into_inner());
    reset();
    let mut f = fixture();
    let (mut ep, start) = provider_with_grants(
        |idx| {
            if idx == 3 {
                assert!(interrupt(
                    &json!({"id":51,"inputId":52,"mode":"steer","q":"别打开，取消全部提议，只告诉我结论"}),
                    0
                ));
            }
            true
        },
        vec![
            call("read", "read_moment", json!({"at":2500,"screen":1})),
            call("show", "show_moment", json!({"id":1})),
            call("pref", "remember", json!({"text":"默认使用毫米"})),
            (
                json!([call("apps", "list_apps", json!({})).0]),
                "tool_calls",
            ),
            call("show-again", "show_moment", json!({"id":1})),
            call(
                "proposal-again",
                "remember",
                json!({"text":"不得保留的提案"}),
            ),
            reply("已取消。记录仍可回看【来源:1】"),
        ],
        || {},
    );
    ep.profile.confirm_text = false;
    ep.profile.memories = true;
    let mut v = json!({"cid":50,"mid":51,"id":51,"q":"打开之前的记录，记住默认使用毫米，查查应用","lane":0,"scope":"all"});
    prepare(&mut f.0, &mut v, &ep.profile).unwrap();
    session::begin(&v, 0, true);
    let server = start();
    let done = run(&f.0, Some(ep), &v, |_| {}).unwrap();
    assert!(session::end(0, &mut v).is_empty());
    let calls = server.join().unwrap();
    assert!(calls[3]["messages"]
        .to_string()
        .contains("requires_user_confirmation"));
    assert!(calls[4]["messages"].to_string().contains("别打开"));
    assert!(done["reveal"].is_null() && done["proposal"].is_null());
    assert_eq!(done["refs"][0]["at"], 2500);
    assert!(f.0.discovery.proposal().is_none());
    let mut late =
        json!({"reveal":0,"proposal":"旧偏好","watchDraft":{"title":"旧规则"},"refs":[1]});
    evidence_check::cancel_if_steered(&[json!({"mode":"follow"})], &mut late);
    assert_eq!(late["reveal"], 0);
    evidence_check::cancel_if_steered(&[json!({"mode":"steer"})], &mut late);
    assert_eq!(late, json!({"refs":[1]}));
    reset();
    f.close();
}

#[test]
fn valid_id_does_not_turn_unrelated_or_negative_text_into_a_receipt() {
    let mut f = fixture();
    add_discovery_frame(&mut f, 0, 3300, "Build", "尚未提交");
    add_discovery_frame(&mut f, 0, 3400, "Build", "构建成功");
    let (ep,server)=provider(true,vec![
        call("one","search_history",json!({"keyword":"ZX42"})),
        call("two","search_history",json!({"keyword":"尚未提交"})),
        call("three","search_history",json!({"keyword":"构建成功"})),
        reply("已经退款【来源:1】\n已提交【来源:2】\n构建成功【来源:3】\n我放大了截图【来源:1】\n错误引用【来源:999】")
    ]);
    let out = run(
        &f.0,
        Some(ep),
        &json!({"q":"核对处理结果","consent":true}),
        |_| {},
    )
    .unwrap();
    assert_eq!(server.join().unwrap().len(), 4);
    let t = string(&out, "text");
    assert!(
        !t.contains("已经退款") && !t.contains("已提交") && !t.contains("我放大了截图"),
        "{t}"
    );
    assert!(
        t.contains("构建成功") && t.contains("引用无效") && t.contains("无法确认"),
        "{t}"
    );
    assert_eq!(out["refs"].as_array().unwrap().len(), 3);
    f.close()
}

#[test]
fn follow_reference_is_bound_to_source_and_branch_even_if_original_scope_is_wider() {
    let mut f = fixture();
    let ep = Endpoint::new(
        "http://127.0.0.1:1/v1".into(),
        "anchor".into(),
        "local".into(),
    )
    .unwrap();
    let mut first = json!({"q":"查一下","cid":20,"mid":21,"scope":"all","lane":2});
    f.0.scope = Scope::new(&first, 3999).unwrap();
    prepare(&mut f.0, &mut first, &ep.profile).unwrap();
    f.0.lookup(&json!({"keyword":"visible","screen":1}), || false)
        .unwrap();
    let result = f.0.verified("这条记录【来源:1】", "anchor", None).unwrap();
    crate::chat_store::append(&f.0.path, &first, &result).unwrap();
    let v = json!({"q":"从此处再核对","cid":20,"mid":22,"referenceMid":21,"referenceStart":2000,
                "lane":0,"cursorLane":0,"scope":"all","at":2000,"textOnly":true});
    let test = |s: &mut Search, mut args: Value, profile: &crate::model_config::Config| {
        s.scope = Scope::new(&args, 5000).unwrap();
        prepare(s, &mut args, profile)
    };
    test(&mut f.0, v.clone(), &ep.profile).unwrap();
    for (field, bad) in [
        ("at", 2001),
        ("referenceMid", 22),
        ("referenceStart", 2001),
        ("lane", 1),
        ("cid", 42),
        ("cursorLane", 1),
    ] {
        let mut wrong = v.clone();
        wrong[field] = json!(bad);
        assert!(test(&mut f.0, wrong, &ep.profile).is_err(), "{field}");
    }
    let other = Endpoint::new(ep.profile.base.clone(), "anchor".into(), "other".into()).unwrap();
    assert!(test(&mut f.0, v.clone(), &other.profile).is_err());
    let ui = crate::chat_store::handle(&f.0.path, &json!({"op":"load","cid":20})).unwrap();
    assert!(ui["turns"][0]["refs"][0]["text"]
        .as_str()
        .unwrap()
        .contains("visible"));
    let history = crate::chat_store::history(&f.0.path, 20, 0, 1).unwrap();
    assert!(history[0]["refs"][0]["text"].is_null() && history[0]["refs"][0]["preview"].is_null());
    f.1.annotate(0, 2000, "替换后的文字").unwrap();
    let ui = crate::chat_store::handle(&f.0.path, &json!({"op":"load","cid":20})).unwrap();
    assert!(ui["turns"][0]["refs"][0]["text"].is_null());
    let mut here = v.clone();
    here["scope"] = json!("here");
    assert!(special_consent(&here, &ep));
    f.close()
}

#[test]
fn held_frame_replay_keeps_anchors_without_retransmitting_the_same_ocr() {
    let f = fixture();
    let mut responses = vec![];
    for n in 0..12 {
        responses.push(call(
            &format!("r{n}"),
            "read_moment",
            json!({"at":2100+20*n,"screen":1}),
        ));
    }
    responses.push(reply("两次核实【来源:1,12】"));
    let (ep, server) = provider(true, responses);
    let r = run(
        &f.0,
        Some(ep),
        &json!({"cid":50,"q":"核查变化","consent":true,"lane":0}),
        |_| {},
    )
    .unwrap();
    let wire = server.join().unwrap();
    let last = wire[12]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["role"] == "tool")
        .map(|m| m["content"].to_string())
        .collect::<String>();
    assert_eq!(last.matches("ZX42 visible").count(), 1);
    assert_eq!(last.matches("same_ocr_as_id").count(), 11);
    assert_eq!(discovery::used(&f.0.ids.lock().unwrap()), 1);
    assert_eq!(r["refs"][0]["at"], 2100);
    assert_eq!(r["refs"][1]["at"], 2320);
    assert!(r["activity"][11].as_str().unwrap().contains("复用"));
    assert!(r["activity"][11]
        .as_str()
        .unwrap()
        .contains(Local::label(2320).split_whitespace().last().unwrap()));
    println!("12 independent read requests: {} payloads, {} encoded bytes, 1 physical frame, 11 OCR references on last request",wire.len(),wire.iter().map(|q|q.to_string().len()).sum::<usize>());
    f.close()
}

#[test]
fn batched_held_frame_replay_keeps_anchors_without_retransmitting_the_same_ocr() {
    let f = fixture();
    let mut responses = vec![];
    for n in 0..4 {
        responses.push(call(
            &format!("r{n}"),
            "read_moment",
            json!({"ats":[2100+60*n,2120+60*n,2140+60*n],"screen":1}),
        ));
    }
    responses.push(reply("两次核实【来源:1,12】"));
    let (ep, server) = provider(true, responses);
    let r = run(
        &f.0,
        Some(ep),
        &json!({"cid":50,"q":"核查变化","consent":true,"lane":0}),
        |_| {},
    )
    .unwrap();
    let wire = server.join().unwrap();
    let last = wire[4]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["role"] == "tool")
        .map(|m| m["content"].to_string())
        .collect::<String>();
    assert_eq!(last.matches("ZX42 visible").count(), 1);
    assert_eq!(last.matches("same_ocr_as_id").count(), 11);
    assert_eq!(discovery::used(&f.0.ids.lock().unwrap()), 1);
    assert_eq!(r["refs"][0]["at"], 2100);
    assert_eq!(r["refs"][1]["at"], 2320);
    assert_eq!(wire.len(), 5);
    assert_eq!(r["activity"].as_array().unwrap().len(), 4);
    println!("4 batched read requests: {} payloads, {} encoded bytes, 1 physical frame, 11 OCR references on last request",wire.len(),wire.iter().map(|q|q.to_string().len()).sum::<usize>());
    f.close()
}

#[test]
fn productive_search_gets_extra_steps_then_only_known_ids_can_be_read() {
    let f = fixture();
    f.0.lookup(&json!({"keyword":"ZX42"}), || false).unwrap();
    f.0.calls.store(48, Ordering::Relaxed);
    assert_eq!(f.0.allowance(false), 49);
    f.0.lookup(&json!({"keyword":"visible"}), || false).unwrap();
    assert!(f.0.lookup(&json!({"keyword":"visible"}), || false).is_err());
    for _ in 0..4 {
        assert!(f.0.read_moments(&json!({"id":1}), || false).is_ok());
    }
    assert!(f.0.read_moments(&json!({"id":1}), || false).is_err());
    f.close()
}

#[test]
fn verify_individual_facts_per_marker_without_overwriting_neighbors() {
    let f = fixture();
    *f.0.ids.lock().unwrap() = vec![
        json!({"at":1,"start":1,"lane":0,"text":"构建成功"}),
        json!({"at":2,"start":2,"lane":1,"text":"退款成功"}),
        json!({"at":3,"start":3,"lane":0,"text":"已提交失败"}),
        json!({"at":4,"start":4,"lane":1,"text":"帮助中心：如何申请已经退款的订单"}),
    ];
    let check = |text: &str| evidence_check::check_claims(&f.0, text, &[], false).unwrap();
    assert!(!check("<think>订单核验</think>订单已经退款【来源:1】").contains("已经退款"));
    assert!(check("屏 2 构建成功【来源:1】").contains("屏幕不一致"));
    let table = check("|状态|已经退款【来源:1】|备注|");
    assert!(table.starts_with("|状态|") && table.ends_with("|备注|"));
    let good = "构建成功【来源:1】，已经退款【来源:2】。";
    assert_eq!(check(good), good);
    let wrong = check("已经退款【来源:1】，构建成功【来源:2】。");
    assert!(!wrong.contains("已经退款") && !wrong.contains("构建成功"));
    assert!(!wrong.contains("。【来源:2】。"));
    let mixed = check("构建成功【来源:1】，已提交【来源:3】。");
    assert!(mixed.starts_with("构建成功【来源:1】") && !mixed.contains("已提交"));
    assert!(check("副屏构建成功【来源:1】").contains("屏幕不一致"));
    assert!(!check("已经退款【来源:4】").contains("已经退款"));
    assert!(!check("我放大了截图，金额是 200").contains("金额是"));
    assert_eq!(
        check("你问的是“已经退款”这个状态【来源:1】"),
        "你问的是“已经退款”这个状态【来源:1】"
    );
    f.close();
}

#[tokio::test]
async fn denied_or_partial_visual_reservations_never_consume_a_frame_slot() {
    let mut f = fixture();
    f.0.scope.lane = -1;
    f.0.scope.cursor_lane = -1;
    f.0.discovery = discovery::Access::new(8192, None);
    for n in 0..6 {
        add_discovery_frame(&mut f, 0, 3300 + 90 * n, "app", &format!("held{n}"));
    }
    for n in 0..5 {
        f.0.read_moments(&json!({"at":3300+n*90,"screen":1}), || false)
            .unwrap();
    }
    let mut ep = Endpoint::new("http://127.0.0.1:1/v1".into(), "dual".into(), "".into()).unwrap();
    ep.profile.vision = true;
    let eyes = sight::Eyes::new(&f.0, &ep, &json!({}));
    let tools = tools::catalog(&f.0, Default::default(), &eyes);
    let inspect = tools.iter().find(|t| t.name() == "inspect_frames").unwrap();
    let result = tokio::time::timeout(
        Duration::from_secs(2),
        inspect.execute(
            json!({"current":true}),
            HostContext {
                tool_call_id: "thin".into(),
                cancel: Default::default(),
            },
        ),
    )
    .await
    .unwrap();
    assert!(result.is_err());
    assert_eq!(discovery::used(&f.0.ids.lock().unwrap()), 5);
    assert_eq!(
        f.0.read_moments(&json!({"at":3750,"screen":1}), || false)
            .unwrap()["items"][0]["ocr"],
        "held5"
    );
    assert_eq!(discovery::used(&f.0.ids.lock().unwrap()), 6);
    f.close();
}

#[test]
fn pin_uses_only_the_live_source_when_a_second_display_expires() {
    let mut f = fixture();
    let ep = Endpoint::new("http://127.0.0.1:1/v1".into(), "anchor".into(), "local".into()).unwrap();
    let mut first = json!({"q":"回顾今天","cid":20,"mid":21,"scope":"all","lane":2});
    f.0.scope = Scope::new(&first, 3999).unwrap();
    prepare(&mut f.0, &mut first, &ep.profile).unwrap();
    for (word, screen) in [("forbidden", 2), ("visible", 1)] {
        f.0.lookup(&json!({"keyword":word,"screen":screen}), || false).unwrap();
    }
    let mut out = f.0.verified("旧回答【来源:1】【来源:2】", "anchor", None).unwrap();
    assert_eq!(out["refs"][0]["lane"], 1);
    assert_eq!(out["refs"][1]["lane"], 0);
    // Simulate a changed application at an otherwise identical source position.
    out["sourceGuards"]["refs"][0] = json!("obsolete-app");
    crate::chat_store::append(&f.0.path, &first, &out).unwrap();
    let rows = crate::chat_store::history(&f.0.path, 20, 0, 1).unwrap();
    assert_eq!(rows[0]["expired"], true);
    assert_eq!(rows[0]["refs"].as_array().unwrap().len(), 1);
    assert_eq!(rows[0]["refs"][0]["lane"], 0);
    assert_eq!(rows[0]["anchors"][0]["ref"], 0);
    for lane in [0,1] {
        let mut v = json!({"q":"请从这条引用核实，当时能确认什么，哪些还不能确定？","cid":20,"mid":22,
            "referenceMid":21,"referenceStart":2000,"lane":lane,"cursorLane":lane,"scope":"all","at":2000,"textOnly":true});
        f.0.scope = Scope::new(&v,5000).unwrap();
        let checked = prepare(&mut f.0, &mut v, &ep.profile);
        if lane == 0 {
            checked.unwrap();
            assert!(history(&v,&ep.profile,&f.0.scope).iter().all(|p| p.answer.is_empty()));
        } else {
            assert!(checked.is_err());
        }
    }
    f.close()
}

#[test]
fn today_pin_reopens_only_the_chosen_display_and_cites_a_fresh_read() {
    let mut f = fixture();
    let day = Local::day(1_785_000_000_000, 0).unwrap();
    let now = day + 12 * 3600_000;
    let at = day + (3600 + 34 * 60 + 41) * 1000;
    add_discovery_frame(&mut f, 0, at, "Editor", "ZX42 primary");
    add_discovery_frame(&mut f, 1, at, "Calendar", "ZX42 other-screen");
    let (ep,server) = provider(true,vec![
        call("verify","read_moment",json!({"at":at,"screen":1})),
        reply("可见 ZX42 primary【来源:1】"),
    ]);
    let mut first=json!({"cid":now-2,"mid":now-1,"scope":"today","lane":2,"cursorLane":2,"at":at,"q":"回顾今天"});
    f.0.scope=Scope::new(&first,now).unwrap();
    prepare(&mut f.0,&mut first,&ep.profile).unwrap();
    f.0.lookup(&json!({"keyword":"ZX42","screen":1}), ||false).unwrap();
    f.0.lookup(&json!({"keyword":"ZX42","screen":2}), ||false).unwrap();
    let out=f.0.verified("过往推断【来源:1】【来源:2】","anchor",None).unwrap();
    crate::chat_store::append(&f.0.path,&first,&out).unwrap();
    f.0.ids.lock().unwrap().clear();
    let mut request=json!({"q":"请从这条引用核实，当时能确认什么，哪些还不能确定？",
        "cid":now-2,"mid":now+1,"referenceMid":now-1,"referenceStart":at,"lane":0,"cursorLane":0,
        "scope":"today","at":at,"textOnly":true,"consent":true});
    f.0.scope=Scope::new(&request,now+1).unwrap();
    prepare(&mut f.0,&mut request,&ep.profile).unwrap();
    let mut tomorrow=request.clone();
    f.0.scope=Scope::new(&tomorrow,now+86_400_000).unwrap();
    assert!(prepare(&mut f.0,&mut tomorrow,&ep.profile).is_err());
    f.0.scope=Scope::new(&request,now+1).unwrap();
    let answer=run(&f.0,Some(ep),&request,|_|{}).unwrap();
    let wire=server.join().unwrap();
    assert_eq!(wire.len(),2);
    let text=wire[1]["messages"].to_string();
    assert!(text.contains("ZX42 primary"));
    assert!(!text.contains("other-screen") && !text.contains("过往推断") && !text.contains("image_url"));
    assert_eq!(answer["refs"][0]["at"],at);
    assert_eq!(answer["refs"][0]["lane"],0);
    f.close()
}

#[test]
fn sampled_sources_do_not_establish_concrete_user_actions() {
    let f = fixture();
    *f.0.ids.lock().unwrap() = vec![
        json!({"at":1,"start":1,"lane":0,"sampled":true}),
        json!({"at":2,"start":2,"lane":0,"sampled":true}),
        json!({"at":3,"start":3,"lane":0,"text":"你输入了文字"}),
    ];
    let check = |s: &str| evidence_check::check_claims(&f.0, s, &[], false).unwrap();
    for action in [
        "你点击了按钮",
        "你按下了回车",
        "你输入了文字",
        "你粘贴了内容",
        "你执行了命令",
        "用户手动执行了命令",
        "您随后点击了确认",
        "你运行了程序",
    ] {
        let answer = format!("编辑器处于前台【来源:1】，{action}【来源:1,2】。");
        let checked = check(&answer);
        assert!(checked.starts_with("编辑器处于前台【来源:1】"));
        assert!(checked.contains("仅凭前后状态无法确认具体操作"));
        assert!(checked.ends_with("【来源:1】【来源:2】。"));
        assert!(!checked.contains(action));
    }
    for text in [
        "编辑器之后出现终端【来源:1,2】",
        "无法确认你点击了按钮【来源:1】",
        "可能是你执行了命令【来源:1】",
        "推测是你执行了命令【来源:1】",
        "提示 `你点击了按钮`【来源:1】",
        "应用执行了命令【来源:1】",
        "你点击了按钮",
        "你输入了文字吗？【来源:1】",
        "提示“你点击了按钮”【来源:1】",
        "你输入了文字【来源:3】",
    ] {
        assert_eq!(check(text), text);
    }
    let action = "你点击了按钮【来源:1】";
    let view = |t| json!({"at":t,"start":t,"lane":0});
    assert_eq!(
        evidence_check::check_claims(&f.0, action, &[view(1)], false).unwrap(),
        action
    );
    assert!(evidence_check::check_claims(&f.0, action, &[view(2)], true)
        .unwrap()
        .contains("无法确认具体操作"));
    f.close();
}

#[test]
fn sequence_without_any_other_evidence_rejects_unmarked_actions() {
    let f = fixture();
    let (ep, server) = provider(
        true,
        vec![
            call(
                "seq",
                "sample_timeline",
                json!({"strategy":"sequence","screen":1,"at":2500}),
            ),
            reply("前台是编辑器【来源:1】。\n你点击了重试。"),
        ],
    );
    let answer = run(
        &f.0,
        Some(ep),
        &json!({"q":"当时有什么变化","consent":true}),
        |_| {},
    )
    .unwrap();
    assert_eq!(server.join().unwrap().len(), 2);
    let text = answer["text"].as_str().unwrap();
    assert!(text.starts_with("前台是编辑器"));
    assert!(!text.contains("点击了重试"));
    assert!(text.contains("仅凭前后状态无法确认具体操作"));
    assert_eq!(answer["refs"][0]["at"], 2500);
    f.close();
}
