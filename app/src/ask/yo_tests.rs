use super::adapter::{configure_ep, StreamView};
use yoagent::StreamDelta;
#[test]
fn provider_configuration_reaches_the_agent() {
    let mut p = Endpoint::new(
        "https://example.invalid/v1".into(),
        "vision".into(),
        String::new(),
    )
    .unwrap()
    .profile;
    p.vision = true;
    p.context = 262144;
    p.output = 65536;
    p.thinking = true;
    p.effort = "xhigh".into();
    let (cfg, level) = configure_ep(&p);
    assert!(cfg.image_input && cfg.reasoning);
    assert_eq!((cfg.context_window, cfg.max_tokens), (262144, 65536));
    assert_eq!(level, yoagent::ThinkingLevel::XHigh);
    p.effort = "none".into();
    let (cfg, _) = configure_ep(&p);
    assert_eq!(
        cfg.extra_body["chat_template_kwargs"]["enable_thinking"],
        false
    );
}

#[test]
fn prolonged_search_stops_retrieving_and_finishes_on_the_evidence() {
    let f = fixture();
    let n = f.0.discovery.calls() as usize;
    assert!(n > 14);
    let mut responses: Vec<_> = (0..n)
        .map(|i| {
            call(
                &format!("step{i}"),
                "search_history",
                json!({"keyword":format!("missing{i}")}),
            )
        })
        .collect();
    responses.push(reply("已查完，证据不足。"));
    let (ep, serve) = provider_with_grants(move |index| index < n, responses, || {});
    let server = serve();
    let result = run(
        &f.0,
        Some(ep),
        &json!({"q":"核查这些不同的时段","consent":true}),
        |_| {},
    )
    .unwrap();
    let bodies = server.join().unwrap();
    assert_eq!(bodies.len(), n + 1);
    assert_eq!(result["text"], "已查完，证据不足。");
    assert!(bodies[n]["messages"].to_string().contains("本次检索已结束"));
    assert_eq!(f.0.calls.load(Ordering::Relaxed), n as u64);
    assert_eq!(result["activity"].as_array().unwrap().len(), 32);
    assert!(result["activity"]
        .to_string()
        .contains(&format!("missing{}", n - 1)));
    f.close();
}

#[test]
fn broader_text_search_respects_existing_activity_and_source_grants() {
    for window in [2048, 24576, 262144] {
        let access = discovery::Access::new(window, None);
        assert!(access.activity_pages() * access.limit().min(12) as u64 <= 168);
        for _ in 0..access.activity_pages() {
            access.take_activity_page().unwrap();
        }
        assert!(access.clone().take_activity_page().is_err());
        assert!(access.calls() > access.activity_pages());
    }
}

#[test]
#[ignore = "wall-clock regression, local HTTP and synthetic history, 126 seconds"]
fn long_visual_session_crosses_two_minutes_in_real_time() {
    let f = fixture();
    let (mut ep, serve) = provider_with_grants(
        |index| {
            if index > 0 {
                std::thread::sleep(Duration::from_secs(42));
            }
            true
        },
        vec![
            call("one", "search_history", json!({"keyword":"ZX42"})),
            call("two", "read_moment", json!({"at":2500})),
            call("three", "list_apps", json!({})),
            reply("长任务已完成"),
        ],
        || {},
    );
    ep.profile.vision = true;
    ep.profile.visual = "ask".into();
    let server = serve();
    let started = Instant::now();
    let answer = run(
        &f.0,
        Some(ep),
        &json!({"q":"分步核对","consent":true}),
        |_| {},
    )
    .unwrap();
    let elapsed = started.elapsed();
    let requests = server.join().unwrap();
    assert!(requests[0]["tools"].to_string().contains("inspect_frames"));
    assert_eq!(requests.len(), 4);
    assert!(elapsed > Duration::from_secs(120));
    assert_eq!(answer["text"], "长任务已完成");
    eprintln!(
        "elapsed={:.2}s requests={}",
        elapsed.as_secs_f64(),
        requests.len()
    );
    f.close();
}

#[test]
fn tool_progress_keeps_a_long_request_alive() {
    let f = fixture();
    let idle = f.0.idle.clone();
    let (ep, serve) = provider_with_grants(
        move |index| {
            // Each subsequent model reply arrives after another 200 seconds.
            if index > 0 {
                idle.advance(200);
            }
            true
        },
        vec![
            call("one", "search_history", json!({"keyword":"ZX42"})),
            call("two", "read_moment", json!({"at":2500})),
            reply("完成"),
        ],
        || {},
    );
    let server = serve();
    let answer = run(&f.0, Some(ep), &json!({"q":"继续","consent":true}), |_| {}).unwrap();
    assert_eq!(answer["text"], "完成");
    assert_eq!(server.join().unwrap().len(), 3);
    f.close();
}

#[test]
fn visual_consent_pauses_idle_timeout_but_not_cancellation() {
    let _guard = CONSENT_TEST.lock().unwrap();
    for cancel in [false, true] {
        let f = fixture();
        let mut replies = vec![call("a", "inspect_frames", json!({"current":true}))];
        if !cancel {
            replies.push(reply("仅文字"));
        }
        let (mut ep, server) = provider(true, replies);
        ep.profile.vision = true;
        let result = run(
            &f.0,
            Some(ep),
            &json!({"q":"查看","consent":true}),
            |event| {
                if let Some(token) = event["visualToken"].as_u64() {
                    f.0.idle.advance(900);
                    assert!(!f.0.expired());
                    if cancel {
                        f.0.epoch.fetch_add(1, Ordering::AcqRel);
                        assert_eq!(f.0.stop_reason(), Some("请求已取消"));
                    } else {
                        sight::visual_decision(f.0.ticket, &json!({"token":token,"allow":false}));
                    }
                }
            },
        );
        let requests = server.join().unwrap();
        if cancel {
            assert_eq!(result.unwrap_err(), "请求已取消");
            assert_eq!(requests.len(), 1);
        } else {
            assert_eq!(result.unwrap()["text"], "仅文字");
            assert_eq!(requests.len(), 2);
            f.0.idle.advance(300);
            assert_eq!(f.0.stop_reason(), Some(idle::TIMED_OUT));
        }
        f.close();
    }
}

#[test]
fn tool_activity_pairs_by_id_and_never_reveals_thinking_or_tool_deltas() {
    let mut ui = StreamView::default();
    ui.delta(StreamDelta::Thinking {
        delta: "private".into(),
    });
    assert_eq!(ui.status, "思考中");
    ui.delta(StreamDelta::Text {
        delta: "draft".into(),
    });
    ui.delta(StreamDelta::ToolCallDelta {
        delta: "private".into(),
    });
    assert!(ui.text.is_empty());
    ui.start("a".into(), "search_history", &json!({"keyword":"abc"}));
    ui.start("b".into(), "read_moment", &json!({"at":1050,"screen":2}));
    ui.finish("b", true, None);
    ui.finish("a", false, Some(0));
    let lines = ui.lines();
    assert!(lines[0].contains("abc") && lines[0].contains("0 条"));
    assert!(lines[1].contains("屏幕 2") && lines[1].contains("未完成"));
    ui.publish(&|v| assert!(!v.to_string().contains("private")));
}

#[test]
#[ignore = "requires an isolated warm slot"]
fn warm_instance_is_clean_and_expires() {
    let ep = Endpoint::new(
        "https://example.invalid/v1".into(),
        "warm".into(),
        String::new(),
    )
    .unwrap();
    let lease = |n| yo_pool::acquire(json!([n]), configure_ep(&ep.profile).0);
    yo_context::runtime().unwrap().block_on(async {
        let mut original = lease(1);
        let id = original.identity();
        original.agent.api_key = "transient-key".to_string();
        original.agent.system_prompt = "private".to_string();
        original
            .agent
            .append_message(yoagent::AgentMessage::Llm(yoagent::Message::user(
                "private",
            )));
        yo_pool::park(original);
        let same = lease(1);
        assert_eq!(same.identity(), id);
        assert!(same.agent.api_key.is_empty() && same.agent.system_prompt.is_empty());
        assert!(same.agent.messages().is_empty());
        yo_pool::park(same);
        let changed = lease(2);
        assert_ne!(changed.identity(), id);
        let id = changed.identity();
        yo_pool::park(changed);
        yo_pool::expire_for_test();
        let fresh = lease(2);
        assert_ne!(fresh.identity(), id);
        let fresh_id = fresh.identity();
        yo_pool::revoke();
        yo_pool::park(fresh);
        assert_ne!(lease(2).identity(), fresh_id);
        yo_pool::revoke()
    })
}

