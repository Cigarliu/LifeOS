//! Immutable replay surfaces. The history worker owns the decoder, the UI
//! owns the protected device, and each outstanding picture holds an Arc.
use crate::decode::{dec_step, dec_surface};
use std::{
    ffi::c_void,
    mem::ManuallyDrop,
    ptr,
    sync::{
        atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering::SeqCst},
        Arc, LazyLock, Mutex, MutexGuard,
    },
};
use windows::{
    core::{w, Interface, Result, HRESULT, PSTR, PWSTR},
    Win32::{
        Foundation::*,
        Graphics::{
            Direct3D10::ID3D10Multithread,
            Direct3D11::*,
            Dxgi::{Common::*, *},
            Imaging::*,
        },
        Media::MediaFoundation::{MFShutdown, MFStartup, MFSTARTUP_FULL, MF_VERSION},
        Security::Cryptography::{
            CryptBinaryToStringA, CRYPT_STRING, CRYPT_STRING_BASE64, CRYPT_STRING_NOCRLF,
        },
        System::{
            Com::{
                StructuredStorage::{CreateStreamOnHGlobal, PROPBAG2},
                *,
            },
            SystemInformation::GetTickCount64,
            Variant::VARIANT,
            WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED},
        },
    },
};
type Handle = *mut c_void;
pub type Picture = Arc<ID3D11Texture2D>;
type Size = (u32, u32);
const MAX_BUDGET: u64 = 96 << 20;
const SLOTS: usize = 32;
const VISIBLE: usize = 12;

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct Stats {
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
const _: () = assert!(size_of::<Stats>() == 112);
#[repr(C)]
#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub struct ThumbKey {
    pub lane: i32,
    pub at: i64,
}
#[derive(Default)]
struct TextureStats {
    created: u64,
    reused: u64,
    peak_bytes: u64,
}
struct Entry {
    key: ThumbKey,
    thumb: bool,
    texture: Picture,
    bytes: u64,
    used: u64,
    size: Size,
    request: i64,
}
type Cache = [Option<Entry>; SLOTS];
#[derive(Default)]
struct Presentation {
    active: Option<ID3D11Device>,
    cache: Cache,
    tick: u64,
    from_key: u64,
    stats: Stats,
    textures: TextureStats,
    visible: [ThumbKey; VISIBLE],
    count: usize,
    filtered: bool,
    pending: ThumbKey,
}
static UI: LazyLock<Mutex<Presentation>> = LazyLock::new(|| Mutex::new(Presentation::default()));
static REVISION: AtomicU64 = AtomicU64::new(0);
static LATEST: [AtomicI64; 2] = [const { AtomicI64::new(0) }; 2];
static DISCARDED: AtomicBool = AtomicBool::new(false);

fn lock() -> MutexGuard<'static, Presentation> {
    UI.lock().unwrap_or_else(|e| e.into_inner())
}
impl Presentation {
    fn on_screen(&self, key: ThumbKey) -> bool {
        !self.filtered || self.visible[..self.count].contains(&key)
    }
    fn lookup(&mut self, key: ThumbKey, thumb: bool) -> Option<&Picture> {
        let e = self
            .cache
            .iter_mut()
            .flatten()
            .find(|e| e.key == key && e.thumb == thumb)?;
        self.tick += 1;
        e.used = self.tick;
        Some(&e.texture)
    }
}

// Retired pictures and device references must be released outside the lock.
fn invalidate(replace: bool, mut device: Option<ID3D11Device>, software: bool) {
    let _retired;
    let mut ui = lock();
    REVISION.fetch_add(1, SeqCst);
    for id in &LATEST {
        id.store(0, SeqCst);
    }
    ui.count = 0;
    ui.filtered = false;
    DISCARDED.store(true, SeqCst);
    _retired = std::mem::take(&mut ui.cache);
    ui.stats.bytes = 0;
    if replace {
        std::mem::swap(&mut ui.active, &mut device);
        ui.stats = Stats {
            warps: software as u64,
            budget: MAX_BUDGET,
            ..Default::default()
        };
        ui.textures = TextureStats::default();
        ui.from_key = 0;
    }
}

