//! WGC calibration is limited to a synthetic DIB owned by this process.
//! Only decisions and diagnostic counts leave the prepass. The separate
//! encoder comparison uses the authored images after capture has ended.
use crate::{
    desktop::{require, step, CaptureError, Result, STEP},
    encode::write,
    roi::{create, Decision},
    scene::{bitmap_info, Canvas},
};
use std::{
    cell::{Cell, RefCell},
    ffi::c_void,
    ptr::null_mut,
    rc::Rc,
    sync::OnceLock,
    time::{Duration, Instant},
};
use windows::{
    core::{factory, h, w, Interface, PCWSTR},
    Foundation::Metadata::ApiInformation,
    Graphics::{
        Capture::*,
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
    },
    Win32::{
        Foundation::*,
        Graphics::{
            Direct3D11::*,
            Dwm::DwmFlush,
            Dxgi::{Common::*, IDXGIDevice, DXGI_ERROR_WAS_STILL_DRAWING},
            Gdi::*,
        },
        System::{
            LibraryLoader::GetModuleHandleW,
            Threading::{Sleep, SwitchToThread},
            WinRT::{
                Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess},
                Graphics::Capture::IGraphicsCaptureItemInterop,
                RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED,
            },
        },
        UI::{HiDpi::*, WindowsAndMessaging::*},
    },
};

type Raw = *mut c_void;
const REPORT: GraphicsCaptureDirtyRegionMode = GraphicsCaptureDirtyRegionMode::ReportOnly;

fn run<T>(wgc: bool, f: impl FnOnce() -> Result<T>) -> std::result::Result<T, String> {
    let reason = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(Ok(value)) => return Ok(value),
        Ok(Err(CaptureError::Windows(hr))) => format!("Windows error 0x{:08X}", hr.0),
        Ok(Err(CaptureError::Detail(message))) => message,
        Err(_) => "Unexpected native error".to_owned(),
    };
    Err(if wgc {
        format!("{} / {reason}", STEP.get())
    } else {
        reason
    })
}

unsafe fn call<T>(wgc: bool, err: *mut u8, n: i32, failure: T, f: impl FnOnce() -> Result<T>) -> T {
    run(wgc, f).unwrap_or_else(|reason| {
        write(err, n, &reason);
        failure
    })
}

unsafe fn device(raw: Raw, w: i32, h: i32) -> Result<ID3D11Device> {
    const BAD: &str = "Invalid device or capture size";
    require((1..=8192).contains(&w) && (1..=8192).contains(&h), BAD)?;
    Ok(ID3D11Device::from_raw_borrowed(&raw).ok_or(BAD)?.clone())
}

fn bgra(w: i32, h: i32) -> D3D11_TEXTURE2D_DESC {
    D3D11_TEXTURE2D_DESC {
        Width: w as u32,
        Height: h as u32,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        ..Default::default()
    }
}

unsafe fn validate(frame: &ID3D11Texture2D, w: i32, h: i32) -> Result<()> {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    frame.GetDesc(&mut desc);
    require(
        desc.Width == w as u32
            && desc.Height == h as u32
            && desc.ArraySize == 1
            && desc.MipLevels == 1
            && desc.Format == DXGI_FORMAT_B8G8R8A8_UNORM
            && desc.SampleDesc.Count == 1,
        "Unexpected BGRA texture size or format",
    )
}

// Bound readback latency, flushing only when the first nonblocking map stalls.
unsafe fn read_map(
    c: &ID3D11DeviceContext,
    resource: &ID3D11Resource,
) -> Result<D3D11_MAPPED_SUBRESOURCE> {
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut map = D3D11_MAPPED_SUBRESOURCE::default();
    let mut attempts = 0;
    loop {
        match c.Map(
            resource,
            0,
            D3D11_MAP_READ,
            D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32,
            Some(&mut map),
        ) {
            Err(e) if e.code() == DXGI_ERROR_WAS_STILL_DRAWING => {
                if attempts == 0 {
                    c.Flush();
                }
                require(Instant::now() < deadline, "D3D11 readback timeout")?;
                attempts += 1;
                if attempts > 512 {
                    Sleep(1);
                } else {
                    let _ = SwitchToThread();
                }
            }
            status => {
                status?;
                return Ok(map);
            }
        }
    }
}

