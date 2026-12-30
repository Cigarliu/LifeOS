//! Invariant tests use the actual SQLite schema and Windows DPAPI where available.
use super::{
    tests::{db, frame, recognized},
    *,
};

#[test]
fn compatible_upgrade_restart_old_writer_and_retention() {
    let file = std::env::temp_dir().join(format!("lifeos-legacy-{}.db", std::process::id()));
    assert!(!file.exists());
    let mut db = Archive::open(&file).unwrap();
    for m in 0..2 {
        for t in [100, 4000, 9000] {
            frame(&mut db, m, t, t, None);
            db.annotate_ocr(m, t, &recognized("报错 RTK-42", vec![[5, 5, 90, 90]]), true)
                .unwrap();
        }
    }
    db.star(2, 4000, true).unwrap();
    // Strip only the 0.6 schema to replay the last 0.5.3 state.
    for stmt in [
        "DROP TRIGGER memory_add",
        "DROP TRIGGER memory_del",
        "DROP TRIGGER memory_change",
        "DROP TABLE memory_v1",
        "DROP TABLE memory_key",
        "DROP INDEX stars_by_time",
    ] {
        db.db.exec(stmt, &[]).unwrap();
    }
    drop(db);
    let read = |a: &Archive| {
        a.ask("rtk-42", "cod", -1, 0, 10_000, None, 20, || false)
            .unwrap()
    };
    let old = Archive::reader(&file).unwrap();
    assert_eq!(old.memory_state().unwrap()["enabled"], false);
    let reference = read(&old);
    assert_eq!(reference["items"].as_array().unwrap().len(), 6);
    assert_eq!(reference["items"][0]["marks"], json!([[1, 5, 5, 90, 90]]));
    drop(old);
    let db = Archive::open(&file).unwrap();
    assert_eq!(db.memory_state().unwrap()["pending"], true);
    assert_eq!(db.db.one("SELECT COUNT(*) FROM memory_v1", &[]).unwrap(), 0);
    assert_eq!(read(&db), reference);
    assert_eq!(db.backfill(2).unwrap(), 2);
    assert_eq!(read(&db), reference);
    drop(db);
    let mut db = Archive::open(&file).unwrap();
    assert_eq!(db.backfill(64).unwrap(), 4);
    assert_eq!(db.memory_state().unwrap()["pending"], false);
    assert_eq!(
        db.db
            .one("SELECT MIN(length(bits)) FROM memory_v1", &[])
            .unwrap(),
        32
    );
    assert_eq!(read(&db), reference);
    assert_eq!(db.stars().unwrap(), [(2, 4000)]);
    // A downgraded writer does not know about memory_v1.
    db.db
        .put(
            "INSERT OR REPLACE INTO words VALUES(0,100,?)",
            &[],
            &crypt("旧版替换".as_bytes(), true).unwrap(),
        )
        .unwrap();
    assert_eq!(db.memory_state().unwrap()["pending"], true);
    assert_eq!(db.search("替换", "all", &Value::Null).unwrap()[0][1], 100);
    assert_eq!(db.backfill(3).unwrap(), 1);
    assert_eq!(db.search("替换", "all", &Value::Null).unwrap()[0][1], 100);
    assert_eq!(read(&db)["items"].as_array().unwrap().len(), 5);
    assert_eq!(db.moment(0, 101).unwrap()["text"], "旧版替换");
    assert!(db.moment(0, 2100).is_err());
    db.erase(4000).unwrap();
    assert!(db.moment(1, 4000).is_err());
    assert_eq!(db.db.one("SELECT COUNT(*) FROM memory_v1", &[]).unwrap(), 2);
    db.erase(0).unwrap();
    assert_eq!(db.db.one("SELECT COUNT(*) FROM memory_v1", &[]).unwrap(), 0);
    assert_eq!(read(&db)["items"], json!([]));
    drop(db);
    std::fs::remove_file(file).unwrap();
}

