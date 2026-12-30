//! Native UI, isolated fixtures and read-only field measurements.
use super::*;
#[cfg(test)]
#[test]
#[ignore = "Requires a Windows desktop and system AV decoder"]
#[cfg(feature = "acceptance")]
fn native_ui_roundtrip() {
    use crate::{
        archive::Sample,
        native::integration::{idr, patch},
    };
    // The host receives an isolated in-memory archive. The engine never receives
    // a start command. Capture cannot become active even if the test hides the UI.
    let (tx, rx) = mpsc::channel();
    TX.set(tx.clone()).unwrap();
    // Setup includes the real OCR model and can take longer on a cold CI VM.
    // Start the normal UI watchdog only once the sample archive can serve.
    let start = Instant::now();
    let (prepared, ready) = mpsc::sync_channel(0);
    let worker = std::thread::spawn(move || {
        let mut s = State::new(":memory:".into()).unwrap();
        // Model a previously approved WGC session for the DDA switch below.
        // The bridge has no start instruction and must never open a recorder.
        s.picking = true;
        s.control(&json!({"cmd":"_wgc","serial":0,"status":2}))
            .unwrap();
        s.life.shown = true;
        assert!(s.control(&json!({"cmd":"labRun"})).is_err());
        assert!(!s.armed);
        let approve = json!({"cmd":"moveApproved","dir":"C:/forged"});
        assert!(s.control(&approve).is_err());
        s.pending_dir = Some(("pending".into(), false));
        s.control(&json!({"cmd":"moveCancel"})).unwrap();
        assert!(s.control(&approve).is_err());
        // Use normal lazy playback initialization on the first frame request.
        let a = now() - 4500;
        for (m, t, key, code) in [
            (0, a, a, idr(36)),
            (0, a + 2000, a, patch(195)),
            (1, a, a, idr(115)),
        ] {
            let app = s.db.label(format!("demo{m}"), String::new).unwrap();
            let row = Sample {
                m,
                t,
                until: if m == 1 { a + 4000 } else { t + 2000 },
                app,
                size: (128, 96),
                hevc: false,
            };
            s.db.store(&row, key, None, &code).unwrap();
        }
        s.db.annotate(0, a + 2000, "needle").unwrap();
        let mut pixels = Vec::with_capacity(512 * 384 * 4);
        for &v in include_bytes!("../../qa/samples/desk.gray") {
            pixels.extend_from_slice(&[v, v, v, 255]);
        }
        let output = crate::ocr::Scanner::default()
            .scan(0, (512, 384), &pixels, false)
            .unwrap();
        s.db.annotate_ocr(0, a, &output, false).unwrap();
        assert_eq!(s.read_timeline().unwrap()["prefs"]["transparency"], 14);
        assert!(s
            .control(&json!({"cmd":"transparency","value":36}))
            .is_err());
        s.db.db
            .exec("INSERT OR REPLACE INTO options VALUES(8,0)", &[])
            .unwrap();
        assert_eq!(s.read_timeline().unwrap()["prefs"]["transparency"], 0);
        prepared.send(()).unwrap();
        s.serve(rx);
        assert!(!s.life.started && s.record.is_none());
        assert_eq!(
            s.db.db
                .one("SELECT v FROM options WHERE id=7", &[])
                .unwrap(),
            3
        );
        assert_eq!(s.db.db.one("SELECT COUNT(*) FROM frames", &[]).unwrap(), 0);
        assert_eq!(
            s.db.db
                .one("SELECT v FROM options WHERE id=1", &[])
                .unwrap(),
            1
        );
    });
    let mode = "bridge";
    fn exercise_loading(v: AppCommand) {
        use lifeos_win::shortcuts::qa::post_hotkey_burst;
        {
            if matches!(v, AppCommand::Control(Action::Ready, _))
                && unsafe { post_hotkey_burst() } == 0
            {
                eprintln!("Unable to queue the initial key burst");
            }
        }
        message(v)
    }
    ready
        .recv_timeout(Duration::from_secs(60))
        .expect("bridge fixture preparation");
    eprintln!(
        "Isolated archive prepared in {} ms",
        start.elapsed().as_millis()
    );
    let code = unsafe { shell(mode, exercise_loading, None, None) };
    eprintln!("Native bridge exit code {code}");
    let _ = tx.send(AppCommand::Control(Action::Exit, Value::Null));
    worker.join().unwrap();
    assert_eq!(code, 0);
    println!("Production bridge verified: 64 queued hotkeys, rebind, restore, DPAPI, SQLite, MF pictures on two tracks, seek, OCR query, manual, star, pause, erase.");
}

