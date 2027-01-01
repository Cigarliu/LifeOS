// Used only by a pinned 0.9.8, 0.9.9, 1.0.0, 1.1.0 or 1.2.0 test host after it has been
// copied to the exact installed/portable path. Python owns runner cleanup.
#[test]
#[ignore = "opt in on a clean disposable Windows upgrade runner only"]
fn login() {
    use lifeos_win::settings::startup_setting;
    assert_eq!(std::env::var("GITHUB_ACTIONS").unwrap(), "true");
    assert_eq!(
        std::env::var("RUNNER_ENVIRONMENT").unwrap(),
        "github-hosted"
    );
    assert!(matches!(env!("UPGRADE_VERSION"), "0.9.8" | "0.9.9" | "1.0.0" | "1.1.0" | "1.2.0"));
    assert!(profile().join("upgrade-fixture").is_file());
    assert_eq!(
        std::env::current_exe().unwrap().file_name().unwrap(),
        "LifeOS.exe"
    );
    assert_eq!(unsafe { startup_setting(-1) }, 0);
    assert_eq!(unsafe { startup_setting(1) }, 1);
    assert_eq!(unsafe { startup_setting(-1) }, 1);
}