// Compare every RGB level, without hashes or image readback.
const DIFF_SHADER: &str = r#"
Texture2D<float4> currentFrame : register(t0);
Texture2D<float4> lastKept : register(t1);
RWStructuredBuffer<uint> changed : register(u0);
groupshared uint tile;
[numthreads(16,16,1)]
void main(uint3 p : SV_DispatchThreadID, uint lane : SV_GroupIndex) {
    if (lane == 0) tile = 0;
    GroupMemoryBarrierWithGroupSync();
    uint w, h;
    currentFrame.GetDimensions(w,h);
    if (p.x < w && p.y < h) {
        if (any(currentFrame.Load(int3(p.xy,0)).rgb != lastKept.Load(int3(p.xy,0)).rgb))
            InterlockedOr(tile, 1u);
    }
    GroupMemoryBarrierWithGroupSync();
    if (lane == 0 && tile != 0) InterlockedOr(changed[0], 1u);
}"#;

struct Diff {
    w: i32,
    h: i32,
    initialized: bool,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    last: ID3D11Texture2D,
    input: Option<ID3D11Texture2D>,
    a: Option<ID3D11ShaderResourceView>,
    b: ID3D11ShaderResourceView,
    gpu: Decision,
}

impl Diff {
    unsafe fn new(raw: Raw, w: i32, h: i32) -> Result<Self> {
        let d = device(raw, w, h)?;
        let context = d.GetImmediateContext()?;
        static CODE: OnceLock<Vec<u8>> = OnceLock::new();
        let gpu = Decision::new(&d, &CODE, DIFF_SHADER).map_err(CaptureError::Detail)?;
        let desc = D3D11_TEXTURE2D_DESC {
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            ..bgra(w, h)
        };
        let last = create("last frame", |p| d.CreateTexture2D(&desc, None, Some(p)))
            .map_err(CaptureError::Detail)?;
        let b = create("last frame SRV", |p| {
            d.CreateShaderResourceView(&last, None, Some(p))
        })
        .map_err(CaptureError::Detail)?;
        Ok(Self {
            w,
            h,
            initialized: false,
            device: d,
            context,
            last,
            input: None,
            a: None,
            b,
            gpu,
        })
    }

    unsafe fn test(&mut self, raw: Raw) -> Result<i32> {
        let texture =
            ID3D11Texture2D::from_raw_borrowed(&raw).ok_or("Missing GPU comparison frame")?;
        if Some(texture) != self.input.as_ref() {
            validate(texture, self.w, self.h)?;
            self.a = Some(
                create("comparison SRV", |p| {
                    self.device.CreateShaderResourceView(texture, None, Some(p))
                })
                .map_err(CaptureError::Detail)?,
            );
            self.input = Some(texture.clone());
        }
        if self.initialized {
            self.gpu.submit(
                &self.context,
                [self.a.clone(), Some(self.b.clone())],
                (self.w as u32).div_ceil(16),
                (self.h as u32).div_ceil(16),
            );
            let map = read_map(&self.context, &self.gpu.staging)?;
            let value = map.pData.cast::<u32>().as_ref().copied();
            self.context.Unmap(&self.gpu.staging, 0);
            if value.ok_or("Missing GPU comparison result")? == 0 {
                return Ok(0);
            }
        }
        self.context.CopyResource(&self.last, texture);
        self.initialized = true;
        Ok(1)
    }
}

/// # Safety
/// Pass a live D3D11 device and a writable error buffer of `n` bytes.
#[no_mangle]
pub unsafe extern "C" fn diff_new(dev: Raw, w: i32, h: i32, err: *mut u8, n: i32) -> Raw {
    call(false, err, n, null_mut(), || {
        Ok(Box::into_raw(Box::new(Diff::new(dev, w, h)?)).cast())
    })
}

