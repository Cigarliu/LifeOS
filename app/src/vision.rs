//! One-shot manual or tool-authorized attachments from the archive. The
//! caller owns grants, per-turn quotas and cancellation before transmission.
//! No live capture, filesystem image cache or UI texture access is involved.
use crate::{
    archive::{Archive, Size},
    native::{Decoded, Decoder, Device},
};
use lifeos::Res;
use std::path::Path;

const MANUAL_EDGE: usize = 1440;
const MAX_EDGE: usize = 2160;
const MAX_BYTES: usize = 4 * 1024 * 1024;
extern "C" {
    fn vision_jpeg(bgr: *mut u8, len: u32, w: u32, h: u32, out: *mut u8, capacity: u32) -> u32;
}

pub fn jpeg(path: &Path, lane: i64, at: i64) -> Res<Vec<u8>> {
    inspect(path, lane, at, MANUAL_EDGE, None)
}

/// Inspect an existing, explicitly selected timestamp. Production sources
/// carrying an expected start additionally use inspect_source below.
pub fn inspect(
    path: &Path,
    lane: i64,
    at: i64,
    edge: usize,
    region: Option<[f64; 4]>,
) -> Res<Vec<u8>> {
    extract(path, lane, at, None, edge, region)
}

pub fn inspect_source(
    path: &Path,
    lane: i64,
    at: i64,
    expected_start: i64,
    edge: usize,
    region: Option<[f64; 4]>,
) -> Res<Vec<u8>> {
    extract(path, lane, at, Some(expected_start), edge, region)
}

fn extract(
    path: &Path,
    lane: i64,
    at: i64,
    expected_start: Option<i64>,
    edge: usize,
    region: Option<[f64; 4]>,
) -> Res<Vec<u8>> {
    if !(0..=1).contains(&lane) || at <= 0 {
        return Err("请先选择单个屏幕和可回放的时刻".into());
    }
    let db = Archive::media_reader(path)?;
    // Keep clip and packet selection in the same read-only snapshot. No
    // fallback to a nearby time, a different screen or the live desktop.
    db.db.exec("BEGIN", &[])?;
    // Only Rust test binaries run on WARP. Both the user and hardware QA
    // binaries request a real Windows video adapter.
    let bytes = selected(&db, lane, at, expected_start, edge, region, cfg!(test))?;
    db.db.exec("COMMIT", &[])?;
    Ok(bytes)
}

// Pixel geometry is always computed relative to the original video, never
// from a downsampled preview. Use visible dimensions, not padded NV12 rows.
pub(crate) fn geometry((w, h): Size, edge: usize, region: Option<[f64; 4]>) -> Res<[u32; 6]> {
    if !(2..=8192).contains(&w)
        || !(2..=8192).contains(&h)
        || (w | h) & 1 != 0
        || !(1..=MAX_EDGE).contains(&edge)
    {
        return Err("所选画面的尺寸无效".into());
    }
    let [x, y, rw, rh] = region.unwrap_or([0., 0., 1., 1.]);
    if ![x, y, rw, rh].into_iter().all(|v| (0.0..=1.0).contains(&v))
        || rw == 0.
        || rh == 0.
        || x + rw > 1.
        || y + rh > 1.
    {
        return Err("局部坐标超出了画面范围".into());
    }
    let span = |a: f64, len: f64, n: i32| -> Res<(u32, u32)> {
        let start = (a * n as f64).round() as u32;
        let end = ((a + len) * n as f64).round() as u32;
        if end <= start || end > n as u32 {
            return Err("请选择更大的区域".into());
        }
        Ok((start, end - start))
    };
    let (left, cw) = span(x, rw, w)?;
    let (top, ch) = span(y, rh, h)?;
    let long = cw.max(ch);
    let fit = |n: u32| ((n * long.min(edge as u32) + long / 2) / long).max(1);
    Ok([left, top, cw, ch, fit(cw), fit(ch)])
}

