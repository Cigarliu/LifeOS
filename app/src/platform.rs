//! Platform-neutral media boundary. The owner thread retains native GPU handles.
//! Borrowed output stays valid until the next encoder operation. No Send bound,
//! shared byte buffer or dynamic dispatch on the GPU path.
use lifeos::Res;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Hevc,
    Avc,
}
impl Format {
    pub fn from_hevc(v: bool) -> Self {
        if v {
            Self::Hevc
        } else {
            Self::Avc
        }
    }
    pub fn hevc(self) -> bool {
        self == Self::Hevc
    }
}
pub trait Media {
    type Device;
    type Display;
    type Surface: Clone;
    type Encoder;
    type Decoder;
    type Packet<'a>
    where
        Self: 'a;
    type Options;
    fn display(
        gpu: &Self::Device,
        other: Option<&Self::Device>,
        options: Self::Options,
        access: &mut [i32; 2],
    ) -> Res<Self::Display>;
    fn surface(gpu: &Self::Device, size: (i32, i32)) -> Res<Self::Surface>;
    fn take(display: &Self::Display, lane: usize, dst: Self::Surface) -> Res<(bool, Option<u32>)>;
    fn decoder(gpu: &Self::Device, size: (i32, i32), fmt: Format) -> Res<Self::Decoder>;
    fn encoder(
        gpu: &Self::Device,
        size: (i32, i32),
        fmt: Format,
        peer: Option<&Self::Encoder>,
    ) -> Res<Self::Encoder>;
    fn submit<'a>(
        encoder: &'a mut Self::Encoder,
        image: &Self::Surface,
    ) -> Res<Option<Self::Packet<'a>>>;
}
// Negotiate the entire display group. A failure on the second display drops
// the first encoder before attempting the fallback. Never mix codecs in a pair.
pub fn negotiate<T>(mut open: impl FnMut(Format) -> Res<T>) -> Res<(T, Option<String>)> {
    match open(Format::Hevc) {
        Ok(group) => Ok((group, None)),
        Err(reason) => open(Format::Avc)
            .map(|g| (g, Some(reason.clone())))
            .map_err(|e| format!("HEVC · {reason} / H.264 · {e}")),
    }
}
pub fn pipeline<M: Media>(
    gpu: &M::Device,
    size: (i32, i32),
    fmt: Format,
    peer: Option<&M::Encoder>,
) -> Res<M::Encoder> {
    drop(M::decoder(gpu, size, fmt)?);
    M::encoder(gpu, size, fmt, peer)
}

#[cfg(windows)]
pub struct System;
#[cfg(windows)]
use crate::native;
#[cfg(windows)]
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
    fn submit<'a>(
        enc: &'a mut Self::Encoder,
        image: &Self::Surface,
    ) -> Res<Option<Self::Packet<'a>>> {
        enc.submit(image)
    }
}
pub trait Calendar {
    fn day(ms: i64, offset: i32) -> Res<i64>;
    fn label(ms: i64) -> String;
}
pub struct Local;
#[cfg(windows)]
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
#[cfg(all(test, not(windows)))]
impl Calendar for Local {
    fn day(ms: i64, offset: i32) -> Res<i64> {
        Ok((ms / 86400000 + offset as i64) * 86400000)
    }
    fn label(ms: i64) -> String {
        ms.to_string()
    }
}
#[test]
fn group_fallback_requires_usable_decoder_and_encoder() {
    use Format::*;
    let mut calls = Vec::new();
    let (picked, why) = negotiate(|fmt| {
        calls.push(fmt);
        if fmt == Hevc {
            Err("no decoder".into())
        } else {
            Ok(fmt)
        }
    })
    .unwrap();
    assert_eq!(calls, [Hevc, Avc]);
    assert_eq!(picked, Avc);
    assert_eq!(why.unwrap(), "no decoder");
    assert_eq!(negotiate(Ok).unwrap(), (Hevc, None));
    assert!(negotiate::<()>(|_| Err("no hardware".into())).is_err());
}
