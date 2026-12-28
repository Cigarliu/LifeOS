use crate::{native::*, plan::*, quality::*};
use serde_json::{json, Value};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
    time::Instant,
};
type Res<T> = Result<T, String>;
fn io(e: std::io::Error) -> String {
    e.to_string()
}
fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.
}

const TRIALS: [&str; 6] = [
    "0 · 旧版工具窗口",
    "1 · 增加 DwmFlush",
    "2 · 移除 TOOLWINDOW",
    "3 · 再移除 NOACTIVATE",
    "4 · 已是 ReportOnly 时跳过写入",
    "5 · 再保留系统光标设置",
];

fn partial(row: &Value) -> bool {
    row["status"] == "ok"
        && row["stages"].as_array().is_some_and(|stages| {
            stages
                .iter()
                .any(|s| s["name"] == "text" && s["partial"].as_u64().unwrap_or(0) > 0)
        })
}

pub fn probe() -> Value {
    let p = Platform::new(false);
    let mut trials: Vec<Value> = TRIALS
        .iter()
        .enumerate()
        .map(|(i, label)| {
            let mut row = p
                .probe(i as i32)
                .unwrap_or_else(|e| json!({"status":"unavailable","reason":e}));
            row["label"] = json!(label);
            println!(
                "   {label}   {}   {}",
                row["status"].as_str().unwrap_or("?"),
                row["reason"].as_str().unwrap_or("")
            );
            row
        })
        .collect();
    let seq: Vec<_> = (0..N).map(|i| scene(i, 0)).collect();
    let mut result = json!({"gpu":p.name,"build":build()});
    // Prefer the regular top-level window. Keep full-frame-only calibration
    // results distinct from actual evidence of partial damage.
    let preference = [4usize, 3, 2, 1, 0, 5];
    let mut chosen = None;
    let mut last_error = None;
    for want_partial in [true, false] {
        for i in preference {
            if trials[i]["status"] != "ok" || partial(&trials[i]) != want_partial {
                continue;
            }
            let err = match p.signals(i as i32, &seq) {
                Ok(flags) if verified(&flags, &seq) => {
                    result["flags"] = json!(flags);
                    result["selected"] = json!(TRIALS[i]);
                    chosen = Some(i);
                    break;
                }
                Ok(_) => "720p / WGC missed a known edit".to_string(),
                Err(e) => format!("720p / {e}"),
            };
            trials[i]["signalError"] = json!(&err);
            last_error = Some(err);
        }
        if chosen.is_some() {
            break;
        }
    }
    let representative = chosen.unwrap_or_else(|| {
        preference
            .into_iter()
            .find(|&i| partial(&trials[i]))
            .unwrap_or(4)
    });
    if chosen.is_none() {
        result["reason"] = json!(
            last_error.unwrap_or_else(|| trials[representative]["reason"]
                .as_str()
                .unwrap_or("WGC calibration failed")
                .to_string())
        );
    }
    result["probe"] = trials[representative].clone();
    result["trials"] = Value::Array(trials);
    result
}

#[test]
fn full_damage_is_not_partial() {
    assert!(!partial(
        &json!({"status":"ok","stages":[{"name":"text","full":6,"partial":0}]})
    ));
    assert!(!partial(
        &json!({"status":"ok","stages":[{"name":"repaint","partial":1}]})
    ));
    assert!(partial(
        &json!({"status":"ok","stages":[{"name":"text","partial":2}]})
    ));
}

