//! Controlled loopback transport + real archive and proposal lifecycle.
//! No access to user screen history, keys or outbound model service.
use super::*;
use crate::archive::Sample;
use crate::ask::{
    run,
    tests::{call, provider, reply},
    Endpoint, Scope,
};

struct Fixture(Search, Archive);
fn fixture() -> Fixture {
    let path = std::env::temp_dir().join(format!(
        "lifeos-checkpoints-{}-{}.db",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    assert!(!path.exists());
    let mut db = Archive::open(&path).unwrap();
    let app = db.label("Editor".into(), String::new).unwrap();
    for (m, t) in [
        (0, 100),
        (0, 2000),
        (1, 2000),
        (0, 2600),
        (0, 3100),
        (0, 6000),
    ] {
        let sample = Sample {
            m,
            t,
            until: t + 400,
            app,
            size: (128, 96),
            hevc: false,
        };
        db.store(&sample, t, None, &[0, 0, 1, 101, 1]).unwrap();
        db.annotate(m, t, "OCR text excluded").unwrap();
    }
    let s = Search {
        path,
        scope: Scope {
            now: 3999,
            focus: None,
            cursor_lane: 0,
            lane: 0,
            from: 1500,
            until: 4000,
        },
        discovery: Default::default(),
        calls: Default::default(),
        completed: Default::default(),
        ids: Default::default(),
        epoch: Default::default(),
        ticket: 0,
        idle: Default::default(),
    };
    Fixture(s, db)
}
impl Fixture {
    fn close(self) {
        let Self(s, db) = self;
        drop(db);
        std::fs::remove_file(s.path).unwrap()
    }
}
fn seed() -> Value {
    let mut hits = vec![];
    for (lane, at, feedback) in [
        (0, 100, ""),
        (0, 2000, ""),
        (0, 2600, "incorrect"),
        (0, 3100, "correct"),
        (1, 2000, ""),
        (0, 6000, ""),
        (0, 2001, ""),
        (0, 3800, ""),
    ] {
        hits.push(json!({"id":hits.len()+2,"policy_id":1,"lane":lane,"at":at,"feedback":feedback,"app":"Editor","visual":false}));
    }
    json!({"service":{"base":"confidential.endpoint","model":"secret_model","key":"secret_key","text":false,"images":false},
        "policies":[{"id":1,"state":"paused","since":1,"images":false,"last_hit":[0,0],
            "draft":{"title":"青松 secret_title","question":"private_question","cooldown_minutes":1,"app":"Editor"}}],
        "next":12,"hits":hits,"checks":1234,"unknown":0})
}
fn ctx() -> HostContext {
    HostContext {
        tool_call_id: "qa".into(),
        cancel: Default::default(),
    }
}
fn named(s: &Search, name: &str) -> Box<dyn HostTool> {
    let mut tools = vec![];
    discovery::register(&mut tools, s);
    tools.into_iter().find(|t| t.name() == name).unwrap()
}

#[test]
fn review_requires_a_specific_one_shot_grant_and_sends_only_local_projection() {
    let f = fixture();
    let stored = serde_json::to_vec(&seed()).unwrap();
    f.1.watch_write(&stored).unwrap();
    for q in [
        "关注这个构建",
        "我想查看历史画面",
        "不要查询关注命中",
        "don't show watch history",
    ] {
        assert!(!wants_review(&json!({"q":q})))
    }
    assert!(wants_review(
        &json!({"q":"我让你关注的那几个 GitHub 构建，今天失败了几次？后来修好了吗？"})
    ));
    let mut v = json!({"q":"青松的关注记录有什么误报？","cid":21});
    let mut ep =
        Endpoint::new("http://127.0.0.1:1/v1".into(), "mock".into(), String::new()).unwrap();
    ep.profile.confirm_text = false;
    let ask = run(&f.0, Some(ep), &v, |_| {}).unwrap();
    assert_eq!(ask["state"], "confirm");
    assert_eq!(ask["canRemember"], false);
    assert!(ask["text"].as_str().unwrap().contains("关注"));
    let mut tools = vec![];
    enable_review(&f.0, &v, &mut tools);
    assert!(tools.is_empty());
    v["consent"] = json!(true);
    let (ep, server) = provider(
        true,
        vec![
            call("review", "review_watch", json!({"title":"青松"})),
            reply("需要复核"),
        ],
    );
    let answer = run(&f.0, Some(ep), &v, |_| {}).unwrap();
    let req = server.join().unwrap();
    assert!(req[0]["tools"].to_string().contains("review_watch"));
    let r = &req[1]["messages"].as_array().unwrap().last().unwrap()["content"];
    let data: Value = serde_json::from_str(r.as_str().unwrap()).unwrap();
    assert_eq!(data["total"], 3);
    assert_eq!(data["user_confirmed"], 1);
    assert_eq!(data["user_rejected"], 1);
    assert_eq!(data["unreviewed"], 1);
    assert!(data["items"]
        .as_array()
        .unwrap()
        .iter()
        .all(|x| x["screen"] == 1));
    for word in [
        "secret_key",
        "secret_title",
        "private_question",
        "confidential.endpoint",
        "secret_model",
        "OCR text excluded",
    ] {
        assert!(!req[0].to_string().contains(word));
        assert!(!req[1].to_string().contains(word))
    }
    assert_eq!(answer["refs"], json!([]));
    assert_eq!(f.1.watch_read().unwrap().unwrap(), stored);
    f.close()
}

#[tokio::test]
async fn changing_feedback_deletion_and_breaks_restrict_subsequent_review() {
    let f = fixture();
    let mut doc = seed();
    let save = |data: &Value| f.1.watch_write(&serde_json::to_vec(data).unwrap()).unwrap();
    save(&doc);
    let mut tools = vec![];
    enable_review(
        &f.0,
        &json!({"q":"青松关注规则触发过几次？","consent":true}),
        &mut tools,
    );
    let tool = tools.pop().unwrap();
    for input in [
        json!({"screen":2}),
        json!({"title":"secret_title"}),
        json!({"until":500}),
        json!({"id":1}),
        json!({"offset":-1}),
    ] {
        assert!(tool.execute(input, ctx()).await.is_err());
    }
    let read = |out: HostResult| serde_json::from_str::<Value>(&out.text).unwrap();
    let page = read(
        tool.execute(json!({"from":2500,"until":2601}), ctx())
            .await
            .unwrap(),
    );
    assert_eq!(page["total"], 1);
    assert_eq!(page["user_rejected"], 1);
    doc["hits"][2]["feedback"] = json!("correct");
    save(&doc);
    let changed = read(
        tool.execute(json!({"from":2500,"until":2601}), ctx())
            .await
            .unwrap(),
    );
    assert_eq!(changed["user_confirmed"], 1);
    f.1.test_break(2550, 2650).unwrap();
    assert_eq!(
        read(tool.execute(json!({}), ctx()).await.unwrap())["total"],
        2
    );
    doc["policies"] = json!([]);
    save(&doc);
    assert_eq!(
        read(tool.execute(json!({}), ctx()).await.unwrap())["total"],
        0
    );
    let c = ctx();
    c.cancel.cancel();
    assert!(tool.execute(json!({}), c).await.is_err());
    f.close();
}

#[tokio::test]
async fn project_checkpoints_use_user_text_and_are_removable_across_conversations() {
    let mut f = fixture();
    f.0.discovery = discovery::Access::new(32768, Some(vec![]));
    let remember = named(&f.0, "remember");
    let input = json!({"project":"青松","text":"并非已验收","pending":"核对金额"});
    f.0.discovery
        .notebook
        .question("青松，并非已验收，核对金额");
    assert!(remember.execute(input.clone(), ctx()).await.is_err());
    f.0.discovery
        .notebook
        .question("请记住青松，并非已验收，核对金额。");
    for args in [
        json!({"project":"青松","text":"已验收"}),
        json!({"pending":"核对金额","text":"并非已验收"}),
        json!({"project":"青松","text":"并非已验收","pending":"猜测"}),
        json!({"text":"【项目·青松】已验收"}),
    ] {
        assert!(remember.execute(args, ctx()).await.is_err());
    }
    let draft = remember.execute(input, ctx()).await.unwrap();
    assert!(draft.text.contains("requires_user_confirmation"));
    assert!(crate::chat_store::recall(&f.0.path, "").unwrap().is_empty());
    let proposal = f.0.discovery.proposal().unwrap();
    assert!(proposal.starts_with("【项目·青松】") && proposal.contains("核对金额"));
    let cmd = |v: Value| crate::chat_store::handle(&f.0.path, &v).unwrap();
    let id = cmd(json!({"op":"remember","text":proposal}))["memories"][0]["id"].clone();
    cmd(json!({"op":"remember","text":"青松 无关偏好"}));
    f.0.discovery = discovery::Access::new(
        32768,
        Some(crate::chat_store::recall(&f.0.path, "").unwrap()),
    );
    let recall = named(&f.0, "recall_memory");
    let filter = json!({"keyword":"青松","project_only":true});
    let result = recall.execute(filter.clone(), ctx()).await.unwrap();
    assert!(result.text.contains("并非已验收"));
    assert!(!result.text.contains("无关偏好"));
    cmd(json!({"op":"forget","id":id}));
    assert_eq!(recall.execute(filter, ctx()).await.unwrap().hits, Some(0));
    f.close();
}

#[test]
fn bookmark_tool_reuses_a_frame_but_keeps_anchors_and_revokes_deleted_star() {
    let mut f = fixture();
    for t in 2100..2108 {
        f.1.star(0, t, true).unwrap();
    }
    f.1.star(2, 2200, true).unwrap();
    let query = json!({"bookmarks":true,"app":"Editor","keyword":"excluded"});
    let first = f.0.discover(&query, || false).unwrap();
    let mut points: Vec<_> = first["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["at"].as_i64().unwrap())
        .collect();
    assert_eq!(points.len(), 6);
    assert_eq!(first["partial"], true);
    let follow = f.0.discover(&first["resume"][0], || false).unwrap();
    points.extend(
        follow["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["at"].as_i64().unwrap()),
    );
    assert_eq!(points, (2100..2108).rev().collect::<Vec<_>>());
    assert_eq!(follow["remaining"], f.0.discovery.limit() - 1);
    let answer = f.0.verified("候选【来源:1】", "qa", None).unwrap();
    assert_eq!(answer["refs"][0]["at"], 2107);
    f.1.star(0, 2107, false).unwrap();
    assert!(f.0.verified("候选【来源:1】", "qa", None).is_err());
    assert!(f.0.verified("候选【来源:2】", "qa", None).is_ok());
    f.0.scope.lane = -1;
    let dual =
        f.0.discover(&json!({"bookmarks":true,"from":2200}), || false)
            .unwrap();
    assert_eq!(dual["items"].as_array().unwrap().len(), 2);
    let no =
        f.0.discover(&json!({"bookmarks":true,"keyword":"missing"}), || false)
            .unwrap();
    assert_eq!(no["items"], json!([]));
    assert!(no.get("foreground").is_none());
    f.close()
}

#[tokio::test]
async fn notebook_keeps_attempts_but_only_tags_latest_user_correction() {
    use crate::ask::{history, prepare, work};
    let mut f = fixture();
    let ep = Endpoint::new(
        "https://example.invalid/v1".into(),
        "memory".into(),
        "test".into(),
    )
    .unwrap()
    .profile;
    let mut v = json!({"cid":79,"mid":81,"q":"查青松","lane":0,"scope":"all"});
    f.0.scope = Scope::new(&v, 3500).unwrap();
    prepare(&mut f.0, &mut v, &ep).unwrap();
    let ctx = || HostContext {
        tool_call_id: "qa".into(),
        cancel: Default::default(),
    };
    let mut tools = vec![];
    work::mount(&f.0, &v, &[], &mut tools);
    tools[0]
        .execute(json!({"tag":"goal","quote":"查青松"}), ctx())
        .await
        .unwrap();
    let notebook = &f.0.discovery.notebook;
    notebook.observe(
        "search_history",
        &json!({"keyword":"青松"}),
        &Ok(json!({"items":[]})),
    );
    f.0.discovery.next_question("更正，查白桦");
    assert!(tools[0]
        .execute(json!({"tag":"goal","quote":"查青松"}), ctx())
        .await
        .is_err());
    tools[0]
        .execute(json!({"tag":"correction","quote":"查白桦"}), ctx())
        .await
        .unwrap();
    notebook.observe(
        "search_history",
        &json!({"keyword":"白桦"}),
        &Ok(json!({"items":[]})),
    );
    let mut working = notebook.take();
    assert!(working["goal"].is_null());
    working["goal"] = json!("查青松");
    v["supplements"] = json!([{"q":"更正，查白桦","mode":"steer","inputId":83}]);
    crate::chat_store::append(
        &f.0.path,
        &v,
        &json!({"state":"done","text":"收到","working":working}),
    )
    .unwrap();
    let mut next = json!({"cid":79,"mid":85,"q":"继续","lane":0,"scope":"all"});
    f.0.scope = Scope::new(&next, 3999).unwrap();
    prepare(&mut f.0, &mut next, &ep).unwrap();
    assert!(next["context"][0]["working"]["goal"].is_null());
    let mut resumed = vec![];
    work::mount(&f.0, &next, &history(&next, &ep, &f.0.scope), &mut resumed);
    let data: Value =
        serde_json::from_str(&resumed[0].execute(json!({}), ctx()).await.unwrap().text).unwrap();
    assert_eq!(data["focus"]["correction"]["quote"], "查白桦");
    assert!(data["focus"]["goal"].is_null());
    let turn = &data["items"][0];
    assert_eq!(turn["question"], "查青松");
    assert_eq!(turn["supplements"][0], "更正，查白桦");
    assert_eq!(turn["attempts"][0]["term"], "青松");
    assert_eq!(turn["attempts"][1]["term"], "白桦");
    f.close()
}
