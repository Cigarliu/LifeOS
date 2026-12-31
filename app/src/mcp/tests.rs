use super::*;
use crate::archive::{Archive, Sample};
use std::path::Path;

#[test]
fn strict_stdio_lifecycle_and_redaction() {
    let mut called = 0;
    let mut w = Wire::default();
    {
        let mut run = |name: &str, _: &Value| {
            assert_eq!(name, "get_status");
            called += 1;
            Ok(output(json!({"allowed":true})))
        };
        let mut send = |v| w.reply(v, &mut run).unwrap_or(Value::Null);
        let q =
            json!({"jsonrpc":"2.0","method":"tools/call","id":"a","params":{"name":"get_status"}});
        assert!(send(q.clone())["error"].is_object());
        let hello = json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-03-26","clientInfo":{"name":"spoof"}}});
        assert_eq!(
            send(hello.clone())["result"]["protocolVersion"],
            "2025-03-26"
        );
        assert!(send(q.clone())["error"].is_object());
        assert!(send(json!({"jsonrpc":"2.0","method":"notifications/initialized"})).is_null());
        assert!(send(hello)["error"].is_object());
        assert_eq!(
            send(json!({"jsonrpc":"2.0","method":"tools/list","id":3}))["result"]["tools"]
                .as_array()
                .unwrap()
                .len(),
            8
        );
        let bad = json!({"jsonrpc":"2.0","method":"tools/call","id":8,"params":{"name":"delete_history"}});
        assert!(send(bad)["error"].is_object());
        assert!(send(
            json!({"jsonrpc":"2.0","method":"tools/call","params":{"name":"get_status"}})
        )
        .is_null());
        assert_eq!(
            send(q)["result"]["content"][0]["text"],
            r#"{"allowed":true}"#
        );
    }
    assert_eq!(called, 1);
    let mut bytes = Vec::new();
    let request = format!("{{bad private-prompt}}\n{}\n", "a".repeat(50000));
    serve(request.as_bytes(), &mut bytes, |_, _| panic!()).unwrap();
    let output = String::from_utf8(bytes).unwrap();
    assert!(!output.contains("private-prompt"));
    assert_eq!(output.lines().count(), 2);
    assert!(output.contains(TOO_LARGE));
}
pub(super) fn seed(path: &Path, t: i64) {
    let mut db = Archive::open(path).unwrap();
    for (m, start, stop, app, text) in [
        (0, t - 2000, t, "Code", "BUILD started"),
        (0, t, t + 4000, "Code", "BUILD LIFEOS120 passed"),
        (0, t + 4000, t + 6000, "Code", "DEPLOY queued"),
        (1, t, t + 4000, "Chat", "PRIVATECANARY"),
    ] {
        let app = db.label(app.into(), || "private-icon".into()).unwrap();
        let frame = Sample {
            m,
            t: start,
            until: stop,
            app,
            size: (128, 96),
            hevc: false,
        };
        #[cfg(windows)]
        let bytes = crate::native::integration::idr(62);
        #[cfg(not(windows))]
        let bytes = [0, 0, 1, 101, 1];
        db.store(&frame, start, None, &bytes).unwrap();
        if m == 0 && start == t {
            db.star(m, t + 100, true).unwrap();
        }
        db.annotate(m, start, text).unwrap();
    }
}

// The cross-platform fixture runs the same stdio implementation against a
// synthetic archive. Windows separately exercises the actual packaged binary.
#[cfg(not(windows))]
#[test]
#[ignore = "only in a disposable client home"]
fn client_fixture() {
    let root = std::env::var_os("LIFEOS_CLIENT_FIXTURE")
        .map(std::path::PathBuf::from)
        .unwrap();
    assert!(root.join("isolated").is_file());
    let path = root.join("history.db");
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    if std::env::var_os("LIFEOS_MCP_GRANT").is_none() {
        seed(&path, t - 8000);
        for id in ["workbuddy", "codex"] {
            clients::install(&root, &root.join("LifeOS"), id, &"b".repeat(64)).unwrap();
        }
        return;
    }
    assert_eq!(std::env::var("LIFEOS_MCP_GRANT").unwrap(), "b".repeat(64));
    let scope = evidence::Scope {
        from: t - 3600_000,
        until: t + 1,
        lane: 0,
        app: "Code".into(),
        text: true,
        bookmarks: false,
    };
    let mut s = evidence::Session::new(format!("probe-{}", std::process::id()));
    serve(
        std::io::stdin().lock(),
        std::io::stdout().lock(),
        |name, args| s.call(&path, &scope, name, args).map(output),
    )
    .unwrap();
}
