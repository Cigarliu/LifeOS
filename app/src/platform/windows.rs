mod session;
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
    type Options = i32;
    type Access = crate::border::Border;
    fn display(
        d: &Self::Device,
        d2: Option<&Self::Device>,
        path: Self::Options,
        border: &mut Self::Access,
    ) -> Res<Self::Display> {
        Self::Display::open(d, d2, path, border.granted(), &mut border.screens)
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
        use lifeos_win::encode::QualityChange;
        match encoder.quality(quality) {
            QualityChange::Applied => Reconfigure::Applied,
            QualityChange::Unsupported => Reconfigure::Unsupported,
            QualityChange::RestartRequired => Reconfigure::RestartRequired,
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
        lifeos_win::protection::calendar_bound(ms, offset, 0).ok_or_else(|| "本地日期无效".into())
    }
    fn label(ms: i64) -> String {
        lifeos_win::protection::calendar_label(ms)
    }
}