// Drive the shipping profile, launch, persistence and transport paths. The
// loopback peer chooses actions and replies, but cannot supply the transcript.
#[test]
fn visual_permission_changes_preserve_authorized_dialogue_on_the_wire() {
    let _guard = CONSENT_TEST.lock().unwrap();
    const GOAL: &str = "请定位校样 J-418 并核查图案";
    const WAITING: &str = "等允许看图后再核查 S-772";
    const APPROVED: &str = "我给你授权了 你看看";
    const OBSERVED: &str = "检查完成 V-906";
    const WARM: &str = "这次看到了吗";
    const SEEN: &str = "观察编号 W-367";
    const MORE: &str = "继续刚才的目标";
    // Test a change of visual permission alone, then enabling vision and
    // expanding a text-only, single-screen selection to both displays.
    for (before, expand) in [("off", false), ("ask", false), ("off", true)] {
        let mut f = fixture();
        let root = f.0.path.with_extension("profile");
        std::fs::create_dir(&root).unwrap();
        let app = f.1.label("Synthetic".into(), String::new).unwrap();
        let sample = Sample {
            m: 0,
            t: 8100,
            until: 10100,
            app,
            size: (128, 96),
            hevc: false,
        };
        f.1.store(&sample, 8100, None, &field::test_board([1, 2, 3, 4], 0))
            .unwrap();
        // Require exactly one real image when a decoder is available.
        // A missing Windows Server AVC decoder cannot skip the text checks.
        #[cfg(windows)]
        let decode = match crate::vision::inspect_source(&f.0.path, 0, 8600, 8100, 640, None) {
            Ok(_) => true,
            Err(err) => {
                #[link(name = "shlwapi")]
                extern "system" {
                    fn IsOS(kind: u32) -> i32;
                }
                assert!(
                    unsafe { IsOS(29) } != 0
                        && (err.contains("0xC00D5212") || err.contains("0x80040154")),
                    "{err}"
                );
                eprintln!("::warning::No AVC decoder on Windows Server. Testing dialogue only.");
                false
            }
        };
        #[cfg(not(windows))]
        let decode = std::env::var("LIFEOS_EVAL_FFMPEG").as_deref() == Ok("1");
        let (ep, server) = provider(
            true,
            vec![
                call("old-lookup", "read_moment", json!({"screen":1, "at":2500})),
                reply(&format!("{WAITING}【来源:1】")),
                call("new-view", "inspect_frames", json!({"current":true})),
                reply(OBSERVED),
                reply(SEEN),
                reply("已继续 R-623"),
                call("limited", "conversation_memory", json!({"back":3})),
                reply("限定范围内继续"),
                call("rotated", "conversation_memory", json!({})),
                reply("新账户"),
            ],
        );
        let save = |vision: bool, visual: &str, key: &str| {
            reset();
            let (tx, rx) = std::sync::mpsc::channel();
            crate::model_config::handle(
                &root,
                &json!({
                    "cmd":"modelSave","enabled":true,"base":ep.profile.base,
                    "model":ep.profile.model,"key":key,"tools":true,"vision":vision,
                    "visual":visual,"alwaysChosen":visual=="always",
                    "confirmText":false,"directTextChosen":true,"context":262144
                }),
                move |msg| tx.send(msg).unwrap(),
            );
            let saved = rx.recv_timeout(Duration::from_secs(5)).unwrap();
            assert_eq!(saved["type"], "modelSaved");
            assert_eq!(saved["visual"], visual);
            assert_eq!(saved["confirmText"], false);
        };
        let ask = |n: u64, q: &str, limited: bool| {
            let (tx, rx) = std::sync::mpsc::channel();
            let v = json!({"id":n,"cid":77,"mid":n,"q":q,"askRevision":n,
                "scope":if limited {"here"} else {"all"},"lane":if limited {0} else {2},
                "at":if limited {2500} else {8600},"cursorLane":0,
                "textOnly":limited,"image":false,"consent":false});
            launch(
                root.clone(),
                f.0.path.clone(),
                v,
                11000 + n as i64,
                Arc::new(AtomicU64::new(n)),
                move |v| {
                    if v["state"] != "working" {
                        let _ = tx.send(v);
                    }
                },
            )
            .unwrap();
            let out = rx.recv_timeout(Duration::from_secs(10)).unwrap();
            assert_eq!(out["state"], "done", "{out}");
            assert_ne!(out["unsaved"], true);
            out
        };
        save(!expand, before, "key-a");
        let first = ask(81, GOAL, expand);
        assert_eq!(first["text"], WAITING);
        assert_eq!(first["refs"][0]["at"], 2500);
        save(true, "always", "key-a");
        let second = ask(82, APPROVED, false);
        let warm = ask(83, WARM, false);
        reset(); // No live agent or warm cache survives a cold reopen.
        let ui = crate::chat_store::handle(&f.0.path, &json!({"op":"load","cid":77})).unwrap();
        assert_eq!(ui["turns"][0]["q"], GOAL);
        assert_eq!(ui["turns"][1]["text"], OBSERVED);
        assert_eq!(ui["turns"][2]["text"], SEEN);
        let reopened = ask(84, MORE, false);
        let limited = ask(85, "只用这个范围", true);
        save(true, "always", "key-b");
        let rotated = ask(86, "现在呢", false);
        reset();
        let calls = server.join().unwrap();
        f.close();
        std::fs::remove_dir_all(root).unwrap();
        assert_eq!(calls.len(), 10);
        for payload in calls.iter().chain([&first, &second]) {
            let wire = payload.to_string();
            assert!(
                !wire.contains("appKey")
                    && !wire.contains("attachmentKey")
                    && !wire.contains("sourceGuards")
            );
        }
        assert_eq!(
            calls[0]["tools"].to_string().contains("inspect_frames"),
            before == "ask"
        );
        assert!(calls[1]["messages"].to_string().contains("ZX42 visible"));
        assert!(calls[2]["tools"].to_string().contains("inspect_frames"));
        for (i, count) in [(0, 1), (2, 3), (4, 5), (5, 7)] {
            let messages = calls[i]["messages"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|m| m["role"] != "system")
                .collect::<Vec<_>>();
            assert_eq!(
                messages.len(),
                count,
                "request {i}, before={before}, expanded={expand}"
            );
            for (m, (role, text)) in messages.iter().zip([
                ("user", GOAL),
                ("assistant", WAITING),
                ("user", APPROVED),
                ("assistant", OBSERVED),
                ("user", WARM),
                ("assistant", SEEN),
                ("user", MORE),
            ]) {
                assert_eq!(m["role"], role);
                assert!(m["content"].to_string().contains(text));
            }
            if count > 1 {
                assert!(messages[1]["content"].to_string().contains("2500"));
            }
        }
        for (i, req) in calls.iter().enumerate().skip(2) {
            let body = req["messages"].to_string();
            assert!(!body.contains("old-lookup") && !body.contains("ZX42 visible"));
            if i != 3 {
                assert!(!body.contains("image_url") && !body.contains("data:image/"));
            }
        }
        if decode {
            assert_eq!(second["views"][0]["at"], 8600);
            assert_eq!(
                calls[3]["messages"]
                    .to_string()
                    .matches("data:image/jpeg;base64,")
                    .count(),
                1
            );
        }
        // The indicator and the transcript the provider received must agree.
        // No usage data is supplied by this SSE fixture.
        for (i, item) in [&first, &second, &warm, &reopened].iter().enumerate() {
            assert_eq!(item["contextTurns"], i);
            assert_eq!(item["contextQuestions"], 0);
            assert_eq!(item["contextReported"], false);
            assert_eq!(item["contextMax"], 262144);
            assert!(item["contextUsed"].as_u64().unwrap() > 0);
            if i < 3 {
                assert_eq!(ui["turns"][i]["contextTurns"], i);
                assert_eq!(ui["turns"][i]["contextUsed"], item["contextUsed"]);
            }
        }
        assert_eq!(limited["contextQuestions"], if expand { 3 } else { 4 });
        assert!(!string(&limited, "contextNotice").is_empty());
        assert_eq!(rotated["contextTurns"], 0);
        assert_eq!(rotated["contextQuestions"], 0);
        assert!(!string(&rotated, "contextNotice").is_empty());
        assert!(calls[7]["messages"].to_string().contains("question_only"));
        for i in [6, 7] {
            let narrowed = calls[i]["messages"].to_string();
            assert!(narrowed.contains(GOAL) && narrowed.contains(APPROVED));
            assert!(
                !narrowed.contains(OBSERVED)
                    && !narrowed.contains(SEEN)
                    && !narrowed.contains("R-623")
            );
        }
        let rotated = format!("{}{}", calls[8]["messages"], calls[9]["messages"]);
        for old in [
            GOAL,
            WAITING,
            APPROVED,
            OBSERVED,
            WARM,
            SEEN,
            MORE,
            "只用这个范围",
            "限定范围内继续",
        ] {
            assert!(!rotated.contains(old));
        }
    }
}