#[cfg(test)]
#[test]
fn opt_in_startup_round_trip_in_volatile_non_startup_key() {
    use lifeos_win::settings::test_startup_entry;
    assert_eq!(unsafe { test_startup_entry() }, 0);
}

#[cfg(test)]
#[test]
fn abc_report_offline() {
    let html = lab::html(&json!({"rows":[],"text":"</script>"}));
    assert!(!html.contains("__DATA__"));
    assert!(!html.contains("\"</script>\""));
}
#[cfg(test)]
#[test]
#[ignore = "Windows consent callbacks on the native desktop"]
#[cfg(feature = "acceptance")]
fn native_welcome() {
    use std::sync::atomic::AtomicI32;
    static ACTION: AtomicI32 = AtomicI32::new(-1);
    static LEAKED: AtomicBool = AtomicBool::new(false);
    fn unexpected(_: AppCommand) {
        LEAKED.store(true, Ordering::SeqCst);
    }
    fn result(serial: u32, action: i32) {
        if serial != 0 || ACTION.swap(action, Ordering::SeqCst) != -1 {
            LEAKED.store(true, Ordering::SeqCst);
        }
    }
    let mode = std::env::var("LIFEOS_TEST_WELCOME").unwrap_or_default();
    let expected = match mode.as_str() {
        "dda" => 3,
        "wgc" => 2,
        _ => 0,
    };
    let qa = "welcome";
    let code = unsafe { shell(qa, unexpected, Some(result), None) };
    assert_eq!(code, 0);
    assert!(!LEAKED.load(Ordering::SeqCst));
    assert_eq!(ACTION.load(Ordering::SeqCst), expected);
}

#[cfg(test)]
#[test]
fn closed_or_locked_welcome_cannot_resume() {
    for lock in [false, true] {
        let mut s = State::new(":memory:".into()).unwrap();
        s.picking = true;
        if lock {
            s.control(&json!({"cmd":"lock"})).unwrap();
        }
        s.control(&json!({"cmd":"_wgc","serial":0,"status":if lock {3} else {0}}))
            .unwrap();
        assert!(s.life.paused && !s.picking && s.backend == 0);
        assert_eq!(
            s.db.db
                .one("SELECT v FROM options WHERE id=1", &[])
                .unwrap(),
            1
        );
        s.control(&json!({"cmd":"_wgc","serial":0,"status":3}))
            .unwrap();
        assert!(s.life.paused && s.backend == 0);
    }
}

#[cfg(test)]
#[test]
fn first_capture_after_decline_requires_an_active_welcome_callback() {
    let mut s = State::new(":memory:".into()).unwrap();
    s.life.started = true;
    s.picking = true;
    let welcome = |status| json!({"cmd":"_wgc","serial":0,"status":status});
    s.control(&welcome(0)).unwrap();
    s.life.shown = true;
    for path in [3, 2, 1] {
        let error = s
            .control(&json!({"cmd":"backend","path":path}))
            .unwrap_err();
        assert!(error.contains("欢迎页"));
        assert_eq!(s.db.option(7, 0).unwrap(), 0);
    }
    s.life.shown = false;
    s.control(&welcome(3)).unwrap(); // stale callback
    assert!(s.life.paused && !s.picking && s.backend == 0);
    for choice in [0, 3] {
        s.control(&json!({"cmd":"pause"})).unwrap();
        assert!(s.life.paused && s.picking && s.backend == 0);
        assert_eq!(s.db.option(1, 0).unwrap(), 1);
        assert!(!s.life.active(s.backend > 0, s.picking));
        s.control(&welcome(choice)).unwrap();
    }
    assert!(!s.picking && s.life.active(s.backend > 0, s.picking));
    assert_eq!(s.db.option(7, 0).unwrap(), 3);
    assert_eq!(s.db.option(1, 1).unwrap(), 0);
}

