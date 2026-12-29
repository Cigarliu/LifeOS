//! One-shot WIC encoding on the Ask worker. Its COM apartment is already
//! initialized. No paths, metadata, disk cache or static renderer state.
use std::{ptr, slice};
use windows::{
    core::PWSTR,
    Win32::{
        Foundation::HGLOBAL,
        Graphics::Imaging::*,
        System::{
            Com::{
                StructuredStorage::{CreateStreamOnHGlobal, PROPBAG2},
                *,
            },
            Variant::VARIANT,
        },
    },
};

unsafe fn jpeg(bgr: &[u8], width: u32, height: u32, out: *mut u8, capacity: u32) -> Option<u32> {
    let factory: IWICImagingFactory =
        CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
    let stream = CreateStreamOnHGlobal(HGLOBAL::default(), true).ok()?;
    let encoder = factory
        .CreateEncoder(&GUID_ContainerFormatJpeg, ptr::null())
        .ok()?;
    encoder.Initialize(&stream, WICBitmapEncoderNoCache).ok()?;
    let (mut frame, mut properties) = (None, None);
    encoder.CreateNewFrame(&mut frame, &mut properties).ok()?;
    let frame = frame?;
    if let Some(properties) = &properties {
        let mut labels = ["ImageQuality\0", "JpegYCrCbSubsampling\0"]
            .map(|s| s.encode_utf16().collect::<Vec<_>>());
        let names = labels.each_mut().map(|label| PROPBAG2 {
            pstrName: PWSTR(label.as_mut_ptr()),
            ..Default::default()
        });
        let values = [
            VARIANT::from(0.9f32),
            VARIANT::from(WICJpegYCrCbSubsampling444.0 as u8),
        ];
        properties.Write(2, names.as_ptr(), values.as_ptr()).ok()?;
    }
    frame.Initialize(properties.as_ref()).ok()?;
    frame.SetSize(width, height).ok()?;
    let mut format = GUID_WICPixelFormat24bppBGR;
    frame.SetPixelFormat(&mut format).ok()?;
    if format != GUID_WICPixelFormat24bppBGR {
        return None;
    }
    frame.WritePixels(height, width * 3, bgr).ok()?;
    frame.Commit().ok()?;
    encoder.Commit().ok()?;
    let mut stat = STATSTG::default();
    stream.Stat(&mut stat, STATFLAG_NONAME).ok()?;
    if stat.cbSize == 0 || stat.cbSize > capacity as u64 {
        return None;
    }
    stream.Seek(0, STREAM_SEEK_SET, None).ok()?;
    let mut bytes = 0;
    stream
        .Read(out.cast(), stat.cbSize as u32, Some(&mut bytes))
        .ok()
        .ok()?;
    (bytes == stat.cbSize as u32).then_some(bytes)
}

#[no_mangle]
pub unsafe extern "C" fn vision_jpeg(
    bgr: *mut u8,
    len: u32,
    width: u32,
    height: u32,
    out: *mut u8,
    capacity: u32,
) -> u32 {
    if bgr.is_null()
        || out.is_null()
        || !(1..=2160).contains(&width)
        || !(1..=2160).contains(&height)
        || len != width * height * 3
        || capacity == 0
    {
        return 0;
    }
    jpeg(
        slice::from_raw_parts(bgr, len as usize),
        width,
        height,
        out,
        capacity,
    )
    .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn jpeg_checks_length_before_writing_and_returns_exact_size() {
        unsafe {
            assert_eq!(crate::bridge::mta(), 1);
            let mut bgr = [128; 16 * 16 * 3];
            let mut output = [0; 4096];
            let mut encode =
                |len, cap| vision_jpeg(bgr.as_mut_ptr(), len, 16, 16, output.as_mut_ptr(), cap);
            assert_eq!(encode(767, 4096), 0);
            assert_eq!(encode(768, 1), 0);
            let n = encode(768, 4096) as usize;
            crate::bridge::uninit();
            assert!(n > 4);
            assert_eq!(&output[..2], &[0xff, 0xd8]);
            assert_eq!(&output[n - 2..n], &[0xff, 0xd9]);
        }
    }
}
