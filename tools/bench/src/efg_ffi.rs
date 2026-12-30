// D3D textures never leave this single-threaded owner. The only video bytes
// borrowed by Rust are a single compressed packet, counted before the next call.
use super::{Bitstream, Res, Sample, Size};
use std::{
    ffi::c_void,
    ptr::{null, null_mut},
    rc::Rc,
    time::{Duration, Instant},
};
type P = *mut c_void;
type Error = [u8; 1024];
use lifeos_win::convert::Converter;
use lifeos_win::desktop::Capture;
use lifeos_win::encode::Session;
#[cfg(test)]
use lifeos_win::platform::texture_upload;
use lifeos_win::platform::{
    gpu_headroom, live_reset, live_sample, platform_close, platform_open, process_ms, texture_free,
    texture_new, win_build,
};
#[cfg(test)]
use lifeos_win::roi::roi_test;
use lifeos_win::roi::{roi_close, roi_open, roi_poll, roi_submit};
pub fn cpu() -> f64 {
    unsafe { process_ms() }
}
pub fn build() -> i32 {
    unsafe { win_build() }
}
fn msg(e: &Error) -> String {
    String::from_utf8_lossy(e.split(|b| *b == 0).next().unwrap()).into_owned()
}
struct Handle(P, unsafe fn(P));
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { (self.1)(self.0) }
    }
}
fn own(h: P, close: unsafe fn(P), err: &Error) -> Res<Handle> {
    if h.is_null() {
        Err(msg(err))
    } else {
        Ok(Handle(h, close))
    }
}
pub struct Device {
    p: Handle,
    dev: P,
    pub name: String,
}
impl Device {
    pub fn open(warp: bool) -> Res<Self> {
        if warp && !cfg!(test) {
            return Err("WARP only allowed in tests".into());
        }
        let (mut d, mut mf, mut e) = (null_mut(), 0, [0; 1024]);
        let p = own(
            unsafe { platform_open(warp as i32, &mut d, &mut mf, e.as_mut_ptr(), 1024) },
            platform_close,
            &e,
        )
        .map_err(|s| format!("未找到支持 D3D11 视频的硬件适配器 · {s}"))?;
        if d.is_null() || (!warp && mf != 1) {
            return Err("D3D11 / Media Foundation 初始化失败".into());
        }
        Ok(Self {
            p,
            dev: d,
            name: msg(&e),
        })
    }
    pub fn reset(&self) {
        unsafe { live_reset(self.p.0) }
    }
    pub fn counters(&self) -> [f64; 6] {
        let mut v = [-1.; 6];
        unsafe { live_sample(self.p.0, v.as_mut_ptr()) };
        v
    }
    pub fn headroom(&self) -> f64 {
        unsafe { gpu_headroom(self.p.0) }
    }
    pub fn alloc(&self, size: Size) -> Res<Rc<Texture>> {
        let p = unsafe { texture_new(self.p.0, size.0, size.1) };
        if p.is_null() {
            Err("D3D11 无法分配桌面纹理，请检查可用显存".into())
        } else {
            Ok(Rc::new(Texture(Handle(p, texture_free))))
        }
    }
    #[cfg(test)]
    pub fn self_test(&self) -> Res<()> {
        let mut e = [0; 1024];
        if unsafe { roi_test(self.dev, e.as_mut_ptr(), 1024) } == 1 {
            Ok(())
        } else {
            Err(msg(&e))
        }
    }
    #[cfg(test)]
    pub fn upload(&self, size: Size, pixels: &[u8]) -> Rc<Texture> {
        assert_eq!(pixels.len(), (size.0 * size.1 * 4) as usize);
        let tex = self.alloc(size).unwrap();
        unsafe { texture_upload(self.p.0, tex.ptr(), pixels.as_ptr(), size.0) };
        tex
    }
}
pub struct Texture(Handle);
impl Texture {
    fn ptr(&self) -> P {
        (self.0).0
    }
}
pub struct Desktop {
    h: Capture,
    pub sizes: Vec<Size>,
}
impl Desktop {
    pub fn open(device: &Device, single: bool) -> Res<Self> {
        super::check_stop()?;
        if single && !cfg!(test) {
            return Err("需要两台扩展显示器".into());
        }
        let (h, sizes) = unsafe { Capture::open(device.dev, null_mut(), single, 1, false, None)? };
        for &(w, h) in &sizes {
            if !(2..=8192).contains(&w) || !(2..=8192).contains(&h) || (w | h) & 1 != 0 {
                return Err(format!("NV12 硬件编码需要偶数宽高，检测到 {w} × {h}"));
            }
        }
        let s = Self { h, sizes };
        let start = Instant::now();
        while !s.h.ready() {
            if start.elapsed() > Duration::from_secs(8) {
                return Err("等待所有显示器的 WGC 首帧超时".into());
            }
            super::check_stop()?;
            s.pump(12)?;
        }
        Ok(s)
    }
    pub fn pump(&self, wait: i32) -> Res<()> {
        self.h.pump(wait)
    }
    pub fn take(&self, index: usize, tex: Rc<Texture>) -> Res<Sample> {
        let size = self.sizes[index];
        let mut mask = vec![0; super::tiles(size)];
        let c = unsafe { self.h.snapshot(index, tex.ptr(), Some(&mut mask)) }
            .map_err(|e| format!("WGC 屏幕 {} 取样失败 · {e}", index + 1))?
            .counts;
        if c[4] as usize != mask.iter().filter(|&&x| x != 0).count() {
            return Err("WGC tile count mismatch".into());
        }
        Ok(Sample { tex, mask, meta: c })
    }
}
pub struct Compare(Handle);
impl Compare {
    pub fn new(d: &Device, (w, h): Size) -> Res<Self> {
        let mut e = [0; 1024];
        own(
            unsafe { roi_open(d.dev, w, h, e.as_mut_ptr(), 1024) },
            roi_close,
            &e,
        )
        .map(Self)
    }
    pub fn submit(&self, prev: &Texture, cur: &Texture, mask: Option<&[u8]>) -> Res<()> {
        let mut e = [0; 1024];
        let (ptr, len) = mask.map_or((null(), 0), |m| (m.as_ptr(), m.len() as i32));
        if unsafe {
            roi_submit(
                (self.0).0,
                prev.ptr(),
                cur.ptr(),
                ptr,
                len,
                e.as_mut_ptr(),
                1024,
            )
        } == 1
        {
            Ok(())
        } else {
            Err(msg(&e))
        }
    }
    pub fn poll(&self, wait: bool) -> Res<Option<bool>> {
        let mut e = [0; 1024];
        match unsafe { roi_poll((self.0).0, wait as _, e.as_mut_ptr(), 1024) } {
            0 if !wait => Ok(None),
            1 => Ok(Some(false)),
            2 => Ok(Some(true)),
            _ => Err(msg(&e)),
        }
    }
}
pub struct Codec {
    enc: Session,
    conv: Converter,
    pub info: String,
    pub bits: Bitstream,
}
impl Codec {
    pub fn open(d: &Device, (w, h): Size) -> Res<Self> {
        let conv = unsafe { Converter::open(d.dev, w, h)? };
        let enc = unsafe { Session::open(d.dev, w, h, true, 82)? };
        let info = enc.info().to_string();
        Ok(Self {
            enc,
            conv,
            info,
            bits: Bitstream::default(),
        })
    }
    pub fn submit(&mut self, src: &Texture) -> Res<()> {
        let t = unsafe { self.conv.frame(src.ptr())? };
        if let Some(packet) = self.enc.submit(t)? {
            self.bits.add(packet.as_ref())?;
        }
        Ok(())
    }
    pub fn drain(&mut self, expected: usize) -> Res<()> {
        while let Some(packet) = self.enc.poll(true)? {
            self.bits.add(packet.as_ref())?;
            if self.bits.count > expected {
                return Err("HEVC 多余数据包".into());
            }
        }
        self.bits.validate(expected)
    }
}
// Independent dense 16x16 implementation from the prior A–F bench. Never
// shares the sparse dispatcher's tile list, shader or previous-frame state.
use lifeos_win::capture::{diff_free, diff_new, diff_test};
pub struct Oracle(Handle);
impl Oracle {
    pub fn new(d: &Device, (w, h): Size) -> Res<Self> {
        let mut e = [0; 1024];
        own(
            unsafe { diff_new(d.dev, w, h, e.as_mut_ptr(), 1024) },
            diff_free,
            &e,
        )
        .map(Self)
    }
    pub fn changed(&self, t: &Texture) -> Res<bool> {
        let mut e = [0; 1024];
        match unsafe { diff_test((self.0).0, t.ptr(), e.as_mut_ptr(), 1024) } {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(msg(&e)),
        }
    }
}