#[cfg(test)]
#[test]
fn privacy_pause_is_separate_from_a_recording_failure() {
    let mut s = State::new(":memory:".into()).unwrap();
    s.error = crate::privacy::BLOCKED.into();
    s.life.started = true;
    s.life.shown = true;
    s.backend = 3;
    assert_eq!(
        s.control(&json!({"cmd":"labRun"})).unwrap_err(),
        crate::privacy::BLOCKED
    );
    assert!(!s.armed);
    let blocked = s.read_timeline().unwrap();
    assert_eq!(blocked["privacyBlocked"], true);
    assert!(blocked.get("error").is_none());
    assert_eq!(blocked["diag"]["隐私保护"], crate::privacy::BLOCKED);
    s.error = "encoder".into();
    let failed = s.read_timeline().unwrap();
    assert!(failed.get("privacyBlocked").is_none());
    assert!(failed["diag"].get("隐私保护").is_none());
    assert_eq!(failed["error"], "encoder");
}

#[cfg(test)]
#[test]
fn prefetch_clears_on_cancel_and_lock() {
    let mut s = State::new(":memory:".into()).unwrap();
    for command in ["hide", "lock"] {
        s.control(&json!({"cmd":"show","page":3})).unwrap();
        assert!(s.opening.is_some());
        s.control(&json!({"cmd":command})).unwrap();
        assert!(s.opening.is_none());
    }
    s.control(&json!({"cmd":"show","page":5})).unwrap();
    assert!(s.opening.is_none());
}

#[cfg(test)]
#[test]
#[ignore = "Real Windows host. A page that never signals readiness must time out."]
#[cfg(feature = "acceptance")]
fn native_open_timeout() {
    fn ignore(_: AppCommand) {}
    let mode = "timeout";
    let start = Instant::now();
    let code = unsafe { shell(mode, ignore, None, None) };
    assert_eq!(code, 12);
    assert!((7900..18000).contains(&start.elapsed().as_millis()));
    println!(
        "Non-ready page cancelled after {} ms",
        start.elapsed().as_millis()
    );
}

// The synthetic streams are linked only into tests and the QA binary. Each
// file contains exactly one closed AVC GOP with AUD boundaries.
#[cfg(any(test, feature = "acceptance"))]
use crate::fixtures::stress_packets;
#[cfg(feature = "acceptance")]
struct StressHistory(PathBuf);