#[test]
fn occupancy_does_not_fall_back_to_a_zero_reserve_during_tool_chains() {
    use yoagent::{AgentMessage, CompactionStrategy, Message, Usage};
    let metrics = yo_context::Metrics::new(&[], 2800, Default::default());
    let mut cfg = yoagent::context::ContextConfig::from_context_window(262144);
    cfg.system_prompt_tokens = 0;
    let prompts = vec![AgentMessage::Llm(Message::user("核对这段对话"))];
    metrics.mark(&prompts, 0, 0);
    assert!(!metrics.sample().reported && metrics.sample().used > 2800);
    metrics.complete(
        &Usage {
            input: 3000,
            output: 100,
            cache_read: 200,
            cache_write: 20,
            ..Default::default()
        },
        8,
    );
    let _ = metrics.compact(prompts, &cfg);
    assert!(metrics.sample().reported);
    assert_eq!(metrics.sample().used, 3320);
    metrics.complete(
        &Usage {
            total_tokens: 1777,
            ..Default::default()
        },
        0,
    );
    assert_eq!(metrics.sample().used, 1777);
    metrics.complete(&Usage::default(), 33);
    assert!(!metrics.sample().reported && metrics.sample().used >= 2833);
}

#[test]
fn compaction_never_sends_a_request_without_the_current_question() {
    let mut f = fixture();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let mut ep = Endpoint::new(
        format!("http://{}/v1", listener.local_addr().unwrap()),
        "small".into(),
        String::new(),
    )
    .unwrap();
    ep.profile.context = 4096;
    ep.profile.output = 2048;
    f.0.idle = Arc::new(idle::Idle::new(Duration::from_secs(3)));
    let v = json!({"q":"问".repeat(1500),"consent":true});
    let problem = run(&f.0, Some(ep), &v, |_| {}).unwrap_err();
    assert!(problem.contains("上下文空间不足"), "{problem}");
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );

    // The initial request fits. Native hard-budget eviction on the next
    // turn would keep the tool result but drop this still-unanswered ask.
    let (mut ep, server) = provider(
        true,
        vec![call("find", "search_history", json!({"keyword":"ZX42"}))],
    );
    ep.profile.context = 4096;
    ep.profile.output = 2048;
    let v = json!({"q":"核".repeat(1340),"consent":true});
    let problem = run(&f.0, Some(ep), &v, |_| {}).unwrap_err();
    assert!(problem.contains("上下文空间不足"), "{problem}");
    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 1);
    assert!(requests[0]["messages"]
        .to_string()
        .contains(v["q"].as_str().unwrap()));
    f.close();
}

#[test]
fn selected_image_moves_the_live_view_before_delivery_without_becoming_evidence() {
    let f = fixture();
    let mut ep =
        Endpoint::new("https://example.invalid".into(), "m".into(), String::new()).unwrap();
    ep.profile.vision = true;
    ep.profile.visual = "always".into();
    let eyes = sight::Eyes::new(&f.0, &ep, &json!({}));
    let image = json!({"id":1,"lane":0,"at":2500,"start":2000,"app":"Editor",
        "appKey":sight::record(&f.1, 0, 2500).unwrap()["appKey"],"pending":true,
        "crop":true,"bounds":[500,1000,4000,6000],"text":"private"});
    f.0.ids.lock().unwrap().push(image.clone());
    let snapshot = |done| {
        let mut out = json!({});
        f.0.discovery.trace.lock().unwrap().render(&mut out, done);
        out
    };
    eyes.queue_for_test(image.clone(), 150);
    assert!(eyes.take_images(|_, _, _| false).is_err());
    assert_eq!(snapshot(false), json!({}));
    for seq in 1..=2 {
        eyes.queue_for_test(image.clone(), 150);
        let selected = eyes.take_images(|_, _, _| true).unwrap();
        let before = eyes.revision();
        let preview = eyes.preview_images(&selected).unwrap();
        assert_ne!(eyes.revision(), before);
        assert_eq!(
            snapshot(false),
            json!({"previewSeq":seq,"focusPreview":[{"kind":"inspect","lane":0,
                "at":2500,"start":2000,"crop":true,"bounds":[500,1000,4000,6000]}]})
        );
        assert_eq!(snapshot(true), json!({}));
        assert!(eyes.receipts().unwrap().is_empty());
        assert_eq!(f.0.ids.lock().unwrap()[0]["pending"], true);
        drop(preview);
        assert_eq!(snapshot(false), json!({}));
        if seq == 2 {
            eyes.delivered(selected).unwrap();
        }
    }
    assert_eq!(eyes.receipts().unwrap().len(), 1);
    assert_eq!(f.0.ids.lock().unwrap()[0]["pending"], false);
    assert_eq!(snapshot(false)["focusSeq"], 1);
    assert_eq!(snapshot(true)["trail"].as_array().unwrap().len(), 1);
    f.close();
}

#[test]
fn compaction_reserves_only_images_for_the_next_request() {
    use yoagent::{context::total_tokens, AgentMessage, CompactionStrategy, Message};
    let f = fixture();
    let mut ep = Endpoint::new(
        "https://example.invalid".into(),
        "vision".into(),
        String::new(),
    )
    .unwrap();
    ep.profile.vision = true;
    ep.profile.visual = "always".into();
    let eyes = sight::Eyes::new(&f.0, &ep, &json!({}));
    let reserve = eyes.image_reserve();
    let metrics = yo_context::Metrics::new(&[], 100, reserve.clone());
    let mut cfg = yoagent::context::ContextConfig::from_context_window(4096);
    cfg.max_context_tokens = 1000;
    cfg.system_prompt_tokens = 100;
    cfg.keep_first = 0;
    cfg.keep_recent = 1;
    let messages = vec![
        AgentMessage::Llm(Message::user("old ".repeat(680))),
        AgentMessage::Llm(Message::user("刚才的画面")),
    ];
    let frame = json!({"lane":0,"at":2500,"start":2000,"app":"Editor",
        "appKey":sight::record(&f.1, 0, 2500).unwrap()["appKey"]});
    eyes.queue_for_test(frame.clone(), 150);
    eyes.queue_for_test(frame, 160);
    assert_eq!(reserve.tokens(), 310);
    let trimmed = metrics.compact(messages.clone(), &cfg);
    metrics.start();
    assert_eq!(trimmed.last(), messages.last());
    assert!(total_tokens(&trimmed) + 310 + 100 <= cfg.max_context_tokens);
    assert_eq!(
        metrics.sample().used as usize,
        total_tokens(&trimmed) + 310 + 100
    );
    assert_eq!(eyes.take_images(|_, _, _| true).unwrap().len(), 2);
    assert_eq!(reserve.tokens(), 0);
    assert_eq!(metrics.compact(messages.clone(), &cfg), messages);
    metrics.start();
    assert_eq!(
        metrics.sample().used as usize,
        total_tokens(&messages) + 100
    );
    f.close();
}