#[test]
fn ui_and_agent_pages_cover_off_window_events_once() {
    let mut a = db();
    let long = format!("{} 故障 QZ-123 {}", "工单".repeat(30), "a".repeat(100));
    for n in 1..=64 {
        for m in 0..2 {
            let t = n * 12000;
            frame(&mut a, m, t, t, None);
            a.annotate(m, t, &long).unwrap();
        }
        a.star(2, n * 12000, true).unwrap();
    }
    for (q, f, total) in [("故障", "all", 128), ("", "star", 64), ("code", "all", 128)] {
        let mut keys = std::collections::HashSet::new();
        let mut cursor = None;
        loop {
            let page = a
                .find_page(q, f, &Value::Null, "", 0, i64::MAX, cursor, || false)
                .unwrap();
            for row in page["rows"].as_array().unwrap() {
                assert!(keys.insert((row[0].as_i64(), row[1].as_i64())));
                if q == "故障" {
                    assert_eq!(row[5], long);
                    assert_ne!(row[5], row[2]);
                }
            }
            cursor = serde_json::from_value(page["next"].clone()).unwrap();
            if cursor.is_none() {
                break;
            }
        }
        assert_eq!(keys.len(), total);
    }
    for q in ["", "障", "qz-1"] {
        let first = a
            .ask(q, "co", -1, 12_500, 24_000, None, 1, || false)
            .unwrap();
        assert_eq!(first["items"][0]["id"], "1:12000");
        let cursor = serde_json::from_value(first["next"].clone()).unwrap();
        let second = a
            .ask(q, "co", -1, 12_500, 24_000, cursor, 1, || false)
            .unwrap();
        assert_eq!(second["items"][0]["id"], "0:12000");
        assert!(second["next"].is_null());
    }
    assert_eq!(
        a.ask("障", "", 0, 0, i64::MAX, None, 1, || true).unwrap()["items"],
        json!([])
    );
    assert_eq!(
        a.ask("障", "other", 0, 0, i64::MAX, None, 1, || false)
            .unwrap()["items"],
        json!([])
    );
    assert!(a.ask("", "", 2, 0, i64::MAX, None, 1, || false).is_err());
}

#[test]
fn long_lived_screen_at_window_boundary_and_no_ocr() {
    let mut a = db();
    frame(&mut a, 0, 1, 1, None);
    a.extend(0, 1, 12_000_001).unwrap();
    a.db.exec(
        "WITH RECURSIVE x(t) AS (VALUES(1) UNION ALL SELECT t+2000 FROM x WHERE t<11998001)
               INSERT INTO frames SELECT 1,t,t+2000,t,1,128,96,1,1,X'00' FROM x",
        &[],
    )
    .unwrap();
    let start = a.timeline_at(1).unwrap();
    let mid = a.timeline_at(6_000_000).unwrap();
    let last = a.timeline().unwrap();
    for item in [&start, &mid, &last] {
        assert_eq!(item["times"][1].as_array().unwrap().len(), 1024);
        assert_eq!(item["times"][0], json!([1]));
        assert_eq!(item["runs"][0][0], item["windowStart"]);
        assert_eq!(item["runs"][0][1], item["windowEnd"]);
        assert_eq!(item["icons"]["Code"], "");
    }
    assert_eq!(start["hasEarlier"], false);
    assert_eq!(mid["hasEarlier"], true);
    assert_eq!(mid["hasLater"], true);
    assert_eq!(last["hasLater"], false);
    assert_eq!(a.moment(0, 500_000).unwrap()["text"], "");
    let hits = a
        .find_range("", "all", &Value::Null, "", 10_001_000, 10_002_000, || {
            false
        })
        .unwrap();
    assert_eq!(hits, json!([[1, 10_000_001, "", 1, []], [0, 1, "", 0, []]]));
}