#[no_mangle]
pub unsafe extern "C" fn pb_ui_attach(raw: Handle) -> bool {
    let Some(d) = ID3D11Device::from_raw_borrowed(&raw) else {
        return false;
    };
    if d.GetCreationFlags() & D3D11_CREATE_DEVICE_SINGLETHREADED.0 != 0 {
        return false;
    }
    let Ok(ctx) = d.GetImmediateContext() else {
        return false;
    };
    let Ok(mt) = ctx.cast::<ID3D10Multithread>().or_else(|_| d.cast()) else {
        return false;
    };
    let _ = mt.SetMultithreadProtected(true);
    if !mt.GetMultithreadProtected().as_bool() {
        return false;
    }
    let software = d
        .cast::<IDXGIDevice>()
        .and_then(|dx| dx.GetAdapter())
        .and_then(|a| a.cast::<IDXGIAdapter1>())
        .and_then(|a| a.GetDesc1())
        .is_ok_and(|desc| desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0);
    invalidate(true, Some(d.clone()), software);
    true
}
#[no_mangle]
pub unsafe extern "C" fn pb_ui_detach() {
    invalidate(true, None, false);
}
#[no_mangle]
pub unsafe extern "C" fn pb_ui_clear() {
    invalidate(false, None, false);
}
#[no_mangle]
pub unsafe extern "C" fn pb_ui_expect(lane: i32, id: i64) {
    if let Some(latest) = LATEST.get(lane as usize) {
        latest.store(id, SeqCst);
    }
}
#[no_mangle]
pub unsafe extern "C" fn pb_ui_prune(keys: *const ThumbKey, n: usize) {
    let mut retired: Cache = Default::default();
    let mut ui = lock();
    ui.filtered = true;
    ui.count = if keys.is_null() { 0 } else { n.min(VISIBLE) };
    if ui.count > 0 {
        ptr::copy_nonoverlapping(keys, ui.visible.as_mut_ptr(), ui.count);
    }
    if !ui.on_screen(ui.pending) {
        DISCARDED.store(true, SeqCst);
    }
    for (i, slot) in retired.iter_mut().enumerate() {
        if let Some(e) = &ui.cache[i] {
            if e.thumb && !ui.on_screen(e.key) {
                ui.stats.bytes -= e.bytes;
                *slot = ui.cache[i].take();
            }
        }
    }
}
/// Keep this lease through the last draw. Cloning only the COM handle would
/// let the cache reuse a destination that a presentation still references.
pub fn picture(lane: i32, at: i64, thumb: bool) -> Option<Picture> {
    lock().lookup(ThumbKey { lane, at }, thumb).cloned()
}

#[no_mangle]
pub unsafe extern "C" fn pb_ui_get(lane: i32, at: i64, thumb: bool) -> Handle {
    picture(lane, at, thumb).map_or(ptr::null_mut(), |p| Arc::into_raw(p).cast_mut().cast())
}

struct Blitter {
    output: Option<Picture>,
    processor: Option<ID3D11VideoProcessor>,
    formats: Option<ID3D11VideoProcessorEnumerator>,
    vctx: Option<ID3D11VideoContext>,
    video: Option<ID3D11VideoDevice>,
    context: ID3D11DeviceContext,
    device: ID3D11Device,
    coded: Size,
    size: Size,
    out: Size,
}
impl Blitter {
    unsafe fn new(device: ID3D11Device) -> Result<Self> {
        let context = device.GetImmediateContext()?;
        Ok(Self {
            output: None,
            processor: None,
            formats: None,
            vctx: context.cast().ok(),
            video: device.cast().ok(),
            context,
            device,
            coded: (0, 0),
            size: (0, 0),
            out: (0, 0),
        })
    }
    unsafe fn texture(&self, staging: bool, shader: bool) -> Result<ID3D11Texture2D> {
        let mut desc = D3D11_TEXTURE2D_DESC {
            Width: self.out.0,
            Height: self.out.1,
            ArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            ..Default::default()
        };
        if staging {
            desc.Usage = D3D11_USAGE_STAGING;
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as _;
        } else {
            desc.BindFlags = D3D11_BIND_RENDER_TARGET.0 as _;
            if shader {
                desc.BindFlags |= D3D11_BIND_SHADER_RESOURCE.0 as u32;
            }
        }
        let mut texture = None;
        self.device
            .CreateTexture2D(&desc, None, Some(&mut texture))?;
        texture.ok_or_else(|| E_FAIL.into())
    }

