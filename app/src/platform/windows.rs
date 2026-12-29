use super::*;
pub struct System;
use crate::native;
impl Media for System {
    type Device = native::Device;
    type Display = native::Desktop;
    type Surface = std::rc::Rc<native::Texture>;
    type Encoder = native::Codec;
    type Decoder = native::Decoder;
    type Packet<'a> = native::Packet<'a>;
    type Options = (i32, bool);
    fn display(
        d: &Self::Device,
        d2: Option<&Self::Device>,
        (path, granted): Self::Options,
        access: &mut [i32; 2],
    ) -> Res<Self::Display> {
        Self::Display::open(d, d2, path, granted, access)
    }
    fn surface(d: &Self::Device, size: (i32, i32)) -> Res<Self::Surface> {
        d.alloc(size)
    }
    fn take(display: &Self::Display, i: usize, dst: Self::Surface) -> Res<(bool, Option<u32>)> {
        display.take_motion(i, dst)
    }
    fn decoder(d: &Self::Device, size: (i32, i32), fmt: Format) -> Res<Self::Decoder> {
        Self::Decoder::open(d, size, fmt.hevc())
    }
    fn encoder(
        d: &Self::Device,
        size: (i32, i32),
        fmt: Format,
        peer: Option<&Self::Encoder>,
    ) -> Res<Self::Encoder> {
        Self::Encoder::open(d, size, fmt.hevc(), peer)
    }
    fn poll(encoder: &mut Self::Encoder, drain: bool) -> Res<Option<Self::Packet<'_>>> {
        encoder.poll(drain)
    }
    fn request_key(encoder: &mut Self::Encoder) {
        encoder.force_key()
    }
    fn reconfigure(encoder: &mut Self::Encoder, quality: u32) -> Reconfigure {
        match encoder.quality(quality) {
            1 => Reconfigure::Applied,
            0 => Reconfigure::Unsupported,
            _ => Reconfigure::RestartRequired,
        }
    }
    fn restart(encoder: &mut Self::Encoder, gpu: &Self::Device, fmt: Format) -> Res<()> {
        encoder.restart(gpu, fmt.hevc())
    }
    fn submit<'a>(
        enc: &'a mut Self::Encoder,
        image: &Self::Surface,
    ) -> Res<Option<Self::Packet<'a>>> {
        enc.submit(image)
    }
}
impl Calendar for Local {
    fn day(ms: i64, offset: i32) -> Res<i64> {
        extern "C" {
            fn calendar_bound(ms: i64, days: i32, hour: i32) -> i64;
        }
        let time = unsafe { calendar_bound(ms, offset, 0) };
        if time < 0 {
            Err("本地日期无效".into())
        } else {
            Ok(time)
        }
    }
    fn label(ms: i64) -> String {
        extern "C" {
            fn calendar_label(ms: i64, out: *mut u8, n: usize) -> i32;
        }
        let mut buf = [0; 32];
        let n = unsafe { calendar_label(ms, buf.as_mut_ptr(), buf.len()) }.clamp(0, 32);
        String::from_utf8_lossy(&buf[..n as usize]).into_owned()
    }
}
