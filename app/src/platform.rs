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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reconfigure {
    Applied,
    Unsupported,
    RestartRequired,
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
    fn poll(encoder: &mut Self::Encoder, drain: bool) -> Res<Option<Self::Packet<'_>>>;
    fn request_key(encoder: &mut Self::Encoder);
    fn reconfigure(encoder: &mut Self::Encoder, quality: u32) -> Reconfigure;
    fn restart(encoder: &mut Self::Encoder, gpu: &Self::Device, fmt: Format) -> Res<()>;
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
mod windows;
#[cfg(windows)]
pub use windows::System;
pub trait Calendar {
    fn day(ms: i64, offset: i32) -> Res<i64>;
    fn label(ms: i64) -> String;
}
pub struct Local;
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

#[cfg(test)]
mod contract {
    use super::*;
    use std::{cell::Cell, rc::Rc};
    struct Probe;
    impl Media for Probe {
        type Device = bool;
        type Display = u8;
        type Surface = Rc<Cell<u8>>;
        type Options = ();
        type Decoder = ();
        type Encoder = [u8; 1];
        type Packet<'a> = &'a [u8];
        fn display(_: &bool, _: Option<&bool>, _: (), _: &mut [i32; 2]) -> Res<u8> {
            Ok(7)
        }
        fn surface(_: &bool, _: (i32, i32)) -> Res<Self::Surface> {
            Ok(Rc::default())
        }
        fn take(src: &u8, lane: usize, dst: Self::Surface) -> Res<(bool, Option<u32>)> {
            dst.set(*src + lane as u8);
            Ok((true, None))
        }
        fn decoder(hevc: &bool, _: (i32, i32), fmt: Format) -> Res<()> {
            if !*hevc && fmt.hevc() {
                Err("decoder unavailable".into())
            } else {
                Ok(())
            }
        }
        fn encoder(hevc: &bool, _: (i32, i32), fmt: Format, _: Option<&[u8; 1]>) -> Res<[u8; 1]> {
            assert!(*hevc || !fmt.hevc());
            Ok([0])
        }
        fn poll(_: &mut [u8; 1], _: bool) -> Res<Option<&[u8]>> {
            Ok(None)
        }
        fn request_key(_: &mut [u8; 1]) {}
        fn reconfigure(_: &mut [u8; 1], _: u32) -> Reconfigure {
            Reconfigure::Unsupported
        }
        fn restart(_: &mut [u8; 1], _: &bool, _: Format) -> Res<()> {
            Ok(())
        }
        fn submit<'a>(enc: &'a mut [u8; 1], image: &Self::Surface) -> Res<Option<&'a [u8]>> {
            enc[0] = image.get();
            Ok(Some(enc))
        }
    }
    #[test]
    fn second_display_unsupported_rebuilds_pair_and_preserves_handle() {
        let (mut pair, reason) = negotiate(|fmt| {
            let first = pipeline::<Probe>(&true, (4, 4), fmt, None)?;
            let second = pipeline::<Probe>(&false, (4, 4), fmt, Some(&first))?;
            Ok([first, second])
        })
        .unwrap();
        assert!(reason.is_some());
        let display = Probe::display(&true, Some(&false), (), &mut [0; 2]).unwrap();
        let dst = Probe::surface(&false, (4, 4)).unwrap();
        assert_eq!(Probe::take(&display, 1, dst.clone()).unwrap(), (true, None));
        assert_eq!(Probe::submit(&mut pair[1], &dst).unwrap().unwrap(), [8]);
        assert_eq!(
            Probe::reconfigure(&mut pair[1], 70),
            Reconfigure::Unsupported
        );
        assert!(Probe::poll(&mut pair[1], true).unwrap().is_none());
    }
}
