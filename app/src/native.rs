// All handles are owned by the engine thread. Drop streams before the MF platform.
use super::archive::{Archive, Clip, Size};
use base64::prelude::*;
use jpeg_encoder::{ColorType, Encoder, SamplingFactor};
use lifeos::Res;
use std::{
    ffi::c_void,
    ptr::{null, null_mut},
    rc::Rc,
    time::{Duration, Instant},
};
type P = *mut c_void;
type Error = [u8; 1024];
extern "C" {
    fn platform_open(warp: i32, dev: *mut P, mf: *mut i32, name: *mut u8, cap: i32) -> P;
    fn platform_close(h: P);
    fn live_sample(p: P, v: *mut f64);
    fn win_build() -> i32;
    fn process_ms() -> f64;
    fn texture_new(p: P, w: i32, h: i32) -> P;
    fn texture_free(t: P);
    fn shares_display(device: P, lane: i32) -> i32;
    fn gpu_copy(device: P) -> f64;
    fn capture_waits(h: P, out: *mut u64);
    fn capture_metrics(h: P, i: i32, out: *mut u64);
    fn duplicate_take(h: P, i: i32, tex: P, e: *mut u8, cap: i32) -> i32;
    fn capture_open(
        dev: P,
        second: P,
        ci: i32,
        path: i32,
        dims: *mut i32,
        granted: i32,
        states: *mut i32,
        err: *mut u8,
        cap: i32,
    ) -> P;
    fn desk_ready(h: P) -> i32;
    fn desk_pump(h: P, wait: i32, err: *mut u8, cap: i32) -> i32;
    fn desk_take(
        h: P,
        s: i32,
        tex: P,
        mask: *mut u8,
        n: i32,
        counts: *mut i32,
        err: *mut u8,
        cap: i32,
    ) -> i32;
    fn desk_close(h: P);
    fn convert_new(dev: P, w: i32, h: i32, err: *mut u8, cap: i32) -> P;
    fn convert_frame(h: P, tex: P, err: *mut u8, cap: i32) -> P;
    fn convert_free(h: P);
    fn enc_open(dev: P, w: i32, h: i32, hevc: i32, cq: i32, info: *mut u8, cap: i32) -> P;
    fn enc_frame(h: P, t: P, data: *mut *const u8, len: *mut i32, err: *mut u8, cap: i32) -> i32;
    fn enc_flush(h: P, data: *mut *const u8, len: *mut i32, err: *mut u8, cap: i32) -> i32;
    fn enc_close(h: P);
    fn enc_poll(h: P, data: *mut *const u8, len: *mut i32, err: *mut u8, cap: i32) -> i32;
    fn dec_open(dev: P, w: i32, h: i32, hevc: i32, info: *mut u8, cap: i32) -> P;
    fn dec_frame(h: P, data: *const u8, n: i32, out: *mut u8, err: *mut u8, cap: i32) -> i32;
    fn dec_close(h: P);
    fn monitors() -> i32;
    fn read_bgra(tex: P, out: *mut u8, w: i32, h: i32) -> i32;
    fn app_label(screen: i32, label: *mut u8, file: *mut u16);
    fn app_icon(file: *const u16, out: *mut u8) -> i32;
}
pub fn app(db: &mut Archive, m: usize) -> Res<i64> {
    let mut name = [0; 512];
    let mut path = [0; 1024];
    unsafe { app_label(m as _, name.as_mut_ptr(), path.as_mut_ptr()) }
    let n = String::from_utf8_lossy(name.split(|b| *b == 0).next().unwrap()).to_string();
    db.label(if n.is_empty() { "桌面".into() } else { n }, || {
        let mut pix = [0; 4096];
        if unsafe { app_icon(path.as_ptr(), pix.as_mut_ptr()) } == 1 {
            image(&pix, 32, 32, false).unwrap_or_default()
        } else {
            String::new()
        }
    })
}
pub fn cpu() -> f64 {
    unsafe { process_ms() }
}
pub fn build() -> i32 {
    unsafe { win_build() }
}
fn msg(e: &Error) -> String {
    String::from_utf8_lossy(e.split(|b| *b == 0).next().unwrap()).into_owned()
}
struct Handle(P, unsafe extern "C" fn(P));
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { (self.1)(self.0) }
    }
}
fn own(h: P, close: unsafe extern "C" fn(P), err: &Error) -> Res<Handle> {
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
        Self::create(warp as i32)
    }
    pub fn for_display(lane: i32) -> Res<Self> {
        Self::create(2 + lane)
    }
    pub fn shares(&self) -> bool {
        unsafe { shares_display(self.p.0, 1) != 0 }
    }
    pub fn copy_peak(&self) -> f64 {
        unsafe { gpu_copy(self.p.0) }
    }
    fn create(mode: i32) -> Res<Self> {
        let (mut d, mut mf, mut e) = (null_mut(), 0, [0; 1024]);
        let p = own(
            unsafe { platform_open(mode, &mut d, &mut mf, e.as_mut_ptr(), 1024) },
            platform_close,
            &e,
        )
        .map_err(|s| format!("未找到支持 D3D11 视频的硬件适配器 · {s}"))?;
        if d.is_null() || (mode != 1 && mf != 1) {
            return Err("D3D11 / Media Foundation 初始化失败".into());
        }
        Ok(Self {
            p,
            dev: d,
            name: msg(&e),
        })
    }
    pub fn counters(&self) -> [f64; 6] {
        let mut v = [-1.; 6];
        unsafe { live_sample(self.p.0, v.as_mut_ptr()) };
        v
    }
    pub fn alloc(&self, size: Size) -> Res<Rc<Texture>> {
        let p = unsafe { texture_new(self.p.0, size.0, size.1) };
        if p.is_null() {
            Err("D3D11 无法分配桌面纹理，请检查可用显存".into())
        } else {
            Ok(Rc::new(Texture(Handle(p, texture_free))))
        }
    }
}
pub struct Texture(Handle);
impl Texture {
    fn ptr(&self) -> P {
        (self.0).0
    }
}
pub struct Desktop {
    h: Handle,
    pub sizes: Vec<Size>,
    pub path: i32,
}
impl Desktop {
    pub fn open(
        device: &Device,
        secondary: Option<&Device>,
        path: i32,
        granted: bool,
        states: &mut [i32; 2],
    ) -> Res<Self> {
        *states = [0, 0];
        let single = match unsafe { monitors() } {
            1 => true,
            2 => false,
            _ => return Err("需要一个或两个活动显示器".into()),
        };
        let (mut dims, mut e) = ([0; 4], [0; 1024]);
        let h = own(
            unsafe {
                capture_open(
                    device.dev,
                    secondary.map_or(null_mut(), |d| d.dev),
                    single as _,
                    path,
                    dims.as_mut_ptr(),
                    granted as i32,
                    states.as_mut_ptr(),
                    e.as_mut_ptr(),
                    1024,
                )
            },
            desk_close,
            &e,
        )?;
        let mut sizes = vec![(dims[0], dims[1])];
        if !single {
            sizes.push((dims[2], dims[3]))
        }
        for &(w, h) in &sizes {
            if !(2..=8192).contains(&w) || !(2..=8192).contains(&h) || (w | h) & 1 != 0 {
                return Err(format!("NV12 硬件编码需要偶数宽高，检测到 {w} × {h}"));
            }
        }
        let s = Self { h, sizes, path };
        if path == 3 {
            return Ok(s);
        }
        let start = Instant::now();
        while unsafe { desk_ready(s.h.0) } != 1 {
            if start.elapsed() > Duration::from_secs(8) {
                return Err("等待所有显示器的 WGC 首帧超时".into());
            }
            if super::cancelled() {
                return Err("采集已暂停".into());
            }
            s.pump(12)?;
        }
        Ok(s)
    }
    pub fn waits(&self) -> [u64; 2] {
        let mut result = [0; 2];
        unsafe { capture_waits(self.h.0, result.as_mut_ptr()) }
        result
    }
    pub fn stats(&self, i: usize) -> [u64; 13] {
        let mut stats = [0; 13];
        unsafe { capture_metrics(self.h.0, i as _, stats.as_mut_ptr()) };
        stats
    }
    pub fn pump(&self, wait: i32) -> Res<()> {
        let mut e = [0; 1024];
        if unsafe { desk_pump(self.h.0, wait, e.as_mut_ptr(), 1024) } == 1 {
            Ok(())
        } else {
            Err(msg(&e))
        }
    }
    pub fn take(&self, index: usize, tex: Rc<Texture>) -> Res<bool> {
        if self.path == 3 {
            let mut e = [0; 1024];
            let start = Instant::now();
            loop {
                match unsafe {
                    duplicate_take(self.h.0, index as _, tex.ptr(), e.as_mut_ptr(), 1024)
                } {
                    0 => return Ok(false),
                    1 => return Ok(true),
                    2 if super::cancelled() => return Err("已暂停".into()),
                    2 if start.elapsed() < Duration::from_secs(4) => continue,
                    2 => return Err("DDA 首帧超时，请检查显示器或选用 WGC".into()),
                    _ => return Err(msg(&e)),
                }
            }
        }
        let size = self.sizes[index];
        let mut mask = vec![0; (size.0 as usize).div_ceil(32) * (size.1 as usize).div_ceil(32)];
        let mut c = [0; 5];
        let mut e = [0; 1024];
        let ok = unsafe {
            desk_take(
                self.h.0,
                index as _,
                tex.ptr(),
                mask.as_mut_ptr(),
                mask.len() as _,
                c.as_mut_ptr(),
                e.as_mut_ptr(),
                1024,
            )
        };
        if ok != 1 {
            return Err(format!("WGC 屏幕 {} 取样失败 · {}", index + 1, msg(&e)));
        }
        if c[4] as usize != mask.iter().filter(|&&x| x != 0).count() {
            return Err("WGC tile count mismatch".into());
        }
        Ok(c[0] > 0 || c[4] > 0)
    }
}
pub struct Codec {
    enc: Handle,
    conv: Handle,
    pub info: String,
}
impl Codec {
    pub fn force_key(&mut self) {
        extern "C" {
            fn enc_force(h: P);
        }
        unsafe { enc_force(self.enc.0) }
    }
    pub fn open(d: &Device, (w, h): Size, hevc: bool) -> Res<Self> {
        let mut e = [0; 1024];
        let conv = own(
            unsafe { convert_new(d.dev, w, h, e.as_mut_ptr(), 1024) },
            convert_free,
            &e,
        )?;
        let enc = own(
            unsafe { enc_open(d.dev, w, h, hevc as _, 82, e.as_mut_ptr(), 1024) },
            enc_close,
            &e,
        )?;
        let info = msg(&e);
        if !info.starts_with("HW MFT / ") {
            return Err("未协商到硬件编码器".into());
        }
        Ok(Self { enc, conv, info })
    }
    pub fn submit(&mut self, src: &Texture) -> Res<Option<Vec<u8>>> {
        let mut e = [0; 1024];
        let t = unsafe { convert_frame(self.conv.0, src.ptr(), e.as_mut_ptr(), 1024) };
        if t.is_null() {
            return Err(msg(&e));
        }
        self.packet(Some(t), false)
    }
    pub fn poll(&mut self, drain: bool) -> Res<Option<Vec<u8>>> {
        self.packet(None, drain)
    }
    fn packet(&mut self, src: Option<P>, drain: bool) -> Res<Option<Vec<u8>>> {
        let (mut data, mut len, mut e) = (null(), 0, [0; 1024]);
        let r = unsafe {
            match src {
                Some(t) => enc_frame(self.enc.0, t, &mut data, &mut len, e.as_mut_ptr(), 1024),
                None if !drain => enc_poll(self.enc.0, &mut data, &mut len, e.as_mut_ptr(), 1024),
                None => enc_flush(self.enc.0, &mut data, &mut len, e.as_mut_ptr(), 1024),
            }
        };
        if r == 2 {
            return Ok(None);
        }
        if r != 1 || data.is_null() || len < 4 {
            return Err(format!("硬编输出失败 · {}", msg(&e)));
        }
        Ok(Some(
            unsafe { std::slice::from_raw_parts(data, len as usize) }.to_vec(),
        ))
    }
}
impl Texture {
    pub fn pixels(&self, (w, h): Size) -> Res<Vec<u8>> {
        let mut pixels = vec![0; w as usize * h as usize * 4];
        if unsafe { read_bgra(self.ptr(), pixels.as_mut_ptr(), w, h) } == 1 {
            Ok(pixels)
        } else {
            Err("无法取出 OCR 画面".into())
        }
    }
}
pub struct Decoder {
    handle: Handle,
    pub size: Size,
    pub hevc: bool,
    pub info: String,
}
impl Decoder {
    pub fn open(device: &Device, (w, h): Size, hevc: bool) -> Res<Self> {
        if !(2..=8192).contains(&w) || !(2..=8192).contains(&h) || (w | h) & 1 != 0 {
            return Err("画面宽高无效".into());
        }
        let mut e = [0; 1024];
        let handle = own(
            unsafe { dec_open(device.dev, w, h, hevc as _, e.as_mut_ptr(), 1024) },
            dec_close,
            &e,
        )?;
        Ok(Self {
            handle,
            size: (w, h),
            hevc,
            info: msg(&e),
        })
    }
    pub fn read(&mut self, db: &Archive, m: i64, c: &Clip) -> Res<Vec<u8>> {
        let (w, h) = self.size;
        let mut out = vec![0; w as usize * h as usize * 3 / 2];
        db.packets(m, c, |data, last| {
            let mut e = [0; 1024];
            if unsafe {
                dec_frame(
                    self.handle.0,
                    data.as_ptr(),
                    data.len() as _,
                    if last { out.as_mut_ptr() } else { null_mut() },
                    e.as_mut_ptr(),
                    1024,
                )
            } != 1
            {
                return Err(msg(&e));
            }
            if last {
                self.info = msg(&e)
            }
            Ok(())
        })?;
        Ok(unpack(&out, w as _, h as _))
    }
}
// Only the overlay transport and application icons use JPEG. The archive stores MF packets.
pub fn image(bgra: &[u8], w: usize, h: usize, thumb: bool) -> Res<String> {
    if bgra.len() != 4 * w * h {
        return Err("图像尺寸不匹配".into());
    }
    let factor = if thumb { w.div_ceil(400) } else { 1 };
    let mut compact = vec![];
    let input = if factor > 1 {
        for row in bgra.chunks_exact(w * 4).step_by(factor) {
            for px in row.chunks_exact(4).step_by(factor) {
                compact.extend_from_slice(px)
            }
        }
        &compact[..]
    } else {
        bgra
    };
    let mut bytes = vec![];
    let mut enc = Encoder::new(&mut bytes, if thumb { 76 } else { 91 });
    enc.set_sampling_factor(SamplingFactor::F_1_1);
    enc.encode(
        input,
        w.div_ceil(factor) as _,
        h.div_ceil(factor) as _,
        ColorType::Bgra,
    )
    .map_err(|e| e.to_string())?;
    Ok(BASE64_STANDARD.encode(bytes))
}
pub fn unpack(nv12: &[u8], w: usize, h: usize) -> Vec<u8> {
    assert!(w > 0 && h > 0 && (w | h) & 1 == 0);
    assert_eq!(nv12.len(), w * h * 3 / 2);
    let (luma, chroma) = nv12.split_at(w * h);
    let mut bgra = vec![0; w * h * 4];
    let sat = |v: i32| ((v + 128) >> 8).clamp(0, 255) as u8;
    for y in 0..h {
        let uv = &chroma[(y / 2) * w..][..w];
        let row = &mut bgra[y * w * 4..][..w * 4];
        for (x, (px, &v)) in row.chunks_exact_mut(4).zip(&luma[y * w..][..w]).enumerate() {
            let c = (v as i32 - 16) * 298;
            let u = uv[x & !1] as i32 - 128;
            let v = uv[x | 1] as i32 - 128;
            px.copy_from_slice(&[
                sat(c + 516 * u),
                sat(c - 100 * u - 208 * v),
                sat(c + 409 * v),
                255,
            ]);
        }
    }
    bgra
}
#[cfg(test)]
pub(crate) mod integration {
    use super::*;
    use crate::archive::Sample;