/// # Safety
/// Pass an exclusive live comparison handle, a matching D3D11 texture
/// and a writable error buffer of `n` bytes.
#[no_mangle]
pub unsafe extern "C" fn diff_test(ctx: Raw, frame: Raw, err: *mut u8, n: i32) -> i32 {
    call(false, err, n, -1, || {
        ctx.cast::<Diff>()
            .as_mut()
            .ok_or("Missing GPU comparison context")?
            .test(frame)
    })
}

/// # Safety
/// Release a non-null result of [`diff_new`] exactly once.
#[no_mangle]
pub unsafe extern "C" fn diff_free(ctx: Raw) {
    if !ctx.is_null() {
        drop(Box::from_raw(ctx.cast::<Diff>()));
    }
}

// The HWND can synchronously re-enter its window procedure. Keep its data
// at a stable address and end the mutable pixel borrow before any redraw.
struct WindowData {
    bitmap: BITMAPINFO,
    pixels: RefCell<Vec<u8>>,
    painted: Cell<bool>,
    closed: Cell<bool>,
    w: i32,
    h: i32,
}

struct ProbeWindow {
    hwnd: HWND,
    dpi: DPI_AWARENESS_CONTEXT,
    data: Rc<WindowData>,
}

impl Drop for ProbeWindow {
    fn drop(&mut self) {
        unsafe {
            if !self.hwnd.is_invalid() {
                SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
                let _ = DestroyWindow(self.hwnd);
            }
            if !self.dpi.0.is_null() {
                SetThreadDpiAwarenessContext(self.dpi);
            }
        }
    }
}