#[test]
fn wgc_calibration_reports_a_stage_or_real_frames() {
    // A server session may have no DWM. This test verifies reproducibility of
    // the diagnostic, never substitutes WARP data for user hardware results.
    let p = Platform::new(true);
    for i in 0..TRIALS.len() as i32 {
        let row = p.probe(i).unwrap();
        println!("WARP / WGC trial {i}  {row}");
        if row["status"] == "ok" {
            let stages = row["stages"].as_array().unwrap();
            assert_eq!(stages.len(), 3);
            assert!(stages[2]["frames"].as_u64().unwrap() > 0);
            for stage in stages {
                assert_eq!(
                    stage["regions"].as_u64().unwrap(),
                    stage["partial"].as_u64().unwrap() + stage["full"].as_u64().unwrap()
                );
            }
        } else {
            assert!(row["reason"].as_str().unwrap_or("").contains(" / "));
        }
    }
}
// WARP exercises the actual WGC HWND path even when the Windows runner has
// no hardware video adapter. No scripted input is accepted for this check.
#[test]
fn wgc_full_sequence_on_ci_desktop() {
    if std::env::var_os("GITHUB_ACTIONS").is_none() {
        println!("CI interactive desktop test only. Run --wgc locally for the hardware path.");
        return;
    }
    let p = Platform::new(true);
    let check = p.probe(4).unwrap();
    assert!(
        partial(&check),
        "ordinary HWND did not yield any partial text updates: {check}"
    );
    let seq: Vec<_> = (0..N).map(|i| scene(i, 0)).collect();
    let flags = p.signals(4, &seq).expect("720p WGC validation");
    assert!(verified(&flags, &seq), "WGC missed a known edit");
    let saved = flags.iter().filter(|&&f| f).count();
    println!(
        "WARP / WGC 720p: {} verified ticks, {saved} kept, {} excluded, no missed edits",
        flags.len(),
        flags.len() - saved
    );
}

#[derive(Default)]
struct Stats {
    peak: [Option<f64>; 6],
    samples: usize,
}
impl Stats {
    fn poll(&mut self, p: &Platform) {
        let v = p.sample();
        if v[3] >= 0. {
            self.samples += 1;
        }
        for (m, x) in self.peak.iter_mut().zip(v) {
            if x >= 0.0 {
                *m = Some(m.unwrap_or(0.).max(x));
            }
        }
    }
}
struct Track<'a> {
    file: File,
    offsets: Vec<(u64, usize)>,
    sync: Vec<usize>,
    mapping: Vec<usize>,
    ticks: Vec<usize>,
    bytes: [u64; 6],
    enc: Option<Encoder<'a>>,
    hevc: bool,
    removed: usize,
}
impl Track<'_> {
    fn push(&mut self, data: Vec<u8>) -> Res<()> {
        let i = self.offsets.len();
        let t = *self.ticks.get(i).ok_or("too many output samples")?;
        if self.enc.is_none() || idr(&data, self.hevc) {
            self.sync.push(i)
        }
        if self.sync.is_empty() {
            return Err("first output is not Annex B IDR".into());
        }
        self.bytes[t / 12] += data.len() as u64;
        let pos = self.offsets.last().map_or(0, |(p, n)| p + *n as u64);
        self.file.write_all(&data).map_err(io)?;
        self.offsets.push((pos, data.len()));
        Ok(())
    }
    fn read(&mut self, i: usize) -> Res<Vec<u8>> {
        let (pos, len) = self.offsets[i];
        let mut data = vec![0; len];
        self.file.seek(SeekFrom::Start(pos)).map_err(io)?;
        self.file.read_exact(&mut data).map_err(io)?;
        Ok(data)
    }
}

