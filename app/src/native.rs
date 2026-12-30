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
    fn enc_release_packet(h: P);
    fn enc_poll(h: P, data: *mut *const u8, len: *mut i32, err: *mut u8, cap: i32) -> i32;
    fn dec_open(dev: P, w: i32, h: i32, hevc: i32, info: *mut u8, cap: i32) -> P;
    fn dec_frame(h: P, data: *const u8, n: i32, out: *mut u8, err: *mut u8, cap: i32) -> i32;
    fn dec_close(h: P);
    fn monitors() -> i32;
    fn read_rgb(tex: P, out: *mut u8, w: i32, h: i32) -> i32;
    #[cfg(test)]
    fn read_bgra(tex: P, out: *mut u8, w: i32, h: i32) -> i32;
    fn app_label(screen: i32, label: *mut u8, file: *mut u16);
    fn app_icon(file: *const u16, out: *mut u8) -> i32;
}
// Keep foreground metadata inside the same permission window as the pixels.
// No labels are persisted before both displays have passed the final check.
pub struct AppSnapshot {
    name: String,
    path: [u16; 1024],
}
pub fn foreground(m: usize) -> AppSnapshot {
    let mut name = [0; 512];
    let mut path = [0; 1024];
    unsafe { app_label(m as _, name.as_mut_ptr(), path.as_mut_ptr()) }
    let n = String::from_utf8_lossy(name.split(|b| *b == 0).next().unwrap()).to_string();
    AppSnapshot {
        name: if n.is_empty() { "桌面".into() } else { n },
        path,
    }
}
pub fn save_app(db: &mut Archive, AppSnapshot { name, path }: AppSnapshot) -> Res<i64> {
    db.label(name, || {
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
    #[cfg(feature = "acceptance")]
    pub fn test_upload(&self, device: &Device, pixels: &[u8], w: i32) {
        extern "C" {
            fn texture_upload(p: P, t: P, src: *const u8, w: i32);
        }
        assert_eq!((w, pixels.len()), (1920, 1920 * 1080 * 4));
        unsafe { texture_upload(device.p.0, self.ptr(), pixels.as_ptr(), w) }
    }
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
    #[cfg(test)]
    pub fn take(&self, index: usize, tex: Rc<Texture>) -> Res<bool> {
        self.take_motion(index, tex).map(|r| r.0)
    }
    pub fn take_motion(&self, index: usize, tex: Rc<Texture>) -> Res<(bool, Option<u32>)> {
        if self.path == 3 {
            let mut e = [0; 1024];
            let start = Instant::now();
            loop {
                match unsafe {
                    duplicate_take(self.h.0, index as _, tex.ptr(), e.as_mut_ptr(), 1024)
                } {
                    0 => return Ok((false, None)),
                    1 => {
                        extern "C" {
                            fn duplicate_damage(h: P, i: i32) -> u32;
                        }
                        return Ok((
                            true,
                            Some(unsafe { duplicate_damage(self.h.0, index as _) }),
                        ));
                    }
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
        let area = (c[3] == 0 && c[1] > 0).then(|| (c[4] as usize * 1000 / mask.len()) as u32);
        Ok((c[0] > 0 || c[4] > 0, area))
    }
}
// One progressive BGRA -> NV12 blit target per device and size. The engine
// thread serializes convert/submit and makeInput copies before returning.
// Neither the capture texture nor the asynchronous MFT input is shared.
struct Conversion {
    device: P,
    size: Size,
    handle: Handle,
}
pub struct Codec {
    enc: Handle,
    conv: Rc<Conversion>,
    pub info: String,
}
// Keep the exclusive borrow until SQLite has consumed the encrypted sample.
// This prevents a second encoder call from replacing the packet mid-read.
pub struct Packet<'a> {
    codec: &'a mut Codec,
    data: *const u8,
    len: usize,
}
impl Packet<'_> {
    pub fn bytes(&self) -> &[u8] {
        // SAFETY: next() returns the encoder-owned vector and its exact
        // length on success. Its lifetime ends in Drop below.
        unsafe { std::slice::from_raw_parts(self.data, self.len) }
    }
}
impl Drop for Packet<'_> {
    fn drop(&mut self) {
        unsafe { enc_release_packet(self.codec.enc.0) }
    }
}
impl Codec {
    pub fn limit_idle_drain(&mut self) {
        unsafe { lifeos_win::encode::limit_idle_drain(self.enc.0) }
    }
    pub fn quality(&mut self, q: u32) -> i32 {
        extern "C" {
            fn enc_quality(h: P, q: u32) -> i32;
        }
        unsafe { enc_quality(self.enc.0, q) }
    }
    pub fn force_key(&mut self) {
        extern "C" {
            fn enc_force(h: P);
        }
        unsafe { enc_force(self.enc.0) }
    }
    pub fn open(d: &Device, (w, h): Size, hevc: bool, peer: Option<&Self>) -> Res<Self> {
        let mut e = [0; 1024];
        let conv =
            if let Some(other) = peer.filter(|c| c.conv.device == d.dev && c.conv.size == (w, h)) {
                other.conv.clone()
            } else {
                Rc::new(Conversion {
                    device: d.dev,
                    size: (w, h),
                    handle: own(
                        unsafe { convert_new(d.dev, w, h, e.as_mut_ptr(), 1024) },
                        convert_free,
                        &e,
                    )?,
                })
            };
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
    pub fn shared(&self) -> bool {
        Rc::strong_count(&self.conv) > 1
    }
    pub fn restart(&mut self, d: &Device, hevc: bool) -> Res<()> {
        // Release the drained MFT before opening another hardware session.
        // enc_close(nullptr) is safe and enc_flush rejects a null handle.
        drop(std::mem::replace(
            &mut self.enc,
            Handle(null_mut(), enc_close),
        ));
        *self = Self::open(d, self.conv.size, hevc, Some(self))?;
        Ok(())
    }
    pub fn submit(&mut self, src: &Texture) -> Res<Option<Packet<'_>>> {
        let mut e = [0; 1024];
        let t = unsafe { convert_frame(self.conv.handle.0, src.ptr(), e.as_mut_ptr(), 1024) };
        if t.is_null() {
            return Err(msg(&e));
        }
        self.packet(Some(t), false)
    }
    pub fn poll(&mut self, drain: bool) -> Res<Option<Packet<'_>>> {
        self.packet(None, drain)
    }
    fn packet(&mut self, src: Option<P>, drain: bool) -> Res<Option<Packet<'_>>> {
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
        Ok(Some(Packet {
            codec: self,
            data,
            len: len as usize,
        }))
    }
}
impl Texture {
    pub fn rgb(&self, (w, h): Size) -> Res<Vec<u8>> {
        if !(2..=8192).contains(&w) || !(2..=8192).contains(&h) {
            return Err("OCR 画面大小无效".into());
        }
        let n = w as usize * h as usize * 3;
        let mut pixels = Vec::<u8>::new();
        pixels
            .try_reserve_exact(n)
            .map_err(|_| "OCR 画面内存不足")?;
        if unsafe { read_rgb(self.ptr(), pixels.as_mut_ptr(), w, h) } != 1 {
            return Err("无法取出 OCR 画面".into());
        }
        // SAFETY: success initializes exactly w*h RGB triples with no padding.
        unsafe { pixels.set_len(n) };
        Ok(pixels)
    }
    #[cfg(test)]
    pub fn pixels(&self, (w, h): Size) -> Res<Vec<u8>> {
        let mut pixels = vec![0; w as usize * h as usize * 4];
        if unsafe { read_bgra(self.ptr(), pixels.as_mut_ptr(), w, h) } == 1 {
            Ok(pixels)
        } else {
            Err("无法取出 OCR 画面".into())
        }
    }
}
#[test]
fn ocr_readback_preserves_every_channel_and_skips_row_padding() {
    extern "C" {
        fn texture_upload(p: P, t: P, pixels: *const u8, w: i32);
    }
    let dev = Device::open(true).unwrap();
    let size = (18, 7);
    let tex = dev.alloc(size).unwrap();
    let mut bgra = Vec::new();
    let mut rgb = Vec::new();
    for i in 0..126u8 {
        let (r, g, b) = (i, 255 - i, i ^ 0x5a);
        bgra.extend([b, g, r, if i % 2 == 0 { 0 } else { 255 }]);
        rgb.extend([r, g, b]);
    }
    unsafe { texture_upload(dev.p.0, tex.ptr(), bgra.as_ptr(), size.0) };
    assert_eq!(tex.pixels(size).unwrap(), bgra);
    assert_eq!(tex.rgb(size).unwrap(), rgb);
    assert!(tex.rgb((16, 7)).is_err());
    assert!(tex.rgb((-1, 7)).is_err());
}
pub struct Decoder {
    handle: Handle,
    pub size: Size,
    pub hevc: bool,
    pub info: String,
}
pub(crate) enum Decoded {
    Nv12(Vec<u8>),
    CroppedBgr(Vec<u8>),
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
        let nv12 = self.read_nv12(db, m, c)?;
        Ok(unpack(&nv12, w as _, h as _))
    }
    fn read_nv12(&mut self, db: &Archive, m: i64, c: &Clip) -> Res<Vec<u8>> {
        match self.read_target(db, m, c, None)? {
            Decoded::Nv12(v) => Ok(v),
            Decoded::CroppedBgr(_) => Err("解码器返回了错误的像素格式".into()),
        }
    }
    // Decode one archive frame, optionally allowing D3D11 to crop, convert
    // and reduce it before readback. No NV12 pages are touched on success.
    pub(crate) fn read_target(
        &mut self,
        db: &Archive,
        m: i64,
        c: &Clip,
        crop: Option<[u32; 6]>,
    ) -> Res<Decoded> {
        extern "C" {
            fn pb_inspect(
                decoder: P,
                data: *const u8,
                size: i32,
                fallback: *mut u8,
                error: *mut u8,
                cap: i32,
                rect: *const u32,
                bgr: *mut u8,
            ) -> i32;
        }
        if self.size != c.size || self.hevc != c.hevc || !(0..=1).contains(&m) {
            return Err("解码器与所选画面不匹配".into());
        }
        let (w, h) = self.size;
        let bytes = w as usize * h as usize * 3 / 2;
        let mut out = Vec::new();
        out.try_reserve_exact(bytes)
            .map_err(|_| "无法分配解码缓冲区")?;
        let mut bgr = Vec::new();
        let mut packed = 0;
        if let Some([x, y, cw, ch, ow, oh]) = crop {
            if x >= w as u32
                || y >= h as u32
                || cw > w as u32 - x
                || ch > h as u32 - y
                || ow > cw
                || oh > ch
                || !(1..=2160).contains(&ow)
                || !(1..=2160).contains(&oh)
            {
                return Err("画面裁剪范围无效".into());
            }
            packed = ow as usize * oh as usize * 3;
            bgr.try_reserve_exact(packed)
                .map_err(|_| "无法分配裁剪缓冲区")?;
        }
        let mut direct = false;
        db.packets(m, c, |data, last| {
            let mut e = [0; 1024];
            let n = i32::try_from(data.len()).map_err(|_| "视频包过大")?;
            let target = if last { out.as_mut_ptr() } else { null_mut() };
            // SAFETY: all buffers and the optional geometry remain alive
            // throughout this synchronous call. Only the last packet has
            // a target, with space for every byte of its respective format.
            let code = unsafe {
                if let Some(rect) = crop.as_ref().filter(|_| last) {
                    pb_inspect(
                        self.handle.0,
                        data.as_ptr(),
                        n,
                        target,
                        e.as_mut_ptr(),
                        1024,
                        rect.as_ptr(),
                        bgr.as_mut_ptr(),
                    )
                } else {
                    dec_frame(
                        self.handle.0,
                        data.as_ptr(),
                        n,
                        target,
                        e.as_mut_ptr(),
                        1024,
                    )
                }
            };
            if code != 1 && !(code == 2 && last && crop.is_some()) {
                return Err(msg(&e));
            }
            if last {
                direct = code == 2;
                self.info = msg(&e);
                // Only a successful final output initializes these bytes.
                unsafe {
                    if direct {
                        bgr.set_len(packed)
                    } else {
                        out.set_len(bytes)
                    }
                }
            }
            Ok(())
        })?;
        Ok(if direct {
            Decoded::CroppedBgr(bgr)
        } else {
            Decoded::Nv12(out)
        })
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
    pub sequential: u64,
    pub avoided: u64,
    pub retries: u64,
    pub submitted: u64,
    pub budget: u64,
    pub first_decoder_ms: f64,
}