    unsafe fn blit(
        &mut self,
        input: &ID3D11Texture2D,
        index: u32,
        crop: Option<RECT>,
    ) -> Result<()> {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        input.GetDesc(&mut desc);
        let video = self.video.as_ref().ok_or(E_NOINTERFACE)?;
        let ctx = self.vctx.as_ref().ok_or(E_NOINTERFACE)?;
        if desc.MipLevels == 0 || index / desc.MipLevels >= desc.ArraySize {
            return Err(E_NOINTERFACE.into());
        }
        if self.coded != (desc.Width, desc.Height) || self.processor.is_none() {
            self.coded = (desc.Width, desc.Height);
            self.formats = None;
            self.processor = None;
            let rate = DXGI_RATIONAL {
                Numerator: 30,
                Denominator: 1,
            };
            let content = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
                InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
                InputWidth: desc.Width,
                InputHeight: desc.Height,
                OutputWidth: self.out.0,
                OutputHeight: self.out.1,
                InputFrameRate: rate,
                OutputFrameRate: rate,
                Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
            };
            let formats = self
                .formats
                .insert(video.CreateVideoProcessorEnumerator(&content)?);
            let p = self
                .processor
                .insert(video.CreateVideoProcessor(&*formats, 0)?);
            let rect = |(w, h): Size| RECT {
                left: 0,
                top: 0,
                right: w as _,
                bottom: h as _,
            };
            let src = crop.unwrap_or_else(|| rect(self.size));
            let dst = rect(self.out);
            ctx.VideoProcessorSetStreamSourceRect(&*p, 0, true, Some(&src));
            ctx.VideoProcessorSetStreamDestRect(&*p, 0, true, Some(&dst));
            ctx.VideoProcessorSetOutputTargetRect(&*p, true, Some(&dst));
            ctx.VideoProcessorSetStreamFrameFormat(&*p, 0, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE);
            // YCbCr_Matrix=0 (BT.601), Nominal_Range occupies bits 4..5.
            ctx.VideoProcessorSetStreamColorSpace(
                &*p,
                0,
                &D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: 1 << 4 },
            );
            ctx.VideoProcessorSetOutputColorSpace(
                &*p,
                &D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: 2 << 4 },
            );
        }
        let formats = self.formats.as_ref().ok_or(E_FAIL)?;
        let p = self.processor.as_ref().ok_or(E_FAIL)?;
        let i = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
            ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                Texture2D: D3D11_TEX2D_VPIV {
                    ArraySlice: index / desc.MipLevels,
                    MipSlice: index % desc.MipLevels,
                },
            },
            ..Default::default()
        };
        let mut src = None;
        video.CreateVideoProcessorInputView(input, formats, &i, Some(&mut src))?;
        let o = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
            ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        let mut dst = None;
        video.CreateVideoProcessorOutputView(
            self.output.as_deref().ok_or(E_FAIL)?,
            formats,
            &o,
            Some(&mut dst),
        )?;
        let dst = dst.ok_or(E_FAIL)?;
        let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
            Enable: true.into(),
            pInputSurface: ManuallyDrop::new(src),
            ..Default::default()
        };
        let result = ctx.VideoProcessorBlt(p, &dst, 0, std::slice::from_ref(&stream));
        ManuallyDrop::drop(&mut stream.pInputSurface);
        result
    }
}