fn replay(
    p: &Platform,
    track: &mut Track,
    w: usize,
    h: usize,
    screen: usize,
    metrics: &mut Stats,
) -> Res<Value> {
    let jpeg = track.enc.is_none();
    let mut dec = if jpeg {
        None
    } else {
        Some(Decoder::new(p, w, h, track.hevc)?)
    };
    let mut seeks = vec![];
    let mut quality = vec![];
    let mut pics = vec![];
    let mut original = vec![0; w * h * 4];
    let mut out = vec![0; w * h * 3 / 2];
    let mut input_ocr = Value::Null;
    let mut output_ocr = Value::Null;
    let mut traversed = vec![];
    // The first seek warms the decoder. Fixed target order for all groups.
    for (idx, t) in [
        0, 20, 46, 29, 69, 3, 55, 32, 49, 6, 35, 60, 71, 17, 47, 28, 12, 39, 52, 24, 65,
    ]
    .into_iter()
    .enumerate()
    {
        let target = track.mapping[t];
        let anchor = *track
            .sync
            .iter()
            .rev()
            .find(|&&a| a <= target)
            .ok_or("missing IDR")?;
        let start = Instant::now();
        let pixels;
        if let Some(d) = dec.as_mut() {
            for i in anchor..=target {
                let buf = track.read(i)?;
                d.submit(
                    &buf,
                    if i == target {
                        Some(out.as_mut_slice())
                    } else {
                        None
                    },
                )
                .map_err(|e| format!("frame {t} / sample {i} · {e}"))?;
            }
            pixels = unpack(&out, w, h);
        } else {
            pixels = unjpeg(&track.read(target)?, w, h)?;
        }
        if idx == 0 {
            continue;
        }
        seeks.push(ms(start));
        traversed.push(target - anchor + 1);
        metrics.poll(p);
        if !matches!(t, 20 | 46 | 29 | 69 | 3 | 55) {
            continue;
        }

        let (a, b, _) = scene(t, screen);
        draw(&mut original, w, h, (a, b))?;
        let (psnr, ssim) = crate::quality::metrics(&original, &pixels, w, h);
        let mut row = json!({"tick":t,"psnr":psnr,"ssim":ssim});
        let crop_at = |img: &[u8], x, y| crop(img, w, x, y, 480, 192);
        let left = crop_at(&original, 64, 64);
        let right = crop_at(&pixels, 64, 64);
        let (text_psnr, text_ssim) = crate::quality::metrics(&left, &right, 480, 192);
        row["textPsnr"] = json!(text_psnr);
        row["textSsim"] = json!(text_ssim);
        quality.push(row);
        if t == 20 {
            input_ocr = ocr(&left[..480 * 48 * 4]);
            output_ocr = ocr(&right[..480 * 48 * 4]);
        }
        if screen == 0 && matches!(t, 20 | 29 | 69) {
            let (src, res) = if t == 20 {
                (left, right)
            } else {
                (crop_at(&original, 560, 96), crop_at(&pixels, 560, 96))
            };
            pics.push(json!({"tick":t,"raw":png(&src,480,192),"out":png(&res,480,192)}));
        }
    }
    Ok(
        json!({"decoder":dec.as_ref().map_or("JPEG CPU",|d|d.info.as_str()),"seek":seeks,"depth":traversed,
 "p50":percentile(&seeks,50),"p95":percentile(&seeks,95),"samples":quality,"pictures":pics,
 "sourceOcr":input_ocr,"ocr":output_ocr}),
    )
}

