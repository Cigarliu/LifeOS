//! C ABI boundary. The parent never loads the GPU codecs. A worker owns one
//! platform, and drops the individual surfaces / sessions before the device.
use serde_json::{json, Value};
use std::{
    ffi::c_void,
    ptr::{null, null_mut},
};
type Ptr = *mut c_void;
type Msg = [u8; 1024];
fn msg(m: &[u8]) -> String {
    String::from_utf8_lossy(m.split(|b| *b == 0).next().unwrap()).into_owned()
}
extern "C" {
    fn platform_open(warp: i32, dev: *mut Ptr, mf_ok: *mut i32, name: *mut u8, cap: i32) -> Ptr;
    fn platform_close(p: Ptr);
    fn texture_new(p: Ptr, w: i32, h: i32) -> Ptr;
    fn texture_upload(p: Ptr, t: Ptr, pixels: *const u8, w: i32);
    fn texture_free(t: Ptr);
    fn sample(p: Ptr, values: *mut f64);
    fn process_ms() -> f64;
    fn win_build() -> i32;
    fn render(data: *mut u8, w: i32, h: i32, phase: i32, step: i32) -> i32;
    fn enc_open(device: Ptr, w: i32, h: i32, hevc: i32, cq: i32, info: *mut u8, cap: i32) -> Ptr;
    fn enc_frame(
        h: Ptr,
        t: Ptr,
        data: *mut *const u8,
        len: *mut i32,
        err: *mut u8,
        cap: i32,
    ) -> i32;
    fn enc_flush(h: Ptr, data: *mut *const u8, len: *mut i32, err: *mut u8, cap: i32) -> i32;
    fn convert_new(dev: Ptr, w: i32, h: i32, err: *mut u8, cap: i32) -> Ptr;
    fn convert_frame(c: Ptr, t: Ptr, err: *mut u8, cap: i32) -> Ptr;
    fn convert_free(c: Ptr);
    fn enc_close(h: Ptr);
    fn dec_open(device: Ptr, w: i32, h: i32, hevc: i32, info: *mut u8, cap: i32) -> Ptr;
    fn dec_frame(h: Ptr, data: *const u8, size: i32, nv12: *mut u8, err: *mut u8, cap: i32) -> i32;
    fn dec_close(h: Ptr);
    fn diff_new(dev: Ptr, w: i32, h: i32, err: *mut u8, cap: i32) -> Ptr;
    fn diff_test(d: Ptr, t: Ptr, err: *mut u8, cap: i32) -> i32;
    fn diff_free(d: Ptr);
    fn wgc_new(dev: Ptr, w: i32, h: i32, variant: i32, err: *mut u8, cap: i32) -> Ptr;
    fn wgc_next(c: Ptr, bgra: *const u8, stride: i32, present: i32, err: *mut u8, cap: i32) -> i32;
    fn wgc_free(c: Ptr);
    fn wgc_probe(dev: Ptr, variant: i32, json: *mut u8, cap: i32) -> i32;
}
struct Handle(Ptr, unsafe extern "C" fn(Ptr));
impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { (self.1)(self.0) }
        }
    }
}
fn handle(p: Ptr, drop: unsafe extern "C" fn(Ptr), m: &Msg) -> Result<Handle, String> {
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
    enc: Handle,
    conv: Handle,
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
        let mut e = [0; 1024];
        if p.mf_ok != 1 {
            return Err("Media Foundation startup failed".into());
        }
        let conv = handle(
            unsafe { convert_new(p.device()?, w as _, h as _, e.as_mut_ptr(), 1024) },
            convert_free,
            &e,
        )?;
        let enc = handle(
            unsafe {
                enc_open(
                    p.device()?,
                    w as _,
                    h as _,
                    hevc as _,
                    82,
                    e.as_mut_ptr(),
                    1024,
                )
            },
            enc_close,
            &e,
        )?;
        Ok(Self {
            enc,
            conv,
            s,
            info: msg(&e),
        })
    }
    pub fn encode(&mut self, bgra: &[u8]) -> Result<(bool, Option<Vec<u8>>), String> {
        if !self.s.upload(bgra)? {
            return Ok((false, None));
        }
        let mut e = [0; 1024];
        let t = unsafe { convert_frame(self.conv.0, self.s.t.0, e.as_mut_ptr(), 1024) };
        if t.is_null() {
            return Err(msg(&e));
        }
        self.packet(t).map(|packet| (true, packet))
    }
    pub fn flush(&mut self) -> Result<Option<Vec<u8>>, String> {
        self.packet(null_mut())
    }
    fn packet(&mut self, t: Ptr) -> Result<Option<Vec<u8>>, String> {
        let mut e = [0; 1024];
        let mut data = null();
        let mut len = 0;
        let result = unsafe {
            if t.is_null() {
                enc_flush(self.enc.0, &mut data, &mut len, e.as_mut_ptr(), 1024)
            } else {
                enc_frame(self.enc.0, t, &mut data, &mut len, e.as_mut_ptr(), 1024)
            }
        };
        if result == 2 {
            return Ok(None);
        }
        if result != 1 || data.is_null() || len <= 0 {
            return Err(msg(&e));
        }
        Ok(Some(
            unsafe { std::slice::from_raw_parts(data, len as usize) }.to_vec(),
        ))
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