#[tokio::test]
async fn compaction_protects_unanswered_prompts_and_their_corrections() {
    use yoagent::{Message, TurnContext, TurnHook};
    let prompts = [
        Message::user("刚才那个").with_timestamp(7),
        Message::user("更正为副屏").with_timestamp(8),
        Message::user("继续").with_timestamp(9),
    ];
    for (answered, from, blocked) in [
        (true, 1, false),
        (true, 2, true),
        (false, 1, true),
        (false, 0, false),
    ] {
        let focus = yo_context::Focus::default();
        let ack = focus.begin();
        ack.send_modify(|p| {
            p.advance(answered);
            p.advance(false);
        });
        let ctx = TurnContext::new("", &prompts[from..], &[], "tiny").with_run_prompts(&prompts);
        let _ = focus.before_turn(&ctx).await;
        assert_eq!(focus.lost_input(), blocked);
    }
}

#[test]
fn length_limited_tool_preamble_does_not_finish_the_question_before_steering() {
    let _guard = CONSENT_TEST.lock().unwrap();
    let mut f = fixture();
    let (mut tool, _) = call("read", "read_moment", json!({"at":2500}));
    tool["content"] = json!("准备查找");
    let (mut ep, server) = provider_when_started(
        true,
        vec![(json!([tool]), "length"), reply("更正后的答复")],
        || {
            assert!(interrupt(
                &json!({"id":40,"inputId":41,"mode":"steer","q":"补充限定"}),
                0
            ))
        },
    );
    ep.profile.confirm_text = false;
    let mut v = json!({"cid":39,"mid":40,"id":40,"q":"先前任务","scope":"all","lane":0});
    prepare(&mut f.0, &mut v, &ep.profile).unwrap();
    session::begin(&v, 0, true);
    let out = run(&f.0, Some(ep), &v, |_| {}).unwrap();
    assert!(session::end(0, &mut v).is_empty());
    let requests = server.join().unwrap();
    let request = requests[1]["messages"].to_string();
    assert!(request.contains("先前任务") && request.contains("补充限定"));
    assert_eq!(v["q"], "先前任务");
    assert_eq!(v["supplements"][0]["q"], "补充限定");
    assert!(v["priorTurns"].is_null());
    assert_eq!(out["contextTurns"], 0);
    assert_eq!(out["text"], "更正后的答复");
    assert!(out["outputTokens"].as_u64().unwrap() > "更正后的答复".chars().count() as u64);
    reset();
    f.close();
}

#[test]
fn rate_limit_repeated_then_cold_retry_keeps_only_successful_history() {
    let _guard = CONSENT_TEST.lock().unwrap_or_else(|e| e.into_inner());
    reset();
    let f = fixture();
    let root = f.0.path.with_extension("profile");
    std::fs::create_dir(&root).unwrap();
    let mut replies = vec![reply("PREV-OK")];
    replies.extend((0..12).map(|_| (json!({}), "rate-limited")));
    replies.extend([
        (json!({"retry":true}), "rate-limited"),
        reply("ANSWER-OK"),
        reply("CONT-OK"),
    ]);
    let (ep, server) = provider(true, replies);
    let (tx, rx) = std::sync::mpsc::channel();
    crate::model_config::handle(
        &root,
        &json!({
            "cmd":"modelSave","enabled":true,"base":ep.profile.base,"model":ep.profile.model,
            "key":"temporary","tools":true,"vision":false,"visual":"off",
            "confirmText":false,"directTextChosen":true,"context":262144
        }),
        move |msg| tx.send(msg).unwrap(),
    );
    let saved = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(saved["type"], "modelSaved");
    assert_eq!(saved["confirmText"], false);
    let send = |n: u64, cid: i64, q: &str, parent: Option<(i64, i64)>| {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut v = json!({"id":n,"mid":n,"cid":cid,"q":q,"scope":"all","lane":2,"at":2500,"cursorLane":0,"askRevision":n,"textOnly":false,"image":false,"consent":false});
        if let Some((c, m)) = parent {
            v["parentCid"] = json!(c);
            v["parentMid"] = json!(m);
        }
        if matches!(n, 120 | 121) {
            v["reviewDraft"] = json!(true);
            v["id"] = json!(120);
            v["mid"] = json!(120);
            v["consent"] = json!(n == 121);
        }
        launch(
            root.clone(),
            f.0.path.clone(),
            v,
            11000 + n as i64,
            Arc::new(AtomicU64::new(n)),
            move |o| {
                if o["state"] != "working" {
                    let _ = tx.send(o);
                }
            },
        )
        .unwrap();
        rx.recv_timeout(Duration::from_secs(10)).unwrap()
    };
    let load = || crate::chat_store::handle(&f.0.path, &json!({"op":"load","cid":77})).unwrap();
    let first = send(100, 77, "SEED-ONE", None);
    assert_eq!(first["state"], "done", "{first}");
    // A message with this ID exists only in a different conversation.
    let wrong = send(101, 88, "invalid parent", Some((99, 100)));
    assert!(string(&wrong, "text").contains("原对话"), "{wrong}");
    for n in 102..120 {
        let out = send(n, 77, "RETRY-ME", None);
        assert_eq!(out["state"], "error", "{n}: {out}");
        let msg = string(&out, "text");
        assert!(
            msg.contains("限流") && !msg.contains("fixture-private-error"),
            "{n}: {msg}"
        );
        if n >= 114 {
            assert!(msg.contains("秒后"), "{msg}");
        }
    }
    reset();
    let ui = load();
    assert_eq!(ui["turns"].as_array().unwrap().len(), 1);
    assert_eq!(ui["draft"], "RETRY-ME");
    std::thread::sleep(Duration::from_millis(2100));
    let confirm = send(120, 77, "RETRY-ME", None);
    assert_eq!(confirm["state"], "confirm", "{confirm}");
    assert_eq!(confirm["canRemember"], false);
    assert!(string(&confirm, "text").contains("核对当前范围"));
    assert_eq!(load()["draft"], "RETRY-ME");
    assert_eq!(send(121, 77, "RETRY-ME", None)["text"], "ANSWER-OK");
    assert_eq!(send(122, 77, "more", None)["text"], "CONT-OK");
    let ui = load();
    assert_eq!(ui["turns"].as_array().unwrap().len(), 3);
    assert!(string(&ui, "draft").is_empty());
    let calls = server.join().unwrap();
    assert_eq!(calls.len(), 16);
    for req in &calls[1..] {
        let messages = req["messages"].to_string();
        for marker in ["SEED-ONE", "PREV-OK", "RETRY-ME"] {
            assert_eq!(messages.matches(marker).count(), 1, "{marker}");
        }
        assert!(!messages.contains(RATE_NOTICE));
    }
    assert!(calls.last().unwrap()["messages"]
        .to_string()
        .contains("ANSWER-OK"));
    reset();
    f.close();
    let _ = std::fs::remove_dir_all(root);
}

/// A real HTTP/SSE peer. Never log the request bodies, which include system
/// instructions. Handling a rejected continuation must not trigger a loop.
fn scripted_peer(
    count: usize,
    handle: impl Fn(usize, &Value) -> (u16, String) + Send + 'static,
) -> (Endpoint, std::thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    listener.set_nonblocking(true).unwrap();
    let ep = Endpoint::new(base, "protocol".into(), String::new()).unwrap();
    let worker = std::thread::spawn(move || {
        for i in 0..count {
            let start = Instant::now();
            let mut stream = loop {
                if let Ok((s, _)) = listener.accept() {
                    break s;
                }
                assert!(start.elapsed() < Duration::from_secs(10), "request {i}");
                std::thread::sleep(Duration::from_millis(5));
            };
            let (status, data) = handle(i, &request(&mut stream));
            let mime = if status == 200 {
                "text/event-stream"
            } else {
                "application/json"
            };
            write!(stream, "HTTP/1.1 {status} Test\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{data}", data.len()).unwrap();
        }
    });
    (ep, worker)
}

fn ask_chunk(delta: Value, end: Option<&str>) -> String {
    let event = json!({"choices":[{"index":0, "delta":delta, "finish_reason":end}]});
    let done = if end.is_some() {
        "data: [DONE]\n\n"
    } else {
        ""
    };
    format!("data: {event}\n\n{done}")
}