impl ProbeWindow {
    unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        let mut raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
        if msg == WM_NCCREATE {
            raw = (*(lp.0 as *const CREATESTRUCTW)).lpCreateParams as isize;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw);
        }
        if let Some(data) = (raw as *const WindowData).as_ref() {
            match msg {
                WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
                WM_CLOSE => {
                    data.closed.set(true);
                    return LRESULT(0);
                }
                WM_ERASEBKGND => return LRESULT(1),
                WM_PAINT => {
                    let mut ps = PAINTSTRUCT::default();
                    let dc = BeginPaint(hwnd, &mut ps);
                    if !dc.is_invalid() {
                        if let Ok(pixels) = data.pixels.try_borrow() {
                            let n = SetDIBitsToDevice(
                                dc,
                                0,
                                0,
                                data.w as u32,
                                data.h as u32,
                                0,
                                0,
                                0,
                                data.h as u32,
                                pixels.as_ptr().cast(),
                                &data.bitmap,
                                DIB_RGB_COLORS,
                            );
                            data.painted.set(n > 0);
                        }
                    }
                    let _ = EndPaint(hwnd, &ps);
                    return LRESULT(0);
                }
                WM_NCDESTROY => {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                }
                _ => {}
            }
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }

    unsafe fn open(w: i32, h: i32, variant: i32) -> Result<Self> {
        let mut window = Self {
            hwnd: HWND::default(),
            dpi: SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2),
            data: Rc::new(WindowData {
                bitmap: bitmap_info(w, h),
                pixels: RefCell::new(vec![0; (w * h * 4) as usize]),
                painted: Cell::new(false),
                closed: Cell::new(false),
                w,
                h,
            }),
        };
        let (sw, sh) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        require(sw > 0 && sh > 0, "No primary display")?;
        let wc = WNDCLASSW {
            hInstance: GetModuleHandleW(None)?.into(),
            lpfnWndProc: Some(Self::proc),
            lpszClassName: w!("LifeOS_Bench_WGC_OwnDIB"),
            ..Default::default()
        };
        if RegisterClassW(&wc) == 0 {
            let mut found = WNDCLASSW::default();
            require(
                GetLastError() == ERROR_CLASS_ALREADY_EXISTS
                    && GetClassInfoW(Some(wc.hInstance), wc.lpszClassName, &mut found).is_ok()
                    && found
                        .lpfnWndProc
                        .is_some_and(|p| p as usize == Self::proc as *const () as usize),
                "Test window class unavailable",
            )?;
        }
        let ex = match variant {
            0 | 1 => WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            2 => WS_EX_NOACTIVATE,
            _ => WINDOW_EX_STYLE::default(),
        };
        // Keep the authored HWND size even if the virtual display is smaller.
        // Pixel verification covers the entire surface, including offscreen areas.
        step("CreateWindowExW");
        window.hwnd = CreateWindowExW(
            ex,
            wc.lpszClassName,
            w!("LifeOS - synthetic capture calibration"),
            WS_POPUP,
            0.max((sw - w) / 2),
            0.max((sh - h) / 2),
            w,
            h,
            None,
            None,
            Some(wc.hInstance),
            Some(Rc::as_ptr(&window.data).cast()),
        )
        .map_err(|_| CaptureError::from("Cannot open own test window"))?;
        let _ = ShowWindow(window.hwnd, SW_SHOWNOACTIVATE);
        let _ = UpdateWindow(window.hwnd);
        if variant != 0 {
            step("ShowWindow / message pump");
            window.pump()?;
            step("DwmFlush");
            DwmFlush()?;
            window.pump()?;
        }
        Ok(window)
    }

    unsafe fn pump(&self) -> Result<()> {
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, Some(self.hwnd), 0, 0, PM_REMOVE).as_bool() {
            if msg.message == WM_QUIT {
                PostQuitMessage(msg.wParam.0 as i32);
                self.data.closed.set(true);
                break;
            }
            DispatchMessageW(&msg);
        }
        require(
            !self.data.closed.get() && IsWindowVisible(self.hwnd).as_bool(),
            "Synthetic window closed or hidden",
        )
    }

    unsafe fn draw(&self, src: *const u8, stride: i32, present: bool, first: bool) -> Result<bool> {
        let (w, h) = (self.data.w, self.data.h);
        require(
            !src.is_null() && (4 * w..=4 * 16384).contains(&stride),
            "Invalid synthetic image stride",
        )?;
        require(!first || present, "First WGC sample must be presented")?;
        let mut bounds = RECT {
            left: w,
            top: h,
            right: 0,
            bottom: 0,
        };
        {
            let mut pixels = self.data.pixels.borrow_mut();
            for (y, dst) in pixels.chunks_exact_mut((w * 4) as usize).enumerate() {
                let row = std::slice::from_raw_parts(src.add(y * stride as usize), dst.len());
                if !first {
                    for (x, (a, b)) in row
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .zip(dst.as_chunks::<4>().0)
                        .enumerate()
                    {
                        if a[..3] == b[..3] {
                            continue;
                        }
                        bounds.left = bounds.left.min(x as i32);
                        bounds.top = bounds.top.min(y as i32);
                        bounds.right = bounds.right.max(x as i32 + 1);
                        bounds.bottom = y as i32 + 1;
                    }
                }
                if present {
                    dst.copy_from_slice(row);
                }
            }
        }
        let change = first || bounds.right > 0;
        if present {
            self.data.painted.set(false);
            if first || !change {
                bounds = RECT {
                    left: 0,
                    top: 0,
                    right: w,
                    bottom: h,
                };
            }
            require(
                RedrawWindow(
                    Some(self.hwnd),
                    Some(&bounds),
                    None,
                    RDW_INVALIDATE | RDW_UPDATENOW | RDW_NOERASE,
                )
                .as_bool()
                    && self.data.painted.get()
                    && GdiFlush().as_bool(),
                "Synthetic redraw failed",
            )?;
        } else {
            require(!change, "Authored image changed without presentation")?;
        }
        Ok(change)
    }
}

