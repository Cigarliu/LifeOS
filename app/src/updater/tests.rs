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
    assert!(release_after(&fixture(), false, "42.10.1-rc.2")
        .unwrap()
        .is_some());
    assert!(release_after(&fixture(), false, "42.10.1")
        .unwrap()
        .is_none());
    assert!(release_after(&fixture(), false, "42.10.2-rc.1")
        .unwrap()
        .is_none());
    for tag in ["0.0.0", "0.9.9", "1.0.0", "1.1.0"] {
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

fn envelope(v: &Value) -> (Vec<u8>, String) {
    use base64::{engine::general_purpose::STANDARD, Engine};
    use ed25519_dalek::{Signer, SigningKey};
    // Test-only seed. Not accepted by any production key path.
    let sk = SigningKey::from_bytes(&[31; 32]);
    let body = v.to_string();
    let data =
        json!({"payload":body,"signature":STANDARD.encode(sk.sign(body.as_bytes()).to_bytes())});
    (
        data.to_string().into_bytes(),
        STANDARD.encode(sk.verifying_key().to_bytes()),
    )
}

#[test]
fn signature_is_checked_before_parsing_the_release() {
    let mut v = fixture();
    v["schema"] = json!(1);
    v["repository"] = json!("Cigarliu/LifeOS");
    let (valid, key) = envelope(&v);
    for setup in [true, false] {
        assert_eq!(
            signed(&valid, &key, setup).unwrap().unwrap().notes,
            "测试更新\n说明"
        );
    }
    let tampered = String::from_utf8(valid.clone())
        .unwrap()
        .replace("42.10.1", "42.10.2");
    assert_eq!(
        signed(tampered.as_bytes(), &key, false).unwrap_err(),
        SIGNATURE
    );
    assert!(signed(&valid, "bad", false).is_err());
    v["repository"] = json!("other/repo");
    assert!(signed(&envelope(&v).0, &key, false).is_err());
    v["repository"] = json!("Cigarliu/LifeOS");
    v["schema"] = json!(2);
    assert!(signed(&envelope(&v).0, &key, false).is_err());
}
#[test]
fn last_route_is_a_hint_not_an_arbitrary_url() {
    let cfg = Preferences::default();
    let r = lines(&cfg, "https://unrecognized.example/");
    assert_eq!(r[0].name, "direct");
    assert_eq!(r.len(), MIRRORS.len() + 1);
    let p = lines(&cfg, "gh.gh-proxy.cn");
    assert_eq!(
        p[0].url(PROJECT),
        "https://gh.gh-proxy.cn/github/https://github.com/Cigarliu/LifeOS"
    );
    assert_eq!(p[1].name, "direct");
    let d = Preferences {
        route: "direct".into(),
        ..cfg.clone()
    };
    assert_eq!(lines(&d, "fastgit.cc").len(), 1);
    let bad = Preferences {
        route: "custom".into(),
        ..cfg.clone()
    };
    assert!(bad.validated().is_err());
    assert_eq!(
        [0, 1, 2, 3, 4, 99].map(|n| retry_delay(n, 0, true)),
        [60, 300, 900, 1800, 21600, 21600]
    );
    assert_eq!(retry_delay(1, 4000, false), 4000);
}

#[tokio::test(flavor = "current_thread")]
async fn failed_route_then_signed_check_download_cache_and_tamper() {
    let root = Scratch::new();
    let mut v = fixture();
    v["schema"] = json!(1);
    v["repository"] = json!("Cigarliu/LifeOS");
    let (manifest, key) = envelope(&v);
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let addr = listener.local_addr().unwrap();
    let mut routes = vec![];
    for name in ["a", "b"] {
        let p = Preferences {
            mirror: format!("http://{addr}/{name}/"),
            route: "custom".into(),
            ..Default::default()
        };
        let mut l = lines(&p, "").pop().unwrap();
        l.name = name.into();
        routes.push(l);
    }
    let handle = std::thread::spawn(move || {
        for i in 0..4 {
            let (mut socket, _) = listener.accept().unwrap();
            let mut r = BufReader::new(&socket);
            let mut request = String::new();
            r.read_line(&mut request).unwrap();
            assert!(request.starts_with(if i % 2 == 0 {
                "GET /a/https://github.com/"
            } else {
                "GET /b/https://github.com/"
            }));
            assert!(request.contains(if i < 2 {
                "/releases/latest/download/latest.json"
            } else {
                "/releases/download/v42.10.1/LifeOS-42.10.1-Portable-x64.exe"
            }));
            loop {
                let mut line = String::new();
                assert!(r.read_line(&mut line).unwrap() > 0);
                if line == "\r\n" {
                    break;
                }
            }
            let (status, body): (&str, &[u8]) = match i {
                0 => ("429 Busy\r\nRetry-After: 75", b""),
                1 => ("200 OK", &manifest),
                2 => ("200 OK", b"bad"),
                _ => ("200 OK", b"abc"),
            };
            write!(
                socket,
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            )
            .unwrap();
            socket.write_all(body).unwrap()
        }
    });
    let http = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(3))
        .build()
        .unwrap();
    let mut delay = 0;
    let (r, name) = lookup(http.clone(), &routes, false, &mut delay, |_| {}, Some(key))
        .await
        .unwrap();
    assert_eq!(name, "b");
    assert_eq!(delay, 75);
    let r = r.unwrap();
    let (tmp, name) = transfer(http, &root.0, &routes, &r, &mut delay, |_, n| {
        assert!(n < 100)
    })
    .await
    .unwrap();
    handle.join().unwrap();
    assert_eq!(name, "b");
    drop(cache::keep(&root.0, tmp).unwrap());
    let verified = cache::cached(&root.0, &r).unwrap();
    fs::write(&verified.0, b"tampered").unwrap();
    assert!(cache::cached(&root.0, &r).is_none());
    assert!(!verified.0.exists());
}

