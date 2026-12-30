use super::*;
use crate::watch::provider::tests::local_reply;
use serde_json::Value;

#[tokio::test]
#[ignore = "explicit opt-in only: sends synthetic text and colours to the selected service"]
async fn live_synthetic_decisions() {
    let endpoint = std::env::var("LIFEOS_DECISION_ENDPOINT").expect("missing endpoint");
    let model = std::env::var("LIFEOS_DECISION_MODEL").expect("missing model");
    let key = std::env::var("LIFEOS_DECISION_KEY").unwrap_or_default();
    let service = Jev::new(&endpoint, &model, &key).expect("invalid decision settings");
    let stop = CancellationToken::new();
    let mut passed = true;
    for (kind, text, image, expected) in [
        ("text", Some("任务状态：已完成"), None, [true, false]),
        (
            "text-control",
            Some("任务状态：仍在运行"),
            None,
            [false, true],
        ),
        (
            "image",
            None,
            Some(include_bytes!("../probe.jpg").as_slice()),
            [true, false],
        ),
        (
            "image-control",
            None,
            Some(include_bytes!("blue.jpg").as_slice()),
            [false, true],
        ),
    ] {
        let q = if image.is_some() {
            ["图片的主要颜色是红色吗？", "图片的主要颜色是蓝色吗？"]
        } else {
            ["任务是否已完成？", "任务是否仍在运行？"]
        };
        let results = service
            .classify_frame("Test", text, image, &q, &stop)
            .await
            .expect("decision test failed");
        println!("{kind}: {results:?}");
        passed &= choices(results) == expected.map(Some);
    }
    assert!(passed, "synthetic recognition mismatch");
}

#[tokio::test]
async fn classifies_in_request_order_without_using_scores_or_free_text() {
    let official = Jev::new(DEFAULT_ENDPOINT, DEFAULT_MODEL, "synthetic-example-key").unwrap();
    assert_eq!(official.confidence_meaning(), "distribution_shape");
    for (model, meaning) in [
        (DEFAULT_MODEL, "unspecified"),
        ("jev-latest", "unspecified"),
        ("LiquidAI/d1-2B", "selected_probability"),
        ("other", "unspecified"),
    ] {
        let reply = json!({"answers":{
            "q2":{"type":"choice","choice":"unknown","confidence":1.0,"text":"injected"},
            "q1":{"type":"choice","choice":"no","confidence":0.01,"probabilities":{"yes":0.99}},
            "q3":{"type":"choice","choice":"yes","confidence":-1.0}
        }});
        let (endpoint, capture) = local_reply(false, reply);
        let service = Jev::new(&endpoint, model, "").unwrap();
        let answers = service
            .classify(
                "Test",
                "一段文字",
                &["问题一", "问题二", "问题三"],
                &Default::default(),
            )
            .await
            .unwrap();
        let (_, body) = capture.join().unwrap();
        assert_eq!(body["questions"].as_object().unwrap().len(), 3);
        assert_eq!(body["state"]["帧"].as_array().unwrap().len(), 1);
        assert!(body.get("assets").is_none());
        assert_eq!(
            answers[0],
            Judgment {
                choice: Some(false),
                confidence: Some(0.01),
                meaning
            }
        );
        assert_eq!(
            answers[1],
            Judgment {
                choice: None,
                confidence: Some(1.0),
                meaning
            }
        );
        assert_eq!(
            answers[2],
            Judgment {
                choice: Some(true),
                confidence: None,
                meaning
            }
        );
    }
}

fn probe_reply(a: &str, b: &str) -> Value {
    json!({"answers":{"q1":{"type":"choice","choice":a},"q2":{"type":"choice","choice":b}}})
}

#[tokio::test]
async fn probe_requires_correct_opposite_answers_and_never_sends_extra_context() {
    for (a, b, expected) in [
        ("yes", "no", true),
        ("yes", "yes", false),
        ("unknown", "no", false),
    ] {
        let (endpoint, capture) = local_reply(false, probe_reply(a, b));
        let service = Jev::new(&endpoint, "d1-2b", "").unwrap();
        assert_eq!(
            service.probe(false, &Default::default()).await.is_ok(),
            expected
        );
        let (headers, body) = capture.join().unwrap();
        assert!(!headers.contains("typesafe-danger-zone-images"));
        assert_eq!(body["state"]["帧"][0]["文字摘录"], "任务状态：已完成");
        assert!(body.get("assets").is_none());
    }
}

#[tokio::test]
async fn rate_limit_pauses_new_calls_and_cancellation_aborts_a_stalled_read() {
    use crate::watch::provider::tests::server;
    use std::io::Write;
    let (service, request) = server(|socket| {
        write!(
            socket,
            "HTTP/1.1 429 Too Many Requests\r\nContent-Length: 7\r\n\r\nprivate"
        )
        .unwrap();
    });
    let active = CancellationToken::new();
    for _ in 0..2 {
        let result = service.classify("app", "text", &["ok?"], &active).await;
        assert_eq!(result, Err(RATE_LIMIT.into()));
    }
    request.join().unwrap();
    let cancel = active.clone();
    let (resume, hold) = std::sync::mpsc::channel();
    let (service, request) = server(move |socket| {
        write!(socket, "HTTP/1.1 200 OK\r\nContent-Length: 999\r\n\r\n{{").unwrap();
        cancel.cancel();
        hold.recv_timeout(Duration::from_secs(3)).unwrap();
    });
    let result = service.classify("app", "text", &["ok?"], &active).await;
    assert_eq!(result, Err(CANCELLED.into()));
    resume.send(()).unwrap();
    request.join().unwrap();
    assert_eq!(service.probe(true, &active).await, Err(CANCELLED.into()));
}

#[tokio::test]
#[ignore = "explicit opt-in only: run the settings text and synthetic image probe"]
async fn live_synthetic_probe() {
    let endpoint = std::env::var("LIFEOS_DECISION_ENDPOINT").expect("missing endpoint");
    let model = std::env::var("LIFEOS_DECISION_MODEL").expect("missing model");
    let key = std::env::var("LIFEOS_DECISION_KEY").unwrap_or_default();
    let client = Jev::new(&endpoint, &model, &key).expect("invalid decision settings");
    let result = client
        .probe(true, &Default::default())
        .await
        .expect("probe failed");
    assert!(result.chars().count() <= 32);
    println!("{result}");
}