#[test]
fn deepseek_tool_continuation_requires_current_reasoning_only() {
    for (model, replay) in [("deepseek-v4-flash", true), ("other-model", false)] {
        let f = fixture();
        let (mut ep, server) = scripted_peer(2, move |index, body| {
            assert_eq!(body["model"], model);
            if index == 0 {
                assert!(!body.to_string().contains("private-fixture"));
                let (mut delta, end) = call("lookup", "search_history", json!({"keyword":"ZX42"}));
                delta["reasoning_content"] = json!("private-fixture");
                return (200, ask_chunk(delta, Some(end)));
            }
            let rows = body["messages"].as_array().unwrap();
            assert_eq!(rows.last().unwrap()["role"], "tool");
            let tool_call = rows.iter().find(|m| m["tool_calls"].is_array()).unwrap();
            if replay && tool_call["reasoning_content"] != "private-fixture" {
                return (
                    400,
                    json!({"error":{"message":"Missing reasoning_content for a tool call"}})
                        .to_string(),
                );
            }
            assert_eq!(
                body.to_string().matches("private-fixture").count(),
                usize::from(replay)
            );
            (200, ask_chunk(reply("已完成").0, Some("stop")))
        });
        ep.profile.model = model.into();
        ep.profile.thinking = true;
        let out = run(&f.0, Some(ep), &json!({"q":"查找","consent":true}), |e| {
            assert!(!e.to_string().contains("private-fixture"));
        });
        server.join().unwrap();
        f.close();
        let answer = out.unwrap();
        assert_eq!(answer["text"], "已完成");
        assert!(!answer.to_string().contains("private-fixture"));
    }
}

#[test]
fn model_error_notices_are_specific_private_and_not_retried_blindly() {
    for (status, body, hint) in [
        (401, "fixture-private-error", "401"),
        (403, "fixture-private-error", "403"),
        (404, "fixture-private-error", "404"),
        (413, "fixture-private-error", "413"),
        (
            400,
            "context_length_exceeded fixture-private-error",
            "上下文",
        ),
        (400, "invalid tool_choice fixture-private-error", "工具"),
        (
            400,
            "missing reasoning_content fixture-private-error",
            "思考",
        ),
        (504, "fixture-private-error", "超时"),
        (
            200,
            "data: {\"error\":{\"code\":429,\"message\":\"fixture-private-error\"}}\n\n",
            "限流",
        ),
        (
            200,
            "data: {\"error\":{\"code\":500,\"message\":\"fixture-private-error\"}}\n\n",
            "服务内部",
        ),
    ] {
        let f = fixture();
        let (ep, server) = scripted_peer(1, move |_, _| (status, body.to_owned()));
        let err = run(&f.0, Some(ep), &json!({"q":"查询","consent":true}), |ev| {
            assert!(!ev.to_string().contains("fixture-private-error"));
        })
        .unwrap_err();
        server.join().unwrap();
        assert!(err.contains(hint), "{status} should mention {hint}: {err}");
        assert!(!err.contains("fixture-private-error"));
        f.close();
    }
}

#[test]
fn interrupted_text_stream_retries_once_in_place_and_discards_failed_attempt() {
    let f = fixture();
    let (mut ep, server) = scripted_peer(2, |i, req| {
        assert!(!req["messages"].to_string().contains("未完草稿"));
        if i == 0 {
            (200, ask_chunk(reply("未完草稿").0, None))
        } else {
            (200, ask_chunk(reply("最终回答").0, Some("stop")))
        }
    });
    ep.profile.confirm_text = false;
    let progress = std::cell::RefCell::new(vec![]);
    let out = run(&f.0, Some(ep), &json!({"q":"试验"}), |event| {
        progress.borrow_mut().push(event)
    })
    .unwrap();
    server.join().unwrap();
    assert_eq!(out["text"], "最终回答");
    assert!(!out.to_string().contains("未完草稿"));
    assert!(progress
        .into_inner()
        .iter()
        .any(|p| string(p, "text").contains("重试") && p["partial"] == ""));
    f.close();
}

#[test]
fn broken_stream_then_user_retry_does_not_replay_a_failed_answer() {
    let f = fixture();
    let (ep, server) = scripted_peer(2, |i, req| {
        assert!(!req["messages"].to_string().contains("未完草稿"));
        if i == 0 {
            (200, ask_chunk(reply("未完草稿").0, None))
        } else {
            (200, ask_chunk(reply("重试成功").0, Some("stop")))
        }
    });
    let retry = Endpoint::new(
        ep.profile.base.clone(),
        ep.profile.model.clone(),
        String::new(),
    )
    .unwrap();
    let q = json!({"q":"试验","consent":true});
    let err = run(&f.0, Some(ep), &q, |_| {}).unwrap_err();
    assert!(err.contains("中断") && !err.contains("未完草稿"));
    let out = run(&f.0, Some(retry), &q, |_| {}).unwrap();
    server.join().unwrap();
    assert_eq!(out["text"], "重试成功");
    f.close();
}

#[test]
fn model_refusal_and_incomplete_tool_have_distinct_no_answer_reasons() {
    for (reason, hint) in [("content_filter", "拦截"), ("tool_calls", "调用内容")] {
        let f = fixture();
        let (ep, server) = provider(true, vec![(reply("不完整的回答").0, reason)]);
        let err = run(&f.0, Some(ep), &json!({"q":"试验","consent":true}), |_| {}).unwrap_err();
        assert!(err.contains(hint) && !err.contains("不完整的回答"), "{err}");
        server.join().unwrap();
        f.close();
    }
}

#[test]
fn deepseek_new_live_input_cannot_replay_old_tool_reasoning() {
    let _guard = CONSENT_TEST.lock().unwrap_or_else(|e| e.into_inner());
    reset();
    let mut f = fixture();
    let (mut first, _) = call("before", "read_moment", json!({"at":2500}));
    let (mut next, _) = call("after", "list_apps", json!({}));
    first["reasoning_content"] = json!("private-before-steer");
    next["reasoning_content"] = json!("private-after-steer");
    let (mut ep, server) = provider_when_started(
        true,
        vec![
            (json!([first]), "tool_calls"),
            (next, "tool_calls"),
            reply("已核对"),
        ],
        || {
            assert!(interrupt(
                &json!({"id":40,"inputId":41,"mode":"steer","q":"改查应用"}),
                0
            ))
        },
    );
    ep.profile.model = "deepseek-v4-pro".into();
    ep.profile.thinking = true;
    ep.profile.confirm_text = false;
    let mut v = json!({"cid":39,"mid":40,"id":40,"q":"查记录","scope":"all","lane":0});
    prepare(&mut f.0, &mut v, &ep.profile).unwrap();
    session::begin(&v, 0, true);
    let out = run(&f.0, Some(ep), &v, |e| {
        assert!(!e.to_string().contains("private-"))
    })
    .unwrap();
    assert!(session::end(0, &mut v).is_empty());
    let requests = server.join().unwrap();
    assert!(requests[1]["messages"].to_string().contains("改查应用"));
    assert!(!requests[1]["messages"].to_string().contains("private-"));
    let last = requests[2]["messages"].to_string();
    assert!(!last.contains("private-before-steer"));
    assert_eq!(last.matches("private-after-steer").count(), 1);
    assert!(!out.to_string().contains("private-"));
    assert!(!v.to_string().contains("private-"));
    assert_eq!(out["text"], "已核对");
    reset();
    f.close();
}

