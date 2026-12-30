//! One-shot WIC encoding on the Ask worker. Its COM apartment is already
//! initialized. No paths, metadata, disk cache or static renderer state.
use std::ptr;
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

pub fn vision_jpeg(bgr: &[u8], width: u32, height: u32, capacity: usize) -> Option<Vec<u8>> {
    if !(1..=2160).contains(&width)
        || !(1..=2160).contains(&height)
        || bgr.len() != (width * height * 3) as usize
        || capacity == 0
    {
        return None;
    }
    // SAFETY: WIC receives a complete, bounded slice for the synchronous
    // pixel write. All COM objects and the stream stay on this worker.
    unsafe { jpeg(bgr, width, height, capacity) }
}

unsafe fn jpeg(bgr: &[u8], width: u32, height: u32, capacity: usize) -> Option<Vec<u8>> {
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
    // A small crop should not allocate the attachment cap. Measure the
    // committed stream first, then allocate only the exact encoded length.
    let len = u32::try_from(stat.cbSize).ok()?;
    let mut out = Vec::<u8>::new();
    out.try_reserve_exact(len as usize).ok()?;
    out.resize(len as usize, 0);
    let mut read = 0;
    let result = stream.Read(out.as_mut_ptr().cast(), len, Some(&mut read));
    if result.is_err() || read != len {
        out.fill(0);
        std::hint::black_box(&out);
        return None;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn jpeg_checks_length_before_writing_and_returns_exact_size() {
        unsafe {
            assert_eq!(crate::bridge::mta(), 1);
            let bgr = [128; 16 * 16 * 3];
            let encode = |len, cap| vision_jpeg(&bgr[..len], 16, 16, cap);
            assert!(encode(767, 4096).is_none());
            assert!(encode(768, 1).is_none());
            let output = encode(768, 4 * 1024 * 1024).unwrap();
            let n = output.len();
            assert!(n > 4);
            assert!(output.capacity() < 4096);
            assert!(encode(768, n - 1).is_none());
            assert_eq!(encode(768, n).unwrap(), output);
            crate::bridge::uninit();
            assert_eq!(&output[..2], &[0xff, 0xd8]);
            assert_eq!(&output[n - 2..], &[0xff, 0xd9]);
        }
    }
}
