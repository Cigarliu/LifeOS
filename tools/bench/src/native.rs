//! The parent never loads the GPU codecs. A worker owns one
//! platform, and drops the individual surfaces / sessions before the device.
use serde_json::{json, Value};
use std::{ffi::c_void, ptr::null_mut};
type Ptr = *mut c_void;
type Msg = [u8; 1024];
fn msg(m: &[u8]) -> String {
    String::from_utf8_lossy(m.split(|b| *b == 0).next().unwrap()).into_owned()
}
use lifeos_win::capture::{diff_free, diff_new, diff_test, wgc_free, wgc_new, wgc_next, wgc_probe};
use lifeos_win::convert::Converter;
use lifeos_win::decode::{dec_close, dec_frame, dec_open};
use lifeos_win::encode::Session;
use lifeos_win::platform::{
    platform_close, platform_open, process_ms, sample, texture_free, texture_new, texture_upload,
    win_build,
};
use lifeos_win::scene::render;
struct Handle(Ptr, unsafe fn(Ptr));
impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { (self.1)(self.0) }
        }
    }
}
fn handle(p: Ptr, drop: unsafe fn(Ptr), m: &Msg) -> Result<Handle, String> {
    if p.is_null() {
        Err(msg(m))
    } else {
        Ok(Handle(p, drop))
    }
}
pub fn cpu() -> f64 {
    unsafe { process_ms() }
}
pub fn build() -> i32 {
    unsafe { win_build() }
}
pub fn draw(
    buf: &mut [u8],
    w: usize,
    h: usize,
    (phase, step): (usize, usize),
) -> Result<(), String> {
    assert_eq!(buf.len(), w * h * 4);
    if unsafe { render(buf.as_mut_ptr(), w as _, h as _, phase as _, step as _) } == 1 {
        Ok(())
    } else {
        Err("GDI scene unavailable".into())
    }
}
pub struct Platform {
    p: Handle,
    dev: Ptr,
    mf_ok: i32,
    pub name: String,
}
impl Platform {
    pub fn new(warp: bool) -> Self {
        let mut dev = null_mut();
        let mut mf_ok = -1;
        let mut info = [0; 1024];
        let p = unsafe { platform_open(warp as _, &mut dev, &mut mf_ok, info.as_mut_ptr(), 1024) };
        Self {
            p: Handle(p, platform_close),
            dev,
            mf_ok,
            name: msg(&info),
        }
    }
    fn device(&self) -> Result<Ptr, String> {
        if self.dev.is_null() {
            Err("DXGI 无可用 D3D11 视频适配器".into())
        } else {
            Ok(self.dev)
        }
    }
    pub fn sample(&self) -> [f64; 6] {
        let mut s = [0.; 6];
        unsafe { sample(self.p.0, s.as_mut_ptr()) }
        s
    }
    pub fn probe(&self, variant: i32) -> Result<Value, String> {
        let mut buf = [0; 8192];
        unsafe { wgc_probe(self.device()?, variant, buf.as_mut_ptr(), 8192) };
        serde_json::from_str(&msg(&buf)).map_err(|_| "WGC probe returned no valid data".into())
    }
    pub fn signals(
        &self,
        variant: i32,
        sequence: &[(usize, usize, bool)],
    ) -> Result<Vec<bool>, String> {
        let mut e = [0; 1024];
        let c = handle(
            unsafe { wgc_new(self.device()?, 1280, 720, variant, e.as_mut_ptr(), 1024) },
            wgc_free,
            &e,
        )?;
        let mut buf = vec![0; 1280 * 720 * 4];
        let mut flags = Vec::new();
        for &(phase, step, present) in sequence {
            draw(&mut buf, 1280, 720, (phase, step))?;
            match unsafe {
                wgc_next(
                    c.0,
                    buf.as_ptr(),
                    1280 * 4,
                    present as _,
                    e.as_mut_ptr(),
                    1024,
                )
            } {
                0 => flags.push(false),
                1 => flags.push(true),
                _ => return Err(format!("frame {} · {}", flags.len(), msg(&e))),
            }
        }
        Ok(flags)
    }
}
struct Surface<'a> {
    p: &'a Platform,
    t: Handle,
    diff: Option<Handle>,
    w: usize,
    h: usize,
}
impl<'a> Surface<'a> {
    fn new(p: &'a Platform, w: usize, h: usize, diff: bool) -> Result<Self, String> {
        let d = p.device()?;
        let t = Handle(unsafe { texture_new(p.p.0, w as _, h as _) }, texture_free);
        if t.0.is_null() {
            return Err("D3D11 texture unavailable".into());
        }
        let mut e = [0; 1024];
        let diff = if diff {
            Some(handle(
                unsafe { diff_new(d, w as _, h as _, e.as_mut_ptr(), 1024) },
                diff_free,
                &e,
            )?)
        } else {
            None
        };
        Ok(Self { p, t, diff, w, h })
    }
    fn upload(&mut self, pixels: &[u8]) -> Result<bool, String> {
        assert_eq!(pixels.len(), 4 * self.w * self.h);
        unsafe { texture_upload(self.p.p.0, self.t.0, pixels.as_ptr(), self.w as _) };
        if let Some(d) = &self.diff {
            let mut e = [0; 1024];
            match unsafe { diff_test(d.0, self.t.0, e.as_mut_ptr(), 1024) } {
                1 => Ok(true),
                0 => Ok(false),
                _ => Err(msg(&e)),
            }
        } else {
            Ok(true)
        }
    }
}
pub struct Encoder<'a> {
    enc: Session,
    conv: Converter,
    s: Surface<'a>,
    pub info: String,
}
impl<'a> Encoder<'a> {
    pub fn new(
        p: &'a Platform,
        w: usize,
        h: usize,
        hevc: bool,
        diff: bool,
    ) -> Result<Self, String> {
        let s = Surface::new(p, w, h, diff)?;
        if p.mf_ok != 1 {
            return Err("Media Foundation startup failed".into());
        }
        let conv = unsafe { Converter::open(p.device()?, w as _, h as _)? };
        let enc = unsafe { Session::open(p.device()?, w as _, h as _, hevc, 82)? };
        let info = enc.info().to_string();
        Ok(Self { enc, conv, s, info })
    }
    pub fn encode(&mut self, bgra: &[u8]) -> Result<(bool, Option<Vec<u8>>), String> {
        if !self.s.upload(bgra)? {
            return Ok((false, None));
        }
        let t = unsafe { self.conv.frame(self.s.t.0)? };
        let packet = self.enc.submit(t)?.map(|p| p.into_vec());
        Ok((true, packet))
    }
    pub fn flush(&mut self) -> Result<Option<Vec<u8>>, String> {
        Ok(self.enc.poll(true)?.map(|p| p.into_vec()))
    }
}
pub struct Decoder {
    dec: Handle,
    len: usize,
    pub info: String,
}
impl Decoder {
    pub fn new(p: &Platform, w: usize, h: usize, hevc: bool) -> Result<Self, String> {
        if p.mf_ok != 1 {
            return Err("Media Foundation startup failed".into());
        }
        let mut e = [0; 1024];
        let dec = handle(
            unsafe { dec_open(p.device()?, w as _, h as _, hevc as _, e.as_mut_ptr(), 1024) },
            dec_close,
            &e,
        )?;
        Ok(Self {
            dec,
            len: w * h * 3 / 2,
            info: msg(&e),
        })
    }
    pub fn submit(&mut self, data: &[u8], out: Option<&mut [u8]>) -> Result<(), String> {
        let mut e = [0; 1024];
        let dst = out.map_or(null_mut(), |v| {
            assert_eq!(v.len(), self.len);
            v.as_mut_ptr()
        });
        if unsafe {
            dec_frame(
                self.dec.0,
                data.as_ptr(),
                data.len() as _,
                dst,
                e.as_mut_ptr(),
                1024,
            )
        } != 1
        {
            return Err(msg(&e));
        }
        if !dst.is_null() && e[0] != 0 {
            self.info = msg(&e)
        }
        Ok(())
    }
}
pub fn ocr(buf: &[u8]) -> Value {
    use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};
    let init = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
    if let Err(e) = init {
        return json!({"error":format!("WinRT {e}")});
    }
    let res = crate::ocr::recognize(480, 48, buf);
    unsafe { RoUninitialize() };
    match res {
        Ok(text) => json!({"text":text,"cer":crate::quality::cer("LifeOS Windows 2026",&text)}),
        Err(e) => json!({"error":e}),
    }
}
#[test]
fn warp_shader_finds_one_channel_at_last_pixel() {
    let p = Platform::new(true);
    let mut s = Surface::new(&p, 66, 34, true).unwrap();
    let mut bytes = vec![0u8; 66 * 34 * 4];
    assert!(s.upload(&bytes).unwrap());
    assert!(!s.upload(&bytes).unwrap());
    *bytes.last_mut().unwrap() = 255;
    assert!(!s.upload(&bytes).unwrap());
    bytes[66 * 34 * 4 - 3] = 1;
    assert!(s.upload(&bytes).unwrap());
    assert!(!s.upload(&bytes).unwrap());
}