extern "C" {
    fn pb_open(device: *mut P) -> P;
    fn pb_close(handle: P);
    fn pb_bound(handle: P) -> i32;
    fn pb_valid(handle: P) -> i32;
    fn pb_cancel(handle: P);
    fn pb_epoch(handle: P) -> u64;
    fn pb_dual(handle: P) -> i32;
    fn pb_archive_changed(handle: P);
    fn pb_opened(handle: P, ms: f64);
    fn pb_account(handle: P, inputs: u64, baseline: u64, resumed: i32, retried: i32);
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
    fn pb_step(
        handle: P,
        decoder: P,
        data: *const u8,
        n: i32,
        ordinal: u32,
        target: u32,
        fallback: *mut u8,
    ) -> i32;
    fn pb_stats(stats: *mut ReplayStats);
    fn dec_cancel(handle: P) -> i32;
    fn dec_inputs(handle: P) -> u64;
}
pub fn replay_stats() -> ReplayStats {
    let mut info = ReplayStats::default();
    unsafe { pb_stats(&mut info) };
    info
}

// An ordinal is one-based inside a single IDR group. Zero means a completed
// conventional seek, with no reference pictures retained in this MFT.
#[derive(Clone, Copy)]
struct Position {
    key: i64,
    at: i64,
    size: Size,
    hevc: bool,
    ordinal: u32,
    staged: bool,
}
impl Position {
    // A forward IDR starts a new ordered stream, never a cross-GOP reference.
    fn ordered_from(&self, c: &Clip, fast: bool) -> Option<u32> {
        if self.size != c.size
            || self.hevc != c.hevc
            || c.t <= self.at
            || c.t.saturating_sub(self.at) > 8_000
        {
            return None;
        }
        if self.key == c.key {
            return Some(self.ordinal);
        }
        (fast && self.at < c.key && c.key <= c.t && c.size.0 * c.size.1 <= 1920 * 1200).then_some(0)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum FrameKind {
    Normal,
    Fast,
    Thumbnail,
}

// An invalid output poisons this decoder and its GOP, never every future
// picture of that size. After repeated failures skip 1, 3, then at most 7
// *additional* groups between probes. A new format starts without a penalty.
#[derive(Default)]
struct RetryWindow {
    failed: Option<(Size, bool, i64)>,
    level: u8,
    skip: u8,
}
impl RetryWindow {
    fn suppress(&mut self, c: &Clip) -> bool {
        let Some((size, hevc, key)) = &mut self.failed else {
            return false;
        };
        if (*size, *hevc) != (c.size, c.hevc) {
            *self = Self::default();
            return false;
        }
        if *key == c.key {
            return true;
        }
        if self.skip == 0 {
            return false;
        }
        *key = c.key;
        self.skip -= 1;
        true
    }
    fn fail(&mut self, c: &Clip) {
        self.failed = Some((c.size, c.hevc, c.key));
        self.skip = (1 << self.level) - 1;
        self.level = (self.level + 1).min(3);
    }
}

#[derive(Default)]
struct Track {
    decoder: Option<Decoder>,
    previous: Option<Position>,
    // Failure to allocate the second MFT is independent of a bad sample.
    pool_limited: Option<(Size, bool, i64)>,
    retry: RetryWindow,
}
impl Track {
    fn active(&self) -> bool {
        self.previous.is_some_and(|p| p.ordinal > 0)
    }
    fn flush(&mut self) {
        self.previous = None;
        if self
            .decoder
            .as_ref()
            .is_some_and(|d| unsafe { dec_cancel(d.handle.0) == 0 })
        {
            self.decoder = None;
        }
    }
}

#[derive(Default)]
struct Work {
    inputs: u64,
    baseline: u64,
    resumed: bool,
    retried: bool,
}

pub struct Playback {
    // Rust drops fields in declaration order. Stop the decoder before MFShutdown.
    tracks: [Track; 2],
    sink: Handle,
    device: P,
    scratch: Vec<u8>,
    cpu_bgra: Vec<u8>,
    packets: [crate::archive::PacketWindow; 2],
    epoch: u64,
    archive: Option<*const Archive>,
    #[cfg(test)]
    exercise_ordered: bool,
    #[cfg(test)]
    exercise_seek: bool,
}
impl Playback {
    pub fn new() -> Res<Self> {
        let mut device = null_mut();
        let sink = unsafe { pb_open(&mut device) };
        if sink.is_null() {
            return Err("回放设备尚未就绪或已关闭".into());
        }
        Ok(Self {
            tracks: Default::default(),
            sink: Handle(sink, pb_close),
            device,
            scratch: Vec::new(),
            cpu_bgra: Vec::new(),
            packets: Default::default(),
            epoch: 0,
            archive: None,
            #[cfg(test)]
            exercise_ordered: false,
            #[cfg(test)]
            exercise_seek: false,
        })
    }
    pub fn is_bound(&self) -> bool {
        unsafe { pb_bound(self.sink.0) != 0 }
    }
    fn exercise(&self) -> bool {
        #[cfg(test)]
        return self.exercise_ordered;
        #[cfg(not(test))]
        false
    }
    fn ensure_decoder(&mut self, lane: usize, c: &Clip) -> Res<()> {
        let other = lane ^ 1;
        let compatible = |d: &Decoder| d.size == c.size && d.hevc == c.hevc;
        // A single warmed decoder serves both screens for isolated seeks,
        // large pictures, software output and low-memory devices.
        let dual = self.tracks[lane].pool_limited != Some((c.size, c.hevc, c.key))
            && (self.exercise()
                || (unsafe { pb_dual(self.sink.0) } != 0
                    && c.size.0 * c.size.1 <= 1920 * 1200
                    && self.tracks[other]
                        .decoder
                        .as_ref()
                        .is_some_and(|d| d.size.0 * d.size.1 <= 1920 * 1200)));
        if !dual && self.tracks[other].active() {
            self.tracks[other].flush();
        }
        if !self.tracks[lane].decoder.as_ref().is_some_and(compatible) {
            self.tracks[lane].decoder = None;
            if !self.tracks[other].active()
                && self.tracks[other].decoder.as_ref().is_some_and(compatible)
            {
                self.tracks[lane].decoder = self.tracks[other].decoder.take();
            }
        }
        if !dual {
            self.tracks[other].decoder = None;
        }
        if self.tracks[lane].decoder.is_none() {
            let start = Instant::now();
            let opened = Decoder::on_device(self.device, c.size, c.hevc);
            let d = match opened {
                Ok(d) => d,
                Err(_) if self.tracks[other].decoder.is_some() => {
                    // Some system decoders cannot open a second pool.
                    self.tracks[lane].pool_limited = Some((c.size, c.hevc, c.key));
                    self.tracks[other].flush();
                    return self.ensure_decoder(lane, c);
                }
                Err(e) => return Err(e),
            };
            unsafe { pb_opened(self.sink.0, start.elapsed().as_secs_f64() * 1000.) };
            self.tracks[lane].decoder = Some(d);
        }
        Ok(())
    }
    pub fn read(&mut self, db: &Archive, lane: i64, c: &Clip) -> Res<Vec<u8>> {
        let i = lane as usize;
        if i > 1 {
            return Err("无效屏幕".into());
        }
        if self.tracks[i].active() {
            self.tracks[i].flush()
        }
        self.ensure_decoder(i, c)?;
        let result = self.tracks[i].decoder.as_mut().unwrap().read(db, lane, c);
        if result.is_err() {
            self.tracks[i].decoder = None;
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
        let kind = if thumb {
            FrameKind::Thumbnail
        } else {
            FrameKind::Normal
        };
        self.render(db, lane, c, kind, id, start)
    }
    pub fn frame_fast(
        &mut self,
        db: &Archive,
        lane: i64,
        c: &Clip,
        id: i64,
        start: Instant,
    ) -> Res<Option<String>> {
        self.render(db, lane, c, FrameKind::Fast, id, start)
    }
    fn render(
        &mut self,
        db: &Archive,
        lane: i64,
        c: &Clip,
        kind: FrameKind,
        id: i64,
        start: Instant,
    ) -> Res<Option<String>> {
        let (w, h) = c.size;
        let thumb = kind == FrameKind::Thumbnail;
        let size = Self::output_size(c.size, thumb)?;
        let sink = self.sink.0;
        if !(0..=1).contains(&lane) {
            return Err("无效屏幕".into());
        }
        if self
            .archive
            .replace(db)
            .is_some_and(|last| !std::ptr::eq(last, db))
        {
            unsafe { pb_archive_changed(sink) };
            for track in &mut self.tracks {
                track.retry = RetryWindow::default();
                track.pool_limited = None;
            }
        }
        let status = unsafe {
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
        };
        let epoch = unsafe { pb_epoch(sink) };
        if self.epoch != epoch {
            self.epoch = epoch;
            for track in &mut self.tracks {
                if track.active() {
                    track.flush()
                }
                track.previous = None;
            }
            self.tracks[1].decoder = None;
            self.packets = Default::default();
        }
        match status {
            2 => return Ok(None),
            1 => {}
            -1 => {
                unsafe { pb_cancel(sink) };
                return Err("回放请求已取消".into());
            }
            _ => return Err("无法创建回放纹理".into()),
        }
        let i = lane as usize;
        let mut work = Work::default();
        let result = self.submit(db, i, c, (size, kind), start, &mut work);
        let success = result.is_ok();
        unsafe {
            pb_account(
                sink,
                work.inputs,
                if success { work.baseline } else { 0 },
                i32::from(success && work.resumed),
                i32::from(work.retried),
            )
        };
        if !success {
            if unsafe { pb_valid(sink) } == 0 {
                self.tracks[i].flush();
            } else {
                self.tracks[i].previous = None;
                self.tracks[i].decoder = None;
            }
            unsafe { pb_cancel(sink) };
        }
        result.map(Some)
    }
    fn submit(
        &mut self,
        db: &Archive,
        i: usize,
        c: &Clip,
        (size, kind): (Size, FrameKind),
        start: Instant,
        work: &mut Work,
    ) -> Res<String> {
        let sink = self.sink.0;
        let thumb = kind == FrameKind::Thumbnail;
        let fast = kind == FrameKind::Fast
            && (self.exercise() || unsafe { pb_dual(sink) } != 0)
            && self.tracks[i ^ 1]
                .decoder
                .as_ref()
                .is_none_or(|d| d.size.0 * d.size.1 <= 1920 * 1200);
        // Permit a CPU destination only after a successful staged seek on
        // this lane. A single retained decoder also works on WARP. Never
        // override the device's dual-pool decision or grow a 4K reference set.
        let small_fast = kind == FrameKind::Fast && c.size.0 * c.size.1 <= 1920 * 1200;
        let staged = small_fast
            && self.tracks[i].previous.is_some_and(|p| p.staged)
            && (fast || (self.tracks[i].decoder.is_some() && self.tracks[i ^ 1].decoder.is_none()));
        let exercise = self.exercise();
        let lane = &mut self.tracks[i];
        let previous = lane
            .previous
            .filter(|prev| !thumb && (!prev.staged || staged || exercise))
            .and_then(|prev| prev.ordered_from(c, fast || staged))
            .filter(|_| {
                lane.pool_limited != Some((c.size, c.hevc, c.key)) && !lane.retry.suppress(c)
            });
        #[cfg(test)]
        let previous = previous.filter(|_| !self.exercise_seek);
        // Flush delayed samples before starting at ordinal one. Going through
        // seek() here would drain the new GOP's first target, then feed its
        // entire prefix a second time on the following request.
        if previous.unwrap_or(0) == 0 && self.tracks[i].active() {
            self.tracks[i].flush();
        }
        self.ensure_decoder(i, c)?;
        let previous =
            previous.filter(|_| self.tracks[i].pool_limited != Some((c.size, c.hevc, c.key)));
        let mut ordinal = 0;
        let mut ready = None;
        if let Some(prev) = previous {
            let d = self.tracks[i].decoder.as_ref().unwrap().handle.0;
            let before = unsafe { dec_inputs(d) };
            let trial = self.advance(db, i, c, d, prev, staged || exercise);
            work.inputs += unsafe { dec_inputs(d) } - before;
            if unsafe { pb_valid(sink) } == 0 {
                return Err("回放请求已取消".into());
            }
            match trial {
                Ok((target, direct)) => {
                    work.baseline = u64::from(target);
                    work.resumed = prev > 0;
                    self.tracks[i].retry = RetryWindow::default();
                    ordinal = target;
                    ready = Some((
                        if direct {
                            "DXGI NV12 · D3D11 顺序解码"
                        } else {
                            "MF NV12 · 顺序解码 · CPU 回退"
                        }
                        .into(),
                        direct,
                    ));
                }
                Err(_reason) => {
                    #[cfg(any(test, feature = "acceptance"))]
                    {
                        extern "C" {
                            fn dec_issue(handle: P, out: *mut u8, cap: i32);
                            #[cfg(feature = "acceptance")]
                            fn benchmark_retry(lane: i32, kind: i32, detail: *const u8);
                        }
                        let mut issue = [0; 1024];
                        unsafe { dec_issue(d, issue.as_mut_ptr(), 256) };
                        #[cfg(test)]
                        eprintln!("Ordered decode retry, lane {i}: {_reason} {}", msg(&issue));
                        // Never export arbitrary archive or OS error text.
                        #[cfg(feature = "acceptance")]
                        {
                            let kind = match _reason.as_str() {
                                "无法验证输出帧顺序" => 1,
                                "视频解码器延迟过大" => 2,
                                "预读帧序号不连续" | "视频段时间不连续" => 3,
                                _ => 0,
                            };
                            unsafe { benchmark_retry(i as i32, kind, issue.as_ptr()) };
                        }
                    }
                    // No pixels have been committed. Never continue a decoder
                    // after unexpected timing, unbounded delay or read failure.
                    work.retried = true;
                    self.tracks[i].previous = None;
                    self.tracks[i].decoder = None;
                    self.tracks[i].retry.fail(c);
                    self.ensure_decoder(i, c)?;
                }
            }
        }
        let (info, direct) = if let Some(pair) = ready {
            pair
        } else {
            let d = self.tracks[i].decoder.as_ref().unwrap().handle.0;
            let before = unsafe { dec_inputs(d) };
            let decoded = self.seek(db, i as i64, c, d);
            work.baseline = unsafe { dec_inputs(d) } - before;
            work.inputs += work.baseline;
            decoded?
        };
        self.tracks[i].previous =
            (!thumb && (direct || exercise || small_fast)).then_some(Position {
                key: c.key,
                at: c.t,
                size: c.size,
                hevc: c.hevc,
                ordinal,
                staged: !direct,
            });
        if unsafe { pb_valid(sink) } == 0 {
            return Err("回放请求已取消".into());
        }
        let (w, h) = c.size;
        let scaled;
        let data = if direct {
            null()
        } else {
            // Only a confirmed readback initializes the packed NV12 planes.
            unsafe {
                self.scratch.set_len(w as usize * h as usize * 3 / 2);
            }
            if size == (w, h) && w * h <= 1920 * 1200 {
                // One shared, lazily allocated destination for both tracks.
                // UpdateSubresource has copied it when pb_commit returns.
                convert_420(&self.scratch, &mut self.cpu_bgra, w, h)?;
                self.cpu_bgra.as_ptr()
            } else {
                scaled = resample(&self.scratch, w as _, h as _, size.0 as _, size.1 as _);
                scaled.as_ptr()
            }
        };
        match unsafe { pb_commit(sink, data, start.elapsed().as_secs_f64() * 1000.) } {
            1 => Ok(info),
            -1 => Err("回放请求已取消".into()),
            _ => Err("回放设备已失效".into()),
        }
    }

    // A retained lane consumes only new access units. For delayed decoders,
    // feed only as many future packets as needed within this one GOP. The
    // Windows AVC decoder can hold more than six inputs before frame one.
    // Keep the compressed prefix cache bounded and validate each ordinal
    // and synthetic PTS before conversion, including delayed tail samples.
    fn advance(
        &mut self,
        db: &Archive,
        i: usize,
        c: &Clip,
        d: P,
        previous: u32,
        allow_staging: bool,
    ) -> Res<(u32, bool)> {
        let sink = self.sink.0;
        let lane = i as i64;
        let mut index = 0u32;
        let mut status = 0;
        let fallback = if allow_staging {
            self.scratch.clear();
            self.scratch
                .try_reserve_exact(c.size.0 as usize * c.size.1 as usize * 3 / 2)
                .map_err(|_| "无法分配兼容解码缓冲区")?;
            self.scratch.as_mut_ptr()
        } else {
            null_mut()
        };
        let step = |data: &[u8], ordinal, target| -> Res<i32> {
            let n = i32::try_from(data.len()).map_err(|_| "视频包过大")?;
            let status = unsafe { pb_step(sink, d, data.as_ptr(), n, ordinal, target, fallback) };
            if status == 0 {
                return Err("无法验证输出帧顺序".into());
            }
            Ok(status)
        };
        self.packets[i].stream(db, lane, c, |data, last| {
            index += 1;
            if index <= previous {
                return Ok(());
            }
            status = step(data, index, if last { index } else { 0 })?;
            Ok(())
        })?;
        if index <= previous || status == 0 {
            return Err("视频段时间不连续".into());
        }
        if status == 1 {
            // One extra timestamp distinguishes hitting the bounded lookahead
            // limit from reaching the last packet, where draining is safe.
            let limit = if c.hevc { 4usize } else { 16 };
            let mut following = Vec::with_capacity(limit + 1);
            let mut ended = false;
            db.db.query(
                "SELECT t,g,w,h,hv FROM frames WHERE m=? AND t>? ORDER BY t LIMIT ?",
                &[lane, c.t, (limit + 1) as i64],
                |row| {
                    ended |= row.n(1) != c.key;
                    if !ended {
                        if row.n(2) != i64::from(c.size.0)
                            || row.n(3) != i64::from(c.size.1)
                            || row.n(4) != i64::from(c.hevc)
                        {
                            return Err("预读画面参数不一致".into());
                        }
                        following.push(row.n(0));
                    }
                    Ok(())
                },
            )?;
            for (n, at) in following.iter().take(limit).enumerate() {
                let next = Clip { t: *at, ..*c };
                let mut seen = 0;
                self.packets[i].stream(db, lane, &next, |data, last| {
                    seen += 1;
                    if last {
                        if seen != index + n as u32 + 1 {
                            return Err("预读帧序号不连续".into());
                        }
                        status = step(data, seen, index)?;
                    }
                    Ok(())
                })?;
                if status != 1 {
                    break;
                }
            }
            if status == 1 {
                if following.len() > limit {
                    return Err("视频解码器延迟过大".into());
                }
                status = step(&[], 0, index)?;
                if status == 1 {
                    return Err("缺少目标画面".into());
                }
            }
        }
        Ok((index, status == 2))
    }
    fn seek(&mut self, db: &Archive, lane: i64, c: &Clip, decoder: P) -> Res<(String, bool)> {
        let sink = self.sink.0;
        let (w, h) = c.size;
        let mut info = [0; 1024];
        let mut direct = None;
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
            if last {
                direct = Some(status == 2);
            }
            Ok(())
        })?;
        Ok((msg(&info), direct.ok_or("视频段没有目标帧")?))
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
fn convert_420(src: &[u8], dst: &mut Vec<u8>, w: i32, h: i32) -> Res<()> {
    extern "C" {
        fn pb_bgra(src: *const u8, dst: *mut u8, w: i32, h: i32);
    }
    if !(2..=8192).contains(&w)
        || !(2..=8192).contains(&h)
        || (w | h) & 1 != 0
        || w * h > 1920 * 1200
        || src.len() != (w * h * 3 / 2) as usize
    {
        return Err("NV12 画面尺寸无效".into());
    }
    let len = (w * h * 4) as usize;
    dst.clear();
    dst.try_reserve_exact(len)
        .map_err(|_| "无法分配兼容转换缓冲区")?;
    // SAFETY: checked packed NV12 input and capacity for every BGRA byte.
    unsafe {
        pb_bgra(src.as_ptr(), dst.as_mut_ptr(), w, h);
        dst.set_len(len);
    }
    Ok(())
}
#[test]
fn fallback_bgra_is_exact_even_at_unaligned_widths() {
    let mut seed = 734141u32;
    let mut dst = Vec::new();
    for (w, h) in [
        (2, 2),
        (6, 4),
        (8, 8),
        (14, 6),
        (16, 10),
        (18, 12),
        (34, 32),
        (1920, 1080),
        (128, 96),
    ] {
        let input = (0..w * h * 3 / 2)
            .map(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                (seed >> 24) as u8
            })
            .collect::<Vec<_>>();
        convert_420(&input, &mut dst, w, h).unwrap();
        assert!(
            dst == resample(&input, w as _, h as _, w as _, h as _),
            "incorrect BGRA at {w}x{h}"
        );
    }
    assert!(convert_420(&[0; 6], &mut dst, 3, 2).is_err());
    assert!(convert_420(&[0; 5], &mut dst, 2, 2).is_err());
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
    fn retry_only_after_a_new_group_and_at_bounded_intervals() {
        let mut r = RetryWindow::default();
        let mut c = Clip {
            key: 1,
            t: 1,
            size: (1920, 1080),
            hevc: false,
        };
        for delay in [0, 1, 3, 7, 7, 7] {
            assert!(!r.suppress(&c));
            r.fail(&c);
            for _ in 0..=delay {
                assert!(r.suppress(&c));
                c.t += 2000;
                assert!(r.suppress(&c));
                c.key = c.t;
            }
        }
        r.fail(&c);
        c.hevc = true;
        assert!(!r.suppress(&c));
        c.hevc = false;
        assert!(!r.suppress(&c));
    }

    #[test]
    fn fast_idr_requires_recent_direct_position_and_compatible_format() {
        for hevc in [false, true] {
            let mut prev = Position {
                key: 1,
                at: 4001,
                size: (1920, 1080),
                hevc,
                ordinal: 3,
                staged: false,
            };
            let mut c = Clip {
                key: 1,
                t: 6001,
                size: prev.size,
                hevc,
            };
            assert_eq!(prev.ordered_from(&c, false), Some(3));
            c.key = 6001;
            assert_eq!(prev.ordered_from(&c, false), None);
            assert_eq!(prev.ordered_from(&c, true), Some(0));
            c.t = 12001;
            assert_eq!(prev.ordered_from(&c, true), Some(0));
            c.t += 1;
            assert_eq!(prev.ordered_from(&c, true), None);
            c.t = 1;
            assert_eq!(prev.ordered_from(&c, true), None);
            c.t = 6001;
            c.hevc = !hevc;
            assert_eq!(prev.ordered_from(&c, true), None);
            c.hevc = hevc;
            c.size = (3840, 2160);
            assert_eq!(prev.ordered_from(&c, true), None);
            prev.size = c.size;
            assert_eq!(prev.ordered_from(&c, true), None);
        }
    }

    #[test]
    fn replay_dimensions_and_software_thumbnail_are_bounded() {
        assert_eq!(std::mem::size_of::<ReplayStats>(), 112);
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
            fn pb_test_texture(lease: P) -> P;
            fn pb_test_unpin(lease: P);
            fn pb_test_texture_stats(out: *mut u64);
            fn pb_test_clear();
            fn pb_test_prune();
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
        if let Err(err) = playback.ensure_decoder(0, &left) {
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
        let dec = playback.tracks[0].decoder.as_ref().unwrap().handle.0;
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
        struct Pinned {
            texture: Texture,
            _lease: Handle,
        }
        impl Pinned {
            fn pixels(&self, size: Size) -> Res<Vec<u8>> {
                self.texture.pixels(size)
            }
        }
        let pin = |lane, t| {
            let lease = unsafe { pb_test_pin(lane, t, 0) };
            assert!(!lease.is_null());
            Pinned {
                texture: Texture(Handle(unsafe { pb_test_texture(lease) }, texture_free)),
                _lease: Handle(lease, pb_test_unpin),
            }
        };
        let texture_stats = || {
            let mut result = [0; 3];
            unsafe { pb_test_texture_stats(result.as_mut_ptr()) };
            result
        };
        let l = pin(0, 2001);
        let r = pin(1, 1);
        let stats = replay_stats();
        assert_eq!(stats.direct + stats.staged, 3);
        assert_eq!(stats.hits, 1);
        assert_eq!(stats.bytes, 3 * 128 * 96 * 4);
        assert_eq!(stats.cancelled, 2);
        assert!(stats.first_decoder_ms > 0. && stats.submitted == 5);
        unsafe {
            pb_test_prune();
        }
        assert_eq!(replay_stats().bytes, 2 * 128 * 96 * 4);
        assert!(playback
            .frame(&a, 0, &left, true, 91, Instant::now())
            .is_err());
        // Hold two UI leases throughout repeated LRU turnover. New pictures
        // are deliberately unlike the retained pair. Exercise the same
        // destination on a cancelled write, then clear all cache ownership.
        let originals = [l.pixels((128, 96)).unwrap(), r.pixels((128, 96)).unwrap()];
        let [created, reused, _] = texture_stats();
        let sink = playback.sink.0;
        for n in 0..64 {
            let lane = (n % 2) as i32;
            let id = 100 + n;
            let t = 5000 + n;
            let solid = vec![200 + (n % 50) as u8; 128 * 96 * 4];
            unsafe {
                pb_test_expect(lane, id);
                assert_eq!(pb_begin(sink, lane, t, id, 0, 128, 96, 128, 96), 1);
                assert_eq!(pb_commit(sink, solid.as_ptr(), 0.), 1);
            }
            assert_eq!(pin(lane, t).pixels((128, 96)).unwrap(), solid);
            let stats = replay_stats();
            assert!(stats.bytes <= stats.budget);
        }
        let [allocations, reuse_count, peak] = texture_stats();
        assert!(allocations - created <= 32 && reuse_count - reused >= 32);
        assert_eq!(allocations - created + reuse_count - reused, 64);
        assert!(peak <= 32 * 128 * 96 * 4);
        unsafe {
            pb_test_expect(0, 200);
            assert_eq!(pb_begin(sink, 0, 8000, 200, 0, 128, 96, 128, 96), 1);
            pb_test_expect(0, 201);
            assert_eq!(pb_commit(sink, originals[0].as_ptr(), 0.), -1);
            pb_cancel(sink);
            assert!(pb_test_pin(0, 8000, 0).is_null());
        }
        unsafe {
            pb_test_clear();
        }
        assert_eq!(replay_stats().bytes, 0);
        assert!(unsafe { pb_test_pin(0, 2001, 0) }.is_null());
        let left = l.pixels((128, 96)).unwrap();
        let right = r.pixels((128, 96)).unwrap();
        assert_eq!(left, originals[0]);
        assert_eq!(right, originals[1]);
        assert!(left[0] > 180 && left[4 * 18] < 45);
        assert!((100..=150).contains(&right[0]));

        // Compare every BGRA pixel of both interleaved streams against a
        // conventional seek, on the same Windows MFT and output device.
        let mut b = Archive::open(std::path::Path::new(":memory:")).unwrap();
        let name = b.label("Synthetic 1080p".into(), String::new).unwrap();
        let size = (1920, 1080);
        for m in 0..2 {
            for (n, data) in crate::resident::stress_packets(m)
                .unwrap()
                .iter()
                .enumerate()
            {
                let t = 1 + n as i64 * 2000;
                b.store(
                    &Sample {
                        m: m as _,
                        t,
                        until: t + 2000,
                        app: name,
                        size,
                        hevc: false,
                    },
                    1,
                    None,
                    data,
                )
                .unwrap();
            }
        }
        let fingerprint = |pixels: &[u8]| {
            pixels.chunks_exact(8).fold(0u64, |hash, word| {
                hash.rotate_left(13).wrapping_mul(0x1_0000_01b3)
                    ^ u64::from_le_bytes(word.try_into().unwrap())
            })
        };
        let mut reference = Vec::new();
        for ordered in [false, true] {
            unsafe {
                pb_test_clear();
                pb_test_expect(0, 31);
                pb_test_expect(1, 40);
            }
            playback.exercise_seek = !ordered;
            playback.exercise_ordered = ordered;
            let before = replay_stats();
            let [_, before_reuse, _] = texture_stats();
            let mut count = 0;
            let mut resumed = [0; 2];
            for n in (0..13).chain([3, 1, 4, 9]) {
                for (m, id) in [(0, 31), (1, 40)] {
                    if m == 1 && n >= 11 {
                        continue;
                    }
                    let prior = replay_stats().sequential;
                    let t = 1 + n * 2000;
                    let c = b.clip(m, t).unwrap();
                    playback
                        .frame(&b, m, &c, false, id, Instant::now())
                        .unwrap();
                    let pixels = pin(m as i32, t).pixels(size).unwrap();
                    let fingerprint = fingerprint(&pixels);
                    if ordered {
                        assert_eq!(
                            fingerprint, reference[count],
                            "wrong frame on lane {m} at {t}"
                        );
                    } else {
                        reference.push(fingerprint);
                    }
                    let s = replay_stats();
                    assert!(s.bytes <= s.budget && s.budget <= 96 << 20);
                    resumed[m as usize] += s.sequential - prior;
                    count += 1;
                }
            }
            let after = replay_stats();
            let [_, reused, peak] = texture_stats();
            assert!(reused > before_reuse, "no BGRA surface reuse");
            assert!(peak <= 6 * 1920 * 1080 * 4);
            if ordered {
                eprintln!(
                    "Interleaved AVC: {} continued, {} saved inputs, {} retries, lanes {:?}, {count} matched frames",
                    after.sequential, after.avoided, after.retries, resumed
                );
                // A safe seek alone can never pass the continuation gate.
                assert_eq!(count, 32);
                assert!(
                    resumed.iter().all(|&n| n > 0),
                    "continuation missing: {resumed:?}"
                );
                assert!(after.avoided > before.avoided, "no inputs saved");
                assert_eq!(after.retries, before.retries, "unexpected fallback");
            } else {
                assert_eq!(after.sequential, before.sequential);
            }
        }
        // Simulate a lost reference on the first lane: the I picture was
        // drained, but a stale position claims the decoder still holds it.
        // Re-seek this target exactly, do not probe the same GOP again, then
        // verify continuation resumes across the next IDR of identical format.
        unsafe {
            pb_test_clear();
            pb_test_expect(0, 31);
            pb_test_expect(1, 40);
        }
        let before = replay_stats();
        let key = 30_001;
        for (n, data) in crate::resident::stress_packets(0)
            .unwrap()
            .iter()
            .enumerate()
        {
            let t = key + n as i64 * 2000;
            b.store(
                &Sample {
                    m: 0,
                    t,
                    until: t + 2000,
                    app: name,
                    size,
                    hevc: false,
                },
                key,
                None,
                data,
            )
            .unwrap();
        }
        for base in [1, key] {
            for n in 0..4 {
                if base == 1 && n == 1 {
                    playback.tracks[0].previous.as_mut().unwrap().ordinal = 1;
                }
                let t = base + n * 2000;
                playback
                    .frame(&b, 0, &b.clip(0, t).unwrap(), false, 31, Instant::now())
                    .unwrap();
                assert_eq!(
                    fingerprint(&pin(0, t).pixels(size).unwrap()),
                    reference[2 * n as usize]
                );
            }
            let stats = replay_stats();
            assert_eq!(stats.retries - before.retries, 1);
            assert_eq!(stats.sequential > before.sequential, base == key);
        }
        eprintln!("AVC fault: one fallback, next IDR resumed, 8 matched frames");
        // Four short groups per lane including a single-IDR group. Skip the
        // second group's first picture on one display, then simulate a stale
        // ordered decoder at the third boundary. No other lane may be reset.
        unsafe {
            pb_test_clear();
            pb_test_expect(0, 31);
            pb_test_expect(1, 40);
        }
        let before = replay_stats();
        let start = 60_001;
        let ordinals = [0, 1, 0, 1, 2, 0, 0, 1];
        for m in 0..2 {
            let packets = crate::resident::stress_packets(m).unwrap();
            for (step, n) in ordinals.iter().copied().enumerate() {
                let t = start + step as i64 * 2000;
                b.store(
                    &Sample {
                        m: m as i64,
                        t,
                        until: t + 2000,
                        app: name,
                        size,
                        hevc: false,
                    },
                    t - n as i64 * 2000,
                    None,
                    packets[n],
                )
                .unwrap();
            }
        }
        for (step, n) in ordinals.into_iter().enumerate() {
            let t = start + step as i64 * 2000;
            for (m, id) in [(0usize, 31), (1, 40)] {
                if m == 1 && step == 2 {
                    continue;
                }
                let fault = m == 0 && step == 5;
                if fault {
                    // Claim a flushed stream while the MFT still has an
                    // active sequence. The ordinal check must reject it.
                    playback.tracks[m].previous.as_mut().unwrap().ordinal = 0;
                }
                let c = b.clip(m as i64, t).unwrap();
                playback
                    .frame_fast(&b, m as i64, &c, id, Instant::now())
                    .unwrap();
                let current = playback.tracks[m].previous.unwrap();
                assert_eq!(current.key, c.key);
                assert_eq!(
                    current.ordinal,
                    if step == 0 || fault { 0 } else { n as u32 + 1 },
                    "lane {m} step {step}"
                );
                assert_eq!(
                    fingerprint(&pin(m as i32, t).pixels(size).unwrap()),
                    reference[2 * n + m],
                    "fast timestamp mismatch on lane {m} step {step}"
                );
            }
        }
        let after = replay_stats();
        assert_eq!(after.retries - before.retries, 1);
        assert_eq!(after.sequential - before.sequential, 5);
        eprintln!("Fast AVC: 15 matched pictures, 1 isolated retry, both lanes recovered");
        // Force system-memory output without any test override for ordering,
        // even on a host that normally returns DXGI surfaces. Compare each
        // presented BGRA surface to an independent seek from the actual IDR.
        unsafe {
            pb_test_clear();
            pb_test_expect(0, 31);
        }
        playback.exercise_ordered = false;
        playback.tracks = Default::default();
        playback.tracks[0].decoder = Some(Decoder::on_device(null_mut(), size, false).unwrap());
        let mut control = Decoder::on_device(null_mut(), size, false).unwrap();
        let before = replay_stats();
        for n in 0..7 {
            let t = 1 + 2000 * n;
            let c = b.clip(0, t).unwrap();
            if n == 6 {
                playback
                    .frame(&b, 0, &c, false, 31, Instant::now())
                    .unwrap();
                assert!(playback.tracks[0].previous.is_none());
            } else {
                playback.frame_fast(&b, 0, &c, 31, Instant::now()).unwrap();
                let p = playback.tracks[0].previous.unwrap();
                assert!(p.staged);
                assert_eq!(p.ordinal, if n == 0 { 0 } else { n as u32 + 1 });
            }
            assert_eq!(
                fingerprint(&pin(0, t).pixels(size).unwrap()),
                fingerprint(&control.read(&b, 0, &c).unwrap()),
                "software picture mismatch at {n}"
            );
        }
        let after = replay_stats();
        assert_eq!(after.staged - before.staged, 7);
        assert_eq!(after.direct, before.direct);
        assert_eq!(after.sequential - before.sequential, 4);
        assert_eq!(after.retries, before.retries);
        eprintln!("Fast CPU AVC: 7 matched pictures, 4 continuations, 0 direct, 0 retries");
        // The same timestamp in another archive cannot reuse this device's
        // retained frame or the previous decrypted packet prefix.
        show(&mut playback, 0, &a.clip(0, 1).unwrap(), false, 31);
        assert_eq!(replay_stats().bytes, 128 * 96 * 4);
        assert!(pin(0, 1).pixels((128, 96)).unwrap()[0] < 45);
        b.db.exec("UPDATE frames SET payload=x'00' WHERE m=1 AND t=2001", &[])
            .unwrap();
        assert!(playback
            .frame(&b, 1, &b.clip(1, 2001).unwrap(), false, 40, Instant::now())
            .is_err());
        assert!(unsafe { pb_test_pin(1, 2001, 0) }.is_null());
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
