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
        app: db.label("fixture".into(), String::new).unwrap(),
        size: (128, 96),
        hevc: false,
    };
    db.store(&sample, t, None, &[0, 0, 1, 101, 1]).unwrap();
    db.annotate(m, t, text).unwrap();
}

fn idle(watch: &mut Watch, db: &Archive, path: &Path, listener: &TcpListener, now: i64) {
    watch.started(now - 7000, 2);
    watch.tick(db, path, now);
    assert!(watch.flight.is_none());
    assert_eq!(listener.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
}

fn reply(listener: &TcpListener, visual: bool, verdict: &str) -> Value {
    let deadline = Instant::now() + Duration::from_secs(15);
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
    assert_eq!(
        headers.contains("typesafe-danger-zone-images: true"),
        visual
    );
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
        "answers": {"q1":{"type":"choice","choice":verdict}},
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
            Draft {
                title: "本地检查".into(),
                question: "是否出现指定标记？".into(),
                app: "fixture.exe".into(),
                cooldown_minutes: 1,
                evidence: None,
            },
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
    watch.started(now - 14_000, 2);
    frame(&mut db, 0, now - 10_000, "first-approved");
    frame(&mut db, 0, now - 8_000, "second-approved");
    frame(&mut db, 1, now - 8_000, "other-screen");
    watch.tick(&db, &path, now);
    assert!(watch.flight.is_some());
    let body = reply(&listener, false, "yes");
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
    let deadline = Instant::now() + Duration::from_secs(15);
    while watch.flight.is_some() {
        assert!(Instant::now() < deadline, "watch worker did not finish");
        std::thread::sleep(Duration::from_millis(5));
        watch.tick(&db, &path, now + 100);
    }
    let report = watch.command(&db, &json!({"action":"list"}), now + 200);
    let hits = report["watch"]["hits"].as_array().unwrap();
    assert_eq!(report["watch"]["checks"], 1);
    assert_eq!(Book::load(&db).unwrap().stats.per_display, [1, 0]);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0]["policy_id"], id);
    assert_eq!(hits[0]["unread"], true);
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
    assert_eq!(restored["watch"]["hits"][0]["unread"], false);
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

#[test]
fn failed_revocation_blocks_service_even_if_database_becomes_writable() {
    let db = Archive::open(Path::new(":memory:")).unwrap();
    let mut w = Watch::open(&db, 1000);
    w.book = super::super::tests::setup();
    w.book.service.ask = true;
    w.book.service.ask_images = true;
    w.book.service.memory_remote = true;
    w.book.store(&db).unwrap();
    assert!(w.ask_allowed());
    assert!(w.memory_service().is_some());
    db.db.exec("PRAGMA query_only=ON", &[]).unwrap();
    let v = w.command(&db, &json!({"action":"pause","id":1}), 2500);
    assert_eq!(v["error"], true);
    db.db.exec("PRAGMA query_only=OFF", &[]).unwrap();
    w.started(3000, 2);
    assert!(w.blocked);
    assert!(!w.ask_allowed());
    assert!(w.ask_access(&json!({})).is_null());
    assert!(w.memory_service().is_none());
    assert!(decision_service(&db).unwrap().is_some()); // stale on-disk grant
}

#[test]
fn sparse_ocr_does_not_burn_network_cooldown_and_full_erase_removes_counters() {
    let mut db = Archive::open(Path::new(":memory:")).unwrap();
    let mut w = Watch::open(&db, 1000);
    w.book = super::super::tests::setup();
    w.started(1000, 2);
    let app = db.label("Editor".into(), String::new).unwrap();
    for t in (2000..=16000).step_by(2000) {
        db.store(
            &Sample {
                m: 0,
                t,
                until: t + 2000,
                app,
                size: (128, 96),
                hevc: false,
            },
            t,
            None,
            &[0, 0, 1, 101, 1],
        )
        .unwrap();
        if t % 10000 == 0 {
            db.annotate(0, t, "old").unwrap();
        }
    }
    w.tick(&db, Path::new(":memory:"), 20080);
    assert!(w.flight.is_none());
    assert!(w.next.unwrap() < Instant::now() + Duration::from_secs(2));
    w.book.checks = 12;
    w.book.stats.batches = 5;
    w.book.policies.clear();
    w.book.store(&db).unwrap();
    w.forget(&db, 0).unwrap();
    assert_eq!(Book::load(&db).unwrap().checks, 0);
    assert_eq!(Book::load(&db).unwrap().stats.batches, 0);
}