// This measures metadata + candidate lookups, NOT a video or full OCR throughput test.
// Two displays, one frame/minute for 8 hours per day, one repeated OCR row
// every five minutes and one unique first-day OCR observation. The frame
// bytes are intentionally invalid so browsing must never decode any packet.
#[test]
#[ignore = "synthetic million-row archive, run release build with --ignored --nocapture"]
fn year_scale_memory_index() {
    use std::time::Instant;
    let mut a = Archive::open(Path::new("")).unwrap();
    let app = a.label("Code".into(), String::new).unwrap();
    let first = 1_700_000_000_000i64;
    let mut previous = 0;
    for years in [1, 3] {
        let days = 365 * years;
        let begin = first + 86_400_000 * previous;
        for m in 0..2 {
            a.db.exec("WITH RECURSIVE batches(d) AS (VALUES(?1) UNION ALL SELECT d+1 FROM batches WHERE d+1<?2),
                minutes(n) AS (VALUES(0) UNION ALL SELECT n+1 FROM minutes WHERE n<479),
                ticks(t) AS (SELECT ?3+86400000*d+60000*n FROM batches CROSS JOIN minutes)
                INSERT INTO frames SELECT ?4,t,t+60000,t,?5,1920,1080,1,1,x'00' FROM ticks",
                &[previous,days,first,m,app]).unwrap();
        }
        let common = "本地自动化 任务成功 42";
        a.annotate(0, begin, common).unwrap();
        a.db.exec(
            "INSERT INTO words SELECT m,t,(SELECT body FROM words WHERE m=0 AND t=?1)
            FROM frames INDEXED BY recent_idx WHERE t>=?1 AND (t-?1)%300000=0 AND (t<>?1 OR m<>0)",
            &[begin],
        )
        .unwrap();
        a.db.exec("UPDATE memory_v1 SET bits=(SELECT bits FROM memory_v1 WHERE m=0 AND t=?) WHERE bits IS NULL",&[begin]).unwrap();
        if years == 1 {
            a.annotate(0, first, "罕见的早期报错 QZX-9876543210")
                .unwrap();
        }
        let frames = a.db.one("SELECT COUNT(*) FROM frames", &[]).unwrap();
        let ocr = a.db.one("SELECT COUNT(*) FROM words", &[]).unwrap();
        assert_eq!(frames, 960 * days);
        assert_eq!(ocr, 192 * days);
        assert_eq!(a.memory_state().unwrap()["pending"], false);
        let now = Instant::now();
        let window = a.timeline().unwrap();
        let window_us = now.elapsed().as_micros();
        let bytes = serde_json::to_vec(&window).unwrap().len();
        assert!(bytes < 65_536);
        for m in 0..2 {
            assert_eq!(window["times"][m].as_array().unwrap().len(), 1024);
        }
        let ask = |q| {
            a.ask(q, "co", -1, first, i64::MAX, None, 5, || false)
                .unwrap()
        };
        let now = Instant::now();
        let rare = ask("早期报错 qzx-9876543210");
        let rare_us = now.elapsed().as_micros();
        assert_eq!(rare["items"].as_array().unwrap().len(), 1);
        assert_eq!(rare["items"][0]["t"], first);
        let now = Instant::now();
        assert_eq!(ask("不存在的长查询 zz-abcde")["items"], json!([]));
        let miss_us = now.elapsed().as_micros();
        let now = Instant::now();
        assert_eq!(ask(common)["items"].as_array().unwrap().len(), 5);
        let top_us = now.elapsed().as_micros();
        let now = Instant::now();
        assert_eq!(a.timeline_at(first).unwrap()["times"][0][0], first);
        let seek_us = now.elapsed().as_micros();
        println!(
            "Memory scale {}",
            json!({"years":years,"frames":frames,"ocr":ocr,"windowBytes":bytes,
            "openWindowUs":window_us,"rareUs":rare_us,"absentUs":miss_us,"commonUs":top_us,"seekUs":seek_us})
        );
        previous = days;
    }
}

#[test]
fn repair_index_or_fallback_to_original_text_and_never_guess_copy() {
    let mut db = db();
    for m in 0..2 {
        frame(&mut db, m, 9000, 9000, None);
        db.annotate(m, 9000, if m == 0 { "Code 17\nCode 18" } else { "other" })
            .unwrap();
    }
    db.star(2, 9200, true).unwrap();
    let query = |filter| {
        db.find_page("code", filter, &Value::Null, "Code", 0, 10000, None, || {
            false
        })
        .unwrap()["rows"]
            .clone()
    };
    let hit = query("text");
    assert_eq!(hit.as_array().unwrap().len(), 1);
    assert_eq!(hit[0][2], "Code 17");
    assert_eq!(hit[0][5], "");
    assert_eq!(query("textstar0")[0][0], 2);
    assert_eq!(query("textstar0")[0][3], 0);
    assert_eq!(query("textstar1"), json!([]));
    assert_eq!(query("star1")[0][3], 1);
    db.db.exec("DELETE FROM memory_v1 WHERE m=0", &[]).unwrap();
    assert_eq!(db.memory_state().unwrap()["pending"], true);
    assert_eq!(query("text"), hit);
    assert_eq!(db.backfill(1).unwrap(), 1);
    db.db.exec("UPDATE memory_v1 SET bits=X'00'", &[]).unwrap();
    assert_eq!(query("text"), hit);
    // Exact source text must reject an all-ones false positive.
    db.db
        .put("UPDATE memory_v1 SET bits=?", &[], &[255; 32])
        .unwrap();
    assert_eq!(query("text"), hit);
    db.db.exec("DELETE FROM memory_key", &[]).unwrap();
    assert_eq!(query("text"), hit);
}

