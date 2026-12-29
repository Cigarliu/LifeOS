//! One child per route. The parent never loads the native codecs.
//! Every secondary transcode reopens the exact bytes produced by A.
use crate::{
    inference, metrics as m,
    native::{self, Device, Frames, Sample},
    research, segment, Res, H, N, W,
};
use serde_json::{json, Value};
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    path::Path,
    time::Instant,
};

fn signature(frames: &Frames) -> String {
    let mut h = DefaultHasher::new();
    frames.hash(&mut h);
    format!("{:016x}", h.finish())
}

fn read_text(engine: &inference::Session, pixels: &[u8]) -> Res<Value> {
    let mut rgb = m::crop(pixels, W, 64, 466, 480, 232);
    for i in 0..480 * 232 {
        let [b, g, r] = [rgb[4 * i], rgb[4 * i + 1], rgb[4 * i + 2]];
        rgb[i * 3..i * 3 + 3].copy_from_slice(&[r, g, b]);
    }
    rgb.truncate(480 * 232 * 3);
    let mut lines =
        engine.read(&qppocr::rgb_from_bytes(480, 232, rgb).map_err(|e| e.to_string())?)?;
    lines.sort_by(|a, b| a.pts[0][0].total_cmp(&b.pts[0][0]));
    let mut rows: [String; 6] = Default::default();
    for l in lines {
        let y = l.pts.iter().map(|p| p[1]).sum::<f32>() / 4.;
        let row = ((y - 22.) / 36.).round().clamp(0., 5.) as usize;
        rows[row].extend(l.text.chars().filter(|c| !c.is_whitespace()));
    }
    Ok(json!(rows))
}

fn pictures(img: &[u8], lane: usize) -> Res<Vec<String>> {
    let mut v = vec![];
    for (x, y, w, h) in [
        (64, 466, 480, 232),
        (64, 64, 480, 192),
        (610, if lane == 0 { 94 } else { 170 }, 480, 192),
    ] {
        v.push(native::png(&m::crop(img, W, x, y, w, h), w, h)?);
    }
    Ok(v)
}

struct ResultSet {
    decoded: Frames,
    row: Value,
}
fn elapsed(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.
}
fn route(d: &Device, id: char, lane: usize, root: &Path, orig: &Frames) -> Res<ResultSet> {
    let cold = matches!(id, 'D' | 'G' | 'H');
    let av = matches!(id, 'C' | 'D' | 'E' | 'K');

    let source = Instant::now();
    let a = if cold {
        let p = segment::load(&root.join(format!("A{lane}.seg")), lane, 0)?;
        let base = d.decode(&p, 0, None)?.frames;
        m::verify(&base, lane)?;
        Some(base)
    } else {
        None
    };
    let pre = if cold { elapsed(source) } else { 0. };
    let frames = a.as_ref().unwrap_or(orig);
    let src = signature(frames);
    let mut row = json!({"input":src,"fixture":signature(orig),"pre":pre});
    if id == 'R' {
        return Ok(ResultSet {
            decoded: orig.clone(),
            row,
        });
    }
    if matches!(id, 'G' | 'H') {
        let (v, bytes, enc, dec, info) = research::run(id, frames, W, H)?;
        row["bytes"] = json!(bytes);
        row["enc"] = json!(enc);
        row["dec"] = json!(dec);
        row["path"] = json!(info);
        return Ok(ResultSet { decoded: v, row });
    }
    let policy = Instant::now();
    let q = match id {
        'B' => 72,
        'F' => {
            let (q, delta) = m::policy(frames);
            row["change"] = json!(100. * delta);
            q
        }
        _ => 82,
    };
    row["policy"] = json!(elapsed(policy));
    let mut tried = vec![];
    let paths: &[bool] = match id {
        'C' | 'D' => &[false, true],
        'E' | 'K' => &[true],
        _ => &[false],
    };
    for &dx12 in paths {
        let attempt = (|| -> Res<ResultSet> {
            let mut peaks = Sample::new();
            peaks.tick();
            let cpu = native::cpu();
            let stream = d.encode(frames, av, q, dx12, id == 'E', &mut peaks)?;
            let bytes = stream.packets.iter().map(Vec::len).sum::<usize>();
            let path = root.join(format!("{id}{lane}-{}.seg", dx12 as u8));
            let path = if id == 'A' {
                root.join(format!("A{lane}.seg"))
            } else {
                path
            };
            let write = Instant::now();
            let sealed = segment::save(&path, lane, av as u8, &stream.packets)?;
            let write_ms = elapsed(write);
            let reopen = Instant::now();
            let packets = segment::load(&path, lane, av as u8)?;
            let reload = elapsed(reopen);
            if packets != stream.packets {
                return Err("存储内容回读不一致".into());
            }
            let dec = d
                .decode(&packets, av as i32, Some(&mut peaks))
                .map_err(|e| {
                    let header = packets[0]
                        .iter()
                        .take(64)
                        .map(|b| format!("{b:02x}"))
                        .collect::<String>();
                    format!(
                        "{} · 已编码 {bytes} B / {:.1} ms · 未通过解码 · {e} · 首包 {header}",
                        stream.details, stream.ms
                    )
                })?;
            m::verify(&dec.frames, lane).map_err(|e| format!("{} · {e}", stream.details))?;
            peaks.tick();
            let cpu_ms = native::cpu() - cpu;
            // Measure independent *cold decoder* seeks from disk incl. unseal,
            // decoder construction, all prefix readbacks & drain. File cache
            // stays warm. Never accept a seek that differs from the same target.
            let mut seeks = vec![];
            for end in [29, 1, 14, 7, 22, 0, 19, 4, 27, 11] {
                let start = Instant::now();
                let p = segment::load(&path, lane, av as u8)?;
                let fresh = d.decode(&p[..=end], av as i32, None)?;
                seeks.push(elapsed(start));
                if fresh.frames.last() != dec.frames.get(end) {
                    return Err(format!("定位不一致 · 轨道 {} / 帧 {}", lane + 1, end + 1));
                }
            }
            let mut r = row.clone();
            r["path"] = json!(stream.details);
            r["d12"] = json!(stream.d12);
            r["decoder"] = json!(dec.details);
            r["bytes"] = json!(bytes);
            r["enc"] = json!(stream.ms);
            r["dec"] = json!(dec.ms);
            r["sealed"] = json!(sealed);
            r["write"] = json!(write_ms);
            r["read"] = json!(reload);
            r["cpu"] = json!(cpu_ms);
            r["peaks"] = json!(peaks.peak);
            r["seeks"] = json!(seeks);
            r["times"] = json!(dec.times);
            Ok(ResultSet {
                decoded: dec.frames,
                row: r,
            })
        })();
        match attempt {
            Ok(mut out) => {
                out.row["prior"] = json!(tried);
                return Ok(out);
            }
            Err(e) => {
                tried.push(e);
            }
        }
    }
    let mut e = tried.join("  |  ");
    if e.starts_with("SKIP:") && !tried.iter().all(|m| m.starts_with("SKIP:")) {
        e = format!("路径未完成 · {e}")
    }
    Err(e)
}