    fn pcm(data: &mut Vec<u8>, y: u8) {
        data.extend([y; 16 * 16]); // one I_PCM luma macroblock
        data.extend([128; 2 * 8 * 8]); // Cb/Cr
    }

    pub(crate) fn idr(y: u8) -> Vec<u8> {
        // No emulation-prevention bytes are needed in this PCM payload.
        assert!(y >= 16);
        // AVC Constrained Baseline L3.1, POC type 2, one reference, 8x6 macroblocks.
        let mut data = vec![
            0, 0, 0, 1, 0x67, 0x42, 0xc0, 0x1f, 0xda, 0x08, 0x36, 0x40, // SPS
            0, 0, 0, 1, 0x68, 0xce, 0x3c, 0x80, // PPS, CAVLC
            0, 0, 0, 1, 0x65, 0xb8, 0x4a, // IDR slice, deblocking disabled
        ];
        for _ in 0..48 {
            data.extend([0x0d, 0x00]); // ue(25) then pcm_alignment_zero_bit
            pcm(&mut data, y);
        }
        data.push(0x80); // rbsp_trailing_bits
        data
    }

    pub(crate) fn patch(y: u8) -> Vec<u8> {
        // P picture. One replacement I_PCM block, then 47 skipped blocks that
        // require the previous frame. This catches stale or reordered output.
        let mut data = vec![0, 0, 0, 1, 0x41, 0xe2, 0x2a, 0x1f];
        pcm(&mut data, y);
        data.extend([0x06, 0x10]);
        data
    }