// Dropped after the blitter and adapter so no worker COM references survive.
struct Session;
impl Drop for Session {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
            RoUninitialize();
        }
    }
}
struct Worker {
    gfx: Blitter,
    adapter: Option<IDXGIAdapter3>,
    _session: Session,
    full: [u64; 2],
    last_query: u64,
    headroom: u64,
    cache_limit: u64,
    budget_known: bool,
    dual: bool,
    epoch: u64,
    key: ThumbKey,
    id: i64,
    thumb: bool,
    direct: bool,
    conversion: HRESULT,
}
impl Worker {
    fn bound(&self, ui: &Presentation) -> bool {
        ui.active.as_ref() == Some(&self.gfx.device)
    }
    fn valid(&self) -> bool {
        self.epoch == REVISION.load(SeqCst)
            && if self.thumb {
                !DISCARDED.load(SeqCst)
            } else {
                LATEST[self.key.lane as usize].load(SeqCst) == self.id
            }
    }
    unsafe fn limits(&mut self, cost: u64) {
        // DXGI memory queries run only on the worker, outside the UI lock.
        let now = GetTickCount64();
        if let Some(a) = &self.adapter {
            if self.last_query == 0 || now - self.last_query >= 1000 {
                self.last_query = now;
                let mut mem = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
                self.budget_known = a
                    .QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut mem)
                    .is_ok()
                    && mem.Budget != 0;
                self.headroom = mem.Budget.saturating_sub(mem.CurrentUsage);
            }
        }
        if !self.thumb {
            self.full[self.key.lane as usize] = cost;
        }
        let limit = budget(self.full, cost, self.budget_known.then_some(self.headroom));
        let ui = lock();
        if self.bound(&ui) {
            self.cache_limit = limit;
            self.dual = self.budget_known && self.headroom >= 128 << 20 && ui.stats.warps == 0;
        }
    }

    // Reserve before decoding. Reuse only unpinned full-size destinations.
    // Other-lane results may still be queued on the UI. Never recycle them
    // or thumbnails that could be referenced by an open compositor batch.
    fn reserve(&mut self, cost: u64) -> bool {
        let mut retired: Cache = Default::default();
        let mut ui = lock();
        if !self.bound(&ui) || !self.valid() {
            return false;
        }
        ui.stats.budget = self.cache_limit;
        while ui.stats.bytes + cost > self.cache_limit || ui.cache.iter().all(Option::is_some) {
            let entries = ui
                .cache
                .iter()
                .enumerate()
                .filter_map(|(i, e)| e.as_ref().map(|e| (i, e)));
            let oldest = entries.clone().min_by_key(|(_, e)| e.used).map(|(i, _)| i);
            let reuse = entries
                .filter(|(_, e)| {
                    !self.thumb
                        && self.gfx.output.is_none()
                        && !e.thumb
                        && e.size == self.gfx.out
                        && Arc::strong_count(&e.texture) == 1
                        && (e.key.lane == self.key.lane
                            || e.request != LATEST[e.key.lane as usize].load(SeqCst))
                })
                .min_by_key(|(_, e)| e.used)
                .map(|(i, _)| i);
            let Some(i) = reuse.or(oldest) else {
                return false;
            };
            let Some(e) = ui.cache[i].take() else {
                return false;
            };
            ui.stats.bytes -= e.bytes;
            if reuse.is_some() {
                self.gfx.output = Some(e.texture);
                ui.textures.reused += 1;
            } else {
                retired[i] = Some(e);
            }
        }
        true
    }
}

fn budget(full: [u64; 2], cost: u64, headroom: Option<u64>) -> u64 {
    let pair = full[0] + full[1];
    let mut limit = (pair * 3).clamp(24 << 20, MAX_BUDGET);
    if let Some(bytes) = headroom {
        limit = limit.min(pair.max(bytes / 8));
    }
    cost.max(limit)
}

unsafe extern "C" fn convert(sink: Handle, input: Handle, index: u32) -> i32 {
    let w = &mut *sink.cast::<Worker>();
    let Some(tex) = ID3D11Texture2D::from_raw_borrowed(&input) else {
        return 0;
    };
    w.conversion = w
        .gfx
        .blit(tex, index, None)
        .map_or_else(|e| e.code(), |_| S_OK);
    w.direct = w.conversion.is_ok();
    w.direct as _
}

