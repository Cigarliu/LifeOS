//! Isolated hardware field test. Exercise the actual encoder, DPAPI archive
//! and decoder without opening a real desktop capture or user history.
use super::*;
use std::{
    ffi::CStr,
    fs,
    path::{Path, PathBuf},
    process::Command,
    thread,
};

const SIZE: Size = (1920, 1080);
const REPORT: &str = "LifeOS-064-HEVC.json";
extern "C" {
    fn trace_init() -> i32;
    fn trace_mark(stage: *const std::ffi::c_char, lane: i32, frame: i32);
    fn enc_shutdown_stats(out: *mut u32);
    fn enc_take_quality_failure(out: *mut u32) -> *const std::ffi::c_char;
    fn enc_probe_unknown_quality();
    fn enc_probe_count() -> u32;
}
fn blocked_at(frame: i32, pending: usize) -> Value {
    let mut fields = [0u32; 4];
    // Same worker as Stream::prepare. The native side returns a string literal
    // and copies HRESULT, expected value, VARTYPE and numeric readback.
    let ptr = unsafe { enc_take_quality_failure(fields.as_mut_ptr()) };
    let mut event = json!({"frame":frame, "pending":pending});
    if ptr.is_null() {
        event["stage"] = json!("stream.restartWithoutControlFailure");
        return event;
    }
    let stage = unsafe { CStr::from_ptr(ptr) }.to_string_lossy();
    event["stage"] = json!(stage);
    if stage != "ICodecAPI.unavailable" {
        event["hresult"] = json!(format!("0x{:08X}", fields[0]));
    }
    if stage.starts_with("GetValue.") || stage.starts_with("SetValue.") {
        event["expected"] = json!(fields[1]);
    }
    if stage.starts_with("GetValue.") {
        event["variantType"] = json!(fields[2]);
        event["actual"] = match fields[2] {
            3 => json!(fields[3] as i32), // VT_I4
            19 => json!(fields[3]),       // VT_UI4
            _ => Value::Null,
        };
    }
    event
}
fn mark(stage: &CStr, lane: usize, frame: i32) {
    unsafe { trace_mark(stage.as_ptr(), lane as i32 + 1, frame + 1) }
}
fn time(n: i32) -> i64 {
    1000 + 2000 * i64::from(n)
}
// Bright/dark markers allow checking lane identity and frame order after a
// random seek. The rest of the pattern is deterministic in both profiles.
fn marker(lane: usize, n: i32, bit: usize) -> u8 {
    if ((lane << 6) | n as usize) & (1 << bit) == 0 {
        224
    } else {
        32
    }
}
fn paint(frame: &mut [u8], lane: usize, n: i32) {
    let phase = if lane == 0 { n.min(59) as usize } else { 0 };
    for (y, row) in frame.chunks_exact_mut(1920 * 4).enumerate() {
        for (x, run) in row.chunks_exact_mut(16 * 4).enumerate() {
            let tone = if x < 14 && y < 128 {
                marker(lane, n, x / 2)
            } else {
                32 + (((x * 17 + y / 8 + phase * 11) ^ (x * y / 128 + phase * 7)) % 192) as u8
            };
            for pixel in run.chunks_exact_mut(4) {
                pixel.copy_from_slice(&[tone, tone, tone, 255]);
            }
        }
    }
}
// These checks run only inside the fixed-quality hardware QA child, against
// the archive it has just generated. No desktop, model or user history.
fn markers_match(lane: usize, n: i32, rect: [u32; 6], bgr: &[u8]) -> bool {
    let [x, y, w, h, ow, oh] = rect.map(|v| v as usize);
    if !matches!(
        rect,
        [0, 0, 1920, 1080, 640, 360] | [32, 16, 192, 96, 192, 96]
    ) || bgr.len() != ow * oh * 3
    {
        return false;
    }
    // The detail deliberately starts one bit into the source: a crop that
    // silently fell back to the origin must fail even at the right size.
    (x / 32..7).all(|bit| {
        let col = (bit * 32 + 16 - x) * ow / w;
        let row = (64 - y) * oh / h;
        marker(lane, n, bit).abs_diff(bgr[(row * ow + col) * 3 + 1]) <= 36
    })
}
fn vision_probe(device: &Device, db: &Archive) -> Res<Value> {
    use crate::{native::Decoded, vision};
    let mut samples = Vec::new();
    let mut direct_count = 0;
    let mut passed = true;
    for lane in 0..2 {
        for n in [29, 60] {
            for detail in [false, true] {
                mark(
                    if detail {
                        c"ask-detail"
                    } else {
                        c"ask-preview"
                    },
                    lane,
                    n,
                );
                let begin = Instant::now();
                let clip = db.clip(lane as i64, time(n))?;
                if clip.t != time(n) || !clip.hevc || clip.size != SIZE {
                    return Err("Invalid visual sample".into());
                }
                let region =
                    detail.then_some([32. / 1920., 16. / 1080., 192. / 1920., 96. / 1080.]);
                let rect = vision::geometry(SIZE, 640, region)?;
                let mut decoder = Decoder::open(device, SIZE, true)?;
                let image = decoder.read_target(db, lane as i64, &clip, Some(rect))?;
                let decoder_info = decoder.info.clone();
                drop(decoder);
                let (mut pixels, direct) = match image {
                    Decoded::CroppedBgr(v) => (v, true),
                    Decoded::Nv12(v) => (vision::resize(&v, SIZE, rect), false),
                };
                let decode_us = begin.elapsed().as_micros() as u64;
                let correct = markers_match(lane, n, rect, &pixels);
                passed &= correct;
                direct_count += usize::from(direct);
                let jpeg = vision::encode(&mut pixels, rect[4] as _, rect[5] as _)?;
                let total_us = begin.elapsed().as_micros() as u64;
                samples.push(json!({"lane":lane,"frame":n,"detail":detail,"rect":rect,
                  "d3d11VideoProcessor":direct,"markerPass":correct,"decoder":decoder_info,
                  "toBgrUs":decode_us,"withJpegUs":total_us,"jpegBytes":jpeg.len()}));
            }
        }
    }
    Ok(
        json!({"pass":passed,"samples":samples,"d3d11Count":direct_count,
              "nv12FallbackCount":samples.len()-direct_count}),
    )
}
fn probe(frames: i32, blocked: &mut [Value; 2]) -> Res<Value> {
    mark(c"device", 0, 0);
    let device = Device::open(false)?;
    let mut db = Archive::open(Path::new(":memory:"))?;
    let label = db.label("synthetic".into(), String::new)?;
    let mut streams = Vec::with_capacity(2);
    for lane in 0..2 {
        mark(c"create", lane, 0);
        streams.push(Stream::new(&device, SIZE, true, streams.first())?);
    }
    let mut pixels = vec![0u8; 1920 * 1080 * 4];
    let mut pending_at_30 = [None; 2];
    for n in 0..frames {
        for (lane, s) in streams.iter_mut().enumerate() {
            mark(c"upload", lane, n);
            paint(&mut pixels, lane, n);
            s.tex.test_upload(&device, &pixels, SIZE.0);
            mark(c"poll", lane, n);
            let start = Instant::now();
            while !s.stored.pending.is_empty() {
                s.pump(&db, false)?;
                // Allow hardware to catch up before a possible switch, but
                // preserve production's refusal to adapt with queued data.
                if !matches!(n, 30 | 60)
                    || s.stored.pending.is_empty()
                    || start.elapsed() >= Duration::from_millis(120)
                {
                    break;
                }
                thread::sleep(Duration::from_millis(1));
            }
            mark(c"prepare", lane, n);
            let damage = if lane == 0 && n < 60 { 920 } else { 12 };
            let pending = s.stored.pending.len();
            if n == 30 {
                pending_at_30[lane] = Some(pending);
            }
            let prepared = s.prepare(&device, &db, Some(damage), time(n));
            if (s.adaptive.blocked || prepared.is_err()) && blocked[lane].is_null() {
                blocked[lane] = blocked_at(n, pending);
            }
            prepared?;
            if (lane == 1 || n < 30 || n == 60) && s.adaptive.quality != adaptive::NORMAL {
                return Err("Unexpected quality outside sustained motion".into());
            }
            mark(c"submit+seal", lane, n);
            s.submit(&db, lane, time(n), label)?;
        }
    }
    let mut lanes = Vec::new();
    for (lane, s) in streams.iter_mut().enumerate() {
        mark(c"drain", lane, frames - 1);
        s.pump(&db, true)?;
        s.stored.close(&db, lane as i64, time(frames))?;
        if s.stored.committed != frames as u64 || !s.stored.pending.is_empty() {
            return Err("Incomplete capture".into());
        }
        let a = &s.adaptive;
        lanes.push(json!({"encoder":s.codec.info,"frames":s.stored.committed,
            "bytes":s.stored.video_bytes,"adaptive":a.enabled,"q70Submitted":a.at_motion,
            "firstBlock":blocked[lane],"pendingAtFrame30":pending_at_30[lane],
            "switches":a.switches,"blocked":a.blocked,"finalQuality":a.quality}));
    }
    // Keep this close to the failure window seen in the independent probe.
    // Allocation sizes are stress inputs, not a statement of root cause.
    mark(c"shutdown", 0, frames - 1);
    drop(streams);
    for n in 0..4 {
        mark(c"post-shutdown-DPAPI", 0, n);
        let source = vec![0x5Au8; if n % 2 == 0 { 459_639 } else { 2_826_878 }];
        let cipher = lifeos::crypt(&source, true)?;
        if lifeos::crypt(&cipher, false)? != source {
            return Err("DPAPI mismatch".into());
        }
    }
    let mut shutdown = [0u32; 3];
    unsafe { enc_shutdown_stats(shutdown.as_mut_ptr()) }
    let mut probes = Vec::new();
    for lane in 0..2 {
        for n in [0, 29, 30, 59, 60].into_iter().filter(|n| *n < frames) {
            mark(c"decode", lane, n);
            let c = db.clip(lane as i64, time(n))?;
            if c.t != time(n) || !c.hevc || c.t - c.key > 64_000 {
                return Err("Invalid seek boundary".into());
            }
            let mut decoder = Decoder::open(&device, SIZE, true)?;
            let out = decoder.read(&db, lane as i64, &c)?;
            for bit in 0..7 {
                let actual = out[(64 * 1920 + bit * 32 + 16) * 4];
                if marker(lane, n, bit).abs_diff(actual) > 36 {
                    return Err("Decoded marker mismatch".into());
                }
            }
            paint(&mut pixels, lane, n);
            let error = pixels
                .chunks_exact(4)
                .zip(out.chunks_exact(4))
                .map(|(a, b)| u64::from(a[1].abs_diff(b[1])).pow(2))
                .sum::<u64>();
            let mse = error as f64 / (1920. * 1080.);
            let psnr = (mse > 0.).then(|| 10. * (255. * 255. / mse).log10());
            probes.push(json!({"lane":lane,"frame":n,"idrDistance":(c.t-c.key)/2000,
                "grayMse":mse,"grayPsnrDb":psnr}));
        }
    }
    let visual = if frames == 61 && std::env::var("LIFEOS_ADAPTIVE_HEVC").as_deref() == Ok("0") {
        vision_probe(&device, &db).unwrap_or_else(|e| json!({"pass":false,"error":e}))
    } else {
        Value::Null
    };
    mark(c"device-close", 0, frames - 1);
    let gpu = device.name.clone();
    drop(device);
    Ok(json!({"ok":shutdown[0]>=2 && shutdown[2]==0,"gpu":gpu,
        "mftClosed":shutdown[0],"mftConfirmed":shutdown[1],"mftTimeouts":shutdown[2],
        "mftUnverified":shutdown[0]-shutdown[1]-shutdown[2],
        "dpapiRounds":4,"randomSeeks":probes.len(),"askVision":visual,"probes":probes,"lanes":lanes}))
}