struct Apartment(bool);
impl Drop for Apartment {
    fn drop(&mut self) {
        if self.0 {
            unsafe {
                RoUninitialize();
            }
        }
    }
}
struct Protection {
    guard: ID3D11Multithread,
    prior: bool,
}
impl Drop for Protection {
    fn drop(&mut self) {
        unsafe {
            let _ = self.guard.SetMultithreadProtected(self.prior);
        }
    }
}
struct Session(GraphicsCaptureSession);
struct Pool(Direct3D11CaptureFramePool);
impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.0.Close();
    }
}
impl Drop for Pool {
    fn drop(&mut self) {
        let _ = self.0.Close();
    }
}

#[derive(Default)]
struct Counters {
    frames: u32,
    regions: u32,
    dirty: u32,
    ms: u128,
    partial: u32,
    full: u32,
}

#[derive(Default)]
struct Mismatch {
    x: i32,
    y: i32,
    count: u32,
    max_error: u8,
}

struct Capture {
    _session: Session,
    pool: Pool,
    _item: GraphicsCaptureItem,
    _device: IDirect3DDevice,
    staging: ID3D11Texture2D,
    context: ID3D11DeviceContext,
    _sync: Protection,
    window: ProbeWindow,
    first: bool,
    mismatch: Mismatch,
    _apartment: Apartment,
}

impl Capture {
    unsafe fn open(raw: Raw, w: i32, h: i32, variant: i32) -> Result<Self> {
        step("RoInitialize");
        let apartment = match RoInitialize(RO_INIT_MULTITHREADED) {
            Ok(()) => Apartment(true),
            Err(error) if error.code() == RPC_E_CHANGED_MODE => Apartment(false),
            Err(error) => return Err(error.into()),
        };
        require((0..=5).contains(&variant), "Unknown probe variant")?;
        let d = device(raw, w, h)?;
        step("ApiInformation.IsPropertyPresent(DirtyRegionMode)");
        require(
            ApiInformation::IsPropertyPresent(
                h!("Windows.Graphics.Capture.GraphicsCaptureSession"),
                h!("DirtyRegionMode"),
            )?,
            "WGC Dirty Regions require Windows build 26100 or newer",
        )?;
        step("GraphicsCaptureSession.IsSupported");
        require(
            GraphicsCaptureSession::IsSupported()?,
            "Windows Graphics Capture unavailable",
        )?;
        let context = d.GetImmediateContext()?;
        step("ID3D11Multithread.QueryInterface");
        let guard = context.cast::<ID3D11Multithread>()?;
        let prior = guard.SetMultithreadProtected(true).as_bool();
        let sync = Protection { guard, prior };
        let desc = D3D11_TEXTURE2D_DESC {
            Usage: D3D11_USAGE_STAGING,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..bgra(w, h)
        };
        step("D3D11.CreateTexture2D(staging)");
        let mut staging = None;
        d.CreateTexture2D(&desc, None, Some(&mut staging))?;
        let staging = staging.ok_or("Missing staging texture")?;
        step("IDXGIDevice.QueryInterface");
        let dxgi: IDXGIDevice = d.cast()?;
        step("CreateDirect3D11DeviceFromDXGIDevice");
        let inspectable = CreateDirect3D11DeviceFromDXGIDevice(&dxgi)?;
        step("IDirect3DDevice.QueryInterface");
        let projected: IDirect3DDevice = inspectable.cast()?;
        step("ProbeWindow.open");
        let window = ProbeWindow::open(w, h, variant)?;
        step("GraphicsCaptureItem.GetActivationFactory");
        let factory = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        step("IGraphicsCaptureItemInterop.CreateForWindow");
        let item: GraphicsCaptureItem = factory.CreateForWindow(window.hwnd)?;
        step("GraphicsCaptureItem.Size");
        let size = item.Size()?;
        require(
            size.Width == w && size.Height == h,
            "WGC window scaled or clipped",
        )?;
        step("Direct3D11CaptureFramePool.CreateFreeThreaded");
        let pool = Pool(Direct3D11CaptureFramePool::CreateFreeThreaded(
            &projected,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            3,
            size,
        )?);
        step("CreateCaptureSession");
        let session = Session(pool.0.CreateCaptureSession(&item)?);
        if variant != 5 {
            step("GraphicsCaptureSession.IsCursorCaptureEnabled(false)");
            session.0.SetIsCursorCaptureEnabled(false)?;
        }
        step("QueryInterface(IGraphicsCaptureSession4)");
        session.0.cast::<IGraphicsCaptureSession4>()?;
        step("GraphicsCaptureSession.get_DirtyRegionMode");
        if variant < 4 || session.0.DirtyRegionMode()? != REPORT {
            step("GraphicsCaptureSession.put_DirtyRegionMode(ReportOnly)");
            session.0.SetDirtyRegionMode(REPORT)?;
        }
        step("GraphicsCaptureSession.verify_DirtyRegionMode");
        require(
            session.0.DirtyRegionMode()? == REPORT,
            "Cannot request WGC ReportOnly mode",
        )?;
        step("GraphicsCaptureSession.StartCapture");
        session.0.StartCapture()?;
        Ok(Self {
            _session: session,
            pool,
            _item: item,
            _device: projected,
            staging,
            context,
            _sync: sync,
            window,
            first: true,
            mismatch: Mismatch {
                x: -1,
                y: -1,
                ..Default::default()
            },
            _apartment: apartment,
        })
    }

