use super::*;
const W: usize = 1440;
const H: usize = 900;
type Area = (usize, usize, usize, usize);
fn read_frame(dir: &Path, name: &str) -> Option<Vec<u8>> {
    let data = fs::read(dir.join(format!("{name}.raw"))).ok()?;
    (data.len() == W * H * 4).then_some(data)
}
fn jpeg(data: &[u8]) -> io::Result<String> {
    let mut out = Vec::new();
    let mut e = Encoder::new(&mut out, 93);
    e.set_sampling_factor(SamplingFactor::F_1_1);
    e.encode(data, W as _, H as _, ColorType::Bgra)
        .map_err(io::Error::other)?;
    Ok(BASE64_STANDARD.encode(out))
}
fn gray(p: &[u8]) -> f64 {
    (p[2] as f64 * 0.299) + (p[1] as f64 * 0.587) + (p[0] as f64 * 0.114)
}
fn similarity(a: &[u8], b: &[u8], (x, y, w, h): Area) -> Value {
    let (mut total, mut miss, mut error, mut count, mut ssim) = (0u64, 0u64, 0u64, 0, 0.0);
    for ry in (y..y + h).step_by(8) {
        for rx in (x..x + w).step_by(8) {
            let (mut u, mut v, mut uu, mut vv, mut uv, mut n) = (0., 0., 0., 0., 0., 0.);
            for j in ry..(ry + 8).min(y + h) {
                for i in rx..(rx + 8).min(x + w) {
                    let k = (j * W + i) * 4;
                    let p = &a[k..k + 3];
                    let q = &b[k..k + 3];
                    let d = (0..3).map(|c| p[c].abs_diff(q[c]) as u64).sum::<u64>();
                    error += d;
                    total += 1;
                    miss += u64::from(d > 24 * 3);
                    let g = gray(p);
                    let h = gray(q);
                    u += g;
                    v += h;
                    uu += g * g;
                    vv += h * h;
                    uv += g * h;
                    n += 1.;
                }
            }
            u /= n;
            v /= n;
            ssim += ((2. * u * v + 6.5025) * (2. * (uv / n - u * v) + 58.5225))
                / ((u * u + v * v + 6.5025) * (uu / n - u * u + vv / n - v * v + 58.5225));
            count += 1;
        }
    }
    json!({"ssim":ssim/count as f64,"mae":error as f64/(total*3) as f64,"diff":miss as f64*100./total as f64})
}
fn roi(name: &str) -> Area {
    match name {
        "welcome" | "compatible" => (470, 166, 500, 570),
        "conflict" => (560, 777, 320, 76),
        "settings" | "hotkey" | "warning" | "picker" | "days" | "gib" => (430, 44, 580, 812),
        "keys" | "text" => (480, 120, 480, 660),
        "calendar" => (553, 312, 334, 460),
        "screens" | "menu" => (1030, 52, 360, 420),
        "search" | "filter" | "code" | "typed" => (148, 80, 1144, 768),
        "enlarged" => (0, 45, 1440, 810),
        _ => (0, 750, 1440, 150),
    }
}
fn measure(a: &[u8], b: &[u8], name: &str) -> Value {
    let full = similarity(a, b, (0, 0, W, H));
    let panel = similarity(a, b, roi(name));
    let head = similarity(a, b, (0, 0, W, 84));
    let pass = full["ssim"].as_f64().unwrap() >= 0.94
        && full["mae"].as_f64().unwrap() <= 8.
        && panel["ssim"].as_f64().unwrap() >= 0.90
        && panel["diff"].as_f64().unwrap() <= 8.
        && head["ssim"].as_f64().unwrap() >= 0.90;
    json!({"full":full,"panel":panel,"head":head,"pass":pass,"roi":roi(name)})
}
// Read the luma strip on the FINAL output, not the requested timestamp.
fn verify_frame(data: &[u8], name: &str) -> Option<bool> {
    let (lane, n, dual) = match name {
        "single" => (0, 0, false),
        "secondary" => (1, 0, false),
        "result" => (0, 1, false),
        "dual" | "star" | "zoom" => (0, 0, true),
        "drag" => (0, 10, true),
        _ => return None,
    };
    for m in lane..=if dual { 1 } else { lane } {
        let (x, y, w, h) = if dual {
            (if m == 0 { 23.05 } else { 729.72 }, 227.69, 687.23, 386.56)
        } else {
            (121.2, 84.16, 1197.59, 673.64)
        };
        for i in 0..9 {
            let cx = (x + w * (760. + 50. * i as f64) / 1920.) as usize;
            let cy = (y + h * 978. / 1080.) as usize;
            let mut luma = 0.;
            for j in cy - 2..=cy + 2 {
                for k in cx - 2..=cx + 2 {
                    luma += gray(&data[(j * W + k) * 4..]);
                }
            }
            let bit = match i {
                0 => 1,
                1 => m,
                8 => 0,
                _ => (n >> (i - 2)) & 1,
            };
            if (bit == 1 && luma < 25. * 180.) || (bit == 0 && luma > 25. * 75.) {
                return Some(false);
            }
        }
    }
    Some(true)
}
fn parse(dir: &Path) -> Value {
    let lines = fs::read_to_string(dir.join("events.tsv")).unwrap_or_default();
    let mut obj =
        json!({"seek":[],"drag":[],"shot":[],"check":[],"mismatch":[],"evidenceWarning":[]});
    for l in lines.lines() {
        if let Some((k, v)) = l.split_once('\t') {
            if matches!(
                k,
                "seek" | "drag" | "check" | "shot" | "mismatch" | "evidenceWarning"
            ) {
                obj[k]
                    .as_array_mut()
                    .unwrap()
                    .push(if k == "seek" || k == "drag" {
                        json!(v.parse::<f64>().ok())
                    } else {
                        json!(v)
                    });
            } else {
                obj[k] = v
                    .parse::<f64>()
                    .map(|n| json!(n))
                    .unwrap_or_else(|_| json!(v))
            }
        }
    }
    if dir.join("timeout").exists() {
        obj["error"] = json!("180 s timeout")
    }
    obj
}
pub fn write(root: &Path, hevc: bool, ci: bool) -> io::Result<bool> {
    let mut ok = true;
    let mut rows = [
        parse(&root.join("A")),
        parse(&root.join("B")),
        parse(&root.join("C")),
    ];
    let mut screens = Vec::new();
    let mut images = Vec::new();
    let mut names = vec![];
    let actions = fs::read_to_string("actions.txt")?;
    for line in actions.lines() {
        let x = line.split_whitespace().nth(2).unwrap();
        if x != "-" {
            names.push(x);
        }
    }
    let expected = actions.lines().count() - 1;
    for name in &names {
        let mut reference = None;
        let mut pics = Vec::new();
        let mut scores = Vec::new();
        for (i, g) in ["A", "B", "C"].iter().enumerate() {
            let d = root.join(g);
            if let Some(data) = read_frame(&d, name) {
                if i == 0 {
                    reference = Some(data.clone())
                }
                let marker = verify_frame(&data, name);
                let mut score = reference
                    .as_ref()
                    .map(|a| measure(a, &data, name))
                    .unwrap_or(json!({}));
                score["marker"] = json!(marker);
                if marker == Some(false) {
                    println!("Frame check failed: {g} {name}");
                    ok = false;
                }
                if score["pass"] != true {
                    println!("Visual review: {g} {name} {score}");
                }
                pics.push(jpeg(&data)?);
                scores.push(score);
            } else {
                ok = false;
                pics.push(String::new());
                scores.push(json!({}));
            }
        }
        screens.push(json!({"name":name,"scores":scores}));
        images.push(pics);
    }
    for (i, row) in rows.iter_mut().enumerate() {
        let valid = row["done"] == 1.0
            && row["miss"] == 0.0
            && row["advance"].as_f64().unwrap_or(0.0) > 0.0
            && row["check"].as_array().unwrap().len() == expected
            && row["seek"].as_array().unwrap().len() == 20
            && row["drag"].as_array().unwrap().len() == 40
            && row["shot"].as_array().unwrap().len() == names.len()
            && row["evidenceWarning"].as_array().unwrap().is_empty()
            && if i == 0 {
                row["base64"].as_f64().unwrap_or(0.) > 0.
            } else {
                row["base64"] == 0.0
            };
        row["valid"] = json!(valid);
        ok &= valid;
    }
    let failed_probe = parse(&root.join("HEVC-probe"));
    let data = json!({"rows":rows,"screens":screens,"codec":if hevc{"HEVC"}else{"H.264"},"ci":ci,
   "hevc_error":failed_probe["error"],
   "base":"7369798","build":option_env!("GITHUB_SHA").unwrap_or("local"),"ok":ok,
   "exe":fs::metadata(std::env::current_exe()?)?.len()});
    fs::write(root.join("metrics.json"), serde_json::to_vec_pretty(&data)?)?;
    let html = include_str!("../report.html")
        .replace("__LAB_DATA__", &data.to_string().replace('<', "\\u003c"))
        .replace("__LAB_IMAGES__", &serde_json::to_string(&images)?);
    fs::write(root.join("LifeOS-Render-ABC.html"), html)?;
    // PNG originals and the standalone report are retained, transient BGRA planes are not.
    for g in ["A", "B", "C"] {
        for name in &names {
            let _ = fs::remove_file(root.join(g).join(format!("{name}.raw")));
        }
    }
    Ok(ok)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn differences_cannot_hide_in_an_unchanged_desktop() {
        let a = vec![32; W * H * 4];
        let mut b = a.clone();
        assert_eq!(measure(&a, &a, "single")["pass"], true);
        for y in 751..899 {
            for x in 0..W {
                b[(y * W + x) * 4..(y * W + x) * 4 + 3].fill(223)
            }
        }
        assert_eq!(measure(&a, &b, "single")["pass"], false);
        assert_eq!(verify_frame(&a, "dual"), Some(false));
    }
}
