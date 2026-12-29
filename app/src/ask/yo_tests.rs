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