// The inspection worker borrows an exact NV12 sample on its own device.
// Align odd native-size crops outward, then trim on readback. Scaled odd
// rectangles require the CPU area resampler for exact addressing.
struct Inspection {
    rect: [u32; 6],
    bgr: *mut u8,
    direct: bool,
}
fn crop(rect: [u32; 6], size: Size) -> Option<(RECT, Size)> {
    let [x, y, cw, ch, ow, oh] = rect;
    if ow == 0
        || oh == 0
        || ow > 2160
        || oh > 2160
        || ow > cw
        || oh > ch
        || x >= size.0
        || y >= size.1
        || cw > size.0 - x
        || ch > size.1 - y
    {
        return None;
    }
    let odd = (x | y | cw | ch) & 1 != 0;
    if odd && (ow, oh) != (cw, ch) {
        return None;
    }
    let (left, top) = (x & !1, y & !1);
    let (right, bottom) = ((x + cw).checked_add(1)? & !1, (y + ch).checked_add(1)? & !1);
    if right > size.0 || bottom > size.1 {
        return None;
    }
    let out = if odd {
        (right - left, bottom - top)
    } else {
        (ow, oh)
    };
    Some((
        RECT {
            left: left as _,
            top: top as _,
            right: right as _,
            bottom: bottom as _,
        },
        out,
    ))
}
unsafe fn inspect_texture(task: &Inspection, tex: &ID3D11Texture2D, index: u32) -> Result<bool> {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    tex.GetDesc(&mut desc);
    let Some((src, size)) = crop(task.rect, (desc.Width, desc.Height)) else {
        return Ok(false);
    };
    let [x, y, _, _, ow, oh] = task.rect;
    let mut gfx = Blitter::new(tex.GetDevice()?)?;
    if gfx.video.is_none() || gfx.vctx.is_none() {
        return Ok(false);
    }
    gfx.out = size;
    gfx.output = Some(Arc::new(gfx.texture(false, false)?));
    gfx.blit(tex, index, Some(src))?;
    let staging = gfx.texture(true, false)?;
    gfx.context
        .CopyResource(&staging, gfx.output.as_deref().ok_or(E_FAIL)?);
    let mut map = D3D11_MAPPED_SUBRESOURCE::default();
    gfx.context
        .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
    let valid = !map.pData.is_null() && map.RowPitch >= size.0 * 4;
    if valid {
        let mut dst = task.bgr;
        for row in 0..oh {
            let off = (row + y - src.top as u32) as usize * map.RowPitch as usize
                + (x - src.left as u32) as usize * 4;
            let p = map.pData.cast::<u8>().add(off);
            for col in 0..ow as usize {
                ptr::copy_nonoverlapping(p.add(4 * col), dst, 3);
                dst = dst.add(3);
            }
        }
    }
    gfx.context.Unmap(&staging, 0);
    Ok(valid)
}
unsafe extern "C" fn inspect(sink: Handle, input: Handle, index: u32) -> i32 {
    let task = &mut *sink.cast::<Inspection>();
    let Some(tex) = ID3D11Texture2D::from_raw_borrowed(&input) else {
        return 0;
    };
    task.direct = inspect_texture(task, tex, index).unwrap_or(false);
    task.direct as _
}
#[no_mangle]
pub unsafe extern "C" fn pb_inspect(
    decoder: Handle,
    data: *const u8,
    n: i32,
    fallback: *mut u8,
    err: *mut u8,
    cap: i32,
    rect: *const u32,
    bgr: *mut u8,
) -> i32 {
    if rect.is_null() || bgr.is_null() {
        return 0;
    }
    let mut task = Inspection {
        rect: *rect.cast::<[u32; 6]>(),
        bgr,
        direct: false,
    };
    if dec_surface(
        decoder,
        data,
        n,
        fallback,
        err,
        cap,
        ptr::from_mut(&mut task).cast(),
        Some(inspect),
    ) == 0
    {
        return 0;
    }
    if task.direct {
        2
    } else {
        1
    }
}

#[no_mangle]
pub unsafe extern "C" fn pb_open(out: *mut Handle) -> Handle {
    if out.is_null() {
        return ptr::null_mut();
    }
    let Some(device) = lock().active.clone() else {
        return ptr::null_mut();
    };
    if RoInitialize(RO_INIT_MULTITHREADED).is_err() {
        return ptr::null_mut();
    }
    if MFStartup(MF_VERSION, MFSTARTUP_FULL).is_err() {
        drop(device);
        RoUninitialize();
        return ptr::null_mut();
    }
    let session = Session;
    let Ok(gfx) = Blitter::new(device) else {
        return ptr::null_mut();
    };
    let adapter = gfx
        .device
        .cast::<IDXGIDevice>()
        .and_then(|dx| dx.GetAdapter())
        .and_then(|a| a.cast())
        .ok();
    *out = gfx.device.as_raw();
    Box::into_raw(Box::new(Worker {
        gfx,
        adapter,
        _session: session,
        full: [0; 2],
        last_query: 0,
        headroom: 0,
        cache_limit: MAX_BUDGET,
        budget_known: false,
        dual: false,
        epoch: 0,
        key: ThumbKey::default(),
        id: 0,
        thumb: false,
        direct: false,
        conversion: S_OK,
    }))
    .cast()
}
#[no_mangle]
pub unsafe extern "C" fn pb_close(h: Handle) {
    if !h.is_null() {
        drop(Box::from_raw(h.cast::<Worker>()));
    }
}
#[no_mangle]
pub unsafe extern "C" fn pb_bound(h: Handle) -> i32 {
    h.cast::<Worker>()
        .as_ref()
        .is_some_and(|w| w.bound(&lock())) as i32
}
#[no_mangle]
pub unsafe extern "C" fn pb_valid(h: Handle) -> i32 {
    h.cast::<Worker>().as_ref().is_some_and(Worker::valid) as i32
}
#[no_mangle]
pub unsafe extern "C" fn pb_epoch(h: Handle) -> u64 {
    h.cast::<Worker>().as_ref().map_or(0, |w| w.epoch)
}
#[no_mangle]
pub unsafe extern "C" fn pb_dual(h: Handle) -> i32 {
    h.cast::<Worker>().as_ref().is_some_and(|w| w.dual) as i32
}
#[no_mangle]
pub unsafe extern "C" fn pb_archive_changed(h: Handle) {
    let w = &*h.cast::<Worker>();
    let _retired;
    let mut ui = lock();
    if !w.bound(&ui) {
        return;
    }
    REVISION.fetch_add(1, SeqCst);
    _retired = std::mem::take(&mut ui.cache);
    ui.stats.bytes = 0;
}
#[no_mangle]
pub unsafe extern "C" fn pb_opened(h: Handle, elapsed: f64) {
    let w = &*h.cast::<Worker>();
    let mut ui = lock();
    if w.bound(&ui) && ui.stats.first_decoder_ms == 0.0 {
        ui.stats.first_decoder_ms = elapsed;
    }
}
#[no_mangle]
pub unsafe extern "C" fn pb_account(
    h: Handle,
    inputs: u64,
    baseline: u64,
    resumed: i32,
    retried: i32,
) {
    let w = &*h.cast::<Worker>();
    let mut ui = lock();
    if !w.bound(&ui) {
        return;
    }
    ui.stats.submitted += inputs;
    ui.stats.sequential += resumed as u64;
    ui.stats.retries += retried as u64;
    ui.from_key += baseline;
    ui.stats.avoided = ui.from_key.saturating_sub(ui.stats.submitted);
}
#[no_mangle]
pub unsafe extern "C" fn pb_cancel(h: Handle) {
    let w = &mut *h.cast::<Worker>();
    w.gfx.output = None;
    let mut ui = lock();
    if w.bound(&ui) && !w.valid() {
        ui.stats.cancelled += 1;
    }
}

