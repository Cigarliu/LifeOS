// Compiled only into the isolated 0.9.2 test host. The production lookup
// reads its pinned test public key, never a key from the loopback mirror.
fn preferences() -> Preferences {
    Preferences {
        auto: false,
        auto_download: false,
        idle: false,
        route: "custom".into(),
        mirror: "https://mirror.invalid/qa/".into(),
    }
}

async fn verified(
    transport: reqwest::Client,
    base: &str,
    setup: bool,
    dir: &Path,
) -> (Temp, Release) {
    let route = |name: &str| {
        lines(
            &Preferences {
                mirror: format!("{base}/{name}/"),
                ..preferences()
            },
            "",
        )
    };
    let mut delay = 0;
    let bad = route("corrupt");
    let good = route("valid");
    assert!(matches!(
        lookup(transport.clone(), &bad, setup, &mut delay, |_| {}, None).await,
        Err(e) if e == SIGNATURE
    ));
    let (r, _) = lookup(transport.clone(), &good, setup, &mut delay, |_| {}, None)
        .await
        .unwrap();
    let r = r.unwrap();
    // A one-byte change leaves Content-Length intact, forcing SHA-256 verification.
    assert!(matches!(
        transport::transfer(transport.clone(), dir, &bad, &r, &mut delay, |_, _| {}).await,
        Err(e) if e == CORRUPT
    ));
    assert_eq!(fs::read_dir(dir).unwrap().count(), 0);
    let (file, _) = transport::transfer(transport, dir, &good, &r, &mut delay, |_, _| {})
        .await
        .unwrap();
    drop(cache::keep(dir, file).unwrap());
    let file = cache::cached(dir, &r).unwrap();
    (file, r)
}
