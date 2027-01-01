//! Synthetic dual 1080p Windows lifecycle. No physical desktop, user history,
//! model services or hardware encoder. All images are repository fixtures.
use super::{cpu, Archive, Device};
use crate::{archive::Sample, budget::Budget, indexing::Indexer};
use lifeos_win::{bridge::resident_memory, platform::texture_upload};
use serde_json::json;
use std::{
    env, fs,
    path::Path,
    time::{Duration, Instant},
};

#[test]
#[ignore = "dedicated WARP worker expiry probe"]
fn warp_idle() {
    let root = std::path::PathBuf::from(env::var_os("SYNTHETIC_DESKTOP_ROOT").unwrap());
    let cores = std::thread::available_parallelism().unwrap().get();
    let report = |phase: &str, tick: usize, elapsed: f64| {
        use windows::Win32::System::{
            ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX2},
            Threading::GetCurrentProcess,
        };
        let mut m = PROCESS_MEMORY_COUNTERS_EX2 {
            cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32,
            ..Default::default()
        };
        unsafe {
            GetProcessMemoryInfo(GetCurrentProcess(), std::ptr::from_mut(&mut m).cast(), m.cb)
                .unwrap();
        }
        let mut data = [0.; 2];
        assert_eq!(unsafe { resident_memory(data.as_mut_ptr()) }, 1);
        let pool = qppocr_kernels::buf::trim_free(usize::MAX).0;
        println!(
            "WARP_OCR {}",
            json!({"phase":phase,"tick":tick,"elapsed_s":elapsed,
            "cores":cores,"cpu_ms":cpu(),"private_ws":m.PrivateWorkingSetSize as f64 / 1048576.,"ws":data[0],"private":data[1],"pool_bytes":pool})
        );
    };
    println!();
    report("start", 0, 0.);
    let mut db = Archive::open(Path::new(":memory:")).unwrap();
    let app = db.label("synthetic".into(), String::new).unwrap();
    let mut idx = Indexer::new(true);
    let device = Device::open(true).unwrap();
    report("device", 0, 0.);
    let size = (1920, 1080);
    let textures = [device.alloc(size).unwrap(), device.alloc(size).unwrap()];
    let first = 1_800_000_000_000i64;
    for (i, name) in ["left", "right"].iter().enumerate() {
        let bgra = fs::read(root.join(format!("qa/samples/{name}.bgra"))).unwrap();
        assert_eq!(bgra.len(), 1920 * 1080 * 4);
        unsafe {
            texture_upload(device.p.0, textures[i].ptr(), bgra.as_ptr(), 1920);
        }
        let packet = fs::read(root.join(format!("target/live-{name}.avc"))).unwrap();
        db.store(
            &Sample {
                m: i as i64,
                t: first,
                until: first + 2000,
                app,
                size,
                hevc: false,
            },
            first,
            None,
            &packet,
        )
        .unwrap();
    }
    report("loaded", 0, 0.);
    let start = Instant::now();
    let mut budget = Budget::default();
    let mut done = None;
    let mut sent = [0; 2];
    let mut last_cpu = cpu();
    let mut last_ms = 0.;
    for tick in 0..150 {
        let due = Duration::from_secs(tick as u64 * 2);
        std::thread::sleep(due.saturating_sub(start.elapsed()));
        let now = start.elapsed().as_secs_f64();
        let t = first + 2000 * tick as i64;
        if tick > 0 {
            let c = cpu();
            budget.sample(now * 1000. - last_ms, c - last_cpu, cores);
            last_ms = now * 1000.;
            last_cpu = c;
            db.extend_pair(first, first, t + 2000).unwrap();
        }
        idx.collect(&db).unwrap();
        if let Some(err) = idx.take_fault() {
            panic!("index error {err}");
        }
        let changed = [tick == 0; 2];
        if let Some(i) = idx.choose(t, changed, 2, &mut budget) {
            sent[i] += 1;
            idx.offer_rgb(i, t, changed[i], size, || textures[i].rgb(size));
        }
        if tick % 5 == 0 {
            let counters = device.counters(false);
            assert!(counters[0] > 0.);
        }
        if done.is_none() && sent == [1, 1] && idx.inactive() {
            for lane in 0..=1 {
                let m = db.moment(lane, first).unwrap();
                assert_eq!(m["ocr_indexed"], true);
                assert!(!m["text"].as_str().unwrap().is_empty());
            }
            done = Some(now);
        }
        let quiet = done.map_or(0., |at| now - at);
        let phase = if quiet >= 24. {
            "idle"
        } else if done.is_some() {
            "complete"
        } else {
            "indexing"
        };
        report(phase, tick, now);
        if quiet >= 34. && tick >= 30 {
            assert_eq!(sent, [1, 1]);
            if env::var_os("REQUIRE_IDLE_RELEASE").is_some() {
                assert_eq!(qppocr_kernels::buf::trim_free(usize::MAX).0, 0);
            }
            drop(idx);
            drop(db);
            drop(textures);
            drop(device);
            report("closed", tick, start.elapsed().as_secs_f64());
            return;
        }
    }
    panic!("timed out before both indexes and quiet period");
}
