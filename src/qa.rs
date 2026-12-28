//! Synthetic offline smoke test. No app startup, desktop capture or user history access.
use crate::ocr;
use crate::store::{Entry, Store};
use std::fmt::Write;
use std::fs;
use std::path::Path;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

const W: u32 = 1280;
const H: u32 = 720;

// Draw "LIFEOS 2026" at high contrast with tiny embedded glyphs. Avoid
// depending on installed fonts, a window station, a display or a GPU.
pub(crate) fn synthetic() -> Vec<u8> {
    let letters: [[u8; 7]; 11] = [
        [16, 16, 16, 16, 16, 16, 31],
        [31, 4, 4, 4, 4, 4, 31],
        [31, 16, 16, 30, 16, 16, 16],
        [31, 16, 16, 30, 16, 16, 31],
        [14, 17, 17, 17, 17, 17, 14],
        [15, 16, 16, 14, 1, 1, 30],
        [0; 7],
        [14, 17, 1, 2, 4, 8, 31],
        [14, 17, 17, 17, 17, 17, 14],
        [14, 17, 1, 2, 4, 8, 31],
        [14, 16, 16, 30, 17, 17, 14],
    ];
    let mut pixels = vec![255; W as usize * H as usize * 4];
    let mut rect = |x: usize, y: usize, w: usize, h: usize, color: [u8; 4]| {
        for row in y..y + h {
            let start = (row * W as usize + x) * 4;
            for px in pixels[start..start + w * 4].chunks_exact_mut(4) {
                px.copy_from_slice(&color);
            }
        }
    };
    rect(0, 0, 1280, 44, [62, 41, 27, 255]);
    rect(0, 44, 150, 676, [240, 235, 233, 255]);
    for line in 0..8 {
        rect(18, 85 + line * 50, 96, 8, [162, 140, 120, 255]);
        rect(
            255,
            335 + line * 33,
            770 - line * 25,
            8,
            [218, 208, 197, 255],
        );
    }
    for (i, glyph) in letters.iter().enumerate() {
        for (row, mask) in glyph.iter().enumerate() {
            for col in 0..5 {
                if mask & (1 << (4 - col)) != 0 {
                    rect(
                        255 + i * 72 + col * 12,
                        155 + row * 12,
                        12,
                        12,
                        [10, 10, 10, 255],
                    );
                }
            }
        }
    }
    pixels
}