pub fn hevc_child() -> i32 {
    // Parent creates an empty, unique working directory for each attempt.
    let frames = match std::env::var("LIFEOS_QA_FRAMES").as_deref() {
        Ok("30") => 30,
        Ok("61") => 61,
        _ => return 3,
    };
    if unsafe { trace_init() } != 1 {
        return 3;
    }
    if frames == 61
        && std::env::var("LIFEOS_ADAPTIVE_HEVC").as_deref() == Ok("1")
        && std::env::var("LIFEOS_QA_NOTIMPL").as_deref() == Ok("1")
    {
        unsafe { enc_probe_unknown_quality() };
    }
    let mut blocked = [Value::Null, Value::Null];
    let mut result = probe(frames, &mut blocked)
        .unwrap_or_else(|e| json!({"ok":false,"error":e,"firstBlock":blocked[0]}));
    result["bypassCount"] = json!(unsafe { enc_probe_count() });
    if fs::File::create_new("result.json")
        .and_then(|mut file| std::io::Write::write_all(&mut file, result.to_string().as_bytes()))
        .is_err()
    {
        return 4;
    }
    if result["ok"] == true {
        mark(c"exit", 0, frames - 1);
        0
    } else {
        2
    }
}

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        for name in ["result.json", "last-stage.txt"] {
            let _ = fs::remove_file(self.0.join(name));
        }
        let _ = fs::remove_dir(&self.0);
    }
}
fn attempt(index: usize, frames: i32, enabled: bool, try_unknown: bool) -> std::io::Result<Value> {
    let dir = std::env::temp_dir().join(format!(
        "LifeOS-HEVC-{}-{}-{index}",
        std::process::id(),
        now()
    ));
    fs::create_dir(&dir)?;
    let scratch = Scratch(dir);
    let start = Instant::now();
    let mut child = Command::new(std::env::current_exe()?)
        .arg("--hevc-child")
        .current_dir(&scratch.0)
        .env("LIFEOS_ADAPTIVE_HEVC", if enabled { "1" } else { "0" })
        .env("LIFEOS_QA_NOTIMPL", if try_unknown { "1" } else { "0" })
        .env("LIFEOS_QA_FRAMES", frames.to_string())
        .spawn()?;
    let mut timeout = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if start.elapsed() < Duration::from_secs(90) => {
                thread::sleep(Duration::from_millis(50))
            }
            other => {
                let _ = child.kill();
                let status = child.wait()?;
                other?;
                timeout = true;
                break status;
            }
        }
    };
    let result = fs::read(scratch.0.join("result.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .unwrap_or(Value::Null);
    let stage = fs::read_to_string(scratch.0.join("last-stage.txt")).unwrap_or_default();
    let trace = stage
        .trim_end_matches('\0')
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    Ok(json!({"ok":status.success()&&!timeout&&result["ok"]==true,
        "framesPerLane":frames,"adaptiveRequested":enabled,"timeout":timeout,
        "exit":status.code().map(|code|format!("0x{code:08X}")),
        "milliseconds":start.elapsed().as_millis() as u64,"trace":trace,"result":result}))
}
// The 30-frame shutdown probes stop before the first eligible boundary.
// Compare only matched 61-frame runs, including both motion and static lanes.
fn comparison(fixed: &Value, adaptive: &Value) -> Value {
    let bytes = |run: &Value| -> Option<u64> {
        let lanes = run["result"]["lanes"].as_array()?;
        if run["ok"] != true || lanes.len() != 2 || lanes.iter().any(|l| l["frames"] != 61) {
            return None;
        }
        lanes[0]["bytes"]
            .as_u64()?
            .checked_add(lanes[1]["bytes"].as_u64()?)
    };
    let motion = &adaptive["result"]["lanes"][0];
    let status = if adaptive["ok"] != true {
        "probeFailed"
    } else if motion["adaptive"] != true {
        "notEnabled"
    } else if motion["blocked"] == true {
        "blocked"
    } else if motion["pendingAtFrame30"].as_u64().unwrap_or(0) > 0 {
        "pendingAtBoundary"
    } else if motion["q70Submitted"] == 30
        && motion["switches"] == 2
        && motion["finalQuality"] == 82
    {
        "switchedAndRestored"
    } else {
        "incompleteSwitch"
    };
    let base = bytes(fixed);
    let candidate = bytes(adaptive);
    let savings = base
        .zip(candidate)
        .filter(|(b, _)| *b > 0)
        .map(|(b, a)| 100.0 * (b as f64 - a as f64) / b as f64);
    json!({"status":status,"switchPass":status=="switchedAndRestored",
        "firstBlock":motion.get("firstBlock").unwrap_or(&adaptive["result"]["firstBlock"]),"fixedBytes":base,
        "adaptiveRunBytes":candidate,"observedSavingsPercent":savings})
}
fn needs_notimpl_probe(run: &Value) -> bool {
    let lane = &run["result"]["lanes"][0];
    let first = &lane["firstBlock"];
    run["ok"] == true
        && run["framesPerLane"] == 61
        && run["adaptiveRequested"] == true
        && lane["adaptive"] == true
        && lane["blocked"] == true
        && first["stage"] == "IsModifiable.quality"
        && first["hresult"] == "0x80004001"
}
fn notimpl_summary(fixed: &Value, run: Value) -> Value {
    let result = &run["result"];
    let comparison = comparison(fixed, &run);
    // Check the encoded stream itself at both actual transition points.
    let idr_pass = [30, 60].into_iter().all(|frame| {
        result["probes"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|p| p["lane"] == 0 && p["frame"] == frame && p["idrDistance"] == 0)
    });
    let count = result["bypassCount"].as_u64().unwrap_or(0);
    let pass = (1..=2).contains(&count)
        && comparison["switchPass"] == true
        && comparison["observedSavingsPercent"].is_number()
        && idr_pass
        && result["mftClosed"] == 2
        && result["mftConfirmed"] == 2;
    json!({"run":run,"comparison":comparison,"bypassCount":count,"idrPass":idr_pass,"pass":pass})
}
pub fn hevc_check() -> i32 {
    let mut runs = Vec::new();
    for (index, (frames, enabled)) in [(30, false), (61, false), (61, true), (30, true)]
        .into_iter()
        .enumerate()
    {
        let row = attempt(index, frames, enabled, false)
            .unwrap_or_else(|e| json!({"ok":false,"io":e.raw_os_error()}));
        runs.push(row);
    }
    let mut stable = runs.iter().all(|run| run["ok"] == true);
    let mut extra = Value::Null;
    if stable && needs_notimpl_probe(&runs[2]) {
        let run = attempt(4, 61, true, true)
            .unwrap_or_else(|e| json!({"ok":false,"io":e.raw_os_error()}));
        stable = run["ok"] == true;
        extra = notimpl_summary(&runs[1], run);
    }
    let comparison = comparison(&runs[1], &runs[2]);
    // Keep hardware acceleration distinct from correct software output
    // and from the pre-existing encoder stability gate.
    let visual = runs[1]["result"]
        .as_object_mut()
        .and_then(|o| o.remove("askVision"))
        .unwrap_or(Value::Null);
    let report = json!({"askVision":visual,"build":env!("BUILD_ID"),"version":env!("CARGO_PKG_VERSION"),
        "test":"Synthetic dual 1080p / hardware MFT / in-memory archive / no desktop",
        "stabilityPass":stable,"adaptiveSwitchObserved":comparison["switchPass"],
        "comparison61":comparison,"notImplProbe61":extra,
        "note":"Exit code covers stability of all attempted runs. comparison61 uses the standard policy. Optional notImplProbe61.pass checks the experimental control path, both IDRs and shutdown, not a savings threshold. Synthetic payloads cannot establish real desktop savings or OCR quality.",
        "runs":runs});
    if fs::write(REPORT, serde_json::to_vec_pretty(&report).unwrap()).is_err() {
        return 3;
    }
    if stable {
        0
    } else {
        2
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visual_probe_recognizes_wrong_lane_shift_and_empty_pixels() {
        let rect = [32, 16, 192, 96, 192, 96];
        let mut pixels = vec![0u8; 192 * 96 * 3];
        for (i, p) in pixels.chunks_exact_mut(3).enumerate() {
            p.fill(marker(0, 29, 1 + (i % 192) / 32));
        }
        assert!(markers_match(0, 29, rect, &pixels));
        assert!(!markers_match(1, 29, rect, &pixels));
        assert!(!markers_match(0, 60, rect, &pixels));
        assert!(!markers_match(0, 29, [0, 0, 192, 96, 192, 96], &pixels));
        assert!(!markers_match(0, 29, rect, &[]));
        pixels.rotate_right(32 * 3);
        assert!(!markers_match(0, 29, rect, &pixels));
    }
    #[test]
    fn stability_alone_does_not_imply_savings_or_switching() {
        let mut run = json!({"ok":true,"result":{"lanes":[
            {"frames":61,"bytes":90,"adaptive":true,"blocked":true,"switches":0,
             "q70Submitted":0,"finalQuality":82,"firstBlock":{"stage":"IsModifiable.quality"}},
            {"frames":61,"bytes":10}
        ]}});
        let fixed = run.clone();
        let blocked = comparison(&fixed, &run);
        assert_eq!(blocked["status"], "blocked");
        assert_eq!(blocked["switchPass"], false);
        assert_eq!(blocked["observedSavingsPercent"], 0.0);
        assert!(comparison(&Value::Null, &run)["observedSavingsPercent"].is_null());
        let motion = &mut run["result"]["lanes"][0];
        motion["blocked"] = json!(false);
        motion["firstBlock"] = Value::Null;
        motion["switches"] = json!(2);
        motion["q70Submitted"] = json!(30);
        motion["bytes"] = json!(75);
        let changed = comparison(&fixed, &run);
        assert_eq!(changed["switchPass"], true);
        assert_eq!(changed["observedSavingsPercent"], 15.0);
    }

    #[test]
    fn notimpl_probe_only_for_the_exact_query_failure() {
        let run = json!({"ok":true,"adaptiveRequested":true,"framesPerLane":61,"result":{
            "lanes":[{"adaptive":true,"blocked":true,"firstBlock":{
                "stage":"IsModifiable.quality","hresult":"0x80004001"}}]}});
        assert!(needs_notimpl_probe(&run));
        for (key, value) in [
            ("/ok", json!(false)),
            ("/framesPerLane", json!(30)),
            ("/adaptiveRequested", json!(false)),
            (
                "/result/lanes/0/firstBlock/stage",
                json!("GetValue.initial.quality"),
            ),
            ("/result/lanes/0/firstBlock/hresult", json!("0x00000001")),
            ("/result/lanes/0/firstBlock/hresult", json!("0x80004005")),
        ] {
            let mut other = run.clone();
            *other.pointer_mut(key).unwrap() = value;
            assert!(!needs_notimpl_probe(&other));
        }
    }

    #[test]
    fn notimpl_probe_checks_real_boundaries_and_confirmed_shutdown() {
        let run = json!({"ok":true,"result":{"bypassCount":2,"mftClosed":2,"mftConfirmed":2,
            "lanes":[{"frames":61,"bytes":90,"adaptive":true,"blocked":false,"switches":2,
                       "q70Submitted":30,"finalQuality":82},{"frames":61,"bytes":10}],
            "probes":[{"lane":0,"frame":30,"idrDistance":0},{"lane":0,"frame":60,"idrDistance":0}]}});
        let good = notimpl_summary(&run, run.clone());
        assert_eq!(good["pass"], true);
        assert_eq!(good["comparison"]["observedSavingsPercent"], 0.0);
        for key in [
            "/ok",
            "/result/bypassCount",
            "/result/mftConfirmed",
            "/result/probes/1/idrDistance",
            "/result/lanes/0/finalQuality",
        ] {
            let mut other = run.clone();
            *other.pointer_mut(key).unwrap() = Value::Null;
            assert_eq!(notimpl_summary(&run, other)["pass"], false);
        }
    }
}
