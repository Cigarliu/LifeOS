//! A one-shot attachment from a specific point in the archive. The caller
//! obtains per-question image consent before calling and checks cancellation
//! again before sending. This is not an agent tool or a desktop capture API.
use crate::{
    archive::{Archive, Size},
    native::{Decoder, Device},
};
use lifeos::Res;
use std::path::Path;

const EDGE: usize = 1440;
const MAX_BYTES: usize = 4 * 1024 * 1024;
extern "C" {
    fn vision_jpeg(bgr: *mut u8, len: u32, w: u32, h: u32, out: *mut u8, capacity: u32) -> u32;
}

pub fn jpeg(path: &Path, lane: i64, at: i64) -> Res<Vec<u8>> {
    if !(0..=1).contains(&lane) || at <= 0 {
        return Err("请先选择单个屏幕和可回放的时刻".into());
    }
    let db = Archive::media_reader(path)?;
    // Keep clip and packet selection in the same read-only snapshot. No
    // fallback to a nearby time, a different screen or the live desktop.
    db.db.exec("BEGIN", &[])?;
    let bytes = selected(&db, lane, at, false)?;
    db.db.exec("COMMIT", &[])?;
    Ok(bytes)
}

fn dimensions((w, h): Size) -> Res<(usize, usize)> {
    if !(2..=8192).contains(&w) || !(2..=8192).contains(&h) || (w | h) & 1 != 0 {
        return Err("所选画面的尺寸无效".into());
    }
    let long = w.max(h) as usize;
    let fit = |v: i32| ((v as usize * EDGE.min(long) + long / 2) / long).max(1);
    Ok((fit(w), fit(h)))
}

fn selected(db: &Archive, lane: i64, at: i64, warp: bool) -> Res<Vec<u8>> {
    let clip = db.clip(lane, at)?;
    if clip.key < 0 || clip.key > clip.t || clip.t > at {
        return Err("所选画面的时间索引无效".into());
    }
    let (ow, oh) = dimensions(clip.size)?;
    // Dedicated thread-local COM + MF + D3D device, independent of the
    // replay window. The decoder drops before WIC, the device drops last.
    let device = Device::open(warp)?;
    let mut source = {
        let mut decoder = Decoder::open(&device, clip.size, clip.hevc)?;
        decoder.read_nv12(db, lane, &clip)?
    };
    let (w, h) = clip.size;
    let mut bgr = resize(&source, w as _, h as _, ow, oh);
    clear(&mut source);
    drop(source);
    let result = encode(&mut bgr, ow, oh);
    clear(&mut bgr);
    result
}

fn clear(bytes: &mut [u8]) {
    bytes.fill(0);
    std::hint::black_box(bytes);
}

// Area-average NV12 directly into a bounded BGR surface. Integer overlaps
// preserve fine text when the source and destination grids do not align.
// The weights of one output pixel sum to w*h, including at the right edge.
fn resize(src: &[u8], w: usize, h: usize, ow: usize, oh: usize) -> Vec<u8> {
    let (y, uv) = src.split_at(w * h);
    let area = (w * h) as i64;
    let avg = |n: i64| ((n + area / 2) / area) as i32;
    let sat = |x: i32| ((x + 128) >> 8).clamp(0, 255) as u8;
    let mut out = vec![0; ow * oh * 3];
    for (row, dst) in out.chunks_exact_mut(ow * 3).enumerate() {
        let top = row * h;
        let bottom = top + h;
        for (col, p) in dst.chunks_exact_mut(3).enumerate() {
            let left = col * w;
            let right = left + w;
            let (mut l, mut u, mut v) = (0, 0, 0);
            for sy in top / oh..bottom.div_ceil(oh) {
                let dy = bottom.min((sy + 1) * oh) - top.max(sy * oh);
                for sx in left / ow..right.div_ceil(ow) {
                    let dx = right.min((sx + 1) * ow) - left.max(sx * ow);
                    let weight = (dy * dx) as i64;
                    let pair = (sy / 2) * w + (sx & !1);
                    l += i64::from(y[sy * w + sx]) * weight;
                    u += i64::from(uv[pair]) * weight;
                    v += i64::from(uv[pair + 1]) * weight;
                }
            }
            let c = (avg(l) - 16) * 298;
            let (u, v) = (avg(u) - 128, avg(v) - 128);
            p.copy_from_slice(&[
                sat(c + 516 * u),
                sat(c - 100 * u - 208 * v),
                sat(c + 409 * v),
            ]);
        }
    }
    out
}

