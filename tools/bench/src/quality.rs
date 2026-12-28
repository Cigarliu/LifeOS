//! Measurements run after encoding. Compare against the original RGB pixels
//! so chroma subsampling and conversion losses remain visible in the scores.

use base64::prelude::*;
use jpeg_decoder::{Decoder, PixelFormat};
use jpeg_encoder::{ColorType, Encoder, SamplingFactor};

fn jpeg_pixels(w: usize, h: usize) -> Result<usize, String> {
    if w == 0 || h == 0 || w > u16::MAX as usize || h > u16::MAX as usize {
        return Err("JPEG dimensions out of range".into());
    }
    Ok(w * h)
}

pub fn jpeg(bgra: &[u8], w: usize, h: usize) -> Result<Vec<u8>, String> {
    if jpeg_pixels(w, h)? * 4 != bgra.len() {
        return Err("JPEG input BGRA size mismatch".into());
    }
    // Same codec, quality and 4:4:4 subsampling as LifeOS src/store.rs.
    let mut bytes = Vec::new();
    let mut enc = Encoder::new(&mut bytes, 88);
    enc.set_sampling_factor(SamplingFactor::F_1_1);
    enc.encode(bgra, w as u16, h as u16, ColorType::Bgra)
        .map_err(|e| e.to_string())?;
    Ok(bytes)
}

pub fn unjpeg(data: &[u8], w: usize, h: usize) -> Result<Vec<u8>, String> {
    let count = jpeg_pixels(w, h)?;
    let mut dec = Decoder::new(data);
    dec.set_max_decoding_buffer_size(count * 4);
    dec.read_info().map_err(|e| e.to_string())?;
    let info = dec.info().ok_or("JPEG missing header")?;
    if info.width as usize != w
        || info.height as usize != h
        || info.pixel_format != PixelFormat::RGB24
    {
        return Err("JPEG dimensions or color format changed".into());
    }
    let mut rgb = dec.decode().map_err(|e| e.to_string())?;
    if rgb.len() != count * 3 {
        return Err("Truncated JPEG pixels".into());
    }
    rgb.reserve_exact(count);
    rgb.resize(count * 4, 255);
    for i in (0..count).rev() {
        let px = [rgb[i * 3 + 2], rgb[i * 3 + 1], rgb[i * 3], 255];
        rgb[i * 4..i * 4 + 4].copy_from_slice(&px);
    }
    Ok(rgb)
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

/// Lossless RGB embeds avoid a second generation of JPEG artifacts in the report.
pub fn png(bgra: &[u8], w: usize, h: usize) -> String {
    assert_eq!(bgra.len(), w * h * 4);
    let mut rgb = Vec::with_capacity(w * h * 3);
    for p in bgra.chunks_exact(4) {
        rgb.extend_from_slice(&[p[2], p[1], p[0]]);
    }
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, w as u32, h as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().expect("PNG header");
    writer.write_image_data(&rgb).expect("PNG data");
    writer.finish().expect("PNG end");
    format!("data:image/png;base64,{}", BASE64_STANDARD.encode(bytes))
}

/// Character error rate on Unicode scalar values. Insertions may push it above 1.
pub fn cer(truth: &str, actual: &str) -> f64 {
    let normalized = |s: &str| {
        s.chars()
            .filter(|c| !c.is_whitespace())
            .flat_map(char::to_lowercase)
            .collect::<Vec<_>>()
    };
    let a = normalized(truth);
    let b = normalized(actual);
    let mut d: Vec<usize> = (0..=a.len()).collect();
    for (i, &v) in b.iter().enumerate() {
        let mut diagonal = d[0];
        d[0] = i + 1;
        for (j, &u) in a.iter().enumerate() {
            let above = d[j + 1];
            d[j + 1] = (above.min(d[j]) + 1).min(diagonal + usize::from(u != v));
            diagonal = above;
        }
    }
    d[a.len()] as f64 / a.len().max(1) as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jpeg_roundtrip_keeps_channel_order_and_444() {
        let input = [0, 20, 200, 0].repeat(17 * 13);
        let data = jpeg(&input, 17, 13).unwrap();
        let sof = data.windows(2).position(|v| v == [0xff, 0xc0]).unwrap();
        assert_eq!([data[sof + 11], data[sof + 14], data[sof + 17]], [0x11; 3]);
        let out = unjpeg(&data, 17, 13).unwrap();
        assert_eq!(out.len(), input.len());
        assert!(out[0] < 5 && out[2] > 195 && out[3] == 255);
        assert!(jpeg(&input[..4], 17, 13).is_err());
        assert!(unjpeg(&data, 13, 17).is_err());
        assert!(unjpeg(&data[..5], 17, 13).is_err());
    }

    #[test]
    fn bt601_nv12_uses_shared_chroma_and_correct_levels() {
        let pixels = unpack(&[16, 235, 81, 81, 16, 235, 81, 81, 128, 128, 90, 240], 4, 2);
        assert_eq!(&pixels[..8], &[0, 0, 0, 255, 255, 255, 255, 255]);
        assert_eq!(&pixels[8..12], &[0, 0, 255, 255]);
        assert_eq!(&pixels[..16], &pixels[16..]);
    }

    #[test]
    fn metrics_cover_edges_and_ignore_alpha() {
        let black = vec![0; 9 * 9 * 4];
        let mut other = [0, 0, 0, 255].repeat(9 * 9);
        assert_eq!(metrics(&black, &other, 9, 9), (100.0, 1.0));
        other[80 * 4] = 255;
        let (psnr, ssim) = metrics(&black, &other, 9, 9);
        assert!((psnr - 10.0 * (3.0f64 * 81.0).log10()).abs() < 1e-8);
        assert!((0.98..1.0).contains(&ssim));
        let (psnr, ssim) = metrics(&black, &[255; 9 * 9 * 4], 9, 9);
        assert_eq!(psnr, 0.0);
        assert!((ssim - 6.5025 / (65025.0 + 6.5025)).abs() < 1e-9);
    }

    #[test]
    fn report_crop_is_a_real_lossless_png() {
        let pixels: Vec<u8> = (0..24).collect();
        let region = crop(&pixels, 3, 1, 0, 1, 2);
        assert_eq!(region, &[4, 5, 6, 7, 16, 17, 18, 19]);
        let url = png(&region, 1, 2);
        let bytes = BASE64_STANDARD
            .decode(url.strip_prefix("data:image/png;base64,").unwrap())
            .unwrap();
        let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
            .read_info()
            .unwrap();
        let mut rgb = [0; 6];
        reader.next_frame(&mut rgb).unwrap();
        assert_eq!(rgb, [6, 5, 4, 18, 17, 16]);
    }

    #[test]
    fn cer_counts_unicode_edits_not_bytes() {
        assert_eq!(cer("大 家好 A", "大家好\na"), 0.0);
        assert_eq!(cer("中文", "中英"), 0.5);
        assert_eq!(cer("中文", "文"), 0.5);
        assert_eq!(cer("中", "中国语言"), 3.0);
        assert_eq!(cer("", ""), 0.0);
    }
}
