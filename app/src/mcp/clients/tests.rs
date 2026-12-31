use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
struct Home(PathBuf);
impl Home {
    fn new() -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let home = std::env::temp_dir().join(format!(
            "lifeos-mcp-config-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&home).unwrap();
        Self(home)
    }
    fn app(&self) -> PathBuf {
        self.0.join("用户 目录/Portable/LifeOS.exe")
    }
}
impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn all_client_profiles_can_pair_relocate_rotate_and_revoke() {
    let h = Home::new();
    let first = "0".repeat(64);
    let second = "1".repeat(64);
    let moved = h.0.join("Moved/LifeOS.exe");
    let previous = std::env::var_os("LIFEOS_MCP_GRANT");
    for (id, expected) in [
        ("workbuddy", ".workbuddy/mcp.json"),
        ("cursor", ".cursor/mcp.json"),
        ("claude", ".claude.json"),
        ("codex", ".codex/config.toml"),
    ] {
        let p = target(&h.0, id).unwrap();
        assert_eq!(p, h.0.join(expected));
        remove(&h.0, &h.app(), id).unwrap();
        assert!(!p.exists());
        install(&h.0, &h.app(), id, &first).unwrap();
        assert!(std::env::var_os("LIFEOS_MCP_GRANT") == previous);
        let before = fs::read_to_string(&p).unwrap();
        assert!(before.contains("用户 目录"));
        assert!(!before.contains("--grant"));
        assert_eq!(before.matches(&first).count(), 1);
        install(&h.0, &h.app(), id, &first).unwrap();
        assert_eq!(before, fs::read_to_string(&p).unwrap());
        install(&h.0, &moved, id, &second).unwrap();
        let after = fs::read_to_string(&p).unwrap();
        assert!(!after.contains(&first) && after.contains("Moved"));
        assert_eq!(after.matches(&second).count(), 1);
        if id != "codex" {
            let data: Value = serde_json::from_str(&after).unwrap();
            assert_eq!(
                data["mcpServers"]["lifeos"],
                entry(&moved, id, &second).unwrap()
            );
        }
        remove(&h.0, &moved, id).unwrap();
        assert!(std::env::var_os("LIFEOS_MCP_GRANT") == previous);
        let gone = fs::read_to_string(&p).unwrap();
        assert!(!gone.contains("LIFEOS_MCP_GRANT"));
        assert!(!gone.contains("lifeos"));
        remove(&h.0, &moved, id).unwrap();
    }
}

#[test]
fn reject_duplicate_foreign_or_customized_names_and_corrupt_json() {
    let h = Home::new();
    let grant = "3".repeat(64);
    let p = target(&h.0, "claude").unwrap();
    for data in [
        "[]",
        "bad",
        "{\"mcpServers\":null}",
        "{\"mcpServers\":{},\"mcpServers\":{}}",
        r#"{"mcpServers":{"lifeos":{"command":"custom.exe"}}}"#,
        r#"{"mcpServers":{"lifeos":1,"lifeos":2}}"#,
        r#"{"mcpServers":{"LifEOS":1}}"#,
        r#"{"mcpServers":{"life\u006fs":true}}"#,
        r#"{"mcpServers":{},}"#,
    ] {
        fs::write(&p, data).unwrap();
        assert!(install(&h.0, &h.app(), "claude", &grant).is_err());
        assert_eq!(fs::read_to_string(&p).unwrap(), data);
    }
    let mut hand = entry(&h.app(), "claude", &grant).unwrap();
    hand["disabled"] = json!(true);
    let raw = json!({"mcpServers":{"lifeos":hand}}).to_string();
    fs::write(&p, &raw).unwrap();
    assert!(remove(&h.0, &h.app(), "claude").is_err());
    assert_eq!(fs::read_to_string(&p).unwrap(), raw);
    let mut hand = entry(&h.app(), "claude", &grant).unwrap();
    hand["env"] = Value::Null;
    let raw = json!({"mcpServers":{"lifeos":hand}}).to_string().replace(
        "null",
        &format!(r#"{{"LIFEOS_MCP_GRANT":"custom","LIFEOS_MCP_GRANT":"{grant}"}}"#),
    );
    fs::write(&p, &raw).unwrap();
    assert!(install(&h.0, &h.app(), "claude", &grant).is_err());
    assert_eq!(fs::read_to_string(&p).unwrap(), raw);
}

#[test]
fn workbuddy_accepts_native_stdio_normalization_only() {
    let h = Home::new();
    let grant = "5".repeat(64);
    let mut native = entry(&h.app(), "workbuddy", &grant).unwrap();
    let other = json!({"command":"other.exe","type":"stdio"});
    for kind in ["stdio", "sse", "http"] {
        native["type"] = json!(kind);
        let s = json!({"mcpServers":{"lifeos":native,"unrelated":other}}).to_string();
        let out = edit::json(&s, &h.app(), "workbuddy", None);
        if kind == "stdio" {
            let kept: Value = serde_json::from_str(&out.unwrap()).unwrap();
            assert_eq!(kept["mcpServers"], json!({"unrelated":other}));
        } else {
            assert!(out.is_err());
        }
    }
}

#[test]
fn preserve_unknown_fields_and_large_numbers_in_client_owned_files() {
    let h = Home::new();
    let p = target(&h.0, "claude").unwrap();
    let legacy = r#""state" : { "veryLarge":123456789012345678901234567890,"a":[true,":,}"]}"#;
    let raw = format!("\u{feff}{{{legacy},\"mcpServers\":{{\"other\":{{\"path\":\"甲\"}}}}}}");
    fs::write(&p, raw).unwrap();
    install(&h.0, &h.app(), "claude", &"1".repeat(64)).unwrap();
    remove(&h.0, &h.app(), "claude").unwrap();
    let data = fs::read_to_string(p).unwrap();
    assert!(data.starts_with('\u{feff}') && data.contains(legacy));
    let v: Value = serde_json::from_str(data.trim_start_matches('\u{feff}')).unwrap();
    assert_eq!(v["mcpServers"], json!({"other":{"path":"甲"}}));
}

#[test]
fn codex_respects_existing_comments_servers_and_manual_opt_out() {
    let h = Home::new();
    let grant = "3".repeat(64);
    let base = "# unrelated\r\nmodel = \"foo\"\r\n[projects.'C:\\Users\\QA\\my project']\r\ntrust_level = \"trusted\"\r\n[mcp_servers.other]\r\ncommand = \"custom\"\r\n";
    let app = h.app();
    let entry = entry(&app, "codex", &grant).unwrap();
    let s = edit::toml(base, &app, Some(&entry)).unwrap();
    assert!(s.starts_with(base));
    assert_eq!(edit::toml(&s, &app, None).unwrap(), base);
    // Codex will reserialize a Windows path as a TOML literal after an
    // unrelated 'codex mcp add' or 'codex mcp remove'.
    let normalized = s.replace(
        &format!("command = {}", json!(app)),
        &format!("command = '{}'", app.display()),
    );
    let foreign = "\r\n[mcp_servers.third]\r\ncommand = \"npx\"\r\n";
    assert_eq!(
        edit::toml(&(normalized.clone() + foreign), &app, None).unwrap(),
        format!("{base}{foreign}")
    );
    assert!(edit::toml(&(normalized + "CUSTOM = 'other'\r\n"), &app, None).is_err());
    let changed = s.replace("args = ", "enabled = false\r\nargs = ");
    assert!(edit::toml(&changed, &app, None).is_err());
    for other in [
        "[mcp_servers.lifeos]",
        "[mcp_servers. 'lifeos'.env]",
        "[\"mcp_servers\" . \"lifeos\"]",
        "[mcp_servers]\nlifeos = {enabled=false}",
        "mcp_servers = { lifeos = {} }",
        "mcp_servers.lifeos.enabled = false",
        "[mcp_servers.lifeos.env]\nincomplete",
        "[mcp_servers.\"life\\u006fs\"]",
    ] {
        assert!(edit::toml(other, &app, Some(&entry)).is_err(), "{other}");
    }
}

#[test]
fn model_setup_text_does_not_disclose_a_pairing_grant() {
    let h = Home::new();
    let a = "a".repeat(64);
    let prompt = setup_prompt(&h.app(), "other").unwrap();
    assert!(!prompt.contains("LIFEOS_MCP_GRANT") && !prompt.contains(&a));
    assert!(prompt.contains(r#"["--mcp","--client","other"]"#));
    assert!(entry(Path::new("relative.exe"), "codex", &a).is_err());
    assert!(entry(&h.app(), "arbitrary", &a).is_err());
    assert!(entry(&h.app(), "cursor", "bad").is_err());
    assert!(install(&h.0, &h.app(), "other", &a).is_err());
    assert!(remove(&h.0, &h.app(), "other").is_ok());
    assert!(setup_prompt(&h.0.join("${VAR}/LifeOS.exe"), "other").is_err());
    assert!(setup_prompt(&h.0.join("../LifeOS.exe"), "other").is_err());
    #[cfg(windows)]
    assert!(setup_prompt(Path::new(r"\\server\share\LifeOS.exe"), "other").is_err());
}

#[cfg(unix)]
#[test]
fn symlinked_config_directory_is_never_followed() {
    let h = Home::new();
    let elsewhere = Home::new();
    std::os::unix::fs::symlink(&elsewhere.0, h.0.join(".cursor")).unwrap();
    assert!(install(&h.0, &h.app(), "cursor", &"0".repeat(64)).is_err());
    assert!(!elsewhere.0.join("mcp.json").exists());
}