#[test]
fn deepseek_network_failure_does_not_resend_private_tool_chain() {
    let f = fixture();
    let (mut ep, server) = scripted_peer(3, |i, body| {
        if i == 0 {
            let (mut delta, end) = call("lookup", "search_history", json!({"keyword":"ZX42"}));
            delta["reasoning_content"] = json!("private-retry");
            return (200, ask_chunk(delta, Some(end)));
        }
        if i == 1 {
            assert!(body["messages"].to_string().contains("private-retry"));
            return (200, ask_chunk(reply("未完成").0, None));
        }
        assert!(!body["messages"].to_string().contains("private-retry"));
        (200, ask_chunk(reply("重试成功").0, Some("stop")))
    });
    ep.profile.model = "deepseek-v4-flash".into();
    ep.profile.thinking = true;
    ep.profile.confirm_text = false;
    let mut retry = Endpoint::new(
        ep.profile.base.clone(),
        ep.profile.model.clone(),
        String::new(),
    )
    .unwrap();
    retry.profile.confirm_text = false;
    retry.profile.thinking = true;
    let q = json!({"q":"查询"});
    let err = run(&f.0, Some(ep), &q, |_| {}).unwrap_err();
    assert!(err.contains("中断"));
    let out = run(&f.0, Some(retry), &q, |_| {}).unwrap();
    server.join().unwrap();
    assert_eq!(out["text"], "重试成功");
    f.close();
}

/// Qwen3.8-compatible SSE streams can split the function arguments across
/// deltas. The reasoning fields must remain absent on the next request.
fn qwen38_lookup_stream(reasoning_field: &str) -> String {
    let mut thought = json!({"role":"assistant"});
    thought[reasoning_field] = json!("qwen-private-marker");
    let first = json!({"tool_calls":[{"index":0, "id":"qwen_lookup", "type":"function",
        "function":{"name":"search_history","arguments":"{\"keyword\":\""}}]});
    let rest = json!({"tool_calls":[{"index":0, "function":{"arguments":"ZX42\"}"}}]});
    ask_chunk(thought, None)
        + &ask_chunk(first, None)
        + &ask_chunk(rest, None)
        + &ask_chunk(json!({}), Some("tool_calls"))
}

fn check_qwen38_request(request: &Value, continuation: bool) {
    assert_eq!(request["model"], "qwen3.8");
    assert_eq!(request["stream"], true);
    assert!(!request.to_string().contains("qwen-private-marker"));
    if continuation {
        let messages = request["messages"].as_array().unwrap();
        let tool = messages.last().unwrap();
        assert_eq!(tool["role"], "tool");
        assert_eq!(tool["tool_call_id"], "qwen_lookup");
        let assistant = &messages[messages.len() - 2];
        assert!(
            assistant.get("reasoning").is_none() && assistant.get("reasoning_content").is_none()
        );
        let args = &assistant["tool_calls"][0]["function"]["arguments"];
        assert_eq!(
            serde_json::from_str::<Value>(args.as_str().unwrap()).unwrap()["keyword"],
            "ZX42"
        );
    }
}

#[test]
fn qwen38_split_tool_arguments_and_both_reasoning_fields() {
    for field in ["reasoning", "reasoning_content"] {
        let f = fixture();
        let (mut ep, server) = scripted_peer(2, move |index, req| {
            check_qwen38_request(req, index > 0);
            if index == 0 {
                return (200, qwen38_lookup_stream(field));
            }
            let mut answer = ask_chunk(reply("核对完成").0, Some("stop"));
            // Some proxies close after finish_reason without a separate [DONE].
            if field == "reasoning" {
                answer = answer.trim_end_matches("data: [DONE]\n\n").into();
            }
            (200, answer)
        });
        ep.profile.model = "qwen3.8".into();
        ep.profile.thinking = true;
        let out = run(
            &f.0,
            Some(ep),
            &json!({"q":"核对记录","consent":true}),
            |ev| assert!(!ev.to_string().contains("qwen-private-marker")),
        )
        .unwrap();
        server.join().unwrap();
        assert_eq!(out["text"], "核对完成");
        assert!(!out.to_string().contains("qwen-private-marker"));
        assert_eq!(f.0.calls.load(Ordering::Relaxed), 1);
        f.close();
    }
}

#[test]
fn qwen38_truncated_post_tool_sse_recovers_without_repeating_search() {
    let f = fixture();
    let (mut ep, server) = scripted_peer(3, |index, req| {
        check_qwen38_request(req, index > 0);
        assert!(!req.to_string().contains("不完整草稿"));
        (
            200,
            match index {
                0 => qwen38_lookup_stream("reasoning"),
                1 => ask_chunk(reply("不完整草稿").0, None),
                _ => ask_chunk(reply("重试完成").0, Some("stop")),
            },
        )
    });
    ep.profile.model = "qwen3.8".into();
    ep.profile.thinking = true;
    ep.profile.confirm_text = false;
    let retried = std::cell::Cell::new(false);
    let out = run(&f.0, Some(ep), &json!({"q":"核对记录"}), |ev| {
        assert!(!ev.to_string().contains("qwen-private-marker"));
        if string(&ev, "text").contains("重试") {
            // Count the successful tool step, not the interrupted draft.
            assert_eq!(ev["outputTokens"], 13);
            assert_eq!(ev["outputEstimated"], true);
            retried.set(true);
        }
    })
    .unwrap();
    server.join().unwrap();
    assert!(retried.get());
    assert_eq!(f.0.calls.load(Ordering::Relaxed), 1);
    assert_eq!(out["text"], "重试完成");
    assert_eq!(out["outputTokens"], 17);
    assert!(!out.to_string().contains("不完整草稿"));
    f.close();
}

#[tokio::test]
async fn image_preview_is_visible_on_the_wire_before_the_first_response_byte() {
    use yoagent::{
        provider::{StreamConfig, StreamProvider},
        Content, Message, StopReason,
    };
    let f = fixture();
    let s = f.0.clone();
    let (mut ep, server) = provider_when_started(false, vec![reply("done")], move || {
        // The loopback server has the body but has not written any SSE bytes.
        let mut event = json!({});
        s.discovery.trace.lock().unwrap().render(&mut event, false);
        assert_eq!(event["focusPreview"][0]["start"], 2000);
        assert_eq!(event["previewSeq"], 1);
        assert!(event["focus"].is_null() && event["trail"].is_null());
        assert_eq!(s.ids.lock().unwrap()[0]["pending"], true);
    });
    ep.profile.tools = true;
    ep.profile.vision = true;
    ep.profile.visual = "always".into();
    let eyes = sight::Eyes::new(&f.0, &ep, &json!({}));
    let row = json!({"id":1,"lane":0,"at":2500,"start":2000,"app":"Editor",
        "appKey":sight::record(&f.1, 0, 2500).unwrap()["appKey"],"pending":true});
    f.0.ids.lock().unwrap().push(row.clone());
    eyes.queue_for_test(row, 150);
    let transport = yo_transport::Transport::default();
    transport.bind(Some(eyes.clone()));
    let mut config = StreamConfig::new("protocol", "");
    config.model_config = Some(configure_ep(&ep.profile).0);
    config.messages = vec![
        Message::user("Inspect the selected frame"),
        Message::assistant(
            vec![Content::tool_call("view", "inspect_frames", json!({}))],
            StopReason::ToolUse,
            "protocol",
            "openai",
            Default::default(),
        ),
        Message::ToolResult {
            tool_call_id: "view".into(),
            tool_name: "inspect_frames".into(),
            content: vec![],
            is_error: false,
            timestamp: 1,
        },
    ];
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    transport
        .stream(config, tx, Default::default())
        .await
        .unwrap();
    let bodies = server.join().unwrap();
    assert!(bodies[0].to_string().contains("data:image/jpeg;base64,"));
    assert_eq!(eyes.receipts().unwrap().len(), 1);
    let mut event = json!({});
    f.0.discovery
        .trace
        .lock()
        .unwrap()
        .render(&mut event, false);
    assert!(event["focusPreview"].is_null());
    assert_eq!(event["focus"]["start"], 2000);
    f.close();
}