// 2 cache hit, 1 submit packets, 0 invalid or allocation failure, -1 superseded.
#[no_mangle]
pub unsafe extern "C" fn pb_begin(
    h: Handle,
    lane: i32,
    at: i64,
    id: i64,
    thumb: i32,
    width: i32,
    height: i32,
    out_w: i32,
    out_h: i32,
) -> i32 {
    if !(0..=1).contains(&lane)
        || !(1..=8192).contains(&width)
        || !(1..=8192).contains(&height)
        || !(1..=width).contains(&out_w)
        || !(1..=height).contains(&out_h)
    {
        return 0;
    }
    let cost = out_w as u64 * out_h as u64 * 4;
    if cost > MAX_BUDGET {
        return 0;
    }
    let w = &mut *h.cast::<Worker>();
    w.gfx.output = None;
    w.key = ThumbKey { lane, at };
    w.id = id;
    w.thumb = thumb != 0;
    {
        let mut ui = lock();
        w.epoch = REVISION.load(SeqCst);
        if w.thumb {
            ui.pending = w.key;
            DISCARDED.store(!ui.on_screen(w.key), SeqCst);
        }
        if !w.bound(&ui) || !w.valid() {
            return -1;
        }
        if ui.lookup(w.key, w.thumb).is_some() {
            ui.stats.hits += 1;
            return 2;
        }
    }
    let (size, out) = ((width as u32, height as u32), (out_w as u32, out_h as u32));
    if w.gfx.size != size || w.gfx.out != out {
        w.gfx.processor = None;
    }
    w.gfx.size = size;
    w.gfx.out = out;
    w.direct = false;
    w.conversion = S_OK;
    w.limits(cost);
    if !w.reserve(cost) {
        return -1;
    }
    let create = w.gfx.output.is_none();
    if create {
        let Ok(texture) = w.gfx.texture(false, true) else {
            return 0;
        };
        w.gfx.output = Some(Arc::new(texture));
    }
    let mut ui = lock();
    if !w.bound(&ui) || w.epoch != REVISION.load(SeqCst) {
        return -1;
    }
    ui.textures.created += create as u64;
    ui.textures.peak_bytes = ui.textures.peak_bytes.max(ui.stats.bytes + cost);
    if w.valid() {
        1
    } else {
        -1
    }
}
#[no_mangle]
pub unsafe extern "C" fn pb_target(
    h: Handle,
    decoder: Handle,
    data: *const u8,
    n: i32,
    fallback: *mut u8,
    err: *mut u8,
    cap: i32,
) -> i32 {
    let w = h.cast::<Worker>();
    (*w).direct = false;
    if dec_surface(decoder, data, n, fallback, err, cap, h, Some(convert)) == 0 {
        return 0;
    }
    if (*w).direct {
        2
    } else {
        1
    }
}
#[no_mangle]
pub unsafe extern "C" fn pb_step(
    h: Handle,
    decoder: Handle,
    data: *const u8,
    n: i32,
    ordinal: u32,
    target: u32,
    fallback: *mut u8,
) -> i32 {
    let w = h.cast::<Worker>();
    if !(*w).valid() {
        return 0;
    }
    (*w).direct = false;
    let status = dec_step(
        decoder,
        data,
        n,
        ordinal,
        target,
        fallback,
        h,
        Some(convert),
    );
    if status == 2 && !(*w).direct {
        if fallback.is_null() {
            0
        } else {
            3
        }
    } else {
        status
    }
}
#[no_mangle]
pub unsafe extern "C" fn pb_commit(h: Handle, bgra: *const u8, ms: f64) -> i32 {
    let w = &mut *h.cast::<Worker>();
    let Some(texture) = w.gfx.output.as_deref() else {
        return 0;
    };
    if !w.direct && bgra.is_null() {
        return 0;
    }
    if !w.valid() {
        return -1;
    }
    if !w.direct {
        w.gfx
            .context
            .UpdateSubresource(texture, 0, None, bgra.cast(), w.gfx.out.0 * 4, 0);
    }
    if w.gfx.device.GetDeviceRemovedReason().is_err() {
        return 0;
    }
    let cost = w.gfx.out.0 as u64 * w.gfx.out.1 as u64 * 4;
    let mut ui = lock();
    if !w.valid() {
        return -1;
    }
    let Some(i) = ui.cache.iter().position(Option::is_none) else {
        return 0;
    };
    if ui.stats.bytes + cost > ui.stats.budget {
        return 0;
    }
    let Some(texture) = w.gfx.output.take() else {
        return 0;
    };
    ui.tick += 1;
    ui.cache[i] = Some(Entry {
        key: w.key,
        thumb: w.thumb,
        texture,
        bytes: cost,
        used: ui.tick,
        size: w.gfx.out,
        request: w.id,
    });
    ui.stats.bytes += cost;
    if w.direct {
        ui.stats.direct += 1;
    } else {
        ui.stats.staged += 1;
    }
    if w.conversion.is_err() {
        ui.stats.failure = w.conversion.0;
    }
    ui.stats.decode_ms = ms;
    1
}
#[no_mangle]
pub unsafe extern "C" fn pb_stats(out: *mut Stats) {
    *out = lock().stats;
}

