// The 0.9.1 client uses the GitHub API digest contract.
fn preferences() -> Preferences {
    Preferences {
        auto: false,
        mirror: "https://mirror.invalid/qa/".into(),
    }
}

async fn verified(
    transport: reqwest::Client,
    base: &str,
    setup: bool,
    dir: &Path,
) -> (Temp, Release) {
    let get = |name: &str| transport.get(format!("{base}/{name}")).send();
    let meta: Value = get("latest").await.unwrap().json().await.unwrap();
    let r = release(&meta, setup).unwrap().unwrap();
    let name = r.url.rsplit('/').next().unwrap();
    let mut bad = r.clone();
    bad.sha = "0".repeat(64);
    assert!(matches!(
        persist_verified(get(name).await.unwrap(), dir, &bad, |_| {}).await,
        Err(e) if e == CORRUPT
    ));
    assert_eq!(fs::read_dir(dir).unwrap().count(), 0);
    let file = persist_verified(get(name).await.unwrap(), dir, &r, |_| {})
        .await
        .unwrap();
    (file, r)
}