fn exercise(dir: &Path) -> Result<String, String> {
    let pixels = synthetic();
    let t = Instant::now();
    // Optional only: Windows OCR may require package identity or language packs.
    // Do not include OCR output or arbitrary OS error messages in the report.
    let ocr_status = match ocr::recognize(W, H, &pixels) {
        Ok(s) if s.replace(char::is_whitespace, "").contains("2026") => "AVAILABLE (matched 2026)",
        Ok(s) if s.trim().is_empty() => "AVAILABLE (no text)",
        Ok(_) => "AVAILABLE (text returned, expected digits not matched)",
        Err(_) => "UNAVAILABLE (optional diagnostic skipped)",
    };
    let ocr_ms = t.elapsed().as_secs_f64() * 1000.0;
    let make_entry = |id| Entry {
        id,
        w: W,
        h: H,
        app: "synthetic.exe".to_string(),
        title: "Offline synthetic test".to_owned(),
        text: "LIFEOS 2026".to_owned(),
        star: false,
    };
    let mut store = Store::open(dir.to_path_buf())?;
    let first = make_entry(1000);
    let second = make_entry(2000);
    let t = Instant::now();
    store.save(first.clone(), &pixels)?;
    let save_ms = t.elapsed().as_secs_f64() * 1000.0;
    let bytes = store.bytes();
    if bytes == 0 || store.save(first.clone(), &pixels).is_ok() {
        return Err("Storage creation or duplicate protection failed".into());
    }
    store.save(second.clone(), &pixels)?;
    store.star(first.id)?;
    drop(store);
    let t = Instant::now();
    let mut store = Store::open(dir.to_path_buf())?;
    let entries = store.list();
    let reopen_ms = t.elapsed().as_secs_f64() * 1000.0;
    if entries
        != [
            Entry {
                star: true,
                ..first.clone()
            },
            second.clone(),
        ]
    {
        return Err("Encrypted metadata roundtrip or ordering failed".into());
    }
    let t = Instant::now();
    let (w, h, decoded) = store.load(first.id)?;
    let load_ms = t.elapsed().as_secs_f64() * 1000.0;
    if w != W || h != H || decoded.len() != pixels.len() {
        return Err("Image dimensions failed validation".into());
    }
    let mae = pixels
        .iter()
        .zip(&decoded)
        .enumerate()
        .filter(|(i, _)| i % 4 != 3)
        .map(|(_, (&a, &b))| u64::from(a.abs_diff(b)))
        .sum::<u64>() as f64
        / (W * H * 3) as f64;
    if mae > 6.0 {
        return Err("Unexpected colour error after JPEG roundtrip".into());
    }
    drop(decoded);
    let t = Instant::now();
    let (pw, ph, preview) = store.image(first.id, true)?;
    let preview_ms = t.elapsed().as_secs_f64() * 1000.0;
    if pw == 0 || ph == 0 || pw >= W || ph >= H || preview.len() != (pw * ph * 4) as usize {
        return Err("Scaled JPEG preview failed".into());
    }
    store.prune(1, 128)?;
    if store.list() != entries[..1] || store.load(second.id).is_ok() {
        return Err("Expiry or favourite preservation failed".into());
    }
    store.star(first.id)?;
    store.prune(u32::MAX, 0)?;
    if store.bytes() != 0 || !store.list().is_empty() {
        return Err("Storage quota enforcement failed".into());
    }
    store.save(second.clone(), &pixels)?;
    store.delete(second.id)?;
    drop(store);
    let empty = Store::open(dir.to_path_buf())?;
    if empty.bytes() != 0 || !empty.list().is_empty() || empty.load(second.id).is_ok() {
        return Err("Explicit deletion failed".into());
    }
    let mut report = String::from("LifeOS synthetic offline self-test\n");
    writeln!(
        report,
        "Input: {W}x{H} fixed BGRA pattern, {} bytes",
        pixels.len()
    )
    .unwrap();
    writeln!(report, "DPAPI save, duplicate guard, reopen, decode: PASS").unwrap();
    writeln!(
        report,
        "Favourite toggle, age retention, quota, deletion: PASS"
    )
    .unwrap();
    writeln!(
        report,
        "Encrypted record: {bytes} bytes (synthetic image only)"
    )
    .unwrap();
    writeln!(report, "JPEG mean absolute error (RGB): {mae:.3}/255").unwrap();
    writeln!(report, "Scaled preview: {pw}x{ph}, {preview_ms:.2} ms").unwrap();
    writeln!(
        report,
        "Sample wall time, ms: save {save_ms:.2}, reopen 2 {reopen_ms:.2}, load {load_ms:.2}"
    )
    .unwrap();
    writeln!(report, "Windows OCR: {ocr_status}, {ocr_ms:.2} ms").unwrap();
    report.push_str("No desktop, user history, GPU or interactive UI tested.\n");
    Ok(report)
}

/// Called before normal startup, on a WinRT MTA thread.
pub fn run() -> Result<String, String> {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| "Clock unavailable")?
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("LifeOS-test-{}-{nonce}", std::process::id()));
    fs::create_dir(&dir).map_err(|_| "Cannot create isolated test directory")?;
    let result = exercise(&dir);
    fs::remove_dir_all(dir).map_err(|_| "Failed to clean synthetic test directory")?;
    let mut report = result?;
    report.push_str("SELF-TEST PASS\n");
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn synthetic_frame_is_opaque_and_not_blank() {
        let px = synthetic();
        assert_eq!(px.len(), W as usize * H as usize * 4);
        assert!(px.chunks_exact(4).all(|p| p[3] == 255));
        assert!(px.chunks_exact(4).any(|p| p[0] < 15));
        assert!(px.chunks_exact(4).any(|p| p[0] > 240));
    }
}