    #[link(name = "shlwapi")]
    extern "system" {
        fn IsOS(kind: u32) -> i32;
    }
    #[test]
    fn windows_seek_from_encrypted_packet_group() {
        let device = Device::open(true).unwrap();
        let mut dec = match Decoder::open(&device, (128, 96), false) {
            Ok(d) => d,
            Err(e)
                if unsafe { IsOS(29) } != 0
                    && (e.contains("0xC00D5212") || e.contains("0x80040154")) =>
            {
                eprintln!("::warning::Server does not provide an AVC decoder. Seek requires Windows client QA. {e}");
                return;
            }
            Err(e) => panic!("{e}"),
        };
        let mut a = Archive::open(std::path::Path::new(":memory:")).unwrap();
        let app = a.label("QA".into(), String::new).unwrap();
        for (t, key, data) in [
            (1, 1, idr(36)),
            (2001, 1, patch(195)),
            (4001, 4001, idr(82)),
        ] {
            let s = Sample {
                m: 0,
                t,
                until: t + 2000,
                app,
                size: (128, 96),
                hevc: false,
            };
            a.store(&s, key, None, &data).unwrap()
        }
        let read = |d: &mut Decoder, t| d.read(&a, 0, &a.clip(0, t).unwrap()).unwrap();
        let p = read(&mut dec, 2600);
        assert!(p[0] > 180 && p[4 * 18] < 45);
        assert!(read(&mut dec, 4400)[0] > 60);
        assert!(read(&mut dec, 1)[0] < 45);
        println!(
            "MF seek, previous-frame patch and decoder restart OK / {}",
            dec.info
        );
    }
    #[test]
    fn dda_seed_move_dirty_and_access_loss() {
        extern "C" {
            fn test_dda_policy() -> i32;
        }
        assert_eq!(unsafe { test_dda_policy() }, 0)
    }
    #[test]
    fn dda_copies_only_new_desktop_pixels_on_real_d3d11_textures() {
        extern "C" {
            fn test_dda_textures(dev: P, src: P, dst: P) -> i32;
        }
        let d = Device::open(true).unwrap();
        let src = d.alloc((4, 4)).unwrap();
        let dst = d.alloc((4, 4)).unwrap();
        assert_eq!(unsafe { test_dda_textures(d.dev, src.ptr(), dst.ptr()) }, 0);
    }
    #[test]
    fn dda_dual_1080p_bind_first_copy_release_and_reopen() {
        extern "C" {
            fn test_dda_pair(dev: P, src: *const P, dst: *const P, small: P) -> i32;
        }
        let d = Device::open(true).unwrap();
        let surface = || d.alloc((1920, 1080)).unwrap();
        let src = [surface(), surface()];
        let dst = [surface(), surface()];
        let small = d.alloc((4, 4)).unwrap();
        let input = src.each_ref().map(|s| s.ptr());
        let output = dst.each_ref().map(|s| s.ptr());
        assert_eq!(
            unsafe { test_dda_pair(d.dev, input.as_ptr(), output.as_ptr(), small.ptr()) },
            0
        );
        println!("DDA 2 x 1920x1080: synthetic DXGI output, WARP D3D11, two first-frame cycles and genuine size mismatch rejected");
    }
    #[test]
    fn wgc_first_frame_then_reuse_on_ephemeral_runner() {
        if std::env::var_os("GITHUB_ACTIONS").is_none() {
            return;
        }
        let d = Device::open(true).unwrap();
        let mut states = [0; 2];
        let desktop = Desktop::open(&d, None, 1, false, &mut states).unwrap();
        for value in &states[..desktop.sizes.len()] {
            assert_eq!(*value, 1, "default WGC must request a visible border");
        }
        println!("WGC default border readback {states:?}");
        let texture = d.alloc(desktop.sizes[0]).unwrap();
        assert!(desktop.take(0, texture.clone()).unwrap());
        assert!(!desktop.take(0, texture).unwrap());
        assert_eq!(desktop.stats(0)[1], 2);
        drop(desktop);
        let paced = Desktop::open(&d, None, 2, false, &mut states).unwrap();
        let texture = d.alloc(paced.sizes[0]).unwrap();
        assert!(paced.stats(0)[10] > 0);
        assert!(paced.take(0, texture.clone()).unwrap());
        assert!(!paced.take(0, texture).unwrap());
        assert_eq!(paced.stats(0)[1], 1);
        println!(
            "A/B WGC first frame + reuse OK. B interval {} us. No desktop readback or persistence.",
            paced.stats(0)[10]
        );
        drop(paced);
        drop(d);
        let Ok(hw) = Device::for_display(0) else {
            println!("DDA live check skipped: no hardware adapter on runner.");
            return;
        };
        let dda = Desktop::open(&hw, None, 3, false, &mut states).unwrap();
        let texture = hw.alloc(dda.sizes[0]).unwrap();
        assert!(dda.take(0, texture).unwrap());
        assert_eq!(dda.stats(0)[1], 1);
        println!("DDA live first surface available.");
    }
}