#[cfg(windows)]
#[test]
fn shadow_unknown_reopens_only_the_granted_lane_as_two_real_jpegs() {
    use crate::native::integration::{idr, patch};
    use base64::{engine::general_purpose::STANDARD, Engine};
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let now = stamp.as_millis() as i64;
    let dir = TempDir(std::env::temp_dir().join(format!(
        "lifeos-shadow-vision-{}-{}",
        std::process::id(),
        stamp.as_nanos()
    )));
    std::fs::create_dir(&dir.0).unwrap();
    let path = dir.0.join("history.db");
    let mut db = Archive::open(&path).unwrap();
    let app = db.label("Editor".into(), String::new).unwrap();
    let t = now - 8000;
    for (m, at, bytes) in [(0, t, idr(36)), (0, t + 2000, patch(195)), (1, t, idr(126))] {
        db.store(
            &Sample {
                m,
                t: at,
                until: at + 2000,
                app,
                size: (128, 96),
                hevc: false,
            },
            t,
            None,
            &bytes,
        )
        .unwrap();
        db.annotate(m, at, if m == 0 { "visible" } else { "not-authorized" })
            .unwrap();
    }
    let decode = |lane, at| crate::vision::inspect_source(&path, lane, at, at, 960, None);
    let first = match decode(0, t) {
        Ok(v) => v,
        Err(e) => {
            #[link(name = "shlwapi")]
            extern "system" {
                fn IsOS(kind: u32) -> i32;
            }
            if unsafe { IsOS(29) } != 0 && (e.contains("0xC00D5212") || e.contains("0x80040154")) {
                eprintln!("::warning::No Windows Server AVC decoder. Verify shadow image requests on a Windows client.");
                return;
            }
            panic!("{e}")
        }
    };
    let second = decode(0, t + 2000).unwrap();
    assert_ne!(first, second);
    assert_ne!(first, decode(1, t).unwrap());
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let mut book = super::super::tests::setup();
    book.service.base = format!("http://{}/v1/systemone", listener.local_addr().unwrap());
    book.service.key = "synthetic-watch-key".into();
    book.policies[0].since = now - 12_000;
    let job = book
        .prepare(&db, 0, now, now - 12000, 0, None)
        .unwrap()
        .unwrap();
    let thread = std::thread::spawn(move || job.run(&path, &book.service, &AtomicBool::new(false)));
    let plain = reply(&listener, false, "unknown");
    assert!(plain.get("assets").is_none());
    let visual = reply(&listener, true, "yes");
    assert!(!visual.to_string().contains("not-authorized"));
    assert_eq!(visual["assets"].as_object().unwrap().len(), 2);
    for (i, expected) in [first, second].into_iter().enumerate() {
        let key = visual["state"]["帧"][i]["画面"].as_str().unwrap();
        assert_eq!(
            visual["assets"][key]["data_base64"],
            STANDARD.encode(expected)
        );
    }
    let result = thread.join().unwrap().unwrap();
    assert_eq!(result.answers, [(1, Some(true), true)]);
}

#[test]
fn staggered_ocr_does_not_starve_the_second_screen() {
    let mut db = Archive::open(Path::new(":memory:")).unwrap();
    let app = db.label("Editor".into(), String::new).unwrap();
    let mut w = Watch::default();
    w.book = super::super::tests::setup();
    w.started(1_000, 2);
    let mut due = 14_080;
    let mut counts = [0, 0];
    for t in (10_000..610_000).step_by(2000) {
        for m in 0..2 {
            db.store(
                &Sample {
                    m,
                    t,
                    until: t + 2000,
                    app,
                    size: (128, 96),
                    hevc: false,
                },
                t,
                None,
                &[0, 0, 1, 101, 1],
            )
            .unwrap();
            if t % 10_000 == m * 2_000 {
                db.annotate(m, t, "sample").unwrap();
            }
        }
        let now = t + 80;
        if now >= due {
            if let Some(job) = w.choose(&db, now).unwrap() {
                assert_eq!(job.times.last(), Some(&(t - 4000)));
                counts[job.lane] += 1;
                w.latest[job.lane] = *job.times.last().unwrap();
                due = now + 20_000;
            }
        }
    }
    assert!(counts.iter().all(|&n| n >= 10), "{counts:?}");
    assert!(counts.iter().sum::<i32>() <= 30);
    // When one display is idle the other must resume, and a single
    // monitor must never select stale second-screen data.
    w.lane = 1;
    w.priority_left = 5;
    for _ in 0..5 {
        assert!(w.choose(&db, 614_080).unwrap().is_none());
    }
    w.latest = [0; 2];
    assert_eq!(w.choose(&db, 604_080).unwrap().unwrap().lane, 0);
    w.started(1000, 1);
    assert!(w.choose(&db, 606_080).unwrap().is_none());
}

#[test]
fn unread_watermark_survives_restart_and_never_acknowledges_a_newer_hit() {
    let db = Archive::open(Path::new(":memory:")).unwrap();
    let mut book = Book::default();
    book.propose(super::super::tests::draft()).unwrap();
    let mut legacy =
        json!({"id":2,"policy_id":1,"at":2,"lane":0,"app":"editor","feedback":"","visual":false});
    let old: Hit = serde_json::from_value(legacy.clone()).unwrap();
    assert!(!old.unread);
    for id in 2..=5 {
        legacy["unread"] = true.into();
        legacy["id"] = id.into();
        legacy["at"] = id.into();
        book.hits
            .insert(0, serde_json::from_value(legacy.clone()).unwrap());
    }
    book.next = 5;
    book.store(&db).unwrap();
    let mut w = Watch::open(&db, 100);
    assert_eq!(w.unread(), 4);
    let result = w.command(&db, &json!({"action":"read","id":3}), 100);
    assert_eq!(result["watch"]["hits"][2]["unread"], false);
    assert_eq!(w.unread(), 3);
    let result = w.command(&db, &json!({"action":"readAll","id":6}), 100);
    assert_eq!(result["error"], true);
    assert_eq!(w.unread(), 3);
    w.command(&db, &json!({"action":"readAll","id":4}), 100);
    let mut w = Watch::open(&db, 100);
    assert_eq!(w.unread(), 1);
    assert_eq!(w.head(), (5, 4));
    w.forget(&db, 5).unwrap();
    assert_eq!(w.unread(), 0);
}