    // Only this synthetic WGC prepass may read the image back. Compare all
    // BGR bytes to distinguish a delayed previous frame from the new one.
    unsafe fn matches(&mut self, frame: &Direct3D11CaptureFrame) -> Result<bool> {
        let data = &self.window.data;
        step("Direct3D11CaptureFrame.Surface");
        let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
        step("Surface.GetInterface(ID3D11Texture2D)");
        let image: ID3D11Texture2D = access.GetInterface()?;
        validate(&image, data.w, data.h)?;
        self.context.CopyResource(&self.staging, &image);
        step("D3D11.Map(staging)");
        let map = read_map(&self.context, &self.staging)?;
        let len = data.w as usize * 4;
        let ok = !map.pData.is_null() && (map.RowPitch as usize) >= len;
        let mut mismatch = Mismatch {
            x: -1,
            y: -1,
            ..Default::default()
        };
        if ok {
            for (y, expected) in data.pixels.borrow().chunks_exact(len).enumerate() {
                let row = std::slice::from_raw_parts(
                    map.pData.cast::<u8>().add(y * map.RowPitch as usize),
                    len,
                );
                for (x, (a, b)) in row
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(expected.as_chunks::<4>().0)
                    .enumerate()
                {
                    if a[..3] == b[..3] {
                        continue;
                    }
                    if mismatch.count == 0 {
                        mismatch.x = x as i32;
                        mismatch.y = y as i32;
                    }
                    mismatch.count += 1;
                    for k in 0..3 {
                        mismatch.max_error = mismatch.max_error.max(a[k].abs_diff(b[k]));
                    }
                }
            }
        }
        self.context.Unmap(&self.staging, 0);
        self.mismatch = mismatch;
        Ok(ok && self.mismatch.count == 0)
    }