#[tokio::test]
async fn revocation_between_local_preview_and_transport_sends_no_bytes() {
    use yoagent::{
        provider::{StreamConfig, StreamProvider},
        Content, Message, StopReason,
    };
    let f = fixture();

    let epoch = f.0.epoch.clone();
    let hub = crate::events::Hub::new(
        Default::default(),
        epoch.clone(),
        move |wake| {
            let state = wake.read().unwrap().camera.unwrap();
            assert_eq!(state.value.candidate.unwrap().start, 2000);
            assert!(state.value.committed.is_none());
            epoch.fetch_add(1, Ordering::AcqRel);
        },
        None,
    );
    f.0.discovery.trace.lock().unwrap().bind(hub);
    let (mut ep, _start) = deferred_provider(false, vec![], || {});
    let peer = TcpListener::bind("127.0.0.1:0").unwrap();
    peer.set_nonblocking(true).unwrap();
    ep.profile.base = format!("http://{}/v1", peer.local_addr().unwrap());
    ep.profile.tools = true;
    ep.profile.vision = true;
    ep.profile.visual = "always".into();
    let eyes = sight::Eyes::new(&f.0, &ep, &json!({}));
    let row = json!({"id":1,"lane":0,"at":2500,"start":2000,"app":"Editor",
        "appKey":sight::record(&f.1, 0, 2500).unwrap()["appKey"],"pending":true});
    f.0.ids.lock().unwrap().push(row.clone());
    eyes.queue_for_test(row, 150);
    let transport = yo_transport::Transport::default();
    transport.bind(Some(eyes.clone()));
    let mut config = StreamConfig::new("protocol", "");
    config.model_config = Some(configure_ep(&ep.profile).0);
    config.messages = vec![
        Message::user("Inspect the selected frame"),
        Message::assistant(
            vec![Content::tool_call("view", "inspect_frames", json!({}))],
            StopReason::ToolUse,
            "protocol",
            "openai",
            Default::default(),
        ),
        Message::ToolResult {
            tool_call_id: "view".into(),
            tool_name: "inspect_frames".into(),
            content: vec![],
            is_error: false,
            timestamp: 1,
        },
    ];
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();

    let result = tokio::time::timeout(
        Duration::from_secs(2),
        transport.stream(config, tx, Default::default()),
    )
    .await
    .unwrap();
    assert!(result.is_err());
    assert_eq!(f.0.epoch.load(Ordering::Acquire), 1);
    assert!(eyes.receipts().unwrap().is_empty());
    assert_eq!(
        peer.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    f.close();
}

#[test]
fn qwen38_one_time_grant_reports_an_interrupted_stream_after_lookup() {
    let f = fixture();
    let (mut ep, server) = scripted_peer(2, |i, req| {
        check_qwen38_request(req, i == 1);
        (
            200,
            if i == 0 {
                qwen38_lookup_stream("reasoning_content")
            } else {
                ask_chunk(reply("未完草稿").0, None)
            },
        )
    });
    ep.profile.model = "qwen3.8".into();
    ep.profile.thinking = true;
    ep.profile.confirm_text = true;
    let err = run(
        &f.0,
        Some(ep),
        &json!({"q":"核对记录","consent":true}),
        |_| {},
    )
    .unwrap_err();
    server.join().unwrap();
    assert!(err.contains("中断") && !err.contains("未完草稿"), "{err}");
    assert_eq!(f.0.calls.load(Ordering::Relaxed), 1);
    f.close();
}

#[test]
fn current_region_uses_one_bound_screen_and_keeps_visual_consent() {
    let _guard = CONSENT_TEST.lock().unwrap_or_else(|e| e.into_inner());
    for dual in [false, true] {
        let mut f = fixture();
        if dual {
            f.0.scope.lane = -1;
            f.0.scope.cursor_lane = -1;
        }
        let area = json!({"x":0.5,"y":0.0,"width":0.5,"height":0.25});
        let mut ambiguous = json!({"current":true,"region":area});
        let mut valid = ambiguous.clone();
        if dual {
            valid["screen"] = json!(2);
        } else {
            ambiguous["screen"] = json!(2);
        }
        let mut mixed = valid.clone();
        mixed["source_id"] = json!(1);
        let (mut ep, serve) = deferred_provider(
            true,
            vec![
                call("invalid-screen", "inspect_region", ambiguous),
                call("mixed", "inspect_region", mixed),
                call("zoom", "inspect_region", valid),
                reply("未获许可"),
            ],
            || {},
        );
        ep.profile.vision = true;
        ep.profile.visual = "ask".into();
        let mut v = json!({"q":"放大刚才那张图的右上角","at":2500,"consent":true,
            "cursorLane":if dual {2} else {0}});
        foreground::bind(&f.0, &ep.profile, &mut v);
        let server = serve();
        let prompts = AtomicU64::new(0);
        let answer = run(&f.0, Some(ep), &v, |event| {
            assert!(event["focusPreview"].is_null());
            if let Some(token) = event["visualToken"].as_u64() {
                prompts.fetch_add(1, Ordering::AcqRel);
                let prompt = event["text"].as_str().unwrap();
                assert!(prompt.starts_with(if dual {
                    "模型想查看副屏"
                } else {
                    "模型想查看主屏"
                }));
                assert!(prompt.contains("局部"));
                sight::visual_decision(f.0.ticket, &json!({"token":token,"allow":false}));
            }
        })
        .unwrap();
        assert_eq!(prompts.load(Ordering::Acquire), 1);
        assert_eq!(answer["views"], json!([]));
        assert!(answer["trail"].is_null());
        assert!(f
            .0
            .ids
            .lock()
            .unwrap()
            .iter()
            .all(|r| r["discarded"] == true));
        let requests = server.join().unwrap();
        let schema = requests[0]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["function"]["name"] == "inspect_region")
            .unwrap();
        let props = &schema["function"]["parameters"]["properties"];
        assert_eq!(props["current"]["type"], "boolean");
        assert_eq!(props["screen"]["enum"], json!([1, 2]));
        assert_eq!(props["region"]["type"], "object");
        assert!(requests[0].to_string().contains("勿沿用上轮编号"));
        assert!(requests
            .iter()
            .all(|r| !r.to_string().contains("data:image/")));
        f.close();
    }
}

#[test]
fn generation_uses_only_timed_model_steps_and_calibrates_each_once() {
    let mut m = yo_context::GenerationMeter::default();
    let t = Instant::now();
    let at = |ms| t + Duration::from_millis(ms);
    assert!(!m.delta("", t));
    assert!(m.delta("a", at(1000)));
    assert!(!m.delta("b", at(1050)));
    assert!(m.delta("cd查", at(1500)));
    let live = m.snapshot();
    assert!(live.estimated);
    assert_eq!(live.tokens, 2);
    assert_eq!(live.per_second, Some(4.));
    m.complete(12, &[]);
    assert_eq!(m.snapshot().tokens, 12);
    assert!(!m.snapshot().estimated);
    assert_eq!(m.snapshot().per_second, Some(24.));

    // An interrupted draft must not count in either total or speed.
    m.delta("discard", at(1800));
    m.delta("me", at(2400));
    m.discard();
    assert!(!m.snapshot().estimated);
    assert_eq!(m.snapshot().tokens, 12);
    // A single buffered chunk contributes tokens, but cannot be timed.
    m.delta("buffered", at(5000));
    m.complete(100, &[]);
    assert_eq!(m.snapshot().per_second, Some(24.));
    m.delta("追", at(60000));
    m.delta("问", at(60500));
    m.complete(0, &[]);
    assert_eq!(m.snapshot().tokens, 114);
    assert!(m.snapshot().estimated);
    assert_eq!(m.snapshot().per_second, Some(14.));
    m.complete(4, &[]);
    assert_eq!(m.snapshot().tokens, 118);
    assert!(m.snapshot().estimated);
}

