//! Run only this test in a fresh release process. OS peaks are cumulative,
//! not stage deltas. A and B must use the same two synthetic frames.
#![cfg(any(windows, target_os = "linux"))]

use super::{Output, Scanner};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{env, path::Path, time::Instant};

const W: usize = 1920;
const H: usize = 1080;

struct Memory {
    ws_kib: usize,
    peak_ws_kib: usize,
    private_commit_kib: Option<usize>,
    anon_rss_kib: Option<usize>,
}

#[cfg(windows)]
fn memory() -> Memory {
    use windows::Win32::System::{
        ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX},
        Threading::GetCurrentProcess,
    };
    let mut m = PROCESS_MEMORY_COUNTERS_EX {
        cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..Default::default()
    };
    // SAFETY: the output is the full extended structure with the matching cb.
    unsafe {
        GetProcessMemoryInfo(GetCurrentProcess(), std::ptr::from_mut(&mut m).cast(), m.cb).unwrap();
    }
    Memory {
        ws_kib: m.WorkingSetSize / 1024,
        peak_ws_kib: m.PeakWorkingSetSize / 1024,
        private_commit_kib: Some(m.PrivateUsage / 1024),
        anon_rss_kib: None,
    }
}

#[cfg(target_os = "linux")]
fn memory() -> Memory {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let kib = |key: &str| {
        status
            .lines()
            .find_map(|s| s.strip_prefix(key))
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap()
            .parse::<usize>()
            .unwrap()
    };
    Memory {
        ws_kib: kib("VmRSS:"),
        peak_ws_kib: kib("VmHWM:"),
        private_commit_kib: None,
        anon_rss_kib: Some(kib("RssAnon:")),
    }
}

fn thread_us() -> Option<u64> {
    #[cfg(windows)]
    return crate::budget::thread_ms().map(|v| v * 1000);
    #[cfg(target_os = "linux")]
    std::fs::read_to_string("/proc/thread-self/schedstat")
        .ok()?
        .split_whitespace()
        .next()?
        .parse::<u64>()
        .ok()
        .map(|ns| ns / 1000)
}

// Read only one RGB frame per job, like the actual background queue.
fn frame(dir: Option<&Path>, lane: usize, patch: bool) -> Vec<u8> {
    let mut rgb = vec![255; W * H * 3];
    if let Some(dir) = dir {
        use std::io::Read;
        let mut f = std::fs::File::open(dir.join(["left.rgb", "right.rgb"][lane])).unwrap();
        assert_eq!(f.metadata().unwrap().len(), rgb.len() as u64);
        f.read_exact(&mut rgb).unwrap();
    } else {
        let gray = include_bytes!("../../qa/samples/desk.gray");
        let (x, y) = [(64, 32), (800, 220)][lane];
        for j in 0..768 {
            let start = ((j + y) * W + x) * 3;
            for (i, pair) in rgb[start..start + 3072].chunks_exact_mut(6).enumerate() {
                pair.fill(gray[(j / 2) * 512 + i]);
            }
        }
    }
    if patch {
        for row in rgb.chunks_exact_mut(W * 3).skip(100).take(50) {
            row[300..1140].fill(77);
        }
    }
    rgb
}

