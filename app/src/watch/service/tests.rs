//! Exercise the production scheduler, archive reader and System One client.
//! Tests use a new temporary database and a loopback-only, synthetic service.
use super::*;
use crate::archive::Sample;
use std::{
    io::{BufRead, BufReader, ErrorKind, Read, Write},
    net::TcpListener,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

struct TempDir(PathBuf);
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn frame(db: &mut Archive, m: i64, t: i64, text: &str) {
    let sample = Sample {
        m,
        t,
        until: t + 2000,
        app: db.label("fixture.exe".into(), String::new).unwrap(),
        size: (128, 96),
        hevc: false,
    };
    db.store(&sample, t, None, &[0, 0, 1, 101, 1]).unwrap();
    db.annotate(m, t, text).unwrap();
}

fn idle(watch: &mut Watch, db: &Archive, path: &Path, listener: &TcpListener, now: i64) {
    watch.started(now - 7000);
    watch.tick(db, path, now);
    assert!(watch.flight.is_none());
    assert_eq!(listener.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
}

fn reply(listener: &TcpListener) -> Value {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut socket = loop {
        match listener.accept() {
            Ok((socket, _)) => break socket,
            Err(e) if e.kind() == ErrorKind::WouldBlock && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(e) => panic!("watch worker did not connect to loopback fixture: {e}"),
        }
    };
    socket.set_nonblocking(false).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut reader = BufReader::new(&mut socket);
    let mut headers = String::new();
    while !headers.ends_with("\r\n\r\n") {
        assert!(reader.read_line(&mut headers).unwrap() > 0);
    }
    let headers = headers.to_ascii_lowercase();
    assert!(headers.starts_with("post /v1/systemone "));
    assert!(headers.contains("authorization: bearer synthetic-watch-key\r\n"));
    assert!(!headers.contains("typesafe-danger-zone-images"));
    let len = headers
        .lines()
        .find_map(|s| s.strip_prefix("content-length: "))
        .unwrap()
        .parse()
        .unwrap();
    let mut bytes = vec![0; len];
    reader.read_exact(&mut bytes).unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    let response = json!({
        "answers": {"q1":{"type":"choice","choice":"yes"}},
        "metadata":"raw-reply-must-not-persist"
    })
    .to_string();
    write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}", response.len()).unwrap();
    body
}

#[test]
fn only_approved_frames_reach_worker_and_feedback_survives_reopen() {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let now = stamp.as_millis() as i64;
    let path = std::env::temp_dir().join(format!(
        "lifeos-watch-{}-{}",
        std::process::id(),
        stamp.as_nanos()
    ));
    std::fs::create_dir(&path).unwrap();
    let dir = TempDir(path);
    let path = dir.0.join("history.db");
    let mut db = Archive::open(&path).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let endpoint = format!("http://{}/v1/systemone", listener.local_addr().unwrap());
    let mut watch = Watch::open(&db, now - 40_000);
    frame(&mut db, 0, now - 36_000, "before-approval");
    idle(&mut watch, &db, &path, &listener, now - 30_000);

    watch
        .propose(
            &db,
            json!({
                "title":"本地检查","question":"是否出现指定标记？",
                "app":"fixture.exe","cooldown_minutes":1
            }),
        )
        .unwrap();
    let saved = watch.command(
        &db,
        &json!({
            "action":"save","base":endpoint,"model":provider::DEFAULT_MODEL,
            "key":"synthetic-watch-key","allowText":true,"allowImages":false
        }),
        now - 25_000,
    );
    assert!(!saved.to_string().contains("synthetic-watch-key"));
    assert_eq!(saved["watch"]["policies"][0]["state"], "draft");
    let id = saved["watch"]["policies"][0]["id"].as_u64().unwrap();
    frame(&mut db, 0, now - 23_000, "draft-only");
    idle(&mut watch, &db, &path, &listener, now - 17_000);

    let enabled = watch.command(
        &db,
        &json!({"action":"enable","id":id,"images":false}),
        now - 15_000,
    );
    assert_eq!(enabled["watch"]["policies"][0]["state"], "enabled");
    watch.started(now - 14_000);
    frame(&mut db, 0, now - 10_000, "first-approved");
    frame(&mut db, 0, now - 8_000, "second-approved");
    frame(&mut db, 1, now - 8_000, "other-screen");
    watch.tick(&db, &path, now);
    assert!(watch.flight.is_some());
    let body = reply(&listener);
    assert!(body.get("assets").is_none());
    assert_eq!(body["questions"].as_object().unwrap().len(), 1);
    assert!(body["questions"]["q1"]["instructions"]
        .as_str()
        .unwrap()
        .contains("是否出现指定标记？"));
    let data = body.to_string();
    assert!(data.find("first-approved").unwrap() < data.find("second-approved").unwrap());
    for excluded in [
        "before-approval",
        "draft-only",
        "other-screen",
        "synthetic-watch-key",
    ] {
        assert!(!data.contains(excluded));
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while watch.flight.is_some() {
        assert!(Instant::now() < deadline, "watch worker did not finish");
        std::thread::sleep(Duration::from_millis(5));
        watch.tick(&db, &path, now + 100);
    }
    let report = watch.command(&db, &json!({"action":"list"}), now + 200);
    let hits = report["watch"]["hits"].as_array().unwrap();
    assert_eq!(report["watch"]["checks"], 1);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0]["policy_id"], id);
    assert_eq!(hits[0]["at"], now - 8_000);
    assert_eq!(hits[0]["lane"], 0);
    let hit = hits[0]["id"].as_u64().unwrap();
    let marked = watch.command(
        &db,
        &json!({"action":"feedback","id":hit,"feedback":"incorrect"}),
        now + 300,
    );
    assert_eq!(marked["watch"]["hits"][0]["feedback"], "incorrect");
    let stored = String::from_utf8(db.watch_read().unwrap().unwrap()).unwrap();
    for excluded in [
        "first-approved",
        "second-approved",
        "raw-reply-must-not-persist",
    ] {
        assert!(!stored.contains(excluded));
        assert!(!report.to_string().contains(excluded));
    }
    drop(watch);
    drop(db);
    let mut db = Archive::open(&path).unwrap();
    let mut watch = Watch::open(&db, now + 400);
    let restored = watch.command(&db, &json!({"action":"list"}), now + 500);
    assert_eq!(restored["watch"]["hits"][0]["id"], hit);
    assert_eq!(restored["watch"]["hits"][0]["feedback"], "incorrect");
    assert!(!restored.to_string().contains("synthetic-watch-key"));
    let paused = watch.command(&db, &json!({"action":"pause","id":id}), now + 600);
    assert_eq!(paused["watch"]["policies"][0]["state"], "paused");
    frame(&mut db, 0, now + 65_000, "after-pause");
    idle(&mut watch, &db, &path, &listener, now + 71_000);

    // Expiry on the next startup must remove stored results even if no new
    // job runs and the user never opens the review panel again.
    drop(watch);
    let expired = Watch::open(&db, now + 7 * DAY);
    assert!(!expired.blocked);
    assert!(Book::load(&db).unwrap().hits.is_empty());
}