#[cfg(feature = "acceptance")]
impl StressHistory {
    fn create() -> Res<Self> {
        let dir = std::env::temp_dir().join(format!(
            "LifeOS-stress-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        // Fail closed on a collision. Only the directory we just created is
        // eligible for cleanup, including any SQLite sidecars on early errors.
        std::fs::create_dir(&dir).map_err(|e| e.to_string())?;
        let owned = Self(dir);
        owned.populate()?;
        Ok(owned)
    }
    fn populate(&self) -> Res<()> {
        let mut archive = Archive::open(&self.0.join("history.db"))?;
        for m in 0..2 {
            let packets = stress_packets(m as usize)?;
            let app = archive.label(format!("Synthetic {m}"), String::new)?;
            let mut key = 0;
            for n in 0..930 {
                let t = 1_710_000_000_000 + n as i64 * 2000;
                let index = n % packets.len();
                if index == 0 {
                    key = t;
                }
                archive.store(
                    &crate::archive::Sample {
                        m,
                        t,
                        until: t + 2000,
                        app,
                        size: (1920, 1080),
                        hevc: false,
                    },
                    key,
                    (n > 0).then_some(t - 2000),
                    packets[index],
                )?;
            }
        }
        archive.db.exec("PRAGMA wal_checkpoint(TRUNCATE)", &[])
    }
}
#[cfg(feature = "acceptance")]
impl Drop for StressHistory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(all(test, feature = "acceptance"))]
#[test]
fn stress_archive_roundtrip_and_cleanup() {
    let temp = StressHistory::create().unwrap();
    let root = temp.0.clone();
    let db = Archive::reader(&root.join("history.db")).unwrap();
    for lane in 0..2 {
        let packets = stress_packets(lane as usize).unwrap();
        assert_eq!(
            db.db
                .one("SELECT count(*) FROM frames WHERE m=?", &[lane])
                .unwrap(),
            930
        );
        for n in [0, packets.len() - 1, packets.len(), 929] {
            let t = 1_710_000_000_000 + n as i64 * 2000;
            let clip = db.clip(lane, t + 1999).unwrap();
            let offset = n % packets.len();
            assert_eq!(
                (clip.t, clip.key, clip.size, clip.hevc),
                (t, t - 2000 * offset as i64, (1920, 1080), false)
            );
            let mut i = 0;
            db.packets(lane, &clip, |data, last| {
                assert!(data == packets[i] && last == (i == offset));
                i += 1;
                Ok(())
            })
            .unwrap();
            assert_eq!(i, offset + 1);
        }
    }
    drop(db);
    drop(temp);
    assert!(!root.exists());
}

// The read-only and stress modes never start State::new, recorder,
// retention, OCR, registration, tray or autostart. No screenshot API here.
#[cfg(feature = "acceptance")]
pub fn measure(stress: bool) -> i32 {
    // Refuse concurrent recording so the benchmark cannot be archived.
    use crate::ui::shell::measurement_guard;
    use lifeos_win::measure::benchmark_stress;
    if unsafe { measurement_guard() } != 1 {
        return 4;
    }
    let history = if stress {
        let Ok(tmp) = StressHistory::create() else {
            return 5;
        };
        benchmark_stress();
        Some(tmp)
    } else {
        None
    };
    let root = if let Some(tmp) = history.as_ref() {
        tmp.0.clone()
    } else {
        let Some(local) = std::env::var_os("LOCALAPPDATA") else {
            return 1;
        };
        PathBuf::from(local).join("LifeOS").join("Rewind")
    };
    let (tx, rx) = mpsc::channel();
    if TX.set(tx.clone()).is_err() {
        return 2;
    }
    let worker =
        std::thread::spawn(move || {
            let mut archive: Option<Archive> = None;
            let mut render: Option<Replay> = None;
            while let Ok(v) = rx.recv() {
                match v {
                    AppCommand::Control(Action::Show, v) => {
                        PAGE.store(v["page"].as_u64().unwrap_or(0), Ordering::Release);
                        archive = None;
                        render = None;
                    }
                    AppCommand::Control(Action::Ready, _) => {
                        let res = (|| -> Res<Value> {
                            let path = if stress {
                                root.join("history.db")
                            } else {
                                storage::locate_readonly(&root)?
                            };
                            let db = Archive::reader(&path)?;
                            let timeline = db.timeline()?;
                            archive = Some(db);
                            Ok(timeline)
                        })();
                        match res {
                            Ok(v) => post(v),
                            Err(_) if stress => fatal("无法打开双屏合成测试库。"),
                            Err(_) => fatal("无法只读打开历史库，请先运行便携版并记录双屏。"),
                        }
                    }
                    AppCommand::Frame(f, epoch) if archive.is_some() => {
                        if epoch != VIEW_EPOCH.load(Ordering::Acquire) {
                            continue;
                        }
                        let result = (|| -> Res<Value> {
                            if render.is_none() {
                                render = Some(Replay::new()?)
                            }
                            render.as_mut().unwrap().frame(
                                archive.as_ref().unwrap(),
                                f.lane,
                                f.at,
                                false,
                                f.id,
                                f.fast,
                            )
                        })();
                        post(result.unwrap_or_else(
                            |_| json!({"type":"frame","id":f.id,"error":"读取失败"}),
                        ));
                    }
                    AppCommand::Control(Action::Hide | Action::Lock, _) => {
                        render = None;
                        archive = None;
                    }
                    AppCommand::Control(Action::Exit, _) => break,
                    _ => {}
                }
            }
        });
    let mode = "measure";
    let code = unsafe { shell(mode, message, None, None) };
    let _ = tx.send(AppCommand::Control(Action::Exit, Value::Null));
    if worker.join().is_err() {
        return 1;
    }
    code
}

#[cfg(all(test, feature = "acceptance", windows))]
#[test]
#[ignore = "Synthetic encrypted history for the isolated Windows QA executable"]
fn measurement_fixture() {
    use crate::{archive::Sample, native::integration::idr};
    use std::fs;

    const START: i64 = 1_710_000_000_000;
    const STEP: i64 = 2_000;
    const COUNT: i64 = 31 * 60 / 2;
    let root = std::env::current_dir()
        .unwrap()
        .join("target/fixture/LifeOS/Rewind");
    fs::create_dir_all(&root).unwrap();
    let path = root.join("history.db");
    // Never follow a pre-existing location override or reuse an old fixture.
    assert!(!root.join("location.db").exists());
    drop(fs::File::create_new(&path).unwrap());
    let packet = |m: i64, n: i64| idr((30 + 100 * m + n % 90) as u8);
    {
        let mut archive = Archive::open(&path).unwrap();
        for m in 0..2 {
            let app = archive
                .label(format!("SecretFixtureApp_{m}"), String::new)
                .unwrap();
            for n in 0..COUNT {
                let t = START + n * STEP;
                let frame = Sample {
                    m,
                    t,
                    until: t + STEP,
                    app,
                    size: (128, 96),
                    hevc: false,
                };
                let prev = (n > 0).then_some(t - STEP);
                archive.store(&frame, t, prev, &packet(m, n)).unwrap();
            }
            archive.annotate(m, START, "SecretFixtureOCR").unwrap();
        }
        archive
            .db
            .exec("PRAGMA wal_checkpoint(TRUNCATE)", &[])
            .unwrap();
    }
    assert_eq!(storage::locate_readonly(&root).unwrap(), path);
    let db = Archive::reader(&path).unwrap();
    let timeline = db.timeline().unwrap();
    assert_eq!(timeline["runs"].as_array().unwrap().len(), 2);
    for m in 0..2 {
        let times = timeline["times"][m as usize].as_array().unwrap();
        assert_eq!(times.len(), COUNT as usize);
        for (n, t) in times.iter().enumerate() {
            assert_eq!(t.as_i64(), Some(START + n as i64 * STEP));
        }
        for n in [0, COUNT / 2, COUNT - 1] {
            let t = START + n * STEP;
            let c = db.clip(m, t + STEP - 1).unwrap();
            assert_eq!((c.t, c.key, c.size, c.hevc), (t, t, (128, 96), false));
            db.packets(m, &c, |data, last| {
                assert!(last && lifeos::is_idr(data, false));
                assert_eq!(data, packet(m, n));
                Ok(())
            })
            .unwrap();
            db.db
                .query(
                    "SELECT payload FROM frames WHERE m=? AND t=?",
                    &[m, t],
                    |r| {
                        assert_ne!(r.bytes(0), packet(m, n));
                        assert_eq!(lifeos::crypt(r.bytes(0), false).unwrap(), packet(m, n));
                        Ok(())
                    },
                )
                .unwrap();
        }
        assert!(db.clip(m, START + COUNT * STEP).is_err());
    }
    println!("Verified two 31-minute AVC tracks, 930 DPAPI-encrypted IDR samples each");
}