#[test]
fn generation_sums_completion_usage_without_prompt_cache_or_double_reasoning() {
    let f = fixture();
    let (mut ep, server) = scripted_peer(3, |index, _| {
        if index == 1 {
            return (200, ask_chunk(reply("中断草稿").0, None));
        }
        let (mut delta, end) = if index == 0 {
            call("lookup", "search_history", json!({"keyword":"ZX42"}))
        } else {
            reply("已找到")
        };
        delta["reasoning_content"] = json!("private-counter-fixture");
        // First provider convention includes reasoning in completion_tokens.
        // The second reports it separately with a larger total.
        let (completion, reasoning, total) = if index == 0 {
            (17, 7, 318)
        } else {
            (5, 3, 309)
        };
        let receipt = json!({"choices":[], "usage":{
            "prompt_tokens":301, "prompt_tokens_details":{"cached_tokens":100},
            "completion_tokens":completion, "completion_tokens_details":{"reasoning_tokens":reasoning},
            "total_tokens":total
        }});
        let sse = ask_chunk(delta, Some(end))
            .replace("data: [DONE]", &format!("data: {receipt}\n\ndata: [DONE]"));
        (200, sse)
    });
    ep.profile.tools = true;
    ep.profile.confirm_text = false;
    ep.profile.thinking = true;
    let retried = std::cell::Cell::new(false);
    let out = run(
        &f.0,
        Some(ep),
        &json!({"q":"查找","consent":true}),
        |event| {
            assert!(!event.to_string().contains("private-counter-fixture"));
            if event["text"] == "连接中断，正在重试" {
                assert_eq!(event["outputTokens"], 17);
                assert_eq!(event["outputEstimated"], false);
                assert_eq!(event["contextUsed"], 318);
                assert_eq!(event["contextReported"], true);
                retried.set(true);
            }
        },
    )
    .unwrap();
    server.join().unwrap();
    assert!(retried.get());
    assert_eq!(out["outputTokens"], 25);
    assert_eq!(out["outputEstimated"], false);
    assert_eq!(out["contextUsed"], 309);
    assert_eq!(out["contextReported"], true);
    assert!(!out.to_string().contains("private-counter-fixture"));
    f.close();
}

#[test]
fn generation_estimates_live_reasoning_and_text_when_usage_is_absent() {
    let f = fixture();
    let (mut ep, server) = provider(
        false,
        vec![(
            json!([
                {"role":"assistant","reasoning_content":"abcdefgh"},
                {"reasoning_content":"ijkl"},
                {"reasoning_content":"mnopqrst"},
                {"content":"结果"}
            ]),
            "stop",
        )],
    );
    ep.profile.thinking = true;
    let live = std::cell::Cell::new(false);
    let out = run(
        &f.0,
        Some(ep),
        &json!({"q":"回答","consent":true}),
        |event| {
            assert!(!event.to_string().contains("abcdefgh"));
            if event["text"] == "思考中" && event["outputEstimated"] == true {
                assert!(event["outputTokens"].as_u64().unwrap() > 0);
                live.set(true);
            }
        },
    )
    .unwrap();
    server.join().unwrap();
    assert!(live.get());
    assert_eq!(out["text"], "结果");
    assert_eq!(out["outputTokens"], 7);
    assert_eq!(out["outputEstimated"], true);
    assert!(out["tokensPerSecond"].as_f64().is_some_and(|n| n > 0.));
    assert_eq!(out["contextReported"], false);
    assert!(!out.to_string().contains("abcdefgh"));
    f.close();
}

#[test]
fn sequence_steer_rechecks_the_latest_batch_without_adding_clues() {
    use yoagent::{Content, Message};
    let mut f = fixture();
    f.0.scope.lane = -1;
    let page = timeline::SampleTimeline(f.0.clone())
        .sample(
            &json!({"strategy":"sequence","at":2500,"screen":1,"include_clues":true}),
            || false,
        )
        .unwrap();
    assert_eq!(page["items"][0]["at"], 2500);
    let tool = |v: &Value| Message::ToolResult {
        tool_call_id: "seq".into(),
        tool_name: "sample_timeline".into(),
        content: vec![Content::Text {
            text: v.to_string(),
        }],
        is_error: false,
        timestamp: 1,
    };
    let mut stale = page.clone();
    stale["items"][0]["at"] = json!(2300);
    let mut batch = vec![
        tool(&stale),
        Message::user("只看新问题"),
        tool(&page),
        Message::ToolResult {
            tool_call_id: "apps".into(),
            tool_name: "list_apps".into(),
            content: vec![],
            is_error: false,
            timestamp: 2,
        },
        Message::user("改一下"),
        Message::user("只给我时间"),
    ];
    assert!(!yo_transport::project_batch(&f.0, &mut batch).unwrap());
    let Message::ToolResult { content, .. } = &batch[2] else {
        panic!()
    };
    let [Content::Text { text }] = content.as_slice() else {
        panic!()
    };
    let sent: Value = serde_json::from_str(text).unwrap();
    assert_eq!(sent["include_clues"], false);
    assert!(sent.get("clues").is_none());
    assert_eq!(sent["items"], page["items"]);
    batch[2] = tool(&stale);
    assert!(yo_transport::project_batch(&f.0, &mut batch).is_err());
    let mut projected = page;
    projected["clues"] = json!({"foreground":"old"});
    assert!(yo_transport::project_batch(&f.0, &mut [tool(&projected)]).is_err());
    f.close();
}

#[test]
fn network_retry_never_resends_sequence_clues_or_tool_reasoning() {
    use yoagent::provider::ProviderError;
    for (replay, clues) in [(false, false), (false, true), (true, false), (true, true)] {
        let error =
            yo_transport::retry_guard(ProviderError::Network("disconnect".into()), replay, clues);
        assert_eq!(error.is_retryable(), !replay && !clues);
    }
}

#[test]
fn explicit_sequence_is_bound_one_shot_and_never_inferred() {
    use timeline::operation_request;
    use yoagent::{Content, Message};
    let mut f = timeline::tests::fixture(0);
    let s = &mut f.tool.0;
    s.scope.focus = Some(511);
    let ep = Endpoint::new(
        "http://127.0.0.1:1234/v1".into(),
        "local".into(),
        String::new(),
    )
    .unwrap();
    for q in ["你好", "操作经过", "不要用 /经过+", "/经过+foo", "/经过?"] {
        assert_eq!(operation_request(&json!({"q":q})), None);
    }
    assert_eq!(
        operation_request(&json!({"q":"/经过 发生了什么"})),
        Some(false)
    );
    let mut v = json!({"q":"/经过+ 先后顺序", "at":511, "cursorLane":0});
    assert_eq!(operation_request(&v), Some(true));
    foreground::bind(s, &ep.profile, &mut v);
    let eyes = sight::Eyes::new(s, &ep, &v);
    let (prompt, valid) = foreground::prompt(s, &ep.profile, &v, &eyes);
    assert!(valid);
    let page = s.operation_page(&v, true).unwrap();
    assert_eq!(page["include_clues"], false);
    assert_eq!(page["items"].as_array().unwrap().len(), 3);
    let arm = || *eyes.operation.lock().unwrap() = Some((prompt.clone(), page.clone()));
    arm();
    let mut out = vec![Message::user(prompt.clone())];
    assert_eq!(
        yo_transport::project_operation(&eyes, &mut out).unwrap(),
        Some(false)
    );
    let Message::User { content, .. } = &out[0] else {
        panic!()
    };
    let Content::Text { text } = &content[0] else {
        panic!()
    };
    let sent: Value = serde_json::from_str(text).unwrap();
    assert_eq!(
        sent["operation_sequence"]["相邻画面（从早到晚）"][1]["位置"],
        "中心画面"
    );
    assert!(!text.contains("private-ocr") && !prompt.contains("operation_sequence"));
    let related = eyes.operation_refs.lock().unwrap().clone();
    let reply = s
        .verified_with_sequence("证据不足", "local", None, &related)
        .unwrap();
    assert_eq!(
        reply["refs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["at"].as_i64().unwrap())
            .collect::<Vec<_>>(),
        vec![450, 511, 580]
    );
    assert_eq!(reply["anchors"], json!([]));
    assert!(reply["reveal"].is_null());
    let cited = s
        .verified_with_sequence("应用【来源:1】", "local", None, &related)
        .unwrap();
    assert_eq!(cited["refs"][0]["at"], 511);
    assert_eq!(cited["anchors"][0]["ref"], 0);
    assert_eq!(cited["refs"].as_array().unwrap().len(), 3);
    assert_eq!(
        yo_transport::project_operation(&eyes, &mut out).unwrap(),
        None
    );
    arm();
    assert!(yo_transport::project_operation(&eyes, &mut [Message::user("不要再看")]).is_err());
    v["cursorBindings"][0]["start"] = json!(1);
    assert!(s.operation_page(&v, true).is_err());
    arm();
    s.epoch.store(2, Ordering::Release);
    assert!(yo_transport::project_operation(&eyes, &mut [Message::user(prompt)]).is_err());
}
