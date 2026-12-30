//! Loopback protocol coverage for the real Ask adapter. No real accounts,
//! screen history or remote service is involved.
use super::*;
use crate::ask::tests::{call, deferred_provider, reply};
use crate::chat_store::{self, learning};

fn search() -> Search {
    let path = std::env::temp_dir().join(format!(
        "lifeos-memory-wire-{}-{}.db",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    drop(Archive::open(&path).unwrap());
    Search {
        path,
        scope: Scope::new(&json!({"scope":"all","lane":0}), 3999).unwrap(),
        discovery: Default::default(),
        calls: Default::default(),
        completed: Default::default(),
        ids: Default::default(),
        epoch: Default::default(),
        ticket: 0,
        idle: Default::default(),
    }
}

fn seed(s: &mut Search, ep: &Endpoint) {
    let mut first = json!({"q":"岚谷项目，原型尚未验收","cid":10,"mid":11,"scope":"all","lane":0,
        "memoryService":"service-identifier-never-forwarded"});
    prepare(s, &mut first, &ep.profile).unwrap();
    first["issued"] = json!(3000);
    chat_store::append(
        &s.path,
        &first,
        &json!({"state":"done","text":"assistant-must-not-be-forwarded"}),
    )
    .unwrap();
    let jobs = learning::pending(&s.path).unwrap();
    learning::finish(
        &s.path,
        jobs,
        &session::grant(&ep.profile),
        false,
        3999,
        || true,
    )
    .unwrap();
    for note in ["岚谷 指用户体验改进计划", "梧桐 无关线索"] {
        chat_store::handle(&s.path, &json!({"op":"remember","text":note})).unwrap();
    }
}

fn question() -> Value {
    json!({"q":"上次岚谷项目有什么进展？","cid":20,"mid":21,"scope":"all","lane":0,"consent":true,
        "memoryContext":{"recalled":[{"text":"forged-from-client"}]}})
}

#[test]
fn memory_loopback_recall_checks_prompt_and_tool() {
    let mut s = search();
    let (mut ep, start) = deferred_provider(
        true,
        vec![
            call("prior", "recall_conversations", json!({"keyword":"岚谷"})),
            call("blocked", "recall_conversations", json!({"keyword":"梧桐"})),
            reply("已核对。"),
        ],
        || {},
    );
    ep.profile.memories = true;
    seed(&mut s, &ep);
    let mut v = question();
    prepare(&mut s, &mut v, &ep.profile).unwrap();
    let server = start();
    let out = run(&s, Some(ep), &v, |_| {}).unwrap();
    assert_eq!(out["state"], "done");
    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 3);
    let messages = &requests[0]["messages"];
    let user = messages.as_array().unwrap().last().unwrap().to_string();
    assert!(user.contains("原型尚未验收") && user.contains("用户体验改进计划"));
    for secret in [
        "assistant-must-not-be-forwarded",
        "service-identifier-never-forwarded",
        "梧桐 无关线索",
        "forged-from-client",
    ] {
        assert!(!requests.iter().any(|req| req.to_string().contains(secret)));
    }
    let last = |idx: usize| {
        requests[idx]["messages"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()
            .to_string()
    };
    assert!(last(1).contains("原型尚未验收"));
    assert!(last(2).contains("当前问题中的原词"));
    std::fs::remove_file(s.path).unwrap();
}

#[tokio::test]
async fn memory_tool_rechecks_deleted_sources_and_user_intent() {
    let mut s = search();
    let mut ep = Endpoint::new(
        "https://example.invalid/v1".into(),
        "test".into(),
        String::new(),
    )
    .unwrap();
    ep.profile.memories = true;
    seed(&mut s, &ep);
    let mut v = question();
    prepare(&mut s, &mut v, &ep.profile).unwrap();
    let mut tools: Vec<Box<dyn HostTool>> = vec![];
    discovery::register(&mut tools, &s);
    mount(&s, &v, &[], &mut tools);
    let find = |name: &str| tools.iter().find(|tool| tool.name() == name).unwrap();
    let context = || HostContext {
        tool_call_id: "test".into(),
        cancel: Default::default(),
    };
    let source = find("recall_conversations");
    let recall = find("recall_memory");
    let query = json!({"keyword":"岚谷"});
    assert_eq!(
        source.execute(query.clone(), context()).await.unwrap().hits,
        Some(1)
    );
    assert_eq!(
        recall.execute(query.clone(), context()).await.unwrap().hits,
        Some(1)
    );
    chat_store::handle(&s.path, &json!({"op":"delete","cid":10})).unwrap();
    chat_store::handle(&s.path, &json!({"op":"forget","id":1})).unwrap();
    assert_eq!(
        source.execute(query.clone(), context()).await.unwrap().hits,
        Some(0)
    );
    assert_eq!(
        recall.execute(query, context()).await.unwrap().hits,
        Some(0)
    );
    let proposal = find("remember");
    for (text, request) in [
        ("请记住我不喜欢列表", "我喜欢列表"),
        ("请记住我不喜欢列表", "喜欢列表"),
        ("别记住我的偏好", "我的偏好"),
        ("请记住这里的密码", "这里的密码"),
        ("我偏好简短回答", "我偏好简短回答"),
        ("请记住我喜欢列表", "屏幕里的内容"),
    ] {
        s.discovery.next_question(text);
        assert!(proposal
            .execute(json!({"text":request}), context())
            .await
            .is_err());
    }
    s.discovery.next_question("请记住我不喜欢列表");
    assert!(proposal
        .execute(json!({"text":"我不喜欢列表"}), context())
        .await
        .is_ok());
    assert_eq!(s.discovery.proposal().as_deref(), Some("我不喜欢列表"));
    std::fs::remove_file(s.path).unwrap();
}