    unsafe fn next(
        &mut self,
        pixels: *const u8,
        stride: i32,
        present: bool,
        counts: &mut Counters,
    ) -> Result<i32> {
        self.window.pump()?;
        step("ProbeWindow.draw");
        let changed = self.window.draw(pixels, stride, present, self.first)?;
        let start = Instant::now();
        let deadline = start + Duration::from_millis(if self.first { 2500 } else { 900 });
        let mut settle = if changed {
            deadline
        } else {
            start + Duration::from_millis(96)
        };
        let mut matched = !changed;
        let (mut seen, mut frames, mut regions) = (0, 0, 0);
        let mut dirty = false;
        let (w, h) = (self.window.data.w, self.window.data.h);
        loop {
            self.window.pump()?;
            step("Direct3D11CaptureFramePool.TryGetNextFrame");
            let frame = match self.pool.0.TryGetNextFrame() {
                Err(error) if error.code().is_ok() => None,
                other => Some(other?),
            };
            if let Some(frame) = &frame {
                seen += 1;
                step("Direct3D11CaptureFrame.ContentSize");
                let size = frame.ContentSize()?;
                require(
                    size.Width == w && size.Height == h,
                    "WGC size changed during capture",
                )?;
                step("QueryInterface(IDirect3D11CaptureFrame2)");
                frame.cast::<IDirect3D11CaptureFrame2>()?;
                step("Direct3D11CaptureFrame.DirtyRegionMode");
                require(
                    frame.DirtyRegionMode()? == REPORT,
                    "Frame was not delivered in ReportOnly mode",
                )?;
                if self.matches(frame)? {
                    // Ignore startup frames. Once matched, accumulate damage
                    // over all duplicate presentations until settling.
                    if !matched {
                        settle = Instant::now() + Duration::from_millis(38);
                    }
                    matched = true;
                    frames += 1;
                    step("Direct3D11CaptureFrame.DirtyRegions");
                    let rects = frame.DirtyRegions()?;
                    for i in 0..rects.Size()? {
                        let r = rects.GetAt(i)?;
                        if r.Width <= 0 || r.Height <= 0 {
                            continue;
                        }
                        if r.X <= 0
                            && r.Y <= 0
                            && r.X as i64 + r.Width as i64 >= w as i64
                            && r.Y as i64 + r.Height as i64 >= h as i64
                        {
                            counts.full += 1;
                        } else {
                            counts.partial += 1;
                        }
                        regions += 1;
                        dirty = true;
                    }
                } else if matched {
                    return Err("WGC delivered a frame out of order".into());
                }
                step("Direct3D11CaptureFrame.Close");
                frame.Close()?;
            }
            let now = Instant::now();
            if matched && now >= settle {
                break;
            }
            if now >= deadline {
                step("Pixel verification");
                if !matched {
                    let m = &self.mismatch;
                    return Err(CaptureError::Detail(format!(
                        "WGC BGR match timeout; primary={}x{} window={w}x{h} frames={seen} last_mismatch={} first=({},{}) max_error={}",
                        GetSystemMetrics(SM_CXSCREEN),GetSystemMetrics(SM_CYSCREEN),m.count,m.x,m.y,m.max_error)));
                }
                break;
            }
            if frame.is_none() {
                Sleep(2);
            }
        }
        // The initial picture is always stored. Missing damage on a later
        // verified change invalidates this prepass.
        step("Damage verification");
        require(
            self.first || !changed || dirty,
            "WGC missed damage on a verified change",
        )?;
        counts.frames += frames;
        counts.regions += regions;
        counts.dirty += dirty as u32;
        let keep = self.first || dirty;
        self.first = false;
        Ok(keep as i32)
    }
}

/// # Safety
/// Pass a live D3D11 device and a writable error buffer of `n` bytes.
/// Keep all handle operations on this thread.
#[no_mangle]
pub unsafe extern "C" fn wgc_new(
    dev: Raw,
    w: i32,
    h: i32,
    variant: i32,
    err: *mut u8,
    n: i32,
) -> Raw {
    call(true, err, n, null_mut(), || {
        step("Capture allocation");
        Ok(Box::into_raw(Box::new(Capture::open(dev, w, h, variant)?)).cast())
    })
}

/// # Safety
/// Use an exclusive owner-thread capture handle. The source must cover all
/// authored rows at `stride` bytes per row. Reserve `n` bytes for errors.
#[no_mangle]
pub unsafe extern "C" fn wgc_next(
    ctx: Raw,
    data: *const u8,
    stride: i32,
    present: i32,
    err: *mut u8,
    n: i32,
) -> i32 {
    call(true, err, n, -1, || {
        ctx.cast::<Capture>()
            .as_mut()
            .ok_or("Missing WGC context")?
            .next(data, stride, present != 0, &mut Counters::default())
    })
}