fn selected(
    db: &Archive,
    lane: i64,
    at: i64,
    expected_start: Option<i64>,
    edge: usize,
    region: Option<[f64; 4]>,
    warp: bool,
) -> Res<Vec<u8>> {
    // A deduplicated frame may still be displayed at a later in-scope cursor.
    // Check both the half-open interval in clip() and the granted frame ID.
    let clip = db.clip(lane, at)?;
    if clip.key < 0
        || clip.key > clip.t
        || clip.t > at
        || expected_start.is_some_and(|start| start != clip.t)
    {
        return Err("所选画面的时间索引无效".into());
    }
    // Check inside the same read transaction. A pause may have started
    // since the UI chose the frame or the agent obtained its source ID.
    if db.db.one(
        "SELECT EXISTS(SELECT 1 FROM breaks
         WHERE a=(SELECT max(a) FROM breaks WHERE a<=?1 AND (b IS NULL OR b>a))
           AND (b IS NULL OR b>?2))",
        &[at, clip.t],
    )? != 0
    {
        return Err("所选时刻有录制中断".into());
    }
    let rect = geometry(clip.size, edge, region)?;
    let (ow, oh) = (rect[4] as usize, rect[5] as usize);
    // COM + MF + D3D belong to this synchronous operation. Release the
    // decoder and GPU surfaces before WIC, and the device after WIC.
    let device = Device::open(warp)?;
    let image = {
        let mut decoder = Decoder::open(&device, clip.size, clip.hevc)?;
        decoder.read_target(db, lane, &clip, Some(rect))?
    };
    let mut bgr = match image {
        Decoded::CroppedBgr(pixels) => pixels,
        Decoded::Nv12(mut source) => {
            let pixels = resize(&source, clip.size, rect);
            clear(&mut source);
            pixels
        }
    };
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
pub(crate) fn resize(src: &[u8], size: Size, crop: [u32; 6]) -> Vec<u8> {
    let [x0, y0, w, h, ow, oh] = crop.map(|v| v as usize);
    let stride = size.0 as usize;
    let (y, uv) = src.split_at(stride * size.1 as usize);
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
                    let pair = ((y0 + sy) / 2) * stride + ((x0 + sx) & !1);
                    l += i64::from(y[(y0 + sy) * stride + x0 + sx]) * weight;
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

pub(crate) fn encode(bgr: &mut [u8], w: usize, h: usize) -> Res<Vec<u8>> {
    if w == 0 || w > MAX_EDGE || h == 0 || h > MAX_EDGE || bgr.len() != w * h * 3 {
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
        assert_eq!(
            geometry((128, 96), 640, None).unwrap(),
            [0, 0, 128, 96, 128, 96]
        );
        assert_eq!(
            geometry((3840, 2160), MANUAL_EDGE, None).unwrap(),
            [0, 0, 3840, 2160, 1440, 810]
        );
        assert_eq!(
            geometry((1080, 1920), MANUAL_EDGE, None).unwrap(),
            [0, 0, 1080, 1920, 810, 1440]
        );
        assert!(geometry((8193, 8192), 640, None).is_err());
        assert!(geometry((1919, 1080), 640, None).is_err());
        let input = [16, 16, 235, 235, 16, 16, 235, 235, 128, 128, 128, 128];
        assert_eq!(
            resize(&input, (4, 2), [0, 0, 4, 2, 2, 1]),
            [0, 0, 0, 255, 255, 255]
        );
        assert_eq!(
            resize(&input, (4, 2), [0, 0, 4, 2, 3, 1]),
            [0, 0, 0, 128, 128, 128, 255, 255, 255]
        );
        assert!(encode(&mut [0; 3], 2, 1).is_err());
        assert!(jpeg(Path::new(":memory:"), 2, 1).is_err());
    }
    #[test]
    fn normalized_region_is_bounded_and_uses_original_pixels() {
        assert_eq!(
            geometry((3840, 2160), 1280, Some([0.25, 0.5, 0.5, 0.5])).unwrap(),
            [960, 1080, 1920, 1080, 1280, 720]
        );
        assert_eq!(
            geometry((1080, 1920), 640, None).unwrap(),
            [0, 0, 1080, 1920, 360, 640]
        );
        assert_eq!(
            geometry((1920, 1080), 2160, Some([0.75, 0.75, 0.25, 0.25])).unwrap(),
            [1440, 810, 480, 270, 480, 270]
        );
        for r in [
            [0., 0., 0., 1.],
            [0., 0., 1., -1.],
            [0., 0., 1., 1.01],
            [0.2, 0., 0.9, 1.],
            [0., 0.1, 1., 1.],
            [f64::NAN, 0., 1., 1.],
            [0., 0., 1., f64::INFINITY],
            [0., 0., 0.00001, 1.],
        ] {
            assert!(geometry((1920, 1080), 640, Some(r)).is_err());
        }
        assert!(geometry((128, 96), MAX_EDGE + 1, None).is_err());
        assert!(geometry((128, 96), 0, None).is_err());
        let mut src = vec![16u8; 16];
        src[5] = 235;
        src[10] = 235;
        // Top-left block is neutral, bottom-right has a red tint.
        src.extend([128, 128, 128, 128, 128, 128, 128, 255]);
        let img = resize(&src, (4, 4), [1, 1, 2, 2, 2, 2]);
        assert_eq!(&img[..9], &[255, 255, 255, 0, 0, 0, 0, 0, 0]);
        assert_eq!(&img[9..], &[255, 152, 255]);
        assert_eq!(resize(&src, (4, 4), [0, 0, 2, 2, 1, 1]), [64, 64, 64]);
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
        let selected = |db: &Archive, m, t, warp| selected(db, m, t, None, MANUAL_EDGE, None, warp);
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
        let crop = |x| {
            super::selected(
                &db,
                0,
                3000,
                Some(2001),
                640,
                Some([x, 0., 0.125, 16. / 96.]),
                true,
            )
            .unwrap()
        };
        let white = crop(0.);
        let unchanged = crop(0.5);
        // The P frame replaced only the first 16x16 block. A full-screen
        // resize or accidental offset to an adjacent tile must not pass.
        assert_ne!(white, unchanged);
        assert!(white
            .windows(9)
            .any(|p| p[0] == 0xff && matches!(p[1], 0xc0..=0xc2) && p[4..] == [8, 0, 16, 0, 16]));
        assert!(super::selected(&db, 0, 3000, Some(1), 640, None, true).is_err());
        assert!(super::selected(&db, 1, 3000, Some(2001), 640, None, true).is_err());
        db.interruption(2900, 1).unwrap();
        assert!(selected(&db, 0, 3000, true).is_err());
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
