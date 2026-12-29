// All handles are owned by the engine thread. Drop streams before the MF platform.
use super::archive::{Archive, Clip, Size};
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
            encode_icon(&pix)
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
    pub fn open(device: &Device, size: Size, hevc: bool) -> Res<Self> {
        Self::on_device(device.dev, size, hevc)
    }
    fn on_device(dev: P, (w, h): Size, hevc: bool) -> Res<Self> {
        if !(2..=8192).contains(&w) || !(2..=8192).contains(&h) || (w | h) & 1 != 0 {
            return Err("画面宽高无效".into());
        }
        let mut e = [0; 1024];
        let handle = own(
            unsafe { dec_open(dev, w, h, hevc as _, e.as_mut_ptr(), 1024) },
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
// Replay is confined to the resident database thread. The native sink owns
// the shared device and CPU staging is used only for OCR or decoder fallback.
#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct ReplayStats {
    pub direct: u64,
    pub staged: u64,
    pub hits: u64,
    pub bytes: u64,
    pub cancelled: u64,
    pub warps: u64,
    pub decode_ms: f64,
    pub failure: i32,
}

extern "C" {
    fn pb_open(device: *mut P) -> P;
    fn pb_close(handle: P);
    fn pb_bound(handle: P) -> i32;
    fn pb_valid(handle: P) -> i32;
    fn pb_cancel(handle: P);
    fn pb_begin(
        handle: P,
        lane: i32,
        at: i64,
        id: i64,
        thumb: i32,
        w: i32,
        h: i32,
        tw: i32,
        th: i32,
    ) -> i32;
    fn pb_target(
        handle: P,
        decoder: P,
        data: *const u8,
        n: i32,
        fallback: *mut u8,
        err: *mut u8,
        cap: i32,
    ) -> i32;
    fn pb_commit(handle: P, fallback: *const u8, ms: f64) -> i32;
    fn pb_stats(stats: *mut ReplayStats);
    fn dec_cancel(handle: P) -> i32;
}
pub fn replay_stats() -> ReplayStats {
    let mut info = ReplayStats::default();
    unsafe { pb_stats(&mut info) };
    info
}

pub struct Playback {
    // Rust drops fields in declaration order. Stop the decoder before MFShutdown.
    decoder: Option<Decoder>,
    sink: Handle,
    device: P,
    scratch: Vec<u8>,
    packets: [crate::archive::PacketWindow; 2],
}
impl Playback {
    pub fn new() -> Res<Self> {
        let mut device = null_mut();
        let sink = unsafe { pb_open(&mut device) };
        if sink.is_null() {
            return Err("回放设备尚未就绪或已关闭".into());
        }
        Ok(Self {
            decoder: None,
            sink: Handle(sink, pb_close),
            device,
            scratch: Vec::new(),
            packets: Default::default(),
        })
    }
    pub fn is_bound(&self) -> bool {
        unsafe { pb_bound(self.sink.0) != 0 }
    }
    fn ensure_decoder(&mut self, c: &Clip) -> Res<()> {
        if !self
            .decoder
            .as_ref()
            .is_some_and(|d| d.size == c.size && d.hevc == c.hevc)
        {
            // Release a no-longer-compatible decoder before allocating a new pool.
            self.decoder = None;
            self.decoder = Some(Decoder::on_device(self.device, c.size, c.hevc)?);
        }
        Ok(())
    }
    pub fn read(&mut self, db: &Archive, lane: i64, c: &Clip) -> Res<Vec<u8>> {
        self.ensure_decoder(c)?;
        let result = self.decoder.as_mut().unwrap().read(db, lane, c);
        if result.is_err() {
            self.decoder = None;
        }
        result
    }
    // A full 4096 x 2304 dual-screen pair fits in the bounded GPU cache.
    // Keep thumbnails small even when the underlying packets are 4K.
    fn output_size((w, h): Size, thumb: bool) -> Res<Size> {
        if !(2..=8192).contains(&w) || !(2..=8192).contains(&h) || (w | h) & 1 != 0 {
            return Err("画面尺寸无效".into());
        }
        let max_edge = if thumb { 384 } else { 4096 };
        let max_area = if thumb { 384 * 384 } else { 4096 * 2304 };
        let scale = (max_edge as f64 / w.max(h) as f64)
            .min((max_area as f64 / f64::from(w * h)).sqrt())
            .min(1.);
        let dim = |x| ((f64::from(x) * scale) as i32 & !1).max(2);
        Ok((dim(w), dim(h)))
    }
    pub fn frame(
        &mut self,
        db: &Archive,
        lane: i64,
        c: &Clip,
        thumb: bool,
        id: i64,
        start: Instant,
    ) -> Res<Option<String>> {
        let (w, h) = c.size;
        let size = Self::output_size(c.size, thumb)?;
        let sink = self.sink.0;
        if !(0..=1).contains(&lane) {
            return Err("无效屏幕".into());
        }
        match unsafe {
            pb_begin(
                sink,
                lane as i32,
                c.t,
                id,
                thumb as i32,
                w,
                h,
                size.0,
                size.1,
            )
        } {
            2 => return Ok(None),
            1 => {}
            -1 => {
                unsafe { pb_cancel(sink) };
                return Err("回放请求已取消".into());
            }
            _ => return Err("无法创建回放纹理".into()),
        }
        let result = self.submit(db, lane, c, size, start);
        if result.is_err() {
            // Cancelled GOPs must never be resumed as if they had drained.
            // Flush is cheaper than reopening the MFT on every rapid seek.
            let cancelled = unsafe { pb_valid(sink) == 0 };
            if !cancelled
                || self
                    .decoder
                    .as_ref()
                    .is_some_and(|d| unsafe { dec_cancel(d.handle.0) == 0 })
            {
                self.decoder = None;
            }
            unsafe { pb_cancel(sink) };
        }
        result.map(Some)
    }
    fn submit(
        &mut self,
        db: &Archive,
        lane: i64,
        c: &Clip,
        size: Size,
        start: Instant,
    ) -> Res<String> {
        self.ensure_decoder(c)?;
        let sink = self.sink.0;
        let decoder = self.decoder.as_ref().unwrap().handle.0;
        let (w, h) = c.size;
        let mut info = [0; 1024];
        let mut direct = false;
        self.packets[lane as usize].stream(db, lane, c, |data, last| {
            if unsafe { pb_valid(sink) } == 0 {
                return Err("回放请求已取消".into());
            }
            let n = i32::try_from(data.len()).map_err(|_| "视频包过大")?;
            let status = if last {
                // Never zero-fill a full NV12 frame on the direct path. The MFT
                // bridge writes only to this reserved capacity on a CPU fallback.
                self.scratch.clear();
                self.scratch
                    .try_reserve_exact(w as usize * h as usize * 3 / 2)
                    .map_err(|_| "无法分配兼容解码缓冲区")?;
                unsafe {
                    pb_target(
                        sink,
                        decoder,
                        data.as_ptr(),
                        n,
                        self.scratch.as_mut_ptr(),
                        info.as_mut_ptr(),
                        1024,
                    )
                }
            } else {
                unsafe {
                    dec_frame(
                        decoder,
                        data.as_ptr(),
                        n,
                        null_mut(),
                        info.as_mut_ptr(),
                        1024,
                    )
                }
            };
            if status == 0 {
                return Err(msg(&info));
            }
            direct = status == 2;
            Ok(())
        })?;
        if unsafe { pb_valid(sink) } == 0 {
            return Err("回放请求已取消".into());
        }
        let pixels = if direct {
            None
        } else {
            // pb_target returned 1. Decoder::planes initialized each byte of
            // the packed Y and UV planes before releasing the MFT sample.
            unsafe {
                self.scratch.set_len(w as usize * h as usize * 3 / 2);
            }
            Some(resample(
                &self.scratch,
                w as _,
                h as _,
                size.0 as _,
                size.1 as _,
            ))
        };
        let data = pixels.as_ref().map_or(null(), |v| v.as_ptr());
        match unsafe { pb_commit(sink, data, start.elapsed().as_secs_f64() * 1000.) } {
            1 => Ok(msg(&info)),
            -1 => Err("回放请求已取消".into()),
            _ => Err("回放设备已失效".into()),
        }
    }
}

// Only new application labels use this legacy JPEG envelope. The replay
// stream never leaves the native texture path to build image strings.
fn encode_icon(pixels: &[u8; 4096]) -> String {
    extern "C" {
        fn pb_encode_icon(bgra: *const u8, text: *mut u8, capacity: u32) -> u32;
    }
    let mut text = [0; 12288];
    let n = unsafe { pb_encode_icon(pixels.as_ptr(), text.as_mut_ptr(), text.len() as _) };
    text.get(..n as usize)
        .and_then(|s| std::str::from_utf8(s).ok())
        .unwrap_or_default()
        .into()
}
pub fn unpack(nv12: &[u8], w: usize, h: usize) -> Vec<u8> {
    assert!(w > 0 && h > 0 && (w | h) & 1 == 0);
    assert_eq!(nv12.len(), w * h * 3 / 2);
    resample(nv12, w, h, w, h)
}
fn resample(nv12: &[u8], w: usize, h: usize, out_w: usize, out_h: usize) -> Vec<u8> {
    let (luma, chroma) = nv12.split_at(w * h);
    let mut bgra = vec![0; out_w * out_h * 4];
    let sat = |v: i32| ((v + 128) >> 8).clamp(0, 255) as u8;
    for dy in 0..out_h {
        let y = dy * h / out_h;
        let uv = &chroma[(y / 2) * w..][..w];
        let row = &mut bgra[dy * out_w * 4..][..out_w * 4];
        for (dx, px) in row.chunks_exact_mut(4).enumerate() {
            let x = if w == out_w { dx } else { dx * w / out_w };
            let v = luma[y * w + x];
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
    fn wic_icon_matches_the_legacy_32px_jpeg_envelope() {
        extern "system" {
            fn CryptStringToBinaryA(
                text: *const u8,
                size: u32,
                flags: u32,
                buf: *mut u8,
                count: *mut u32,
                skip: *mut u32,
                format: *mut u32,
            ) -> i32;
        }
        let mut pixels = [255; 4096];
        for (i, p) in pixels.chunks_exact_mut(4).enumerate() {
            p[0] = (i % 32 * 8) as u8;
            p[1] = (i / 32 * 8) as u8;
        }
        // No recording device has been opened by this test thread.
        let text = encode_icon(&pixels);
        assert!(text.starts_with("/9j/") && !text.contains(char::is_whitespace));
        let mut jpg = [0; 8192];
        let mut len = jpg.len() as u32;
        assert_ne!(
            unsafe {
                CryptStringToBinaryA(
                    text.as_ptr(),
                    text.len() as _,
                    1,
                    jpg.as_mut_ptr(),
                    &mut len,
                    null_mut(),
                    null_mut(),
                )
            },
            0
        );
        let jpg = &jpg[..len as usize];
        assert!(jpg.starts_with(&[0xff, 0xd8]) && jpg.ends_with(&[0xff, 0xd9]));
        assert!(jpg.windows(9).any(|p| p[0] == 0xff
            && matches!(p[1], 0xc0 | 0xc1 | 0xc2)
            && p[4..] == [8, 0, 32, 0, 32]));
    }

    #[test]
    fn replay_dimensions_and_software_thumbnail_are_bounded() {
        assert_eq!(std::mem::size_of::<ReplayStats>(), 64);
        assert_eq!(
            Playback::output_size((1920, 1080), false).unwrap(),
            (1920, 1080)
        );
        assert_eq!(
            Playback::output_size((1920, 1080), true).unwrap(),
            (384, 216)
        );
        for (w, h) in [(1920, 1080), (2160, 3840), (8192, 8192), (6720, 2880)] {
            let (x, y) = Playback::output_size((w, h), true).unwrap();
            assert!(x.max(y) <= 384 && (x | y) & 1 == 0);
            let (x, y) = Playback::output_size((w, h), false).unwrap();
            assert!(x * y * 4 * 2 <= 96 * 1024 * 1024);
        }
        assert!(Playback::output_size((1919, 1080), false).is_err());
        assert!(Playback::output_size((0, 0), true).is_err());
        let mut nv = vec![16; 4 * 4];
        nv[0] = 235;
        nv.extend([128u8; 8]);
        let pixels = resample(&nv, 4, 4, 2, 2);
        assert_eq!(pixels.len(), 16);
        assert_eq!(&pixels[..4], &[255; 4]);
        assert_eq!(&pixels[4..8], &[0, 0, 0, 255]);
    }

    #[test]
    fn native_surface_seek_cache_cancel_and_pinned_pair() {
        extern "C" {
            fn pb_test_attach(device: P) -> i32;
            fn pb_test_expect(lane: i32, id: i64);
            fn pb_test_pin(lane: i32, at: i64, thumb: i32) -> P;
            fn pb_test_clear();
        }
        struct Detach;
        impl Drop for Detach {
            fn drop(&mut self) {
                unsafe {
                    pb_test_attach(null_mut());
                }
            }
        }
        let device = Device::open(true).unwrap();
        assert_eq!(unsafe { pb_test_attach(device.dev) }, 1);
        let _guard = Detach;
        let mut playback = Playback::new().unwrap();
        assert!(playback.is_bound());
        let mut a = Archive::open(std::path::Path::new(":memory:")).unwrap();
        let app = a.label("Synthetic".into(), String::new).unwrap();
        for (m, t, payload) in [(0, 1, idr(36)), (0, 2001, patch(195)), (1, 1, idr(126))] {
            let s = Sample {
                m,
                t,
                until: t + 2000,
                app,
                size: (128, 96),
                hevc: false,
            };
            a.store(&s, 1, None, &payload).unwrap();
        }
        let left = a.clip(0, 2001).unwrap();
        let right = a.clip(1, 1).unwrap();
        if let Err(err) = playback.ensure_decoder(&left) {
            if unsafe { IsOS(29) } != 0
                && (err.contains("0xC00D5212") || err.contains("0x80040154"))
            {
                eprintln!("::warning::System AVC decoder unavailable on Server: {err}");
                return;
            }
            panic!("{err}");
        }
        unsafe {
            pb_test_expect(0, 30);
            pb_test_expect(1, 40);
        }
        assert!(playback
            .frame(&a, 0, &left, false, 29, Instant::now())
            .is_err());
        assert_eq!(replay_stats().cancelled, 1);
        assert_eq!(replay_stats().bytes, 0);
        // Cancel an already submitted IDR before the following P frame. The
        // next successful seek must restart from the keyframe, even in this MFT.
        assert_eq!(
            unsafe { pb_begin(playback.sink.0, 0, 2001, 30, 0, 128, 96, 128, 96) },
            1
        );
        let dec = playback.decoder.as_ref().unwrap().handle.0;
        let mut error = [0; 1024];
        let packet = idr(36);
        assert_eq!(
            unsafe {
                dec_frame(
                    dec,
                    packet.as_ptr(),
                    packet.len() as _,
                    null_mut(),
                    error.as_mut_ptr(),
                    1024,
                )
            },
            1
        );
        unsafe {
            pb_test_expect(0, 31);
        }
        assert_eq!(unsafe { pb_valid(playback.sink.0) }, 0);
        assert_eq!(unsafe { dec_cancel(dec) }, 1);
        unsafe {
            pb_cancel(playback.sink.0);
        }
        let show = |p: &mut Playback, lane, c: &Clip, thumb, id| {
            p.frame(&a, lane, c, thumb, id, Instant::now()).unwrap()
        };
        assert!(show(&mut playback, 0, &left, false, 31).is_some());
        assert!(show(&mut playback, 1, &right, false, 40).is_some());
        assert!(show(&mut playback, 0, &left, false, 31).is_none());
        assert!(show(&mut playback, 0, &left, true, 90).is_some());
        let pin = |lane, t| {
            let tex = unsafe { pb_test_pin(lane, t, 0) };
            assert!(!tex.is_null());
            Texture(Handle(tex, texture_free))
        };
        let l = pin(0, 2001);
        let r = pin(1, 1);
        let stats = replay_stats();
        assert_eq!(stats.direct + stats.staged, 3);
        assert_eq!(stats.hits, 1);
        assert_eq!(stats.bytes, 3 * 128 * 96 * 4);
        assert_eq!(stats.cancelled, 2);
        unsafe {
            pb_test_clear();
        }
        assert_eq!(replay_stats().bytes, 0);
        assert!(unsafe { pb_test_pin(0, 2001, 0) }.is_null());
        let left = l.pixels((128, 96)).unwrap();
        let right = r.pixels((128, 96)).unwrap();
        assert!(left[0] > 180 && left[4 * 18] < 45);
        assert!((100..=150).contains(&right[0]));
        unsafe {
            pb_test_attach(null_mut());
        }
        assert!(!playback.is_bound());
        eprintln!("Verified H.264 archive → BGRA → pinned dual surfaces, mid-GOP cancellation, stale suppression and eviction.");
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
