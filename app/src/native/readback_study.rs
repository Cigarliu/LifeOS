//! Isolate upload, staging, OCR, and annotation in separate release processes.
//! Only synthetic textures. No desktop capture, 2 s scheduler or encoder.
use super::{cpu, Archive, Device};
use crate::{archive::Sample, ocr::Scanner};
use lifeos_win::{bridge::ReadbackBatch, platform::texture_upload};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    mem::size_of,
    path::Path,
    ptr, thread,
    time::{Duration, Instant},
};
use windows::{
    core::Interface,
    Win32::{
        Graphics::{
            Direct3D11::{ID3D11Device, D3D11_QUERY_DESC, D3D11_QUERY_EVENT},
            Dxgi::{
                IDXGIAdapter3, IDXGIDevice, DXGI_MEMORY_SEGMENT_GROUP_LOCAL,
                DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL, DXGI_QUERY_VIDEO_MEMORY_INFO,
            },
        },
        System::{
            ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX2},
            Threading::GetCurrentProcess,
        },
    },
};

const SIZE: (i32, i32) = (1920, 1080);
const FIRST: i64 = 1_800_000_000_000;

fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

fn wait_for_gpu(device: &Device) {
    // SAFETY: the native handle owns the borrowed device for this call.
    unsafe {
        let dev = ID3D11Device::from_raw_borrowed(&device.dev).unwrap();
        let ctx = dev.GetImmediateContext().unwrap();
        let mut query = None;
        dev.CreateQuery(
            &D3D11_QUERY_DESC {
                Query: D3D11_QUERY_EVENT,
                MiscFlags: 0,
            },
            Some(&mut query),
        )
        .unwrap();
        let query = query.unwrap();
        ctx.End(&query);
        ctx.Flush();
        let start = Instant::now();
        // windows-rs maps S_FALSE to Ok. Require the event's BOOL, too.
        loop {
            let mut ready = 0i32;
            ctx.GetData(&query, Some(ptr::from_mut(&mut ready).cast()), 4, 0)
                .unwrap();
            if ready != 0 {
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "WARP fence timeout"
            );
            thread::sleep(Duration::from_millis(1));
        }
    }
}

fn record(phase: &str, device: Option<&Device>) {
    let mut m = PROCESS_MEMORY_COUNTERS_EX2 {
        cb: size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32,
        ..Default::default()
    };
    // SAFETY: interfaces do not outlive device; counters are initialized in place.
    let gpu = unsafe {
        GetProcessMemoryInfo(GetCurrentProcess(), ptr::from_mut(&mut m).cast(), m.cb).unwrap();
        device.and_then(|d| {
            let dx: IDXGIDevice = ID3D11Device::from_raw_borrowed(&d.dev)?.cast().ok()?;
            let adapter: IDXGIAdapter3 = dx.GetAdapter().ok()?.cast().ok()?;
            Some(
                [
                    DXGI_MEMORY_SEGMENT_GROUP_LOCAL,
                    DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL,
                ]
                .map(|group| {
                    let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
                    adapter.QueryVideoMemoryInfo(0, group, &mut info).ok()?;
                    Some(info.CurrentUsage / 1024)
                }),
            )
        })
    };
    assert!(m.PrivateUsage != 0 && m.WorkingSetSize != 0);
    println!(
        "RB_STAGE {}",
        json!({
            "phase":phase, "ws_kib":m.WorkingSetSize/1024,"peak_ws_kib":m.PeakWorkingSetSize/1024,
            "private_ws_kib": (m.PrivateWorkingSetSize>0).then_some(m.PrivateWorkingSetSize/1024),
            "private_commit_kib":m.PrivateUsage/1024,"gpu_local_nonlocal_kib":gpu,
            "cpu_ms":cpu(),"pool_bytes":qppocr_kernels::buf::trim_free(usize::MAX).0
        })
    );
}

