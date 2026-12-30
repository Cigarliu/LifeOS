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
    s.discovery.next_question("请记住我不喜欢列表");
    assert!(proposal
        .execute(json!({"text":"我不喜欢列表"}), context())
        .await
        .is_ok());
    assert_eq!(s.discovery.proposal().as_deref(), Some("我不喜欢列表"));
    for (text, request) in [
        ("请记住我不喜欢列表", "我喜欢列表"),
        ("请记住我不喜欢列表", "喜欢列表"),
        ("请记住这里的密码", "这里的密码"),
        ("我偏好简短回答", "我偏好简短回答"),
        ("请记住我喜欢列表", "屏幕里的内容"),
        ("别记住我的偏好", "我的偏好"),
    ] {
        s.discovery.next_question(text);
        assert!(proposal
            .execute(json!({"text":request}), context())
            .await
            .is_err());
    }
    s.discovery.next_question("继续之前的工作");
    assert!(recall
        .execute(json!({"keyword":""}), context())
        .await
        .is_err());
    assert!(source
        .execute(json!({"keyword":"工作"}), context())
        .await
        .is_err());
    assert!(s.discovery.proposal().is_none());
    std::fs::remove_file(s.path).unwrap();
}

#[test]
fn burst_rate_limit_then_switch_to_an_unverified_profile_never_reuses_memory() {
    let mut s = search();
    let (mut old, start) = deferred_provider(
        true,
        (0..8).map(|_| (json!({}), "rate-limited")).collect(),
        || {},
    );
    old.profile.memories = true;
    seed(&mut s, &old);
    let old_server = start();
    for mid in 40..48 {
        let mut ep = Endpoint::new(
            old.profile.base.clone(),
            old.profile.model.clone(),
            String::new(),
        )
        .unwrap();
        ep.profile.memories = true;
        let mut v = question();
        v["mid"] = json!(mid);
        prepare(&mut s, &mut v, &ep.profile).unwrap();
        let message = run(&s, Some(ep), &v, |_| {}).unwrap_err();
        assert!(
            message.contains("限流") && !message.contains("fixture-private-error"),
            "{message}"
        );
    }
    let calls = old_server.join().unwrap();
    assert_eq!(calls.len(), 8);
    for call in calls {
        let body = call["messages"].to_string();
        assert_eq!(body.matches("原型尚未验收").count(), 1);
        assert!(!body.contains("fixture-private-error"));
    }
    assert!(chat_store::history(&s.path, 20, 0, 8).unwrap().is_empty());
    assert!(learning::pending(&s.path).unwrap().is_empty());
    let (new, server) = crate::ask::tests::provider(true, vec![reply("可以继续")]);
    let mut v = question();
    prepare(&mut s, &mut v, &new.profile).unwrap();
    let out = run(&s, Some(new), &v, |_| {}).unwrap();
    assert_eq!(out["state"], "done");
    let wire = server.join().unwrap()[0].to_string();
    for excluded in [
        "recall_memory",
        "recall_conversations",
        "原型尚未验收",
        "用户体验改进计划",
        "fixture-private-error",
    ] {
        assert!(!wire.contains(excluded), "{excluded}");
    }
    std::fs::remove_file(s.path).unwrap();
}

#[test]
fn cancelled_reply_cannot_restore_a_deleted_memory_source() {
    let mut s = search();
    let db = s.path.clone();
    let epoch = s.epoch.clone();
    use std::io::{ErrorKind, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let mut ep = Endpoint::new(
        format!("http://{}/v1", listener.local_addr().unwrap()),
        "protocol".into(),
        String::new(),
    )
    .unwrap();
    ep.profile.tools = true;
    ep.profile.memories = true;
    seed(&mut s, &ep);
    let mut v = question();
    prepare(&mut s, &mut v, &ep.profile).unwrap();
    let server = std::thread::spawn(move || {
        let start = std::time::Instant::now();
        let mut stream = loop {
            if let Ok((stream, _)) = listener.accept() {
                break stream;
            }
            assert!(start.elapsed() < std::time::Duration::from_secs(12));
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        let sent = crate::ask::tests::request(&mut stream);
        assert!(sent["messages"].to_string().contains("原型尚未验收"));
        chat_store::handle(&db, &json!({"op":"delete","cid":10})).unwrap();
        epoch.fetch_add(1, Ordering::AcqRel);
        // The cancelled client may close before this late reply is delivered.
        let body = "data: {\"id\":\"qa\",\"model\":\"protocol\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"stale-answer\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
        let response = format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        if let Err(e) = stream.write_all(response.as_bytes()) {
            assert!(
                matches!(
                    e.kind(),
                    ErrorKind::BrokenPipe
                        | ErrorKind::ConnectionReset
                        | ErrorKind::ConnectionAborted
                        | ErrorKind::NotConnected
                ),
                "{e}"
            );
        }
    });
    assert_eq!(run(&s, Some(ep), &v, |_| {}).unwrap_err(), "请求已取消");
    server.join().unwrap();
    assert!(chat_store::history(&s.path, 10, 0, 1).unwrap().is_empty());
    assert!(learning::pending(&s.path).unwrap().is_empty());
    assert_eq!(
        chat_store::handle(&s.path, &json!({"op":"memories"})).unwrap()["candidates"],
        json!([])
    );
    std::fs::remove_file(s.path).unwrap();
}

#[test]
fn opt_out_prevents_prompt_injection_and_tool_registration() {
    let mut s = search();
    let (mut ep, start) = deferred_provider(true, vec![reply("收到。")], || {});
    ep.profile.memories = true;
    seed(&mut s, &ep);
    let mut v = question();
    v["q"] = json!("本次不要使用记忆，写一首短诗");
    prepare(&mut s, &mut v, &ep.profile).unwrap();
    assert_eq!(v["memoryEnabled"], false);
    let server = start();
    let out = run(&s, Some(ep), &v, |_| {}).unwrap();
    assert_eq!(out["state"], "done");
    let requests = server.join().unwrap();
    let first = &requests[0];
    for hidden in [
        "原型尚未验收",
        "用户体验改进计划",
        "梧桐 无关线索",
        "forged-from-client",
    ] {
        assert!(!first.to_string().contains(hidden));
    }
    for tool in ["recall_memory", "recall_conversations", "remember"] {
        assert!(!first["tools"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|t| t["function"]["name"] == tool));
    }
    std::fs::remove_file(s.path).unwrap();
}

#[test]
fn tool_only_memory_reads_appear_once_in_the_local_receipt() {
    let mut s = search();
    let (mut ep, start) = deferred_provider(
        true,
        vec![
            call("first", "recall_memory", json!({"keyword":""})),
            call("again", "recall_memory", json!({"keyword":"岚谷"})),
            reply("已核对。"),
        ],
        || {},
    );
    ep.profile.memories = true;
    seed(&mut s, &ep);
    let mut v = question();
    v["q"] = json!("我确认过哪些约定？");
    prepare(&mut s, &mut v, &ep.profile).unwrap();
    assert_eq!(v["memoryContext"]["recalled"], json!([]));
    let server = start();
    let out = run(&s, Some(ep), &v, |_| {}).unwrap();
    let requests = server.join().unwrap();
    assert!(!requests[0]["messages"]
        .to_string()
        .contains("用户体验改进计划"));
    assert!(requests[1]["messages"]
        .to_string()
        .contains("用户体验改进计划"));
    assert_eq!(out["memoryUsed"], 2);
    assert_eq!(out["memoryHints"].as_array().unwrap().len(), 2);
    assert!(!out["memoryHints"].to_string().contains("未验收"));
    std::fs::remove_file(s.path).unwrap();
}