pub fn run(group: char, case: usize, observed: Option<&[bool]>) -> Res<Value> {
    let (w, h, n) = CASES[case];
    let jpeg = group == 'A';
    let hevc = matches!(group, 'C' | 'E' | 'F');
    let dirty = group >= 'D';
    let p = Platform::new(false);
    let mut tracks = Vec::new();
    let start = Instant::now();
    for s in 0..n {
        let enc = if jpeg {
            None
        } else {
            Some(Encoder::new(&p, w, h, hevc, group == 'F')?)
        };
        let file = File::options()
            .create_new(true)
            .read(true)
            .write(true)
            .open(format!("stream-{s}.tmp"))
            .map_err(io)?;
        tracks.push(Track {
            file,
            enc,
            hevc,
            bytes: [0; 6],
            ticks: vec![],
            offsets: vec![],
            sync: vec![],
            mapping: vec![],
            removed: 0,
        });
    }
    let setup = ms(start);
    let mut buf = vec![0; w * h * 4];
    let mut stats = Stats::default();
    stats.poll(&p);
    let mut delays = vec![];
    let mut paint_ms = 0.;
    let mut skipped = 0;
    let observed = observed.filter(|v| v.len() == N && case == 0);
    let clock = Instant::now();
    let c0 = cpu();
    for t in 0..N {
        for (screen, track) in tracks.iter_mut().enumerate() {
            let (a, b, present) = scene(t, screen);
            let render_start = Instant::now();
            draw(&mut buf, w, h, (a, b))?;
            paint_ms += ms(render_start);
            let start = Instant::now();
            let candidate = !dirty || t == 0 || observed.map_or(present, |flags| flags[t]);
            if candidate {
                let (accepted, packet) = if let Some(enc) = &mut track.enc {
                    enc.encode(&buf)?
                } else {
                    (true, Some(crate::quality::jpeg(&buf, w, h)?))
                };
                if accepted {
                    track.ticks.push(t)
                } else {
                    track.removed += 1
                }
                if let Some(data) = packet {
                    track.push(data)?
                }
            } else {
                skipped += 1;
            }
            let index = track
                .ticks
                .len()
                .checked_sub(1)
                .ok_or("empty first frame")?;
            let prior = scene(track.ticks[index], screen);
            if !candidate || track.ticks[index] != t {
                // The workload only schedules semantic duplicates. Never score dropped edits as savings.
                if (a, b) != (prior.0, prior.1) {
                    let mut prev = vec![0; buf.len()];
                    draw(&mut prev, w, h, (prior.0, prior.1))?;
                    if prev != buf {
                        return Err(format!("frame {t}: invalid skip of changed content"));
                    }
                }
            }
            track.mapping.push(index);
            delays.push(ms(start));
        }
        if t % 4 == 3 {
            stats.poll(&p);
        }
    }
    let drain = Instant::now();
    for track in &mut tracks {
        if track.enc.is_some() {
            while let Some(data) = track.enc.as_mut().unwrap().flush()? {
                track.push(data)?
            }
        }
        if track.offsets.len() != track.ticks.len() {
            return Err(format!(
                "{} outputs for {} inputs",
                track.offsets.len(),
                track.ticks.len()
            ));
        }
        track.file.sync_data().map_err(io)?;
    }
    let drain_ms = ms(drain);
    let wall = ms(clock);
    let cpu_ms = cpu() - c0;
    stats.poll(&p);
    let mut bytes = [0u64; 6];
    for t in &tracks {
        for i in 0..6 {
            bytes[i] += t.bytes[i]
        }
    }
    let size: u64 = bytes.iter().sum();
    let count: usize = tracks.iter().map(|t| t.offsets.len()).sum();
    let filtered: usize = tracks.iter().map(|t| t.removed).sum();
    let mut result = json!({"status":"ok","gpu":p.name,"bytes":size,"byPhase":bytes,"count":count,"skipped":skipped,"filtered":filtered,
 "damage":if !dirty{"off"}else if observed.is_some(){"WGC"}else{"scripted"},
 "mbHour":size as f64*3600./(N as f64*2.*1048576.),"setupMs":setup,"wallMs":wall,"paintMs":paint_ms,
 "cpuMs":cpu_ms,"cpuPct":cpu_ms*100./wall/std::thread::available_parallelism().map_or(1,|x|x.get()) as f64,
 "drainMs":drain_ms,"tickP95":percentile(&delays,95),"gpuSamples":stats.samples,"peak":stats.peak});
    let mut streams = vec![];
    let mut read_stats = Stats::default();
    for (s, t) in tracks.iter_mut().enumerate() {
        let mut row = json!({"encoder":t.enc.as_ref().map_or("JPEG Q88 4:4:4",|e|e.info.as_str()),"sync":t.sync,"ticks":t.ticks,
 "map":t.mapping,"byPhase":t.bytes});
        match replay(&p, t, w, h, s, &mut read_stats) {
            Ok(x) => row["replay"] = x,
            Err(e) => {
                row["error"] = json!(e);
                result["status"] = json!("partial");
            }
        }
        streams.push(row);
    }
    result["streams"] = json!(streams);
    result["readPeak"] = json!(read_stats.peak);
    Ok(result)
}

#[test]
fn scenes_deterministic() {
    let mut a = vec![0; 1280 * 720 * 4];
    let mut b = a.clone();
    for phase in 0..6 {
        draw(&mut a, 1280, 720, (phase, 5)).unwrap();
        draw(&mut b, 1280, 720, (phase, 5)).unwrap();
        assert_eq!(a, b);
        assert!(a.chunks_exact(4).all(|px| px[3] == 255));
    }
}