/// # Safety
/// Release a non-null result of [`wgc_new`] once on its owner thread.
#[no_mangle]
pub unsafe extern "C" fn wgc_free(ctx: Raw) {
    if !ctx.is_null() {
        drop(Box::from_raw(ctx.cast::<Capture>()));
    }
}

const PROBE_W: i32 = 480;
const PROBE_H: i32 = 240;
const SAMPLES: usize = 6;

unsafe fn chart(canvas: &Canvas, step: usize) -> Result<*const u8> {
    let r = RECT {
        left: 0,
        top: 0,
        right: PROBE_W,
        bottom: PROBE_H,
    };
    let title: Vec<u16> = format!("LifeOS     /     WGC calibration     /     Sample {step:02}")
        .encode_utf16()
        .collect();
    require(
        ExtTextOutW(
            canvas.dc,
            56,
            106,
            ETO_OPAQUE,
            Some(&r),
            PCWSTR(title.as_ptr()),
            title.len() as u32,
            None,
        )
        .as_bool()
            && GdiFlush().as_bool(),
        "Cannot draw text chart",
    )?;
    Ok(canvas.pixel.cast())
}

unsafe fn probe(dev: Raw, variant: i32) -> Result<[Counters; 3]> {
    step("Chart.open");
    let canvas = Canvas::new(PROBE_W, PROBE_H)?;
    SetBkColor(canvas.dc, COLORREF(0x2C1C16));
    SetTextColor(canvas.dc, COLORREF(0xC6E66E));
    let mut capture = Capture::open(dev, PROBE_W, PROBE_H, variant)?;
    let mut pixels = chart(&canvas, 0)?;
    capture.next(pixels, 4 * PROBE_W, true, &mut Counters::default())?;
    let mut stages: [Counters; 3] = Default::default();
    for (i, counts) in stages.iter_mut().enumerate() {
        let start = Instant::now();
        for j in 0..SAMPLES {
            if i == 2 {
                pixels = chart(&canvas, j + 1)?;
            }
            capture.next(pixels, 4 * PROBE_W, i != 0, counts)?;
        }
        counts.ms = start.elapsed().as_millis();
    }
    Ok(stages)
}

fn probe_json(status: std::result::Result<[Counters; 3], String>) -> String {
    match status {
        Err(reason) => {
            let safe: String = reason
                .bytes()
                .take(255)
                .map(|b| {
                    if (32..127).contains(&b) && b != b'"' && b != b'\\' {
                        b as char
                    } else {
                        '?'
                    }
                })
                .collect();
            format!(
                r#"{{"status":"unavailable","reason":"{safe}","mode":null,"width":{PROBE_W},"height":{PROBE_H},"stages":[]}}"#
            )
        }
        Ok(stages) => {
            let rows = stages.iter().zip(["unchanged","repaint","text"]).map(|(s,name)| {
                format!(r#"{{"name":"{name}","samples":{SAMPLES},"frames":{},"dirty":{},"regions":{},"ms":{},"partial":{},"full":{}}}"#,
                    s.frames,s.dirty,s.regions,s.ms,s.partial,s.full)
            }).collect::<Vec<_>>().join(",");
            format!(
                r#"{{"status":"ok","reason":"","mode":"ReportOnly","width":{PROBE_W},"height":{PROBE_H},"stages":[{rows}]}}"#
            )
        }
    }
}

/// # Safety
/// Pass a live D3D11 device and `n` writable bytes for JSON output.
#[no_mangle]
pub unsafe extern "C" fn wgc_probe(dev: Raw, variant: i32, json: *mut u8, n: i32) -> i32 {
    let status = run(true, || probe(dev, variant));
    let ok = status.is_ok();
    let text = probe_json(status);
    if json.is_null() || n < 3 {
        return 0;
    }
    if text.len() >= n as usize {
        write(json, n, "{}");
        return 0;
    }
    write(json, n, &text);
    ok as i32
}