fn measure(round: usize, stage: &str, run: impl FnOnce() -> Option<Output>) -> Option<String> {
    let cpu = thread_us();
    let start = Instant::now();
    let out = run();
    let wall_us = start.elapsed().as_micros() as u64;
    let thread_cpu_us = cpu.zip(thread_us()).map(|(a, b)| b.saturating_sub(a));
    let mem = memory();
    // A nonbinding limit only reads the pool. Never trim it to pass a gate.
    let pool_bytes = qppocr_kernels::buf::trim_free(usize::MAX).0;
    let digest = out.as_ref().map(|o| {
        assert!(!o.text.is_empty());
        assert_eq!(o.boxes.len(), o.chars.len());
        let bytes = serde_json::to_vec(&(&o.text, &o.boxes, &o.chars)).unwrap();
        Sha256::digest(&bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    });
    let row = json!({
        "round": round, "stage": stage, "ws_kib": mem.ws_kib,
        "peak_ws_kib": mem.peak_ws_kib, "private_commit_kib": mem.private_commit_kib,
        "anon_rss_kib": mem.anon_rss_kib, "pool_bytes": pool_bytes,
        "wall_us": wall_us, "thread_cpu_us": thread_cpu_us, "digest": digest,
        "lines": out.as_ref().map(|o| o.boxes.len()),
        "retries": out.as_ref().map(|o| o.retried),
        "improved": out.as_ref().map(|o| o.improved),
    });
    println!("LIFEOS_OCR_MEMORY {row}");
    if matches!(stage, "idle" | "reset")
        && env::var("LIFEOS_MEMORY_ASSERT_IDLE").as_deref() == Ok("1")
    {
        assert_eq!(pool_bytes, 0, "{stage} retained {pool_bytes} bytes");
    }
    digest
}

#[test]
#[ignore = "isolated release OCR memory and output parity"]
fn memory_cycle() {
    let dir = env::var_os("LIFEOS_MEMORY_RGB").map(std::path::PathBuf::from);
    let rounds = env::var("LIFEOS_MEMORY_ROUNDS").map_or(3, |s| s.parse::<usize>().unwrap());
    assert!((1..=100).contains(&rounds));
    let mut expected = None;
    println!();
    measure(0, "start", || None);
    for round in 1..=rounds {
        let mut scanner = Scanner::default();
        let scan = |s: &mut Scanner, stage, lane, patch, kind| {
            let rgb = frame(dir.as_deref(), lane, patch);
            measure(round, stage, || {
                // Use automatic detector checkpoints, excluding throttle sleeps
                // and source file I/O from the work/CPU comparison.
                let out = crate::budget::paced(
                    16,
                    |_| true,
                    || s.scan_rgb(lane, (W as i32, H as i32), rgb),
                )
                .0
                .unwrap();
                assert_eq!(out.kind, kind);
                Some(out)
            })
            .unwrap()
        };
        let left = scan(&mut scanner, "left", 0, false, "全屏");
        let right = scan(&mut scanner, "right", 1, false, "全屏");
        assert_eq!(left, scan(&mut scanner, "reuse", 0, false, "复用"));
        let patch = scan(&mut scanner, "patch", 0, true, "增量");
        // Directly exercise the 20 s expiry action without a wall-clock wait.
        measure(round, "idle", || {
            scanner.idle();
            None
        });
        assert!(scanner.engine.is_none());
        assert_eq!(
            right,
            scan(&mut scanner, "post_idle_reuse", 1, false, "复用")
        );
        assert!(scanner.engine.is_none());
        let reload = scan(&mut scanner, "reload", 0, false, "增量");
        assert!(scanner.engine.is_some());
        measure(round, "reset", || {
            drop(scanner);
            None
        });
        let results = [left, right, patch, reload];
        assert_eq!(expected.get_or_insert_with(|| results.clone()), &results);
    }
}

// Keep a single scanner alive across all frames of the two immutable clips.
// Emitting hashes instead of recognized content keeps CI logs compact.
#[test]
#[ignore = "run both builds with qa/compare-ocr-memory.py --stream"]
fn clip_parity() {
    let root = std::path::PathBuf::from(env::var_os("LIFEOS_MEMORY_RGB").unwrap());
    let mut scanner = Scanner::default();
    println!();
    for i in 0..13 {
        for lane in 0..2 {
            if lane == 1 && i >= 11 {
                continue;
            }
            let rgb = std::fs::read(root.join(format!("{lane}-{i}.rgb"))).unwrap();
            assert_eq!(rgb.len(), W * H * 3);
            let o = crate::budget::paced(
                16,
                |_| true,
                || scanner.scan_rgb(lane, (W as i32, H as i32), rgb),
            )
            .0
            .unwrap();
            assert_eq!(o.boxes.len(), o.chars.len());
            assert!(!o.text.is_empty());
            let bytes =
                serde_json::to_vec(&(&o.text, &o.boxes, &o.chars, &o.kind, o.retried, o.improved))
                    .unwrap();
            let hash: String = Sha256::digest(bytes)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            println!("LIFEOS_CLIP {lane} {i} {hash}");
        }
    }
}
