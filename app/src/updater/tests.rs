use super::*;
use serde_json::json;
use std::{
    io::{BufRead, BufReader},
    net::TcpListener,
    sync::atomic::{AtomicUsize, Ordering},
};

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        loop {
            let path = std::env::temp_dir().join(format!(
                "lifeos-updater-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("create temporary directory: {e}"),
            }
        }
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

// Known SHA-256 for the short test payload b"abc".
const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
fn fixture() -> Value {
    let asset = |kind: &str| {
        let name = format!("LifeOS-42.10.1-{kind}-x64.exe");
        json!({"name":name,"state":"uploaded","size":3,"digest":format!("sha256:{ABC}"),
               "browser_download_url":format!("https://github.com/Cigarliu/LifeOS/releases/download/v42.10.1/{name}")})
    };
    json!({"tag_name":"v42.10.1","draft":false,"prerelease":false,"body":"测试更新\n说明",
        "assets":[asset("Portable"),asset("Setup")]})
}

#[test]
fn versions_are_numeric_and_only_new_stable_releases_are_offered() {
    assert!(version("1.10.0").unwrap() > version("1.9.99").unwrap());
    for text in [
        "",
        "v1.2.3",
        "1.2",
        "1.2.3.4",
        "1..0",
        "1.0.02",
        "-1.2.3",
        "1.2.3-rc",
        "4294967296.0.0",
    ] {
        assert!(version(text).is_err(), "{text}");
    }
    for tag in ["0.0.0", env!("CARGO_PKG_VERSION")] {
        let mut data = fixture();
        data["tag_name"] = json!(format!("v{tag}"));
        assert!(release(&data, false).unwrap().is_none());
    }
    for field in ["draft", "prerelease"] {
        let mut data = fixture();
        data[field] = json!(true);
        assert!(release(&data, false).is_err());
    }
}

#[test]
fn release_matches_one_uploaded_asset_for_the_current_distribution() {
    for (installed, kind) in [(false, "Portable"), (true, "Setup")] {
        let mut data = fixture();
        let found = release(&data, installed).unwrap().unwrap();
        assert_eq!(found.version, "42.10.1");
        assert!(found.notes.contains("测试更新"));
        assert!(found
            .url
            .ends_with(&format!("LifeOS-42.10.1-{kind}-x64.exe")));
        assert_eq!(found.sha, ABC);
        let assets = data["assets"].as_array_mut().unwrap();
        assets.push(assets[usize::from(installed)].clone());
        assert!(release(&data, installed).is_err());
        data["assets"]
            .as_array_mut()
            .unwrap()
            .retain(|asset| !asset["name"].as_str().unwrap().contains(kind));
        assert!(release(&data, installed).is_err());
        assert!(release(&data, !installed).unwrap().is_some());
    }
    for (field, bad) in [
        ("size", json!(0)),
        ("size", json!(MAX_BYTES + 1)),
        ("size", json!(-1)),
        ("state", json!("open")),
        ("digest", Value::Null),
        ("digest", json!("sha256:123")),
        ("digest", json!(format!("sha256:{}", "g".repeat(64)))),
        (
            "browser_download_url",
            json!("https://mirror.example/download.exe"),
        ),
        (
            "browser_download_url",
            json!(format!("{PROJECT}/releases/download/v42.10.1/other.exe")),
        ),
    ] {
        let mut data = fixture();
        data["assets"][0][field] = bad;
        assert!(release(&data, false).is_err(), "{field}");
    }
}

#[test]
fn new_defaults_preserve_legacy_opt_out_and_fail_closed_on_corruption() {
    let root = Scratch::new();
    assert_eq!(Preferences::load(&root.0), Preferences::default());
    let enabled = Preferences {
        auto: true,
        mirror: "https://mirror.example/github/".into(),
        route: "custom".into(),
        ..Default::default()
    };
    enabled.save(&root.0).unwrap();
    assert_eq!(Preferences::load(&root.0), enabled);
    Preferences::default().save(&root.0).unwrap();
    assert_eq!(Preferences::load(&root.0), Preferences::default());
    let path = root.0.join("updates.json");
    fs::write(
        &path,
        r#"{"auto":false,"mirror":"https://mirror.example/"}"#,
    )
    .unwrap();
    let migrated = Preferences::load(&root.0);
    assert!(
        !migrated.auto && !migrated.auto_download && !migrated.idle && migrated.route == "custom"
    );
    assert!(
        Preferences::default().auto
            && Preferences::default().auto_download
            && !Preferences::default().idle
    );
    for payload in [
        r#"{"auto":true"#,
        r#"{"auto":true,"mirror":"http://mirror.example"}"#,
        r#"{"auto":true,"mirror":"","install":true}"#,
        r#"{"auto":"true","mirror":""}"#,
    ] {
        fs::write(&path, payload).unwrap();
        assert!(!Preferences::load(&root.0).auto);
    }
    assert!(enabled.save(&path).is_err());
}

#[test]
fn mirrors_are_https_transport_prefixes_only() {
    assert_eq!(prefix("  ").unwrap(), "");
    let url = prefix(" https://MIRROR.example:443/gh ").unwrap();
    assert_eq!(url, "https://mirror.example/gh/");
    assert_eq!(prefix(&url).unwrap(), url);
    for s in [
        "http://mirror.example",
        "file:///tmp",
        "https://",
        "https:///no-host",
        "https://u:p@mirror.example",
        "https://x/?a",
        "https://x/#fragment",
        "https://x/a b",
        "https://x/../foo",
        "https://x/%2e",
        "https://x/\\abc",
    ] {
        assert!(prefix(s).is_err(), "{s}");
    }
    assert!(prefix(&format!("https://x/{}", "a".repeat(256))).is_err());
}

#[test]
fn package_requires_both_size_and_digest() {
    let r = release(&fixture(), false).unwrap().unwrap();
    verify(&b"abc"[..], &r).unwrap();
    for bad in [&b"abd"[..], b"ab", b"abcd", b""] {
        assert_eq!(verify(bad, &r).unwrap_err(), CORRUPT);
    }
}

// Only this test client accepts HTTP, and only for a bound loopback socket.
// The real response stream, writes, verification, rename and cleanup run unchanged.
async fn response(headers: &str, body: &[u8]) -> reqwest::Response {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let addr = listener.local_addr().unwrap();
    let mut reply = format!("HTTP/1.1 200 OK\r\nConnection: close\r\n{headers}\r\n").into_bytes();
    reply.extend_from_slice(body);
    let server = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut input = BufReader::new(&socket);
        let mut line = String::new();
        loop {
            line.clear();
            assert!(input.read_line(&mut line).unwrap() > 0);
            if line == "\r\n" {
                break;
            }
        }
        socket.write_all(&reply).unwrap();
    });
    let response = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap()
        .get(format!("http://{addr}/test"))
        .send()
        .await
        .unwrap();
    server.join().unwrap();
    response
}

#[tokio::test(flavor = "current_thread")]
async fn real_http_stream_promotes_only_verified_files_and_cleans_up_on_failure() {
    let root = Scratch::new();
    let r = release(&fixture(), false).unwrap().unwrap();
    let mut progress = Vec::new();
    let ok = response("Content-Length: 3\r\n", b"abc").await;
    let package = persist_verified(ok, &root.0, &r, |p| progress.push(p))
        .await
        .unwrap();
    assert_eq!(fs::read(&package.0).unwrap(), b"abc");
    assert_eq!(package.0.extension().unwrap(), "exe");
    assert!(!progress.is_empty() && progress.iter().all(|&p| p <= 100));
    drop(package);
    assert_eq!(fs::read_dir(&root.0).unwrap().count(), 0);
    for (headers, body) in [
        ("Content-Length: 3\r\n", &b"ab"[..]),
        ("Content-Length: 3\r\n", b"abd"),
        ("Content-Length: 2\r\n", b"ab"),
        ("", b"abcd"),
        ("", b"ab"),
    ] {
        let reply = response(headers, body).await;
        assert!(persist_verified(reply, &root.0, &r, |_| {}).await.is_err());
        assert_eq!(fs::read_dir(&root.0).unwrap().count(), 0);
    }
}
