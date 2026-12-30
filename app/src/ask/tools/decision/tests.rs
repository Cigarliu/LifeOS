//! Synthetic archive, real authorization/recheck + loopback transport.
use super::*;
use crate::{
    archive::Sample,
    ask::{
        run,
        tests::{call, provider, reply},
        Scope,
    },
};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    path::Path,
    thread,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

const SECRET: &str = "private-decision-token";
struct Fixture(Search, Archive);

fn fixture(endpoint: &str, images: bool) -> Fixture {
    let path = std::env::temp_dir().join(format!(
        "lifeos-decide-{}-{}.db",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let mut db = Archive::open(&path).unwrap();
    let app = db.label("Editor".into(), String::new).unwrap();
    for (m, t, text) in [
        (1, 2000, "private-screen"),
        (0, 1000, "private-before"),
        (0, 2000, "first fact"),
        (0, 2500, "second fact"),
        (0, 3000, "third fact"),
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
        db.annotate(m, t, text).unwrap();
    }
    let s = Search {
        path,
        scope: Scope {
            now: 3999,
            lane: 0,
            cursor_lane: 0,
            from: 1500,
            until: 4000,
            focus: Some(2000),
        },
        discovery: Default::default(),
        calls: Default::default(),
        completed: Default::default(),
        ids: Default::default(),
        epoch: Default::default(),
        ticket: 0,
        idle: Default::default(),
    };
    let f = Fixture(s, db);
    f.configure(endpoint, true, images);
    f
}
impl Fixture {
    fn configure(&self, endpoint: &str, ask: bool, images: bool) {
        let mut w = watch::Watch::open(&self.1, 3999);
        let settings = json!({"action":"save","base":endpoint,"model":"d1-2b","key":SECRET,"allowText":false,
            "allowAsk":ask,"allowAskImages":images});
        let result = w.command(&self.1, &settings, 3999);
        assert_ne!(result["error"], true);
    }
    fn seed(&self) {
        let page = self
            .0
            .read_moments(&json!({"ats":[2000,2500,3000]}), || false)
            .unwrap();
        assert_eq!(page["items"][2]["id"], 3);
    }
    fn tools(&self, v: &Value) -> Vec<Box<dyn HostTool>> {
        let mut tools = vec![];
        if let Some(service) = watch::decision_service(&self.1).unwrap() {
            let mut input = v.clone();
            input["decisionAllowed"] = json!(watch::Watch::open(&self.1, 3999).ask_allowed());
            enable_decisions(&self.0, &mut tools, &service, &input);
        }
        tools
    }
    fn close(self) {
        let Fixture(s, db) = self;
        drop(db);
        std::fs::remove_file(s.path).unwrap();
    }
}
fn context() -> HostContext {
    HostContext {
        tool_call_id: "probe".into(),
        cancel: Default::default(),
    }
}
fn data(result: HostResult) -> Value {
    for forbidden in [
        SECRET,
        "data_base64",
        "raw-private",
        "first fact",
        "second fact",
        "third fact",
        "private-screen",
        "private-before",
        "127.0.0.1",
    ] {
        assert!(!result.text.contains(forbidden));
    }
    serde_json::from_str(&result.text).unwrap()
}

fn loopback(replies: Vec<(u16, Vec<&'static str>)>) -> (String, thread::JoinHandle<Vec<Value>>) {
    loopback_with(replies, || {})
}
fn loopback_with(
    replies: Vec<(u16, Vec<&'static str>)>,
    before_reply: impl Fn() + Send + 'static,
) -> (String, thread::JoinHandle<Vec<Value>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let endpoint = format!("http://{}/v1/systemone", listener.local_addr().unwrap());
    let server = thread::spawn(move || {
        let mut bodies = vec![];
        for (status, choices) in replies {
            let begin = Instant::now();
            let mut socket = loop {
                if let Ok((s, _)) = listener.accept() {
                    break s;
                }
                assert!(
                    begin.elapsed() < Duration::from_secs(8),
                    "mock did not receive request"
                );
                thread::sleep(Duration::from_millis(5));
            };
            socket.set_nonblocking(false).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut reader = BufReader::new(&mut socket);
            let mut header = String::new();
            while !header.ends_with("\r\n\r\n") {
                assert_ne!(reader.read_line(&mut header).unwrap(), 0);
            }
            let header = header.to_lowercase();
            assert!(header.contains(&format!("authorization: bearer {SECRET}\r\n")));
            let len: usize = header
                .lines()
                .find_map(|s| s.strip_prefix("content-length: "))
                .unwrap()
                .parse()
                .unwrap();
            let mut bytes = vec![0; len];
            reader.read_exact(&mut bytes).unwrap();
            let body: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(
                header.contains("typesafe-danger-zone-images: true"),
                body.get("assets").is_some()
            );
            assert_eq!(body["state"]["帧"].as_array().unwrap().len(), 1);
            for forbidden in [
                SECRET,
                "private-screen",
                "private-before",
                "private-question",
                "appKey",
            ] {
                assert!(!body.to_string().contains(forbidden));
            }
            bodies.push(body);
            before_reply();
            let mut answers = json!({});
            for (i, choice) in choices.iter().enumerate().rev() {
                let score = if *choice == "yes" { 0.01 } else { 0.99 };
                answers[format!("q{}", i + 1)] = json!({"type":"choice","choice":choice,"confidence":score,"text":"raw-private"});
            }
            let response = json!({"answers":answers,"debug":"raw-private"}).to_string();
            write!(socket,"HTTP/1.1 {status} Reply\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",response.len()).unwrap();
        }
        bodies
    });
    (endpoint, server)
}

#[tokio::test]
async fn one_source_many_questions_and_stable_ranking_without_claiming_facts() {
    let (endpoint, server) = loopback(vec![
        (200, vec!["yes", "unknown", "no"]),
        (200, vec!["no"]),
        (200, vec!["unknown"]),
        (200, vec!["yes"]),
    ]);
    let f = fixture(&endpoint, false);
    f.seed();
    let tools = f.tools(&json!({}));
    assert_eq!(tools.len(), 2);
    assert_eq!(tools[0].name(), "evaluate_evidence");
    assert_eq!(tools[1].name(), "rank_evidence");
    assert!(tools[0].parameters_schema()["properties"]
        .get("image")
        .is_none());
    let answer = data(
        tools[0]
            .execute(json!({"id":1,"questions":["甲","乙","丙"]}), context())
            .await
            .unwrap(),
    );
    assert_eq!(answer["evidence"], "model_estimate_only");
    let row = &answer["items"][0];
    assert_eq!(row["id"], 1);
    assert_eq!(row["answers"][1]["choice"], "unknown");
    assert_eq!(
        row["answers"][1]["confidence_meaning"],
        "selected_probability"
    );
    let ranking = data(
        tools[1]
            .execute(json!({"ids":[1,2,3],"question":"完成了吗？"}), context())
            .await
            .unwrap(),
    );
    assert_eq!(ranking["items"][0]["id"], 3);
    assert_eq!(ranking["items"][1]["id"], 2);
    assert_eq!(ranking["items"][2]["id"], 1);
    let bodies = server.join().unwrap();
    assert_eq!(bodies[0]["questions"].as_object().unwrap().len(), 3);
    assert_eq!(bodies[0]["state"]["帧"][0]["文字摘录"], "first fact");
    assert!(!bodies[0].to_string().contains("second fact"));
    assert!(bodies.iter().all(|b| b.get("assets").is_none()));
    assert_eq!(f.0.ids.lock().unwrap().len(), 3);
    f.close()
}

fn test_image(_: &Path, lane: i64, at: i64, start: i64) -> Result<Vec<u8>, String> {
    assert_eq!(lane, 0);
    assert_eq!(at, start);
    Ok(match at {
        2000 => include_bytes!("../../../watch/provider/probe.jpg").to_vec(),
        2500 => include_bytes!("../../../watch/provider/interactive/blue.jpg").to_vec(),
        _ => panic!("image outside selection"),
    })
}

#[tokio::test]
async fn each_visual_candidate_gets_its_own_identical_question_batch_and_one_asset() {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let (endpoint, server) = loopback(vec![(200, vec!["no", "yes"]), (200, vec!["yes", "no"])]);
    let f = fixture(&endpoint, true);
    f.seed();
    for v in [
        json!({"textOnly":true}),
        json!({"image":true}),
        json!({"selection":{"x":1}}),
        json!({"textOnly":"false"}),
        json!({"image":0}),
    ] {
        let tools = f.tools(&v);
        assert_eq!(tools.len(), 2);
        assert!(tools[0]
            .execute(json!({"id":1,"questions":["q"],"image":true}), context())
            .await
            .is_err());
    }
    assert_eq!(f.tools(&json!({}))[2].name(), "locate_visual");
    let tool = Tool(
        Mode::Locate,
        Arc::new(Session {
            search: f.0.clone(),
            service: watch::decision_service(&f.1).unwrap().unwrap(),
            budget: Default::default(),
            decoder: test_image,
            resolve: watch::decision_service,
        }),
    );
    let result = data(
        tool.execute(
            json!({"ids":[2,1],"questions":["红色？","蓝色？"]}),
            context(),
        )
        .await
        .unwrap(),
    );
    let bodies = server.join().unwrap();
    assert_eq!(bodies[0]["questions"], bodies[1]["questions"]);
    for (i, t) in [2500, 2000].into_iter().enumerate() {
        let body = &bodies[i];
        assert!(body["state"]["帧"][0]["文字摘录"].is_null());
        let asset = body["state"]["帧"][0]["画面"].as_str().unwrap();
        assert_eq!(body["assets"].as_object().unwrap().len(), 1);
        assert_eq!(
            body["assets"][asset]["data_base64"],
            STANDARD.encode(test_image(Path::new(""), 0, t, t).unwrap())
        );
        assert_eq!(result["items"][i]["id"], 2 - i);
        assert_eq!(result["items"][i]["answers"][0]["choice"], ["no", "yes"][i]);
    }
    let mut out = json!({});
    f.0.discovery.trace.lock().unwrap().render(&mut out, false);
    assert_eq!(out["focus"]["at"], 2000);
    assert_eq!(out["focus"]["kind"], "inspect");
    assert!(!out.to_string().contains("data_base64"));
    f.close()
}

#[tokio::test]
async fn invalid_grants_tampered_sources_paths_and_cancellation_stop_before_sending() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let endpoint = format!("http://{}/decision", listener.local_addr().unwrap());
    let f = fixture(&endpoint, false);
    f.seed();
    let tools = f.tools(&json!({}));
    let evaluate = &tools[0];
    let mut denied = vec![];
    let service = watch::decision_service(&f.1).unwrap().unwrap();
    enable_decisions(&f.0, &mut denied, &service, &json!({"consent":true}));
    assert!(denied.is_empty());
    let valid = json!({"id":1,"questions":["有吗？"]});
    for bad in [
        json!({"id":0,"questions":["q"]}),
        json!({"id":4,"questions":["q"]}),
        json!({"id":1,"questions":["q"],"image":true}),
        json!({"id":1,"questions":["q"],"jpeg":"data:image/jpeg;base64,abcd"}),
        json!({"id":1,"questions":["q"],"text":"injected"}),
        json!({"id":1,"questions":["q"],"at":500}),
        json!({"id":1,"questions":["q"],"url":"https://example.invalid"}),
        json!({"id":1,"questions":["q","q"]}),
        json!({"id":1,"questions":["https://example.invalid"]}),
        json!({"id":1,"questions":["sk-example"]}),
        json!({"id":1,"questions":[]}),
        json!({"id":1,"questions":["x".repeat(161)]}),
        json!({"id":1,"questions":[null]}),
    ] {
        assert!(evaluate.execute(bad, context()).await.is_err());
    }
    let ctx = context();
    ctx.cancel.cancel();
    assert!(evaluate.execute(valid.clone(), ctx).await.is_err());
    let secret = data(
        evaluate
            .execute(json!({"id":1,"questions":[SECRET]}), context())
            .await
            .unwrap(),
    );
    assert_eq!(secret["status"], "unavailable");
    let saved = f.0.ids.lock().unwrap()[0].clone();
    for (field, value) in [
        ("pending", json!(true)),
        ("discarded", json!(true)),
        ("lane", json!(1)),
        ("at", json!(1000)),
        ("text", json!("changed")),
    ] {
        f.0.ids.lock().unwrap()[0][field] = value;
        assert!(evaluate.execute(valid.clone(), context()).await.is_err());
        f.0.ids.lock().unwrap()[0] = saved.clone();
    }
    f.configure(&endpoint, false, true);
    assert!(f.tools(&json!({})).is_empty());
    assert!(evaluate.execute(valid, context()).await.is_err());
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    f.close();
}

#[test]
fn a_rate_limited_auxiliary_service_cannot_interrupt_or_pollute_the_main_chat() {
    let (endpoint, server) = loopback(vec![(429, vec![])]);
    let f = fixture(&endpoint, false);
    let (mut ep, chat) = provider(
        true,
        vec![
            call("read", "read_moment", json!({"at":2000})),
            call(
                "judge",
                "evaluate_evidence",
                json!({"id":1,"questions":["通过了吗？"]}),
            ),
            reply("仍需核对【来源:1】"),
        ],
    );
    ep.profile.confirm_text = false;
    let answer = run(
        &f.0,
        Some(ep),
        &json!({"q":"private-question","cid":31,"decisionAllowed":true}),
        |_| {},
    )
    .unwrap();
    let requests = chat.join().unwrap();
    assert_eq!(server.join().unwrap().len(), 1);
    assert_eq!(answer["text"], "仍需核对");
    assert_eq!(answer["refs"][0]["at"], 2000);
    assert!(requests[2]["messages"].to_string().contains("unavailable"));
    let wire = json!([answer, requests]).to_string();
    assert!(!wire.contains(SECRET) && !wire.contains("raw-private") && !wire.contains(&endpoint));
    f.close()
}

#[tokio::test]
async fn image_probe_uses_only_synthetic_evidence_and_does_not_grant_history_access() {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let (endpoint, server) = loopback(vec![(200, vec!["yes", "no"]), (200, vec!["yes", "no"])]);
    let f = fixture(&endpoint, false);
    f.configure(&endpoint, false, false);
    let before = f.1.watch_read().unwrap();
    let watch = watch::Watch::open(&f.1, 3999);
    let client = watch
        .probe_client(&json!({"base":endpoint,"model":"d1-2b","key":""}))
        .unwrap();
    let note = client.probe(true, &Default::default()).await.unwrap();
    assert!(note.chars().count() <= 32);
    let bodies = server.join().unwrap();
    assert!(bodies[0].get("assets").is_none());
    assert_eq!(bodies[0]["state"]["帧"][0]["文字摘录"], "任务状态：已完成");
    let image = &bodies[1];
    assert!(image["state"]["帧"][0]["文字摘录"].is_null());
    assert_eq!(image["state"]["前台应用"], "Test");
    let id = image["state"]["帧"][0]["画面"].as_str().unwrap();
    assert_eq!(
        image["assets"][id]["data_base64"],
        STANDARD.encode(include_bytes!("../../../watch/provider/probe.jpg"))
    );
    assert_eq!(f.1.watch_read().unwrap(), before);
    assert!(!watch.ask_allowed());
    f.close();
}

fn revoke_images(path: &Path) -> Result<(), String> {
    let db = Archive::open(path)?;
    let mut w = watch::Watch::open(&db, 3999);
    let config = w.command(&db, &json!({"action":"list"}), 3999);
    let result = w.command(
        &db,
        &json!({"action":"save","base":config["watch"]["base"],"model":"d1-2b",
            "allowText":false,"allowAsk":true,"allowAskImages":false}),
        3999,
    );
    assert_eq!(result["watch"]["allowAskImages"], false);
    Ok(())
}

#[tokio::test]
async fn revocation_during_decode_drops_pixels_before_send() {
    fn revoke(path: &Path, lane: i64, at: i64, start: i64) -> Result<Vec<u8>, String> {
        revoke_images(path)?;
        test_image(path, lane, at, start)
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let endpoint = format!("http://{}/decision", listener.local_addr().unwrap());
    let f = fixture(&endpoint, true);
    f.seed();
    let tool = Tool(
        Mode::Evaluate,
        Arc::new(Session {
            search: f.0.clone(),
            service: watch::decision_service(&f.1).unwrap().unwrap(),
            budget: Default::default(),
            decoder: revoke,
            resolve: watch::decision_service,
        }),
    );
    let result = tool
        .execute(
            json!({"id":1,"questions":["红色？"],"image":true}),
            context(),
        )
        .await;
    assert!(matches!(result,Err(HostError(msg)) if msg==STALE));
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    assert_eq!(f.tools(&json!({})).len(), 2);
    f.close();
}

#[tokio::test]
#[ignore = "explicit opt-in only: registered tools send one synthetic text and two colour samples"]
async fn live_registered_decision_tools() {
    // Keep real credentials entirely out of the synthetic archive. Only this
    // opt-in test replaces the loopback client in the checked projection.
    fn resolve(db: &Archive) -> Result<Option<DecisionService>, String> {
        let Some(mut service) = watch::decision_service(db)? else {
            return Ok(None);
        };
        let config = json!({
            "base":std::env::var("LIFEOS_DECISION_ENDPOINT").map_err(|_|"missing endpoint")?,
            "model":std::env::var("LIFEOS_DECISION_MODEL").map_err(|_|"missing model")?,
            "key":std::env::var("LIFEOS_DECISION_KEY").unwrap_or_default()
        });
        service.client = Arc::new(watch::Watch::default().probe_client(&config)?);
        Ok(Some(service))
    }
    let f = fixture("http://127.0.0.1:1/v1/systemone", true);
    f.1.annotate(0, 3000, "任务状态：已完成").unwrap();
    f.seed();
    let w = watch::Watch::open(&f.1, 3999);
    let mut tools = vec![];
    register(
        &mut tools,
        &json!({"decisionAllowed":w.ask_allowed(),"textOnly":false}),
        Session {
            search: f.0.clone(),
            service: resolve(&f.1).unwrap().unwrap(),
            budget: Default::default(),
            decoder: test_image,
            resolve,
        },
    );
    assert_eq!(tools.len(), 3);
    let mut passed = true;
    for (name, args, expected) in [
        (
            "evaluate_evidence",
            json!({"id":3,"questions":["任务是否已完成？","任务是否仍在运行？"]}),
            vec![(3, "yes", "no")],
        ),
        (
            "locate_visual",
            json!({"ids":[2,1],"questions":["图片的主要颜色是红色吗？","图片的主要颜色是蓝色吗？"]}),
            vec![(2, "no", "yes"), (1, "yes", "no")],
        ),
    ] {
        let tool = tools.iter().find(|tool| tool.name() == name).unwrap();
        let output = data(tool.execute(args, context()).await.unwrap());
        assert_eq!(output["status"], "ok");
        assert_eq!(output["evidence"], "model_estimate_only");
        assert_eq!(output["items"].as_array().unwrap().len(), expected.len());
        for (index, (id, a, b)) in expected.into_iter().enumerate() {
            let row = &output["items"][index];
            assert_eq!(row["id"], id);
            println!("{name} source={id} answers={}", row["answers"]);
            passed &= row["answers"][0]["choice"] == a && row["answers"][1]["choice"] == b;
        }
    }
    let mut trail = json!({});
    f.0.discovery
        .trace
        .lock()
        .unwrap()
        .render(&mut trail, false);
    assert_eq!(trail["focus"]["at"], 2000);
    assert_eq!(trail["focus"]["kind"], "inspect");
    f.close();
    assert!(passed, "synthetic tool recognition mismatch");
}

#[tokio::test]
async fn rate_limited_batch_preserves_completed_sources_and_distinguishes_unknown() {
    let (endpoint, server) = loopback(vec![(200, vec!["unknown"]), (429, vec![])]);
    let f = fixture(&endpoint, false);
    f.seed();
    let tools = f.tools(&json!({}));
    let output = data(
        tools[1]
            .execute(json!({"ids":[2,3,1],"question":"完成了吗？"}), context())
            .await
            .unwrap(),
    );
    assert_eq!(server.join().unwrap().len(), 2);
    assert_eq!(output["status"], "partial");
    assert_eq!(output["items"].as_array().unwrap().len(), 1);
    assert_eq!(output["items"][0]["id"], 2);
    assert_eq!(output["items"][0]["answers"][0]["choice"], "unknown");
    assert_eq!(output["unavailable_ids"], json!([3, 1]));
    let next = data(
        tools[0]
            .execute(json!({"id":1,"questions":["已完成？"]}), context())
            .await
            .unwrap(),
    );
    assert_eq!(next["status"], "unavailable");
    f.close()
}

#[tokio::test]
async fn main_prompt_and_text_only_click_block_all_registered_decision_images() {
    use crate::ask::{tests::CONSENT_TEST, Endpoint};
    let _guard = CONSENT_TEST.lock().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let endpoint = format!("http://{}/decision", listener.local_addr().unwrap());
    let f = fixture(&endpoint, true);
    f.seed();
    let mut ep = Endpoint::new("http://127.0.0.1:1/v1".into(), "qa".into(), String::new()).unwrap();
    ep.profile.vision = true;
    ep.profile.visual = "ask".into();
    let eyes = sight::Eyes::new(&f.0, &ep, &json!({}));
    let mut tools = f.tools(&json!({}));
    eyes.add_tools(&mut tools);
    let gate = &f.0.discovery.pictures;
    let old = gate.lease().unwrap();
    let inspect = tools.iter().find(|t| t.name() == "inspect_frames").unwrap();
    let reject_images = || async {
        for (index, input) in [
            (0, json!({"id":1,"questions":["q"],"image":true})),
            (1, json!({"ids":[1,2],"question":"q","image":true})),
            (2, json!({"ids":[1],"questions":["q"]})),
        ] {
            let result = tools[index].execute(input, context()).await;
            assert!(matches!(result,Err(HostError(message)) if message==TEXT_ONLY));
        }
    };
    let click = async {
        let question = tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                if let Some(question) = eyes.question() {
                    break question;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert!(question["text"].as_str().unwrap().contains("主屏"));
        assert!(old.stop.is_cancelled());
        assert!(gate.lease().is_none());
        reject_images().await;
        sight::visual_decision(
            f.0.ticket,
            &json!({"token":question["visualToken"],"allow":false}),
        );
    };
    let (result, ()) = tokio::join!(inspect.execute(json!({"source_ids":[1]}), context()), click);
    assert!(result.is_err());
    assert!(!eyes.enabled());
    reject_images().await;
    assert!(!gate.sent());
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    eyes.next_question().unwrap();
    assert!(old.stop.is_cancelled());
    assert!(gate.lease().is_some());
    assert!(!gate.sent());
    f.close()
}

#[tokio::test]
async fn decision_receipt_tracks_only_decision_images_and_revocation_cancels_in_flight() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/decision", listener.local_addr().unwrap());
    let f = fixture(&endpoint, true);
    f.seed();
    let gate = &f.0.discovery.pictures;
    let mut summary = json!({"trail":[{"kind":"inspect"}]});
    crate::ask::trace::hints(
        &mut summary,
        &json!({"decisionAccess":{"images":true}}),
        &f.0,
    );
    assert!(summary["decisionImage"].is_null());
    let tool = Tool(
        Mode::Locate,
        Arc::new(Session {
            search: f.0.clone(),
            service: watch::decision_service(&f.1).unwrap().unwrap(),
            budget: Default::default(),
            decoder: test_image,
            resolve: watch::decision_service,
        }),
    );
    let listener = tokio::net::TcpListener::from_std({
        listener.set_nonblocking(true).unwrap();
        listener
    })
    .unwrap();
    let revoke = async {
        let (socket, _) = listener.accept().await.unwrap();
        socket.readable().await.unwrap();
        assert!(gate.sent());
        gate.lease().unwrap().stop.cancel();
        socket
    };
    let attempt = tool.execute(json!({"ids":[1,2],"questions":["red?"]}), context());
    let (out, _socket) = tokio::time::timeout(Duration::from_secs(3), async {
        tokio::join!(attempt, revoke)
    })
    .await
    .unwrap();
    assert!(matches!(out,Err(HostError(message)) if message==TEXT_ONLY));
    let mut summary = json!({});
    crate::ask::trace::hints(&mut summary, &json!({}), &f.0);
    assert_eq!(summary["decisionImage"], true);
    f.close()
}

#[tokio::test]
async fn revocation_after_first_image_stops_decoding_the_rest_of_the_batch() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    fn decode_count(path: &Path, lane: i64, at: i64, start: i64) -> Result<Vec<u8>, String> {
        CALLS.fetch_add(1, Ordering::Relaxed);
        test_image(path, lane, at, start)
    }
    let (send, path) = std::sync::mpsc::channel::<std::path::PathBuf>();
    let (endpoint, server) = loopback_with(vec![(200, vec!["yes"])], move || {
        revoke_images(&path.recv_timeout(Duration::from_secs(2)).unwrap()).unwrap();
    });
    let f = fixture(&endpoint, true);
    send.send(f.0.path.clone()).unwrap();
    f.seed();
    let tool = Tool(
        Mode::Locate,
        Arc::new(Session {
            search: f.0.clone(),
            service: watch::decision_service(&f.1).unwrap().unwrap(),
            budget: Default::default(),
            decoder: decode_count,
            resolve: watch::decision_service,
        }),
    );
    let out = tool
        .execute(json!({"ids":[1,2],"questions":["red?"]}), context())
        .await;
    assert_eq!(server.join().unwrap().len(), 1);
    assert!(matches!(out,Err(HostError(message)) if message==STALE));
    assert_eq!(CALLS.load(Ordering::Relaxed), 1);
    assert!(f.0.discovery.pictures.sent());
    f.close()
}