#[test]
fn indexed_and_legacy_paths_have_identical_pages() {
    let mut a = db();
    let docs = [
        "Code 52",
        "Γειά πρόβλημα",
        "C# --max-model-len 55",
        "飞行 链路 E6 返航",
        "RTK 正常",
        "4G 中断",
        "E6 İID",
        "01.02.2026 错误 0x80004005",
        "RST",
    ];
    for n in 0..150 {
        for m in 0..2 {
            let t = 10_000 + n * 2000;
            frame(&mut a, m, t, t, None);
            a.annotate(m, t, docs[((n * 17 + m * 5) as usize) % docs.len()])
                .unwrap();
        }
    }
    let collect = |a: &Archive| {
        let mut out = vec![];
        for q in [
            "C#",
            "--max-model-len",
            "4G",
            "Γειά",
            "返",
            "E6",
            "id",
            "0x8000",
            "01.",
            "t",
            "链接",
            "飞行 链路",
            "不存在",
        ] {
            let mut cursor = None;
            loop {
                let page = a
                    .ask(q, "cod", -1, 11_000, 309_999, cursor, 13, || false)
                    .unwrap();
                cursor = serde_json::from_value(page["next"].clone()).unwrap();
                out.push(page);
                if cursor.is_none() {
                    break;
                }
            }
        }
        out
    };
    let indexed = collect(&a);
    a.memory = None;
    assert_eq!(indexed, collect(&a));
}

#[test]
fn mixed_app_ocr_and_bookmark_pages_match_unfiltered_originals() {
    let mut a = db();
    let terminal = a.label("Terminal".into(), String::new).unwrap();
    for n in 1..=110 {
        let t = n * 2000;
        for m in 0..2 {
            frame(&mut a, m, t, t, None);
            if (m + n) % 4 == 0 {
                a.db.exec(
                    "UPDATE frames SET app=? WHERE m=? AND t=?",
                    &[terminal, m, t],
                )
                .unwrap();
            }
            if (m + n) % 7 != 0 {
                let text = match (m + n) % 3 {
                    0 => "Terminal 构建完成",
                    1 => "终端已退出",
                    _ => "参数确认",
                };
                a.annotate_ocr(m, t, &recognized(text, vec![[20, 20, 1200, 300]]), true)
                    .unwrap();
            }
        }
        a.star(2, t + 10, true).unwrap();
    }
    let collect = |a: &Archive| {
        let mut pages = vec![];
        for filter in ["all", "0", "star", "star1", "textstar0"] {
            for q in ["terminal", "终端", "无匹配"] {
                let mut cursor = None;
                loop {
                    let result = a
                        .find_page(
                            q,
                            filter,
                            &json!(["Terminal"]),
                            "",
                            2500,
                            216_001,
                            cursor,
                            || false,
                        )
                        .unwrap();
                    cursor = serde_json::from_value(result["next"].clone()).unwrap();
                    pages.push(result);
                    if cursor.is_none() {
                        break;
                    }
                }
            }
        }
        pages
    };
    let expected = collect(&a);
    assert!(expected[0]["next"].is_array());
    // Null/invalid entries and entries below the backfill floor must fall
    // back to live OCR. A saturated filter must not admit an unrelated line.
    a.db.exec("UPDATE memory_v1 SET bits=NULL WHERE (t/2000)%5=0", &[])
        .unwrap();
    a.db.exec("UPDATE memory_v1 SET bits=x'00' WHERE (t/2000)%5=1", &[])
        .unwrap();
    a.db.put(
        "UPDATE memory_v1 SET bits=? WHERE (t/2000)%5=2",
        &[],
        &[255; 32],
    )
    .unwrap();
    a.db.exec("UPDATE memory_key SET floor0=120000", &[])
        .unwrap();
    a.db.exec(
        "UPDATE memory_v1 SET bits=zeroblob(32) WHERE m=0 AND t<120000",
        &[],
    )
    .unwrap();
    assert_eq!(expected, collect(&a));
    a.memory = None;
    assert_eq!(expected, collect(&a));
}

