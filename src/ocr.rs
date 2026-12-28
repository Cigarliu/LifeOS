//! Local Windows OCR. Call only on an MTA worker, never on the UI thread.
//! A missing language pack, unavailable API or failed OCR is reported to
//! the caller. There is no network fallback and no plaintext temp image.
use windows::{
    Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap},
    Media::Ocr::OcrEngine,
    Storage::Streams::DataWriter,
};

fn grayscale(w: u32, h: u32, bgra: &[u8], max: u32) -> Result<(u32, u32, Vec<u8>), String> {
    let n = u64::from(w) * u64::from(h);
    if n == 0 || n > 36_000_000 || bgra.len() != n as usize * 4 || max == 0 {
        return Err("OCR 输入画面无效".into());
    }
    let longest = w.max(h);
    let max = max.min(longest);
    let scaled = |v| ((u64::from(v) * u64::from(max)) / u64::from(longest)).max(1) as u32;
    let (out_w, out_h) = (scaled(w), scaled(h));
    let mut gray = Vec::with_capacity((out_w * out_h) as usize);
    let luma = |px: &[u8]| {
        ((29 * u32::from(px[0]) + 150 * u32::from(px[1]) + 77 * u32::from(px[2]) + 128) >> 8) as u8
    };
    if longest <= max {
        gray.extend(bgra.chunks_exact(4).map(luma));
    } else {
        // Only downscale when the source exceeds the OS engine's limit.
        let src = |v: u32, len: u32, out: u32| (v as usize * len as usize) / out as usize;
        for y in 0..out_h {
            let row = src(y, h, out_h) * w as usize;
            for x in 0..out_w {
                let offset = (row + src(x, w, out_w)) * 4;
                gray.push(luma(&bgra[offset..offset + 4]));
            }
        }
    }
    Ok((out_w, out_h, gray))
}

pub fn recognize(w: u32, h: u32, bgra: &[u8]) -> Result<String, String> {
    let unavailable = |e: windows::core::Error| {
        format!("系统 OCR 不可用，请检查应用包标识和语言包 ({})", e.code())
    };
    let failure = |e: windows::core::Error| format!("系统 OCR 失败 ({})", e.code());
    let engine = OcrEngine::TryCreateFromUserProfileLanguages().map_err(unavailable)?;
    let max = OcrEngine::MaxImageDimension().map_err(unavailable)?;
    let (w, h, gray) = grayscale(w, h, bgra, max)?;
    let writer = DataWriter::new().map_err(failure)?;
    writer.WriteBytes(&gray).map_err(failure)?;
    drop(gray);
    let buffer = writer.DetachBuffer().map_err(failure)?;
    let bitmap =
        SoftwareBitmap::CreateCopyFromBuffer(&buffer, BitmapPixelFormat::Gray8, w as i32, h as i32)
            .map_err(failure)?;
    drop(buffer);
    let result = engine.RecognizeAsync(&bitmap).and_then(|op| op.join());
    let _ = bitmap.Close();
    let text = result.and_then(|r| r.Text()).map_err(failure)?.to_string();
    Ok(text.trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gray_handles_padding_free_bgra_and_alpha() {
        let pixels = [0, 0, 0, 255, 255, 255, 255, 0, 0, 0, 255, 128];
        assert_eq!(
            grayscale(3, 1, &pixels, 10).unwrap(),
            (3, 1, vec![0, 255, 77])
        );
    }
    #[test]
    fn reject_invalid_or_oversized_input() {
        assert!(grayscale(1, 1, &[], 10).is_err());
        assert!(grayscale(u32::MAX, u32::MAX, &[], 20).is_err());
        assert!(grayscale(0, 1, &[], 10).is_err());
        assert!(grayscale(1, 1, &[0; 4], 0).is_err());
    }
    #[test]
    fn downscale_limits_long_axis() {
        assert_eq!(
            grayscale(8, 4, &[255; 128], 4).unwrap(),
            (4, 2, vec![255; 8])
        );
        assert_eq!(grayscale(1, 8, &[0; 32], 2).unwrap(), (1, 2, vec![0; 2]));
    }
}
