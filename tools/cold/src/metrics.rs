// All transforms use BT.601 studio range. Keep the same NV12 input in
// every run. No JPEG re-encoding of crops embedded in the evidence.
use crate::{Res, H, N, SIZE, W};
use serde_json::{json, Value};

pub fn nv12(b: &[u8]) -> Vec<u8> {
    assert_eq!(b.len(), 4 * W * H);
    let mut a = vec![0; SIZE];
    for y in (0..H).step_by(2) {
        for x in (0..W).step_by(2) {
            let mut sum = [0; 3];
            for p in [
                y * W + x,
                y * W + x + 1,
                (y + 1) * W + x,
                (y + 1) * W + x + 1,
            ] {
                let (r, g, bl) = (b[p * 4 + 2] as i32, b[p * 4 + 1] as i32, b[p * 4] as i32);
                a[p] = (16 + ((66 * r + 129 * g + 25 * bl + 128) >> 8)) as u8;
                sum[0] += r;
                sum[1] += g;
                sum[2] += bl;
            }
            let [r, g, bl] = sum;
            let uv = W * H + y / 2 * W + x;
            a[uv] = (128 + ((-38 * r - 74 * g + 112 * bl + 512) >> 10)) as u8;
            a[uv + 1] = (128 + ((112 * r - 94 * g - 18 * bl + 512) >> 10)) as u8;
        }
    }
    a
}
pub fn verify(v: &[Vec<u8>], lane: usize) -> Res<()> {
    if v.len() != N {
        return Err(format!("轨道 {} 帧数 {} / {N}", lane + 1, v.len()));
    }
    for (i, f) in v.iter().enumerate() {
        if f.len() != SIZE {
            return Err("NV12 帧长度无效".into());
        }
        for bit in 0..6 {
            let p = 728 * W + 74 + bit * 20;
            let high = (lane * N + i + 1) >> bit & 1 == 1;
            let delta = f[p] as i32 - f[p + 16 * W] as i32;
            if (if high { delta } else { -delta }) < 80 {
                return Err(format!("轨道 {} 第 {} 帧序号校验失败", lane + 1, i + 1));
            }
        }
    }
    Ok(())
}

// A cheap prepass on sparse luma samples. Ignore the timecode and the
// permanent truth panel. No app names or lane numbers enter this decision.
pub fn policy(input: &[Vec<u8>]) -> (i32, f64) {
    let (mut changed, mut all) = (0, 0);
    for pair in input.windows(2) {
        for y in (90..960).step_by(12) {
            for x in (560..1890).step_by(12) {
                changed += usize::from(pair[0][y * W + x].abs_diff(pair[1][y * W + x]) > 12);
                all += 1;
            }
        }
    }
    let d = changed as f64 / all.max(1) as f64;
    (if d >= 0.24 { 70 } else { 82 }, d)
}

pub fn p95(times: &[f64]) -> f64 {
    assert!(!times.is_empty());
    let mut v = times.to_vec();
    v.sort_by(f64::total_cmp);
    v[(95 * v.len()).div_ceil(100) - 1]
}

pub fn edits(a: &str, b: &str) -> usize {
    let aa: Vec<_> = a.chars().collect();
    let mut d: Vec<_> = (0..=aa.len()).collect();
    for (i, v) in b.chars().enumerate() {
        let mut prev = d[0];
        d[0] = i + 1;
        for (j, &u) in aa.iter().enumerate() {
            let above = d[j + 1];
            d[j + 1] = (above.min(d[j]) + 1).min(prev + usize::from(u != v));
            prev = above;
        }
    }
    d[aa.len()]
}
pub fn truth(lane: usize, i: usize) -> [String; 6] {
    [
        format!("192.168.10.{}", 100 + lane * N + i),
        "DXGI_ERROR_ACCESS_LOST".into(),
        "0x80070057".into(),
        "Altitude=128.65".into(),
        "动态地理围栏路径规划".into(),
        "硬件加速与双屏回溯测试".into(),
    ]
}

pub fn scores(samples: &[Value], baseline: Option<&[Value]>) -> Res<Value> {
    if samples.len() != N * 2 {
        return Err("OCR samples incomplete".into());
    }
    let mut err = 0;
    let mut total = 0;
    let mut exact = 0;
    let mut lost = 0;
    let mut differences = vec![];
    for (idx, x) in samples.iter().enumerate() {
        let expected = truth(idx / N, idx % N);
        if x.as_array().map(Vec::len) != Some(6) {
            return Err("OCR row count".into());
        }
        for (j, want) in expected.iter().enumerate() {
            let got = x[j].as_str().ok_or("OCR invalid text")?;
            let a = baseline
                .and_then(|rows| rows.get(idx))
                .and_then(|r| r[j].as_str());
            if j >= 4 {
                err += edits(want, got);
                total += want.chars().count();
            } else {
                exact += usize::from(got == want);
                if got != want && a == Some(want.as_str()) {
                    lost += 1;
                }
            }
            if got != want {
                differences.push(json!([idx / N + 1, idx % N + 1, want, got, a]))
            }
        }
    }
    Ok(
        json!({"keys":exact,"keyCount":4*samples.len(),"lost":lost,"errors":err,"chars":total,"cer":100.*err as f64/total as f64,"diff":differences}),
    )
}
/// Tightly packed, even-sized NV12. BT.601 limited range with nearest chroma.
pub fn unpack(nv12: &[u8], w: usize, h: usize) -> Vec<u8> {
    assert!(w > 0 && h > 0 && (w | h) & 1 == 0);
    assert_eq!(nv12.len(), w * h * 3 / 2);
    let (luma, chroma) = nv12.split_at(w * h);
    let mut bgra = vec![0; w * h * 4];
    let sat = |v: i32| ((v + 128) >> 8).clamp(0, 255) as u8;
    for y in 0..h {
        let uv = &chroma[(y / 2) * w..][..w];
        let row = &mut bgra[y * w * 4..][..w * 4];
        for (x, (px, &v)) in row.chunks_exact_mut(4).zip(&luma[y * w..][..w]).enumerate() {
            let c = (v as i32 - 16) * 298;
            let u = uv[x & !1] as i32 - 128;
            let v = uv[x | 1] as i32 - 128;
            px.copy_from_slice(&[
                sat(c + 516 * u),
                sat(c - 100 * u - 208 * v),
                sat(c + 409 * v),
                255,
            ]);
        }
    }
    bgra
}