#[no_mangle]
pub unsafe extern "C" fn pb_test_attach(d: Handle) -> i32 {
    if d.is_null() {
        pb_ui_detach();
        1
    } else {
        pb_ui_attach(d) as i32
    }
}
#[no_mangle]
pub unsafe extern "C" fn pb_test_expect(lane: i32, id: i64) {
    pb_ui_expect(lane, id);
}
#[no_mangle]
pub unsafe extern "C" fn pb_test_pin(lane: i32, at: i64, thumb: i32) -> Handle {
    pb_ui_get(lane, at, thumb != 0)
}
#[no_mangle]
pub unsafe extern "C" fn pb_test_texture(pin: Handle) -> Handle {
    pin.cast::<ID3D11Texture2D>()
        .as_ref()
        .map_or(ptr::null_mut(), |tex| tex.clone().into_raw())
}
#[no_mangle]
pub unsafe extern "C" fn pb_test_unpin(pin: Handle) {
    if !pin.is_null() {
        drop(Arc::from_raw(pin.cast::<ID3D11Texture2D>()));
    }
}
#[no_mangle]
pub unsafe extern "C" fn pb_test_texture_stats(out: *mut u64) {
    let ui = lock();
    let t = &ui.textures;
    out.cast::<[u64; 3]>()
        .write([t.created, t.reused, t.peak_bytes]);
}
#[no_mangle]
pub unsafe extern "C" fn pb_test_clear() {
    pb_ui_clear();
}
#[no_mangle]
pub unsafe extern "C" fn pb_test_prune() {
    pb_ui_prune(ptr::null(), 0);
}

