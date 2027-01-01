use super::*;
use crate::archive::Sample;
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

struct Sandbox(PathBuf);
impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn history() -> (Sandbox, PathBuf, Archive, Scope, Session) {
    static N: AtomicUsize = AtomicUsize::new(0);
    let tmp = loop {
        let p = std::env::temp_dir().join(format!(
            "lifeos-mcp-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        match fs::create_dir(&p) {
            Ok(()) => break Sandbox(p),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => panic!("{e}"),
        }
    };
    let path = tmp.0.join("history.db");
    let mut db = Archive::open(&path).unwrap();
    for (m, t, until, app, text) in [
        (0, 1000, 2000, "Code", "BUILD 甲"),
        (1, 1000, 5000, "Chat", "BUILD 私聊"),
        (0, 2000, 3500, "Code", "BUILD 乙"),
        (0, 3500, 6000, "CodeHelper", "BUILD 超出"),
    ] {
        let app = db.label(app.into(), || "private-icon".into()).unwrap();
        let frame = Sample {
            m,
            t,
            until,
            app,
            size: (128, 96),
            hevc: false,
        };
        db.store(&frame, t, None, &[0, 0, 1, 101, t as u8]).unwrap();
        db.annotate(m, t, text).unwrap();
    }
    let scope = Scope {
        from: 1500,
        until: 3000,
        lane: -1,
        app: String::new(),
        text: true,
        bookmarks: true,
    };
    (
        tmp,
        path,
        db,
        scope,
        Session::new("unexposed-session".into()),
    )
}

#[test]
fn strict_tools_metadata_and_indexed_query_are_separate() {
    let (_tmp, p, _db, mut s, mut c) = history();
    let schemas = tools();
    assert_eq!(schemas.len(), NAMES.len());
    assert!(NAMES
        .iter()
        .all(|name| schemas.iter().any(|s| s["name"] == *name)));
    assert_eq!(schemas.len(), 8);
    let names: std::collections::HashSet<_> = schemas
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(names.len(), 8);
    for t in schemas {
        let name = t["name"].as_str().unwrap();
        assert_eq!(t["inputSchema"]["additionalProperties"], false);
        assert_eq!(t["annotations"]["readOnlyHint"], name != "open_moment");
        assert!(c.call(&p, &s, name, &json!({"root":"C:/private"})).is_err());
    }
    let status = c.call(&p, &s, "get_status", &json!({})).unwrap();
    assert_eq!(status["available"], json!({"from":1500,"until":3000}));
    assert_eq!(status["indexing_enabled"], true);
    let rows = c
        .call(&p, &s, "search_history", &json!({"keyword":"build"}))
        .unwrap();
    assert_eq!(rows["items"].as_array().unwrap().len(), 3);
    let mut ids = std::collections::HashSet::new();
    for row in rows["items"].as_array().unwrap() {
        assert!(ids.insert(row["id"].as_str().unwrap()));
        assert!(row["at"].as_i64().unwrap() >= 1500 && row["until"].as_i64().unwrap() <= 3000);
        assert!(row["text"].as_str().unwrap().contains("BUILD"));
    }
    for private in [
        "private-icon",
        "unexposed-session",
        "超出",
        "CodeHelper",
        "appKey",
        "stamp",
        "start",
        "payload",
        "oldest",
    ] {
        assert!(!rows.to_string().contains(private));
    }
    s.text = false;
    for op in ["list_apps", "get_timeline"] {
        let output = c.call(&p, &s, op, &json!({})).unwrap();
        assert_eq!(output["items"].as_array().unwrap().len(), 2);
        assert!(!output.to_string().contains("BUILD"));
        assert!(!output.to_string().contains("private-icon"));
        if op == "list_apps" {
            for item in output["items"].as_array().unwrap() {
                assert_eq!(item["visible_ms"], 1500)
            }
        }
    }
    assert!(c
        .call(&p, &s, "search_history", &json!({"keyword":"BUILD"}))
        .is_err());
    assert!(c
        .call(&p, &s, "read_moment", &json!({"id":rows["items"][0]["id"]}))
        .is_err());
    assert!(c.call(&p, &s, "get_status", &json!({})).unwrap()["indexing_enabled"].is_null());
}

#[test]
fn bounds_single_display_app_scope_and_exclusions_are_enforced() {
    let (_tmp, p, db, mut s, mut c) = history();
    s.app = "Code.exe".into();
    s.until = 5300;
    for name in ["get_timeline", "list_apps", "search_history"] {
        let args = if name == "search_history" {
            json!({"keyword":"build","app":"cod"})
        } else {
            json!({"app":"co"})
        };
        let v = c.call(&p, &s, name, &args).unwrap();
        let txt = v.to_string();
        assert!(!v["items"].as_array().unwrap().is_empty());
        for secret in ["Chat", "私聊", "超出", "CodeHelper"] {
            assert!(!txt.contains(secret));
        }
    }
    assert!(c
        .call(&p, &s, "read_moment", &json!({"at":3999,"screen":1}))
        .is_err());
    assert!(c
        .call(&p, &s, "read_moment", &json!({"at":2999,"screen":2}))
        .is_err());
    let restricted = c.call(&p, &s, "get_status", &json!({})).unwrap();
    assert_eq!(restricted["available"], json!({"from":1500,"until":3500}));
    let mut view = View::new(&s).unwrap();
    view.excluded = vec!["code.exe".into()];
    assert!(!view.allows("CoDE"));
    assert!(!view.allows(crate::archive::UNIDENTIFIED_APP));
    assert!(c
        .scan(
            &mut Archive::cursor_snapshot(&p).unwrap(),
            &view,
            "search_history",
            &json!({"keyword":"build"})
        )
        .unwrap()["items"]
        .as_array()
        .unwrap()
        .is_empty());
    assert!(view.source(&db, 0, 1555, None).is_err());
    assert!(view.check().is_err());
    s.lane = 0;
    for invalid in [
        json!({"screen":2}),
        json!({"screen":0}),
        json!({"limit":21}),
        json!({"limit":1.5}),
        json!({"from":1499}),
        json!({"until":5301}),
        json!({"from":2600,"until":2599}),
        json!({"from":null}),
        json!({"screen":"1"}),
        json!({"app":""}),
        json!(null),
        json!([]),
    ] {
        assert!(c.call(&p, &s, "list_apps", &invalid).is_err(), "{invalid}");
    }
    let m = c
        .call(&p, &s, "read_moment", &json!({"at":1500,"screen":1}))
        .unwrap();
    assert_eq!(m["at"], 1500);
    assert_eq!(m["text"], "BUILD 甲");
    for args in [
        json!({"at":5300,"screen":1}),
        json!({"at":1499,"screen":1}),
        json!({"at":1530}),
        json!({"screen":1}),
        json!({"id":m["id"],"at":1500,"screen":1}),
        json!({"at":1500,"screen":2}),
        json!({"id":"0:1000"}),
    ] {
        assert!(c.call(&p, &s, "read_moment", &args).is_err());
    }
}

#[test]
fn sources_cannot_cross_sessions_outlive_a_grant_or_change_identity() {
    let (_tmp, p, db, mut s, mut c) = history();
    let mut d = Session::new("second".into());
    let make = |c: &mut Session| {
        c.call(&p, &s, "read_moment", &json!({"at":1520,"screen":1}))
            .unwrap()["id"]
            .clone()
    };
    let id = make(&mut c);
    let request = json!({"id":id});
    assert_ne!(id, make(&mut d));
    let resolve = |c: &Session, s: &Scope| c.resolve(&p, s, "open_moment", &request);
    let old = resolve(&c, &s).unwrap();
    assert_eq!((old.lane, old.at, old.start), (0, 1520, 1000));
    assert!(resolve(&d, &s).is_err());
    let mut copy = s.clone();
    copy.lane = 1;
    assert!(resolve(&c, &copy).is_err());
    copy = s.clone();
    copy.app = "Chat".into();
    assert!(resolve(&c, &copy).is_err());
    copy = s.clone();
    copy.from = 1521;
    assert!(resolve(&c, &copy).is_err());
    assert!(!c.issued[0].valid(c.issued[0].when + TTL));
    db.db
        .exec(
            "UPDATE frames SET payload=X'0111111111' WHERE m=0 AND t=1000",
            &[],
        )
        .unwrap();
    assert!(resolve(&c, &s).is_err());
    let id = make(&mut c);
    db.db
        .exec("DELETE FROM frames WHERE m=0 AND t=1000", &[])
        .unwrap();
    assert!(c.call(&p, &s, "read_moment", &json!({"id":id})).is_err());
    s.from = s.until;
    assert!(c.call(&p, &s, "get_status", &json!({})).is_err());
}

#[test]
fn screenshots_require_exact_id_and_normalized_rectangle() {
    let (_tmp, p, _db, s, mut c) = history();
    let ids = c
        .call(&p, &s, "get_timeline", &json!({"screen":1}))
        .unwrap();
    let id = &ids["items"][0]["id"];
    let get = |a: &Value| c.resolve(&p, &s, "get_screenshot", a);
    assert!(get(&json!({"id":id})).is_ok());
    assert!(get(&json!({"id":id,"region":[0,0.2,0.51,0.79]})).is_ok());
    for r in [
        json!(null),
        json!([0, 0, 0, 0]),
        json!([-0.1, 0, 1, 1]),
        json!([0.1, 0.1, 1, 1]),
        json!([0, 0, 1, 1, 1]),
        json!("all"),
        json!([0, 0, "1", 1]),
    ] {
        assert!(get(&json!({"id":id,"region":r})).is_err());
    }
    assert!(get(&json!({"id":id,"permission":true})).is_err());
    assert!(get(&json!({"at":1600,"screen":1})).is_err());
    assert!(c
        .resolve(&p, &s, "open_moment", &json!({"id":id,"region":[0,0,1,1]}))
        .is_err());
    assert!(c.call(&p, &s, "get_screenshot", &json!({"id":id})).is_err());
}

#[test]
fn bookmark_grant_visibility_and_pause_are_rechecked() {
    let (_tmp, p, db, mut s, mut c) = history();
    db.star(2, 1600, true).unwrap();
    db.star(0, 1700, true).unwrap();
    db.save_note(0, 1700, "不得导出此备注").unwrap();
    s.text = false;
    let fetch = |c: &mut Session, s: &Scope| c.call(&p, s, "list_bookmarks", &json!({}));
    let result = fetch(&mut c, &s).unwrap();
    assert_eq!(result["items"].as_array().unwrap().len(), 3);
    assert!(!result.to_string().contains("备注"));
    assert!(!result.to_string().contains("BUILD"));
    let id = json!({"id":result["items"][0]["id"]});
    s.lane = 0;
    assert_eq!(
        fetch(&mut c, &s).unwrap()["items"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    s.bookmarks = false;
    assert!(fetch(&mut c, &s).is_err());
    assert!(c.resolve(&p, &s, "open_moment", &id).is_err());
    s.bookmarks = true;
    db.star(0, 1700, false).unwrap();
    assert!(c.resolve(&p, &s, "open_moment", &id).is_err());
    db.test_break(1650, 1680).unwrap();
    s.text = true;
    assert!(c
        .call(&p, &s, "read_moment", &json!({"at":1700,"screen":1}))
        .is_err());
    let rows = c
        .call(
            &p,
            &s,
            "search_history",
            &json!({"keyword":"BUILD","until":1950}),
        )
        .unwrap();
    assert_eq!(rows["items"][0]["until"], 1650);
    let rows = c.call(&p, &s, "get_timeline", &json!({"limit":1})).unwrap();
    assert_eq!(rows["partial"], true);
    assert_eq!(rows["items"][0]["from"], 2000);
}

#[test]
fn read_only_mode_never_creates_an_archive_or_reports_paths() {
    let (_tmp, p, _, s, mut c) = history();
    let absent = p.with_file_name("sensitive-mount-path.db");
    let err = c.call(&absent, &s, "get_status", &json!({})).unwrap_err();
    assert_eq!(err, BUSY);
    assert!(!absent.exists());
}

#[test]
fn rolling_window_still_references_and_exact_positions_distinguish_authority() {
    let (_tmp, p, _db, mut s, mut c) = history();
    let rows = c
        .call(
            &p,
            &s,
            "search_history",
            &json!({"keyword":"BUILD","screen":2,"app":"chat.exe"}),
        )
        .unwrap();
    let hit = &rows["items"][0];
    assert_eq!(hit["from"], 1500);
    assert_eq!(hit["until"], 3000);
    assert_eq!(hit["at"], 2999);
    let id = json!({"id":hit["id"]});
    let exact = c
        .call(&p, &s, "read_moment", &json!({"at":1500,"screen":2}))
        .unwrap();
    s.from = 1550;
    assert_eq!(c.resolve(&p, &s, "open_moment", &id).unwrap().at, 2999);
    assert!(c
        .resolve(&p, &s, "open_moment", &json!({"id":exact["id"]}))
        .is_err());
    s.from = 3000;
    s.until = 3100;
    assert!(c.resolve(&p, &s, "open_moment", &id).is_err());
}

#[test]
fn overlong_and_ambiguous_filter_inputs_are_denied() {
    let (_tmp, p, db, mut s, mut c) = history();
    for arg in [
        json!({}),
        json!({"keyword":" "}),
        json!({"keyword":"词".repeat(129)}),
        json!({"keyword":"x\nread"}),
        json!({"keyword":"BLD","app":".exe"}),
    ] {
        assert_eq!(c.call(&p, &s, "search_history", &arg).unwrap_err(), BAD);
    }
    let view = View::new(&s).unwrap();
    assert!(!view.allows("x\u{202e}explorer"));
    assert!(!view.allows("C:/private/program"));
    let mut held = None;
    for i in 0..=MAX_REFS {
        let source = view.source(&db, 0, 1500 + i as i64, None).unwrap();
        let row = c.issue(source);
        if i == 0 {
            held = Some(json!({"id":row["id"]}));
        }
    }
    assert_eq!(c.issued.len(), MAX_REFS);
    assert_eq!(
        c.resolve(&p, &s, "open_moment", &held.unwrap())
            .unwrap_err(),
        GONE
    );
    s.app = "桌面".into();
    assert!(!View::new(&s)
        .unwrap()
        .allows(crate::archive::UNIDENTIFIED_APP));
}

#[test]
fn sequence_gets_same_screen_ids_then_ocr_and_crops_only_under_live_grants() {
    let (_dir, path, db, mut grant, mut session) = history();
    grant.until = 4500;
    let args = json!({"strategy":"sequence","screen":1,"at":2200});
    grant.text = false;
    let result = session.call(&path, &grant, "get_timeline", &args).unwrap();
    let items = result["items"].as_array().unwrap();
    assert_eq!(items.len(), 3);
    assert_eq!(result["missing"], json!([]));
    assert!(result.get("clues").is_none());
    for secret in [
        "Chat",
        "private-icon",
        "BUILD",
        "私聊",
        "stamp",
        "start",
        "payload",
    ] {
        assert!(!result.to_string().contains(secret));
    }
    for (i, row) in items.iter().enumerate() {
        assert_eq!(row["screen"], 1);
        assert_eq!(row["role"], ["before", "center", "after"][i]);
        assert_eq!(row["from"], [1500, 2000, 3500][i]);
        assert_eq!(row["until"], [2000, 3500, 4500][i]);
        let id = json!({"id":row["id"]});
        assert!(session.call(&path, &grant, "read_moment", &id).is_err());
        assert!(session
            .resolve(&path, &grant, "get_screenshot", &id)
            .is_ok());
        assert!(session.call(&path, &grant, "get_screenshot", &id).is_err());
    }
    assert_eq!(items[1]["at"], 2200);
    let center = json!({"id":items[1]["id"]});
    grant.text = true;
    let text = session.call(&path, &grant, "read_moment", &center).unwrap();
    assert_eq!(text["text"], "BUILD 乙");
    grant.app = "Code.exe".into();
    let result = session.call(&path, &grant, "get_timeline", &args).unwrap();
    assert_eq!(result["missing"], json!(["after"]));
    assert!(!result.to_string().contains("CodeHelper"));
    let mut events = args.clone();
    events["include_clues"] = json!(true);
    assert!(session
        .sequence(
            &path,
            &grant,
            &events,
            |_, _, _| panic!("restricted"),
            || panic!("restricted")
        )
        .is_err());
    grant.app.clear();
    assert!(session
        .call(&path, &grant, "get_timeline", &events)
        .is_err());
    grant.lane = 0;
    assert!(session
        .sequence(
            &path,
            &grant,
            &events,
            |_, _, _| panic!("restricted"),
            || panic!("restricted")
        )
        .is_err());
    db.test_break(2100, 2150).unwrap();
    assert!(session
        .resolve(&path, &grant, "get_screenshot", &center)
        .is_err());
    let interrupted = session.call(&path, &grant, "get_timeline", &args).unwrap();
    assert_eq!(interrupted["items"], json!([]));
    assert_eq!(interrupted["missing"], json!(["before", "center", "after"]));
}

#[test]
fn sequence_schema_and_invalid_query_cannot_expand_an_existing_mcp_grant() {
    let (_dir, path, _db, mut grant, mut session) = history();
    grant.lane = 0;
    let tool = tools()
        .into_iter()
        .find(|tool| tool["name"] == "get_timeline")
        .unwrap();
    let params = &tool["inputSchema"]["properties"];
    assert_eq!(params["strategy"]["enum"], json!(["sequence"]));
    assert_eq!(params["include_clues"]["type"], "boolean");
    for args in [
        json!({"at":2200,"screen":1}),
        json!({"strategy":"sequence","at":2200}),
        json!({"strategy":"sequence","screen":1}),
        json!({"strategy":"sequence","at":2200,"screen":2}),
        json!({"strategy":"sequence","at":3000,"screen":1}),
        json!({"strategy":"sequence","at":1499,"screen":1}),
        json!({"strategy":"sequence","at":2200,"screen":1,"limit":1}),
        json!({"strategy":"sequence","at":2200,"screen":1,"include_clues":1}),
        json!({"strategy":"sequence","at":2200,"screen":1,"include_clues":true,"consent":true}),
    ] {
        assert!(
            session.call(&path, &grant, "get_timeline", &args).is_err(),
            "{args}"
        );
    }
    assert!(session.issued.is_empty());
}

#[test]
#[ignore = "mutates the process-wide continuity cache, run alone"]
fn mcp_sequence_expiry_isolated() {
    use crate::{continuity, platform::Signals};
    let (dir, _, _, mut grant, mut session) = history();
    let path = dir.0.join("recent.db");
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
        - 600_000;
    crate::mcp::tests::seed(&path, t);
    // The first held frame straddles the moving left edge.
    grant.from = t - 500;
    grant.until = t + 6000;
    grant.text = false;
    let args = json!({"strategy":"sequence","screen":1,"at":t+100,"include_clues":true});
    let live = || Ok(grant.clone());
    let approved = |lane, from, until| {
        assert_eq!((lane, from, until), (0, grant.from, grant.until));
        Ok(())
    };
    let seed = || {
        continuity::configure(true);
        continuity::record(
            continuity::generation(),
            t,
            t + 2000,
            Signals {
                foreground: vec![
                    (t + 100, 0, "Editor.exe".into()),
                    (t + 500, 1, "PRIVATECANARY.exe".into()),
                    (t + 900, 0, "Terminal.exe".into()),
                ],
                regions: [Some(2), Some(0xff)],
                complete: true,
            },
        );
    };

    // No signal or only other-screen observations: no prompt, no rolling
    // window false rejection, no cross-screen presence information.
    for other_screen in [false, true] {
        continuity::configure(other_screen);
        if other_screen {
            continuity::record(
                continuity::generation(),
                t,
                t + 2000,
                Signals {
                    foreground: vec![(t + 500, 1, "PRIVATECANARY.exe".into())],
                    regions: [None, Some(0xff)],
                    complete: true,
                },
            );
        }
        let page = session
            .sequence(
                &path,
                &grant,
                &args,
                |_, _, _| panic!("no clues to confirm"),
                || panic!("no consent wait"),
            )
            .unwrap();
        assert_eq!(page.get("clues"), Some(&Value::Null));
        assert_eq!(page["items"].as_array().unwrap().len(), 3);
        assert_eq!(page["items"][0]["from"], grant.from);
        assert!(!page.to_string().contains("PRIVATECANARY"));
    }

    seed();
    let page = session
        .sequence(&path, &grant, &args, approved, live)
        .unwrap();
    assert_eq!(
        page["clues"]["foreground"],
        json!([
            {"at":t+100,"app":"Editor.exe"}, {"at":t+900,"app":"Terminal.exe"}
        ])
    );
    assert_eq!(page["clues"]["regions"][0]["cells"], 1);
    let summary = &page["sequence_summary"]["相邻画面（从早到晚）"];
    let switches = "期间前台切换（从早到晚）";
    assert_eq!(summary[1]["来源"], page["items"][1]["id"]);
    assert_eq!(summary[1][switches], json!(["Editor.exe", "Terminal.exe"]));
    assert!(summary[0].get(switches).is_none());
    assert!(summary[2].get(switches).is_none());
    assert!(!page.to_string().contains("PRIVATECANARY"));
    assert!(!page.to_string().contains("BUILD"));
    let count = session.issued.len();
    for narrowed in [
        Scope {
            from: grant.from + 1,
            ..grant.clone()
        },
        Scope {
            until: grant.until - 1,
            ..grant.clone()
        },
        Scope {
            lane: 0,
            ..grant.clone()
        },
        Scope {
            lane: 1,
            ..grant.clone()
        },
        Scope {
            app: "Code".into(),
            ..grant.clone()
        },
    ] {
        assert_eq!(
            session
                .sequence(&path, &grant, &args, approved, || Ok(narrowed))
                .unwrap_err(),
            DENIED
        );
        assert_eq!(session.issued.len(), count);
    }
    let ticket = continuity::generation();
    // Evict the first tick with fine-grained switches on the other screen.
    // No generation bump or simulated clock is required.
    let expired = session.sequence(
        &path,
        &grant,
        &args,
        |lane, from, until| {
            approved(lane, from, until)?;
            for i in 0..8 {
                let start = t + 6000 + i * 2000;
                continuity::record(
                    ticket,
                    start,
                    start + 2000,
                    Signals {
                        foreground: (0..64)
                            .map(|k| (start + k * 25, 1, "Noise.exe".into()))
                            .collect(),
                        complete: true,
                        ..Default::default()
                    },
                );
            }
            assert_eq!(ticket, continuity::generation());
            assert!(continuity::clues(lane, from, until, true).is_none());
            Ok(())
        },
        live,
    );
    assert_eq!(expired.unwrap_err(), GONE);
    assert_eq!(session.issued.len(), count);

    // New evidence arriving in the approved range must not be folded in.
    seed();
    let changed = session.sequence(
        &path,
        &grant,
        &args,
        |_, _, _| {
            continuity::record(
                continuity::generation(),
                t + 2000,
                t + 4000,
                Signals {
                    foreground: vec![(t + 2200, 0, "Late.exe".into())],
                    complete: true,
                    ..Default::default()
                },
            );
            Ok(())
        },
        live,
    );
    assert_eq!(changed.unwrap_err(), GONE);
    // Even identical content must be rejected after a reset and reseed.
    seed();
    let reset = session.sequence(
        &path,
        &grant,
        &args,
        |_, _, _| {
            seed();
            Ok(())
        },
        live,
    );
    assert_eq!(reset.unwrap_err(), GONE);
    assert_eq!(session.issued.len(), count);
    continuity::configure(false);
}