#[inline]
fn luma(p: &[u8]) -> u32 {
    (299 * p[2] as u32 + 587 * p[1] as u32 + 114 * p[0] as u32 + 500) / 1000
}

/// RGB PSNR capped at 100 dB. Luma SSIM uses non-overlapping 8x8 blocks,
/// population moments and pixel-weighted partial blocks at the edges.
pub fn metrics(a: &[u8], b: &[u8], w: usize, h: usize) -> (f64, f64) {
    assert!(w > 0 && h > 0);
    assert_eq!(a.len(), w * h * 4);
    assert_eq!(a.len(), b.len());
    let mut sse = 0u64;
    let mut ssim = 0.0;
    for y in (0..h).step_by(8) {
        let bh = (h - y).min(8);
        for x in (0..w).step_by(8) {
            let bw = (w - x).min(8);
            let (mut sx, mut sy, mut xx, mut yy, mut xy) = (0u32, 0u32, 0u32, 0u32, 0u32);
            let mut rgb_error = 0u32;
            for r in y..y + bh {
                let start = (r * w + x) * 4;
                let end = start + bw * 4;
                for (p, q) in a[start..end]
                    .chunks_exact(4)
                    .zip(b[start..end].chunks_exact(4))
                {
                    for c in 0..3 {
                        rgb_error += (p[c] as i32 - q[c] as i32).pow(2) as u32;
                    }
                    let (u, v) = (luma(p), luma(q));
                    sx += u;
                    sy += v;
                    xx += u * u;
                    yy += v * v;
                    xy += u * v;
                }
            }
            sse += rgb_error as u64;
            let n = (bw * bh) as f64;
            let (mx, my) = (sx as f64 / n, sy as f64 / n);
            let vx = xx as f64 / n - mx * mx;
            let vy = yy as f64 / n - my * my;
            let cov = xy as f64 / n - mx * my;
            let luminance = (2.0 * mx * my + 6.5025) / (mx * mx + my * my + 6.5025);
            let structure = (2.0 * cov + 58.5225) / (vx + vy + 58.5225);
            ssim += n * luminance * structure;
        }
    }
    let n = (w * h) as f64;
    let psnr = if sse == 0 {
        100.0
    } else {
        (10.0 * (255.0 * 255.0 * 3.0 * n / sse as f64).log10()).min(100.0)
    };
    (psnr, (ssim / n).clamp(-1.0, 1.0))
}

pub fn crop(bgra: &[u8], w: usize, x: usize, y: usize, width: usize, height: usize) -> Vec<u8> {
    assert!(w > 0 && x + width <= w && (y + height) * w * 4 <= bgra.len());
    let mut result = Vec::with_capacity(width * height * 4);
    for row in y..y + height {
        let i = (row * w + x) * 4;
        result.extend_from_slice(&bgra[i..i + width * 4]);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn frame_order() {
        let mut frames = vec![vec![16u8; SIZE]; N];
        for (i, f) in frames.iter_mut().enumerate() {
            for j in 0..6 {
                let k = 728 * W + 74 + j * 20;
                f[k + if (i + 1) >> j & 1 == 1 { 0 } else { 16 * W }] = 235;
            }
        }
        assert!(verify(&frames, 0).is_ok());
        assert!(verify(&frames, 1).is_err());
        frames.swap(14, 15);
        assert!(verify(&frames, 0).is_err());
        frames.pop();
        assert!(verify(&frames, 0).is_err());
    }
    #[test]
    fn truth_not_aggregate() {
        let mut orig: Vec<_> = (0..N * 2).map(|i| json!(truth(i / N, i % N))).collect();
        orig[0][0] = json!("bad");
        let mut other = orig.clone();
        other[0][0] = json!(truth(0, 0)[0]);
        other[1][0] = json!("bad");
        other[3][4] = json!("动态地理围栏路径规化");
        let z = scores(&other, Some(&orig)).unwrap();
        assert_eq!(z["lost"], 1);
        assert_eq!(z["errors"], 1);
        assert_eq!(z["keys"], 239);
        assert_eq!(z["chars"], 1260);
        assert!(scores(&orig[1..], None).is_err());
    }
    #[test]
    fn color_and_policy() {
        let a = nv12(&[0, 0, 255, 255].repeat(W * H));
        let b = unpack(&a, W, H);
        assert_eq!(a[0], 82);
        assert!(b[2] >= 253 && b[1] < 3);
        assert_eq!(policy(&[a.clone(), a.clone()]).0, 82);
        assert_eq!(policy(&[a, vec![0; SIZE]]).0, 70);
        assert_eq!(p95(&(1..=20).map(f64::from).collect::<Vec<_>>()), 19.);
        let img = vec![0; 40 * 40 * 4];
        assert_eq!(metrics(&img, &img, 40, 40), (100., 1.));
    }
}