// Preserve the archive's WIC JPEG icon representation. The caller supplies
// a white-backed 32px BGRA icon, never a replay frame.
unsafe fn encode_icon(bgra: *const u8, text: *mut u8, mut cap: u32) -> Result<u32> {
    let factory: IWICImagingFactory =
        CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
    let stream = CreateStreamOnHGlobal(HGLOBAL::default(), true)?;
    let jpeg = factory.CreateEncoder(&GUID_ContainerFormatJpeg, ptr::null())?;
    jpeg.Initialize(&stream, WICBitmapEncoderNoCache)?;
    let (mut frame, mut bag) = (None, None);
    jpeg.CreateNewFrame(&mut frame, &mut bag)?;
    let frame = frame.ok_or(E_FAIL)?;
    if let Some(props) = &bag {
        let options = [
            PROPBAG2 {
                pstrName: PWSTR(w!("ImageQuality").as_ptr().cast_mut()),
                ..Default::default()
            },
            PROPBAG2 {
                pstrName: PWSTR(w!("JpegYCrCbSubsampling").as_ptr().cast_mut()),
                ..Default::default()
            },
        ];
        let values = [
            VARIANT::from(0.91f32),
            VARIANT::from(WICJpegYCrCbSubsampling444.0 as u8),
        ];
        let _ = props.Write(2, options.as_ptr(), values.as_ptr());
    }
    let mut bgr = [0u8; 32 * 32 * 3];
    for i in 0..32 * 32 {
        ptr::copy_nonoverlapping(bgra.add(4 * i), bgr.as_mut_ptr().add(3 * i), 3);
    }
    let mut format = GUID_WICPixelFormat24bppBGR;
    frame.Initialize(bag.as_ref())?;
    frame.SetSize(32, 32)?;
    frame.SetPixelFormat(&mut format)?;
    if format != GUID_WICPixelFormat24bppBGR {
        return Ok(0);
    }
    frame.WritePixels(32, 96, &bgr)?;
    frame.Commit()?;
    jpeg.Commit()?;
    let mut stat = STATSTG::default();
    let mut data = [0u8; 8192];
    stream.Stat(&mut stat, STATFLAG_NONAME)?;
    if stat.cbSize == 0 || stat.cbSize > data.len() as u64 {
        return Ok(0);
    }
    stream.Seek(0, STREAM_SEEK_SET, None)?;
    let mut n = 0;
    stream
        .Read(data.as_mut_ptr().cast(), stat.cbSize as u32, Some(&mut n))
        .ok()?;
    if n != stat.cbSize as u32 {
        return Ok(0);
    }
    if !CryptBinaryToStringA(
        &data[..n as usize],
        CRYPT_STRING(CRYPT_STRING_BASE64.0 | CRYPT_STRING_NOCRLF),
        Some(PSTR(text)),
        &mut cap,
    )
    .as_bool()
    {
        return Ok(0);
    }
    Ok(cap)
}
#[no_mangle]
pub unsafe extern "C" fn pb_encode_icon(bgra: *const u8, text: *mut u8, capacity: u32) -> u32 {
    let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
    if hr.is_err() && hr != RPC_E_CHANGED_MODE {
        return 0;
    }
    let result = if bgra.is_null() || text.is_null() || capacity == 0 {
        0
    } else {
        encode_icon(bgra, text, capacity).unwrap_or(0)
    };
    if hr.is_ok() {
        CoUninitialize();
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn budget_keeps_pairs_under_pressure_and_caps_growth() {
        let mb = 1 << 20;
        assert_eq!(budget([mb, mb], mb, None), 24 * mb);
        assert_eq!(budget([16 * mb, 16 * mb], mb, Some(8 * mb)), 32 * mb);
        assert_eq!(budget([24 * mb, 24 * mb], mb, None), 96 * mb);
        assert_eq!(budget([0, 0], mb, Some(0)), mb);
        assert_eq!(budget([8 * mb, 8 * mb], mb, Some(192 * mb)), 24 * mb);
    }
    #[test]
    fn odd_native_detail_is_trimmed_but_odd_scaling_uses_cpu() {
        let src = (1920, 1088);
        let (box_, size) = crop([31, 15, 192, 95, 192, 95], src).unwrap();
        assert_eq!(
            (box_.left, box_.top, box_.right, box_.bottom),
            (30, 14, 224, 110)
        );
        assert_eq!(size, (194, 96));
        assert!(crop([31, 15, 192, 95, 96, 48], src).is_none());
        assert!(crop([1919, 0, 2, 2, 2, 2], src).is_none());
        assert_eq!(
            crop([0, 0, 1920, 1080, 640, 360], src).unwrap().1,
            (640, 360)
        );
    }
}