pub fn run(id: char, root: &Path) -> Res<Value> {
    let d = Device::new()?;
    if id != 'R' && d.name.contains("WARP") {
        return Err(format!("SKIP: {} · 无可用硬件编码设备", d.name));
    }
    let mut lanes = vec![];
    let mut evidence = vec![];
    let mut samples = vec![];
    let mut total = 0;
    let engine = inference::Session::open()?;
    for lane in 0..2 {
        let orig = native::reference(lane)?;
        let ResultSet {
            decoded: v,
            mut row,
        } = route(&d, id, lane, root, &orig)?;
        m::verify(&v, lane)?;
        row["output"] = json!(signature(&v));
        let mut quality = vec![];
        for (i, (src, dst)) in orig.iter().zip(v.iter()).enumerate() {
            let b = m::unpack(dst, W, H);
            if i == 29 {
                evidence.extend(pictures(&b, lane)?)
            }
            samples.push(read_text(&engine, &b)?);
            let a = m::unpack(src, W, H);
            let (p, s) = m::metrics(&a, &b, W, H);
            let (tp, ts) = m::metrics(
                &m::crop(&a, W, 64, 466, 480, 232),
                &m::crop(&b, W, 64, 466, 480, 232),
                480,
                232,
            );
            quality.push([p, s, tp, ts]);
        }
        row["quality"] = json!(quality);
        total += row["bytes"].as_u64().unwrap_or(0);
        lanes.push(row);
    }
    if id != 'R' && total == 0 {
        return Err("无有效载荷".into());
    }
    if lanes[0]["d12"] != lanes[1]["d12"] || lanes[0]["decoder"] != lanes[1]["decoder"] {
        return Err("两条轨道的编解码后端不一致，拒绝汇总".into());
    }
    Ok(
        json!({"id":id,"status":"ok","gpu":d.name,"os":native::os(),"lanes":lanes,"samples":samples,"images":evidence,"bytes":total,"frames":N*2}),
    )
}

#[test]
fn header_oracle() {
    extern "C" {
        fn av12_selftest() -> i32;
    }
    assert_eq!(unsafe { av12_selftest() }, 1);
}
