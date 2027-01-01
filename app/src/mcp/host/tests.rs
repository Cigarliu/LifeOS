use super::*;
use std::{fs, process::Command};
use windows::{
    core::w,
    Win32::{Foundation::*, UI::WindowsAndMessaging::*},
};

fn approve(yes: bool) -> std::thread::JoinHandle<()> {
    approve_during(yes, || {})
}
fn approve_during(
    yes: bool,
    during: impl FnOnce() + Send + 'static,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || unsafe {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(15) {
            if let Ok(w) = FindWindowW(w!("#32770"), w!("LifeOS · AI 访问确认")) {
                let mut pid = 0;
                GetWindowThreadProcessId(w, Some(&mut pid));
                if pid == std::process::id() {
                    during();
                    let button = if yes { IDYES } else { IDNO };
                    PostMessageW(Some(w), WM_COMMAND, WPARAM(button.0 as usize), LPARAM(0))
                        .unwrap();
                    return;
                }
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("Missing scoped access prompt")
    })
}
fn payload(result: Value) -> Value {
    assert_eq!(result["isError"], false, "tool returned no usable content");
    let s = result["content"][0]["text"].as_str().unwrap();
    assert!(!s.contains("PRIVATECANARY"));
    serde_json::from_str(s).unwrap()
}
#[test]
#[ignore = "starts official clients against a synthetic Windows profile"]
fn windows_end_to_end() {
    assert_eq!(std::env::var("GITHUB_ACTIONS").unwrap(), "true");
    let exe = PathBuf::from(std::env::var_os("LIFEOS_PRODUCT").unwrap());
    assert!(exe.is_file());
    let root = std::env::temp_dir().join(format!("LifeOS QA {}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let home = root.join("home");
    fs::create_dir(&home).unwrap();
    fs::write(home.join("isolated"), "").unwrap();
    let path = root.join("history.db");
    let t = now() - 8000;
    crate::mcp::tests::seed(&path, t);
    initialize(&root, &path);
    assert!(!current(epoch()));
    let scope = json!({"minutes":60,"screen":1,"ocr":true,"bookmarks":false,"app":"Code"});
    let apply = |action: &str, id: &str, scope: &Value| {
        let t = pending();
        let r = config(action, id, scope, &home, &exe);
        sync_state(t, &path, true);
        handled();
        r.unwrap();
    };
    apply("enable", "", &Value::Null);
    for id in ["codex", "workbuddy", "cursor", "claude"] {
        apply("connect", id, &scope);
    }
    let cfg: Value =
        serde_json::from_slice(&fs::read(home.join(".workbuddy/mcp.json")).unwrap()).unwrap();
    let grant = cfg["mcpServers"]["lifeos"]["env"]["LIFEOS_MCP_GRANT"]
        .as_str()
        .unwrap();
    assert_eq!(grant.len(), 64);
    assert!(!snapshot(&json!(1), Ok(String::new()))
        .to_string()
        .contains(grant));
    assert!(Profile::load(&root).unwrap().enabled);
    assert_eq!(Profile::load(&root).unwrap().grants.len(), 4);
    // A late clock callback must never undo a queued lock.
    let lock = pending();
    sync_state(revoke(), &path, true);
    assert!(!current(epoch()));
    sync_state(lock, &path, false);
    handled();
    assert!(!current(epoch()));
    sync_state(revoke(), &path, true);
    assert!(current(epoch()));
    let mut bad = pipe::Bridge::new("codex", grant).unwrap();
    assert_eq!(bad.call("get_status", &json!({})).unwrap()["isError"], true);
    let mut bridge = pipe::Bridge::new("workbuddy", grant).unwrap();
    let mut call = |tool: &str, args: Value| bridge.call(tool, &args).unwrap();
    assert!(payload(call("get_status", json!({})))["text"] == true);
    let events = payload(call("get_timeline", json!({})));
    assert!(!events["items"].as_array().unwrap().is_empty());
    assert!(payload(call("list_apps", json!({})))
        .to_string()
        .contains("Code"));
    let query = json!({"strategy":"sequence","at":t+100,"screen":1});
    let mut hints = query.clone();
    hints["include_clues"] = true.into();
    assert_eq!(call("get_timeline", hints.clone())["isError"], true);
    let mut both = scope.clone();
    both["screen"] = 0.into();
    both["app"] = "".into();
    apply("grant", "workbuddy", &both);
    let empty = payload(call("get_timeline", hints.clone()));
    assert_eq!(empty.get("clues"), Some(&Value::Null));
    assert_eq!(empty["items"].as_array().unwrap().len(), 3);
    crate::continuity::configure(true);
    crate::continuity::record(
        crate::continuity::generation(),
        t,
        t + 2000,
        crate::platform::Signals {
            regions: [Some(2), None],
            foreground: vec![
                (t + 100, 0, "Terminal.exe".into()),
                (t + 350, 0, "Code.exe".into()),
                (t + 720, 1, "PRIVATECANARY.exe".into()),
            ],
            complete: true,
        },
    );
    let plain = payload(call("get_timeline", query.clone()));
    assert_eq!(plain["items"].as_array().unwrap().len(), 3);
    assert!(!plain.to_string().contains("Terminal.exe"));
    let ui = approve(true);
    let extra = payload(call("get_timeline", hints.clone()));
    ui.join().unwrap();
    assert_eq!(extra["clues"]["foreground"][0]["app"], "Terminal.exe");
    assert_eq!(extra["clues"]["foreground"][1]["app"], "Code.exe");
    assert_eq!(extra["clues"]["regions"][0]["at"], t + 2000);
    // Pass a real affirmative answer after the confirmed batch has changed.
    let ui = approve_during(true, move || {
        crate::continuity::record(
            crate::continuity::generation(),
            t + 2000,
            t + 4000,
            crate::platform::Signals {
                foreground: vec![(t + 2200, 0, "Late.exe".into())],
                complete: true,
                ..Default::default()
            },
        );
    });
    assert_eq!(call("get_timeline", hints.clone())["isError"], true);
    ui.join().unwrap();
    let ui = approve(false);
    assert_eq!(call("get_timeline", hints)["isError"], true);
    ui.join().unwrap();
    crate::continuity::configure(false);
    apply("grant", "workbuddy", &scope);
    // Preserve the production three-second rejection cooldown.
    std::thread::sleep(Duration::from_millis(3100));
    println!("Passed sequence, old grant isolation, empty clues, approval, changed batch rejection and refusal");
    let results = payload(call("search_history", json!({"keyword":"LIFEOS120"})));
    let id = &results["items"][0]["id"];
    assert!(payload(call("read_moment", json!({"id":id})))
        .to_string()
        .contains("BUILD LIFEOS120"));
    for (tool, args) in [
        ("get_timeline", json!({"screen":2})),
        ("list_bookmarks", json!({})),
        ("open_moment", json!({"id":"expired"})),
        ("get_screenshot", json!({"id":id,"region":[0,0,2,1]})),
    ] {
        assert!(call(tool, args)["isError"] == true)
    }
    let ui = approve(true);
    let pic = call(
        "get_screenshot",
        json!({"id":id,"region":[0.0,0.0,0.5,0.5]}),
    );
    ui.join().unwrap();
    assert_eq!(
        pic["content"][1]["mimeType"], "image/jpeg",
        "{:?}",
        pic["content"][0]
    );
    let ui = approve(false);
    assert!(call("open_moment", json!({"id":id}))["isError"] == true);
    ui.join().unwrap();
    let mut restricted = scope.clone();
    restricted["ocr"] = false.into();
    restricted["bookmarks"] = true.into();
    apply("grant", "workbuddy", &restricted);
    assert!(call("read_moment", json!({"id":id}))["isError"] == true);
    assert_eq!(
        payload(call("list_bookmarks", json!({})))["items"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    apply("grant", "workbuddy", &scope);
    assert!(call("read_moment", json!({"id":id}))["isError"] == true);
    println!("Passed same-user pipe, token isolation, lock race, 8 tools, screenshot approval, playback refusal and scope revocation");
    for (script, flag, env) in [
        ("qa/mcp-codex.py", "--codex", "LIFEOS_CODEX_EXE"),
        ("qa/mcp-clients-workbuddy.py", "--cli", "LIFEOS_WB_CLI"),
    ] {
        let mut cmd = Command::new("python");
        cmd.args(["-X", "utf8", script, "--home"])
            .arg(&home)
            .arg(flag)
            .arg(std::env::var_os(env).unwrap());
        if flag == "--cli" {
            cmd.arg("--exe").arg(&exe);
        }
        assert!(cmd.status().unwrap().success(), "{script}");
    }
    let audit = snapshot(&Value::Null, Ok(String::new()));
    assert!(!audit.to_string().contains("LIFEOS120"));
    assert!(audit["recent"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["client"] == "codex" && e["ok"] == true && e["tool"] == "search_history"));
    apply("disconnect", "workbuddy", &Value::Null);
    assert!(!host().audit.last.contains_key("workbuddy"));
    assert!(call("get_status", json!({}))["isError"] == true);
    apply("disconnect_all", "", &Value::Null);
    assert!(!current(epoch()));
    assert!(Profile::load(&root).unwrap().grants.is_empty());
    assert!(host().audit.last.is_empty());
    fs::write(root.join(BLOCK), []).unwrap();
    assert!(Profile::load(&root).is_err());
    apply("disable", "", &Value::Null);
    assert!(!Profile::load(&root).unwrap().enabled);
    assert!(pipe::Bridge::new("workbuddy", grant)
        .unwrap()
        .call("get_status", &json!({}))
        .is_err());
    println!("Passed per-client disconnect, global off, cleanup and audit minimization");
    let _ = fs::remove_dir_all(root);
}
