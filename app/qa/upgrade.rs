// Appended only to a temporary copy of the prior release's updater/host.rs by upgrade.py.
// Exercise its private production entry points. No production endpoint, policy,
// or executable is patched. The HTTP fixture replaces only the GitHub transport.
#[cfg(test)]
mod upgrade {
    use super::*;
    use crate::archive::{Archive, Sample};
    use crate::native::integration::idr;

    include!("upgrade-protocol.rs");

    fn profile() -> PathBuf {
        assert_eq!(env!("CARGO_PKG_VERSION"), env!("UPGRADE_VERSION"));
        let profile =
            PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap()).join("LifeOS/Rewind");
        assert!(profile.is_absolute() && profile.join("upgrade-fixture").is_file());
        profile
    }

    #[test]
    #[ignore]
    fn seed() {
        let root = profile();
        let history = root.join("history.db");
        assert!(!history.exists());
        let mut db = Archive::open(&history).unwrap();
        db.set_option(1, 1).unwrap(); // Paused, no capture backend selected.
        db.set_option(5, 30).unwrap();
        let app = db.label("Upgrade QA".into(), String::new).unwrap();
        let t = crate::now() - 12_000;
        let sample = Sample {
            m: 0,
            t,
            until: t + 2_000,
            app,
            size: (128, 96),
            hevc: false,
        };
        db.store(&sample, t, None, &idr(73)).unwrap();
        db.annotate(0, t, "Synthetic upgrade bookmark").unwrap();
        db.star(0, t, true).unwrap();
        preferences().save(&root).unwrap();
    }

    #[test]
    #[ignore]
    fn reopen() {
        let root = profile();
        let db = Archive::reader(&root.join("history.db")).unwrap();
        assert_eq!(db.option(1, 0).unwrap(), 1);
        assert_eq!(db.option(5, 0).unwrap(), 30);
        assert_eq!(db.option(7, 0).unwrap(), 0);
        let stars = db.stars().unwrap();
        assert_eq!(stars.len(), 1);
        let (m, t) = stars[0];
        let clip = db.clip(m, t).unwrap();
        db.packets(m, &clip, |packet, last| {
            assert!(last && packet == idr(73));
            Ok(())
        })
        .unwrap();
        let prefs = Preferences::load(&root);
        assert_eq!(prefs, preferences());
    }

    #[tokio::test(flavor = "current_thread")]
    #[ignore]
    async fn transfer() {
        let dir = profile().join("Updates");
        let port = std::env::var("UPGRADE_PORT")
            .unwrap()
            .parse::<u16>()
            .unwrap();
        let base = format!("http://127.0.0.1:{port}");
        let transport = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(30))
            .build()
            .unwrap();
        let kind = std::env::var("UPGRADE_KIND").unwrap();
        assert!(matches!(
            kind.as_str(),
            "Setup" | "LegacySetup" | "Portable"
        ));
        let setup = kind != "Portable";
        let (file, r) = verified(transport, &base, setup, &dir).await;
        assert_eq!(r.version, "0.9.7");
        assert_eq!(r.sha, std::env::var("UPGRADE_SHA256").unwrap());
        if kind == "Setup" && env!("UPGRADE_VERSION") == "0.9.1" {
            // Separate contract for 0.9.7's unattended update flag.
            fs::copy(&file.0, "verified-setup.exe").unwrap();
        } else {
            let current = std::env::current_exe().unwrap();
            assert_eq!(current.file_name().unwrap(), "LifeOS.exe");
            assert_eq!(installed(&current), setup);
            if kind == "LegacySetup" {
                // Identify the exact child started below. The old launcher
                // itself supplies /NORESTART /SP-, without /LIFEOSUPDATE.
                fs::write("legacy-image.txt", file.0.to_str().unwrap()).unwrap();
            }
            assert_eq!(unsafe { crate::ui::shell::unique_instance() }, 1);
            let update = Install { file, r, setup };
            update
                .launch(crate::ui::shell::release_for_upgrade)
                .unwrap();
        }
    }
}