#[test]
#[ignore = "isolated WARP stages; run with qa/study-readback.py"]
fn synthetic_pair() {
    let root = std::path::PathBuf::from(env::var_os("RB_FIXTURES").unwrap());
    let mode = env::var("RB_MODE").unwrap();
    let (read, ocr, batch, index) = match mode.as_str() {
        "upload" => (false, false, false, false),
        "read" => (true, false, false, false),
        "read_batch" => (true, false, true, false),
        "ocr" => (true, true, false, false),
        "ocr_batch" => (true, true, true, false),
        "index" => (true, true, false, true),
        _ => panic!("unknown readback study mode"),
    };
    println!();
    record("start", None);
    let device = Device::open(true).unwrap();
    wait_for_gpu(&device);
    record("device", Some(&device));
    let textures = [device.alloc(SIZE).unwrap(), device.alloc(SIZE).unwrap()];
    for (i, t) in textures.iter().enumerate() {
        let pixels = fs::read(root.join(format!("{i}.bgra"))).unwrap();
        assert_eq!(pixels.len(), 1920 * 1080 * 4);
        unsafe { texture_upload(device.p.0, t.ptr(), pixels.as_ptr(), SIZE.0) };
        println!("RB_INPUT {i} {}", digest(&pixels));
    }
    wait_for_gpu(&device);
    record("loaded", Some(&device));
    let mut db = index.then(|| {
        let mut db = Archive::open(Path::new(":memory:")).unwrap();
        let app = db.label("synthetic".into(), String::new).unwrap();
        for i in 0..2 {
            let packet = fs::read(root.join(format!("{i}.avc"))).unwrap();
            db.store(
                &Sample {
                    m: i,
                    t: FIRST,
                    until: FIRST + 2000,
                    app,
                    size: SIZE,
                    hevc: false,
                },
                FIRST,
                None,
                &packet,
            )
            .unwrap();
        }
        db
    });
    record("prepared", Some(&device));
    let mut scanner = Scanner::default();
    let mut scratch = ReadbackBatch::default();
    for (i, t) in textures.iter().enumerate() {
        if read {
            let started = Instant::now();
            let rgb = if batch {
                // SAFETY: fixtures are single-sample BGRA on this thread and device.
                unsafe { scratch.rgb(t.ptr(), SIZE.0, SIZE.1) }.unwrap()
            } else {
                t.rgb(SIZE).unwrap()
            };
            let read_us = started.elapsed().as_micros() as u64;
            let rgb_digest = digest(&rgb);
            let mut scan = None;
            let mut scan_us = None;
            if ocr {
                let start = Instant::now();
                let out = crate::budget::paced(16, |_| true, || scanner.scan_rgb(i, SIZE, rgb))
                    .0
                    .unwrap();
                scan_us = Some(start.elapsed().as_micros() as u64);
                assert!(!out.text.is_empty() && !out.boxes.is_empty());
                let bytes = serde_json::to_vec(&(&out.text, &out.boxes, &out.chars)).unwrap();
                scan = Some(
                    json!({"digest":digest(&bytes),"lines":out.boxes.len(),"retries":out.retried,"improved":out.improved}),
                );
                if let Some(db) = db.as_mut() {
                    db.annotate_ocr(i as i64, FIRST, &out, false).unwrap();
                    let m = db.moment(i as i64, FIRST).unwrap();
                    assert_eq!(m["ocr_indexed"], true);
                    assert!(m["text"].as_str().is_some_and(|t| !t.is_empty()));
                }
            }
            println!(
                "RB_LANE {}",
                json!({"lane":i,"read_us":read_us,"rgb":rgb_digest,"ocr":scan,"scan_us":scan_us})
            );
        }
        record(["left", "right"][i], Some(&device));
    }
    drop(scratch);
    wait_for_gpu(&device);
    record("released", Some(&device));
    // Trigger the actual idle action without waiting the 20 s timer.
    scanner.idle();
    assert_eq!(qppocr_kernels::buf::trim_free(usize::MAX).0, 0);
    thread::sleep(Duration::from_millis(250));
    record("idle", Some(&device));
    drop(scanner);
    drop(db);
    drop(textures);
    wait_for_gpu(&device);
    record("no_textures", Some(&device));
    drop(device);
    record("closed", None);
}