// Optional, no credentials, no execution. Inspect both the fixed latest URL and
// a pinned historical asset through production HTTPS clients and prefix rules.
#[tokio::test(flavor = "current_thread")]
#[ignore = "public mirror availability depends on network location"]
async fn public_mirror_smoke() {
    let root = Scratch::new();
    let name = "LifeOS-0.5.3-Windows-x64.zip";
    let zip = Release {
        version: "0.5.3".into(),
        notes: String::new(),
        bytes: 4179222,
        url: format!("{PROJECT}/releases/download/v0.5.3/{name}"),
        sha: "11725787ed02f28ea1b4a3db9da796832ce16a7579db842eb7b03adb790d5ae8".into(),
    };
    let mut tasks = tokio::task::JoinSet::new();
    for line in lines(&Preferences::default(), "") {
        let dir = root.0.join(&line.name);
        let zip = zip.clone();
        tasks.spawn(async move {
            let time = std::time::Instant::now();
            let outcome = probe(&line, &dir, &zip).await;
            println!(
                "{}: {outcome:?}, elapsed {:.1}s",
                line.name,
                time.elapsed().as_secs_f32()
            );
            (line.name, outcome)
        });
    }
    let mut failed = vec![];
    while let Some(result) = tasks.join_next().await {
        let (line, outcome) = result.unwrap();
        if outcome.is_err() {
            failed.push(line)
        }
    }
    assert!(
        failed.is_empty(),
        "Failed routes on this network: {failed:?}"
    );
    async fn probe(line: &Line, dir: &Path, zip: &Release) -> Res<()> {
        let mut delay = 0;
        let digest = transport::probe_latest(line, &mut delay).await?;
        if !digest.contains("LifeOS-") {
            return Err(INVALID.into());
        }
        let (file, _) =
            download(dir, std::slice::from_ref(line), zip, &mut delay, |_, _| {}).await?;
        verify(fs::File::open(&file.0).unwrap(), zip)
    }
}

// Cross-language contract with installer/manifest.py on real candidate assets.
#[test]
#[ignore = "requires a release rehearsal directory"]
fn signed_release_assets() {
    let dir = PathBuf::from(std::env::var_os("LIFEOS_REHEARSAL").unwrap());
    let data = fs::read(dir.join("latest.json")).unwrap();
    let key = fs::read_to_string(dir.join("update-key.txt")).unwrap();
    let meta = authenticated(&data, key.trim()).unwrap();
    for setup in [true, false] {
        let r = release_after(&meta, setup, "0.9.1").unwrap().unwrap();
        let (base, rc) = env!("CARGO_PKG_VERSION")
            .split_once('-')
            .unwrap_or((env!("CARGO_PKG_VERSION"), ""));
        assert_eq!(r.version, base);
        let prior = release_after(&meta, setup, "1.1.0").unwrap().unwrap();
        assert_eq!(
            (prior.url, prior.sha, prior.bytes),
            (r.url.clone(), r.sha.clone(), r.bytes)
        );
        let name = r.url.rsplit('/').next().unwrap();
        verify(fs::File::open(dir.join(name)).unwrap(), &r).unwrap();
        assert_eq!(
            signed(&data, key.trim(), setup).unwrap().is_some(),
            !rc.is_empty()
        );
        assert!(release_after(&meta, setup, base).unwrap().is_none());
        println!("Verified {name} {} {}", r.bytes, r.sha);
    }
    let mut bad: Value = serde_json::from_slice(&data).unwrap();
    bad["payload"] = Value::String(format!("{} ", bad["payload"].as_str().unwrap()));
    assert!(authenticated(&serde_json::to_vec(&bad).unwrap(), key.trim()).is_err());
}