// G08 preflight isolates the storage layer. Measure UI debounce, thumbnails,
// real desktop OCR density and time to first openable frame on Windows.
#[test]
#[ignore = "release-mode 1/7/30 day storage preflight, no video or UI timing"]
fn history_sizes_g08() {
    use std::time::Instant;
    let mut a = Archive::open(Path::new("")).unwrap();
    let app = a.label("Code".into(), String::new).unwrap();
    let first = 1_720_000_000_000i64;
    let mut previous = 0;
    for days in [1, 7, 30] {
        let begin = first + 86_400_000 * previous;
        for m in 0..2 {
            a.db.exec("WITH RECURSIVE batches(d) AS (VALUES(?1) UNION ALL SELECT d+1 FROM batches WHERE d+1<?2),
                ticks(n) AS (VALUES(0) UNION ALL SELECT n+1 FROM ticks WHERE n<14399),
                times(t) AS (SELECT ?3+86400000*d+2000*n FROM batches CROSS JOIN ticks)
                INSERT INTO frames SELECT ?4,t,t+2000,t,?5,1920,1080,1,1,x'00' FROM times",
                &[previous,days,first,m,app]).unwrap();
        }
        let common = "本地成功";
        a.annotate(0, begin, common).unwrap();
        a.db.exec(
            "INSERT INTO words SELECT m,t,(SELECT body FROM words WHERE m=0 AND t=?1)
            FROM frames INDEXED BY recent_idx WHERE t>=?1 AND (t-?1)%60000=0 AND (t<>?1 OR m<>0)",
            &[begin],
        )
        .unwrap();
        a.db.exec("UPDATE memory_v1 SET bits=(SELECT bits FROM memory_v1 WHERE m=0 AND t=?) WHERE bits IS NULL",&[begin]).unwrap();
        if days == 1 {
            a.annotate(0, first, "罕见报错 0x80004005").unwrap();
        }
        let frames = a.db.one("SELECT COUNT(*) FROM frames", &[]).unwrap();
        let ocr = a.db.one("SELECT COUNT(*) FROM words", &[]).unwrap();
        assert_eq!(frames, 28800 * days);
        assert_eq!(ocr, 960 * days);
        let mut hits = vec![];
        let mut misses = vec![];
        let latest = first + 86_400_000 * (days - 1) + 479 * 60_000;
        let read = |q: &str, from, until| {
            a.ask(q, "code", -1, from, until, None, 5, || false)
                .unwrap()
        };
        let timer = Instant::now();
        assert_eq!(read("报错", first, i64::MAX)["items"][0]["t"], first);
        let initial = timer.elapsed().as_micros();
        for n in 0..10 {
            for (q, lo, hi, expected) in [
                (common, first, i64::MAX, latest),
                ("罕见报错", first, i64::MAX, first),
                ("成功", first, i64::MAX, latest),
                ("0x80004005", first, i64::MAX, first),
                (
                    "本地",
                    first + n * 60000,
                    first + (n + 1) * 60000,
                    first + n * 60000,
                ),
            ] {
                let timer = Instant::now();
                let found = read(q, lo, hi);
                hits.push(timer.elapsed().as_micros());
                assert_eq!(found["items"][0]["t"], expected);
            }
        }
        for n in 0..20 {
            let timer = Instant::now();
            assert_eq!(
                read(&format!("没有这条记录 NO-RESULT-{n}"), first, i64::MAX)["items"],
                json!([])
            );
            misses.push(timer.elapsed().as_micros());
        }
        hits.sort_unstable();
        misses.sort_unstable();
        println!(
            "G08 SQLite preflight {}",
            json!({"days":days,"frames":frames,"ocr":ocr,
            "firstQueryUs":initial,"hits":hits.len(),"misses":misses.len(),
            "hitP95Us":hits[47],"missP95Us":misses[18]})
        );
        previous = days;
    }
}