fn encode(bgr: &mut [u8], w: usize, h: usize) -> Res<Vec<u8>> {
    if w == 0 || w > EDGE || h == 0 || h > EDGE || bgr.len() != w * h * 3 {
        return Err("画面缩放失败".into());
    }
    let mut bytes = vec![0u8; MAX_BYTES];
    // SAFETY: both slices remain valid through the synchronous WIC call.
    // WIC receives only BGR pixels; no paths, titles or EXIF are provided.
    let n = unsafe {
        vision_jpeg(
            bgr.as_mut_ptr(),
            bgr.len() as _,
            w as _,
            h as _,
            bytes.as_mut_ptr(),
            MAX_BYTES as _,
        )
    } as usize;
    if !(4..=MAX_BYTES).contains(&n)
        || !bytes.starts_with(&[0xff, 0xd8])
        || bytes[n - 2..n] != [0xff, 0xd9]
    {
        clear(&mut bytes);
        return Err("系统无法生成画面附件，或附件超过 4 MiB".into());
    }
    bytes.truncate(n);
    bytes.shrink_to_fit();
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        archive::Sample,
        native::integration::{idr, patch},
    };

    #[test]
    fn bounded_grayscale_resampling() {
        assert_eq!(dimensions((128, 96)).unwrap(), (128, 96));
        assert_eq!(dimensions((3840, 2160)).unwrap(), (1440, 810));
        assert_eq!(dimensions((1080, 1920)).unwrap(), (810, 1440));
        assert!(dimensions((8193, 8192)).is_err());
        assert!(dimensions((1919, 1080)).is_err());
        let input = [16, 16, 235, 235, 16, 16, 235, 235, 128, 128, 128, 128];
        assert_eq!(resize(&input, 4, 2, 2, 1), [0, 0, 0, 255, 255, 255]);
        assert_eq!(
            resize(&input, 4, 2, 3, 1),
            [0, 0, 0, 128, 128, 128, 255, 255, 255]
        );
        assert!(encode(&mut [0; 3], 2, 1).is_err());
        assert!(jpeg(Path::new(":memory:"), 2, 1).is_err());
    }
    #[test]
    fn selected_picture_only_in_memory() {
        let mut db = Archive::open(Path::new(":memory:")).unwrap();
        let app = db.label("Synthetic".into(), String::new).unwrap();
        for (m, t, payload) in [(0, 1, idr(36)), (0, 2001, patch(195)), (1, 1, idr(126))] {
            db.store(
                &Sample {
                    m,
                    t,
                    until: t + 2000,
                    app,
                    size: (128, 96),
                    hevc: false,
                },
                1,
                None,
                &payload,
            )
            .unwrap();
        }
        assert!(selected(&db, 1, 2001, true).is_err());
        assert!(selected(&db, 0, 4001, true).is_err());
        // WARP is only permitted under cfg(test). The generated P picture
        // depends on the selected lane's IDR. No real screen or file is used.
        let first = match selected(&db, 0, 1, true) {
            Ok(jpg) => jpg,
            Err(e) => {
                #[link(name = "shlwapi")]
                extern "system" {
                    fn IsOS(kind: u32) -> i32;
                }
                if unsafe { IsOS(29) } != 0
                    && (e.contains("0xC00D5212") || e.contains("0x80040154"))
                {
                    eprintln!("::warning::Windows Server AVC decoder unavailable: {e}");
                    return;
                }
                panic!("{e}");
            }
        };
        let other = selected(&db, 1, 1, true).unwrap();
        let patch = selected(&db, 0, 3000, true).unwrap();
        assert_ne!(first, other);
        assert_ne!(first, patch);
        assert_ne!(other, patch);
        for jpg in [first, other, patch] {
            assert!(jpg.len() <= MAX_BYTES);
            assert!(jpg.windows(9).any(|p| p[0] == 0xff
                && matches!(p[1], 0xc0..=0xc2)
                && p[4..] == [8, 0, 96, 0, 128]));
        }
    }
}
