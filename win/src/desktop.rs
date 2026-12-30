//! WGC and DDA share monitor verification, metrics and a single consumer.
//! Free-threaded callbacks only signal the consumer, never handing off frames.
use crate::duplication::{duplicate_output, DdaSession, Metrics};
use std::{
    cell::Cell,
    ffi::c_void,
    mem::{size_of, size_of_val},
    ptr::{copy_nonoverlapping, null_mut},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use windows::{
    core::{factory, h, Error, Interface, Result as WinResult, BOOL, HRESULT, PCWSTR},
    Foundation::{Metadata::ApiInformation, TimeSpan, TypedEventHandler},
    Graphics::{
        Capture::{
            Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureDirtyRegionMode,
            GraphicsCaptureItem, GraphicsCaptureSession,
        },
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
        RectInt32, SizeInt32,
    },
    Win32::{
        Foundation::{
            CloseHandle, E_BOUNDS, E_CHANGED_STATE, E_FAIL, E_INVALIDARG, E_NOTIMPL, HANDLE,
            LPARAM, RECT, WAIT_OBJECT_0, WAIT_TIMEOUT,
        },
        Graphics::{
            Direct3D11::{
                ID3D11Device, ID3D11DeviceContext, ID3D11Multithread, ID3D11Texture2D,
                D3D11_TEXTURE2D_DESC,
            },
            Dwm::DwmFlush,
            Dxgi::{
                Common::DXGI_FORMAT_B8G8R8A8_UNORM, IDXGIDevice, IDXGIDevice2, DXGI_ERROR_MORE_DATA,
            },
            Gdi::{
                EnumDisplayMonitors, EnumDisplaySettingsW, GetMonitorInfoW, IntersectRect,
                DEVMODEW, ENUM_CURRENT_SETTINGS, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
            },
        },
        System::{
            StationsAndDesktops::{
                CloseDesktop, GetUserObjectInformationW, OpenInputDesktop, DESKTOP_READOBJECTS,
                UOI_NAME,
            },
            Threading::{CreateEventW, SetEvent, WaitForSingleObject},
            WinRT::{
                Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess},
                Graphics::Capture::IGraphicsCaptureItemInterop,
            },
        },
        UI::{HiDpi::*, WindowsAndMessaging::MONITORINFOF_PRIMARY},
    },
};

const TILE: i32 = 32;
const SLOTS: i32 = 5;
const MODE: GraphicsCaptureDirtyRegionMode = GraphicsCaptureDirtyRegionMode::ReportOnly;
type Raw = *mut c_void;
pub(super) type Result<T> = std::result::Result<T, CaptureError>;

thread_local! {
    pub(super) static STEP: Cell<&'static str> = const { Cell::new("Desktop") };
    static SCREEN: Cell<usize> = const { Cell::new(0) };
}

pub(super) fn step(name: &'static str) {
    STEP.set(name);
}

#[derive(Debug)]
pub(super) enum CaptureError {
    Windows(HRESULT),
    Detail(String),
}

impl From<Error> for CaptureError {
    fn from(error: Error) -> Self {
        Self::Windows(error.code())
    }
}

impl From<&str> for CaptureError {
    fn from(message: &str) -> Self {
        Self::Detail(message.to_owned())
    }
}

pub(super) fn require(valid: bool, reason: &'static str) -> Result<()> {
    if valid {
        Ok(())
    } else {
        Err(reason.into())
    }
}

// Only optional update metadata can fall back to the complete surface.
// Access, session and device errors must reach the recorder for teardown.
pub(super) fn metadata_missing(error: &Error) -> bool {
    let code = error.code();
    code.is_ok()
        || matches!(
            code,
            E_BOUNDS | E_CHANGED_STATE | E_FAIL | E_INVALIDARG | E_NOTIMPL | DXGI_ERROR_MORE_DATA
        )
}

// All exported operations which report failures share one bounded error format.
unsafe fn call<T>(err: *mut u8, cap: i32, failure: T, run: impl FnOnce() -> Result<T>) -> T {
    SCREEN.set(0);
    let error = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)) {
        Ok(Ok(output)) => return output,
        Ok(Err(error)) => error,
        Err(_) => CaptureError::from("Unexpected native error"),
    };
    if !err.is_null() && cap > 0 {
        let prefix = match SCREEN.get() {
            1 => "Primary / ",
            2 => "Secondary / ",
            _ => "",
        };
        let detail = match error {
            CaptureError::Windows(code) => format!("Windows error 0x{:08X}", code.0 as u32),
            CaptureError::Detail(text) => text,
        };
        let text = format!("{prefix}{} / {detail}", STEP.get());
        let len = text.len().min(cap as usize - 1);
        copy_nonoverlapping(text.as_ptr(), err, len);
        *err.add(len) = 0;
    }
    failure
}

fn wide_string(name: &[u16]) -> String {
    let end = name.iter().position(|x| *x == 0).unwrap_or(name.len());
    String::from_utf16_lossy(&name[..end])
}

// A locked or switched desktop ends the run. Never change desktops or
// privilege levels to continue capturing.
fn active_desktop() -> Result<()> {
    const UNAVAILABLE: &str = "Desktop unavailable or locked";
    step("OpenInputDesktop");
    unsafe {
        let input = OpenInputDesktop(Default::default(), false, DESKTOP_READOBJECTS)
            .map_err(|_| CaptureError::from(UNAVAILABLE))?;
        let mut name = [0u16; 256];
        let ok = GetUserObjectInformationW(
            HANDLE(input.0),
            UOI_NAME,
            Some(name.as_mut_ptr().cast()),
            size_of_val(&name) as u32,
            Some(&mut 0),
        );
        let _ = CloseDesktop(input);
        require(
            ok.is_ok() && wide_string(&name).eq_ignore_ascii_case("Default"),
            UNAVAILABLE,
        )
    }
}

#[derive(Clone, Copy, Default)]
struct Monitor {
    handle: HMONITOR,
    info: MONITORINFOEXW,
}

impl Monitor {
    fn rect(&self) -> RECT {
        self.info.monitorInfo.rcMonitor
    }
    fn width(&self) -> i32 {
        self.rect().right - self.rect().left
    }
    fn height(&self) -> i32 {
        self.rect().bottom - self.rect().top
    }
    fn primary(&self) -> bool {
        self.info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0
    }
    fn same_device(&self, other: &Self) -> bool {
        self.info.szDevice == other.info.szDevice
            || wide_string(&self.info.szDevice)
                .eq_ignore_ascii_case(&wide_string(&other.info.szDevice))
    }
}

#[derive(Default)]
struct Topology {
    count: usize,
    displays: [Monitor; 2],
}

impl Topology {
    unsafe extern "system" fn each(handle: HMONITOR, _: HDC, _: *mut RECT, state: LPARAM) -> BOOL {
        let this = &mut *(state.0 as *mut Self);
        let mut info = MONITORINFOEXW {
            monitorInfo: MONITORINFO {
                cbSize: size_of::<MONITORINFOEXW>() as u32,
                ..Default::default()
            },
            ..Default::default()
        };
        if !GetMonitorInfoW(handle, std::ptr::from_mut(&mut info).cast()).as_bool() {
            return BOOL(0);
        }
        if this.count < 2 {
            this.displays[this.count] = Monitor { handle, info };
        }
        this.count += 1;
        BOOL(1)
    }

    fn scan(wanted: usize) -> Result<Self> {
        step("EnumDisplayMonitors");
        let mut current = Self::default();
        let raw = LPARAM(&mut current as *mut Self as isize);
        require(
            unsafe { EnumDisplayMonitors(None, None, Some(Self::each), raw) }.as_bool(),
            "Monitor enumeration failed",
        )?;
        require(
            current.count == wanted,
            if wanted == 1 {
                "CI needs one active monitor"
            } else {
                "Exactly two active extended monitors required"
            },
        )?;
        if !current.displays[0].primary() && wanted == 2 {
            current.displays.swap(0, 1);
        }
        let [a, b] = &current.displays;
        require(a.primary(), "Primary display unavailable")?;
        if wanted == 2 {
            require(
                !b.primary()
                    && a.handle != b.handle
                    && !a.same_device(b)
                    && !unsafe { IntersectRect(&mut RECT::default(), &a.rect(), &b.rect()) }
                        .as_bool(),
                "Extended displays must have separate desktop areas",
            )?;
        }
        Ok(current)
    }

    fn monitors(&self) -> &[Monitor] {
        &self.displays[..self.count]
    }

    fn verify(&self) -> Result<()> {
        let current = Self::scan(self.count)?;
        for (a, b) in self.monitors().iter().zip(current.monitors()) {
            require(
                a.handle == b.handle && a.rect() == b.rect() && a.same_device(b),
                "Display configuration changed",
            )?;
        }
        Ok(())
    }
}

struct Wake {
    event: HANDLE,
    closed: AtomicBool,
}

// Windows event handles are process-wide. Every callback holds its own Arc,
// so the last CloseHandle cannot race a wait or signal.
unsafe impl Send for Wake {}
unsafe impl Sync for Wake {}
impl Drop for Wake {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.event);
        }
    }
}

// Keep the protected D3D context and DPI state alive until all sessions,
// pools, and projected D3D objects have been released. The caller owns the MTA.
struct Guards {
    dpi: DPI_AWARENESS_CONTEXT,
    threads: Option<ID3D11Multithread>,
    queue: Option<IDXGIDevice2>,
}

impl Drop for Guards {
    fn drop(&mut self) {
        unsafe {
            if let Some(queue) = &self.queue {
                let _ = DwmFlush();
                if let Ok(drained) = CreateEventW(None, false, false, None) {
                    if queue.EnqueueSetEvent(drained).is_ok() {
                        WaitForSingleObject(drained, 2000);
                    }
                    let _ = CloseHandle(drained);
                }
                let _ = DwmFlush();
            }
            SetThreadDpiAwarenessContext(self.dpi);
        }
    }
}

// Configure every session before the first StartCapture. Absent or denied
// permission leaves the OS defaults untouched. Read back the effective state.
trait Border {
    fn disable(&self) -> WinResult<()>;
    fn required(&self) -> WinResult<bool>;
}

fn start_sessions<S: Border>(
    streams: &[S],
    permitted: bool,
    mut states: Option<&mut [i32]>,
    mut start: impl FnMut(usize, &S) -> Result<()>,
) -> Result<()> {
    if let Some(states) = states.as_deref_mut().filter(|_| permitted) {
        for (i, stream) in streams.iter().enumerate() {
            if stream.disable().is_err() {
                states[i] = -1;
            }
        }
    }
    for (i, stream) in streams.iter().enumerate() {
        SCREEN.set(i + 1);
        step("GraphicsCaptureSession.StartCapture");
        start(i, stream)?;
        if let Some(states) = states.as_deref_mut() {
            if states[i] != -1 {
                states[i] = match stream.required() {
                    Ok(true) => 1,
                    Ok(false) => 2,
                    Err(_) => -1,
                };
            }
        }
    }
    Ok(())
}

struct Damage {
    size: SizeInt32,
    columns: i32,
    mask: Vec<u8>,
    whole: bool,
    frames: i32,
    rectangles: i32,
    full: i32,
    uncertain: i32,
}

impl Damage {
    fn new(size: SizeInt32) -> Self {
        let columns = (size.Width + TILE - 1) / TILE;
        Self {
            size,
            columns,
            mask: vec![0; (columns * ((size.Height + TILE - 1) / TILE)) as usize],
            whole: false,
            frames: 0,
            rectangles: 0,
            full: 0,
            uncertain: 0,
        }
    }

    fn mark(&mut self, r: RectInt32, stats: &mut Metrics) -> bool {
        if r.Width <= 0
            || r.Height <= 0
            || r.X < 0
            || r.Y < 0
            || r.Width > self.size.Width - r.X
            || r.Height > self.size.Height - r.Y
        {
            return false;
        }
        self.rectangles += 1;
        stats.rects += 1;
        if r.Width == self.size.Width && r.Height == self.size.Height {
            self.full += 1;
            self.whole = true;
        }
        if self.whole {
            return true;
        }
        let left = r.X / TILE;
        let right = (r.X + r.Width - 1) / TILE;
        for y in r.Y / TILE..=(r.Y + r.Height - 1) / TILE {
            let offset = y * self.columns;
            self.mask[(offset + left) as usize..=(offset + right) as usize].fill(1);
        }
        true
    }

    // A ReportOnly surface is complete. Read metadata in bounded batches
    // and never trust a partial union when one of the batches is missing.
    fn report(
        &mut self,
        count: u32,
        stats: &mut Metrics,
        mut read: impl FnMut(u32, &mut [RectInt32]) -> WinResult<u32>,
    ) -> WinResult<bool> {
        if !(1..=4096).contains(&count) {
            return Ok(false);
        }
        let mut batch = [RectInt32::default(); 64];
        let mut start = 0;
        while start < count {
            let len = (count - start).min(batch.len() as u32);
            let chunk = &mut batch[..len as usize];
            if read(start, chunk)? != len || !chunk.iter().all(|&r| self.mark(r, stats)) {
                return Ok(false);
            }
            start += len;
        }
        Ok(true)
    }

    fn finish_frame(&mut self, first: bool, uncertain: bool, stats: &mut Metrics) {
        if uncertain {
            self.uncertain += 1;
        }
        self.whole |= uncertain || first;
        self.frames += 1;
        stats.frames += 1;
    }

    fn consume(&mut self, tiles: &mut [u8], counts: &mut [i32; 5]) {
        let marked = if self.whole {
            tiles.fill(1);
            tiles.len()
        } else {
            tiles.copy_from_slice(&self.mask);
            self.mask.iter().filter(|&&bit| bit == 1).count()
        };
        *counts = [
            self.frames,
            self.rectangles,
            self.full,
            self.uncertain,
            marked as i32,
        ];
        self.whole = false;
        self.mask.fill(0);
        self.frames = 0;
        self.rectangles = 0;
        self.full = 0;
        self.uncertain = 0;
    }
}

// Partially initialized streams follow the same unsubscribe/close path.
struct Stream {
    damage: Damage,
    paced: bool,
    max_pause: Duration,
    last_time: i64,
    latest: Option<Direct3D11CaptureFrame>,
    session: Option<GraphicsCaptureSession>,
    pool: Option<Direct3D11CaptureFramePool>,
    item: GraphicsCaptureItem,
    arrival: Option<i64>,
    closed: Option<i64>,
}

impl Drop for Stream {
    fn drop(&mut self) {
        if let (Some(pool), Some(token)) = (&self.pool, self.arrival) {
            let _ = pool.RemoveFrameArrived(token);
        }
        if let Some(token) = self.closed {
            let _ = self.item.RemoveClosed(token);
        }
        if let Some(frame) = &self.latest {
            let _ = frame.Close();
        }
        if let Some(session) = &self.session {
            let _ = session.Close();
        }
        if let Some(pool) = &self.pool {
            let _ = pool.Close();
        }
    }
}

impl Border for Stream {
    fn disable(&self) -> WinResult<()> {
        self.session()?.SetIsBorderRequired(false)
    }
    fn required(&self) -> WinResult<bool> {
        self.session()?.IsBorderRequired()
    }
}

impl Stream {
    fn session(&self) -> WinResult<&GraphicsCaptureSession> {
        self.session.as_ref().ok_or_else(Error::empty)
    }

    unsafe fn open(
        display: &Monitor,
        device: &IDirect3DDevice,
        wake: &Arc<Wake>,
        paced: bool,
        stats: &mut Metrics,
    ) -> Result<Self> {
        step("GraphicsCaptureItem.GetActivationFactory");
        let factory = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        step("IGraphicsCaptureItemInterop.CreateForMonitor");
        let item: GraphicsCaptureItem = factory.CreateForMonitor(display.handle)?;
        step("GraphicsCaptureItem.Size");
        let size = item.Size()?;
        require(
            (1..=8192).contains(&size.Width)
                && (1..=8192).contains(&size.Height)
                && size.Width == display.width()
                && size.Height == display.height(),
            "Unexpected desktop dimensions",
        )?;
        let mut settings = DEVMODEW {
            dmSize: size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        let pause_ms = if EnumDisplaySettingsW(
            PCWSTR(display.info.szDevice.as_ptr()),
            ENUM_CURRENT_SETTINGS,
            &mut settings,
        )
        .as_bool()
            && (24..=1000).contains(&settings.dmDisplayFrequency)
        {
            (SLOTS - 1) as u32 * 1000 / settings.dmDisplayFrequency
        } else {
            60
        };
        let mut stream = Self {
            damage: Damage::new(size),
            paced,
            max_pause: Duration::from_millis(pause_ms as u64),
            last_time: 0,
            latest: None,
            session: None,
            pool: None,
            item,
            arrival: None,
            closed: None,
        };
        step("GraphicsCaptureItem.Closed");
        let closed = wake.clone();
        stream.closed = Some(stream.item.Closed(&TypedEventHandler::new(move |_, _| {
            closed.closed.store(true, Ordering::Release);
            let _ = SetEvent(closed.event);
            Ok(())
        }))?);
        step("Direct3D11CaptureFramePool.CreateFreeThreaded");
        let pool = stream
            .pool
            .insert(Direct3D11CaptureFramePool::CreateFreeThreaded(
                device,
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                SLOTS,
                size,
            )?);
        step("Direct3D11CaptureFramePool.FrameArrived");
        let arrival = wake.clone();
        stream.arrival = Some(pool.FrameArrived(&TypedEventHandler::new(move |_, _| {
            let _ = SetEvent(arrival.event);
            Ok(())
        }))?);
        step("CreateCaptureSession");
        let session = stream
            .session
            .insert(pool.CreateCaptureSession(&stream.item)?);
        step("GraphicsCaptureSession.IsCursorCaptureEnabled");
        session.SetIsCursorCaptureEnabled(false)?;
        require(
            !session.IsCursorCaptureEnabled()?,
            "Cursor capture could not be disabled",
        )?;
        if paced {
            step("WGC / MinUpdateInterval");
            session.SetMinUpdateInterval(TimeSpan {
                Duration: 5_000_000,
            })?;
            let interval = session.MinUpdateInterval()?.Duration / 10;
            require(interval > 0, "WGC rejected the update interval")?;
            stats.interval = interval as u64;
        }
        step("GraphicsCaptureSession.DirtyRegionMode");
        if session.DirtyRegionMode()? != MODE {
            session.SetDirtyRegionMode(MODE)?;
        }
        require(
            session.DirtyRegionMode()? == MODE,
            "WGC ReportOnly unavailable",
        )?;
        Ok(stream)
    }

    fn drain(&mut self, pause: Duration, stats: &mut Metrics) -> Result<()> {
        let pool = self.pool.as_ref().ok_or("Missing WGC frame pool")?;
        for n in 0..2 * SLOTS {
            step("Direct3D11CaptureFramePool.TryGetNextFrame");
            // A successful WinRT call returning a null interface projects
            // to Error::empty(). It means this queue has drained.
            let frame = match pool.TryGetNextFrame() {
                Err(e) if e.code().is_ok() => break,
                other => other?,
            };
            step("Direct3D11CaptureFrame.ContentSize");
            require(
                frame.ContentSize()? == self.damage.size,
                "Display size changed",
            )?;
            step("Direct3D11CaptureFrame.DirtyRegionMode");
            require(
                frame.DirtyRegionMode()? == MODE,
                "WGC stopped delivering ReportOnly surfaces",
            )?;
            step("Direct3D11CaptureFrame.SystemRelativeTime");
            let time = frame.SystemRelativeTime()?.Duration;
            // The latest image occupies one slot. A long pause outside the
            // wait, a backlog, or a timestamp regression invalidates the union.
            let first = self.latest.is_none();
            let uncertain = !first
                && ((n == 0 && pause > self.max_pause) || n >= SLOTS - 2 || time <= self.last_time);
            self.last_time = time;
            step("Direct3D11CaptureFrame.DirtyRegions");
            let report = frame.DirtyRegions().and_then(|regions| {
                self.damage.report(regions.Size()?, stats, |start, batch| {
                    regions.GetMany(start, batch)
                })
            });
            let complete = match report {
                Err(error) if metadata_missing(&error) => false,
                result => result?,
            };
            stats.missing += u64::from(!complete);
            self.damage
                .finish_frame(first, uncertain || !complete, stats);
            step("Direct3D11CaptureFrame.Close");
            if let Some(latest) = self.latest.replace(frame) {
                latest.Close()?;
            }
        }
        Ok(())
    }

    unsafe fn snapshot(
        &mut self,
        ctx: &ID3D11DeviceContext,
        target: Raw,
        tiles: *mut u8,
        len: i32,
        counts: *mut i32,
        stats: &mut Metrics,
    ) -> Result<i32> {
        step("Snapshot arguments");
        const BAD: &str = "Missing texture or short tile array";
        let target = ID3D11Texture2D::from_raw_borrowed(&target).ok_or(BAD)?;
        require(
            !tiles.is_null() && !counts.is_null() && len >= self.damage.mask.len() as i32,
            BAD,
        )?;
        let Some(latest) = &self.latest else {
            return Ok(0);
        };
        let tiles = std::slice::from_raw_parts_mut(tiles, self.damage.mask.len());
        let counts = &mut *counts.cast::<[i32; 5]>();
        stats.age = 0;
        if self.paced && self.damage.frames == 0 {
            tiles.fill(0);
            counts.fill(0);
            return Ok(1);
        }
        if self.damage.frames > 0 {
            stats.timestamp(self.last_time as f64 / 10_000_000.)?;
        }
        step("Direct3D11CaptureFrame.Surface");
        let access: IDirect3DDxgiInterfaceAccess = latest.Surface()?.cast()?;
        step("Surface.GetInterface(ID3D11Texture2D)");
        let image: ID3D11Texture2D = access.GetInterface()?;
        step("Snapshot texture validation");
        let device = ctx.GetDevice()?;
        require(&image != target, "WGC source aliases destination")?;
        for texture in [&image, target] {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            texture.GetDesc(&mut desc);
            require(
                desc.Width == self.damage.size.Width as u32
                    && desc.Height == self.damage.size.Height as u32
                    && desc.Format == DXGI_FORMAT_B8G8R8A8_UNORM
                    && desc.MipLevels == 1
                    && desc.ArraySize == 1
                    && desc.SampleDesc.Count == 1
                    && texture.GetDevice()? == device,
                "Incompatible BGRA texture",
            )?;
        }
        step("D3D11.CopyResource");
        ctx.CopyResource(target, &image);
        device.GetDeviceRemovedReason()?;
        stats.copies += 1;
        self.damage.consume(tiles, counts);
        Ok(1)
    }
}

// Rust drops fields in declaration order. The streams must close before
// dropping the wrapped device and finally flushing the protected queue.
struct Desktop {
    streams: Vec<Stream>,
    duplicate: Vec<DdaSession>,
    metrics: [Metrics; 2],
    topology: Topology,
    wake: Arc<Wake>,
    _wrapped: Option<IDirect3DDevice>,
    context: Option<ID3D11DeviceContext>,
    device: ID3D11Device,
    signals: u64,
    timers: u64,
    last_check: Instant,
    last_pump: Instant,
    _guards: Guards,
}

impl Desktop {
    unsafe fn open(
        raw: Raw,
        second: Raw,
        single: i32,
        path: i32,
        dims: *mut i32,
        permitted: bool,
        states: *mut i32,
    ) -> Result<Self> {
        step("Desktop initialization");
        const INVALID: &str = "Invalid device, output or wake event";
        require(!dims.is_null() && matches!(single, 0 | 1), INVALID)?;
        let device = ID3D11Device::from_raw_borrowed(&raw)
            .ok_or(INVALID)?
            .clone();
        let event =
            CreateEventW(None, false, false, None).map_err(|_| CaptureError::from(INVALID))?;
        let wake = Arc::new(Wake {
            event,
            closed: AtomicBool::new(false),
        });
        let dpi = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        require(!dpi.0.is_null(), "Cannot enable per-monitor DPI awareness")?;
        let mut guards = Guards {
            dpi,
            threads: None,
            queue: None,
        };
        active_desktop()?;
        let topology = Topology::scan(if single == 1 { 1 } else { 2 })?;
        let mut metrics = [Metrics::default(), Metrics::default()];
        let mut streams = Vec::new();
        let mut duplicate = Vec::new();
        let (mut context, mut wrapped) = (None, None);
        if path == 3 {
            for (i, monitor) in topology.monitors().iter().enumerate() {
                SCREEN.set(i + 1);
                let owner = if i == 1 {
                    ID3D11Device::from_raw_borrowed(&second).unwrap_or(&device)
                } else {
                    &device
                };
                let output = duplicate_output(owner, monitor.handle)?;
                duplicate.push(DdaSession::bind(
                    output,
                    owner,
                    monitor.width(),
                    monitor.height(),
                    &mut *dims.add(2 * i).cast::<[i32; 2]>(),
                    &mut metrics[i],
                )?);
            }
        } else {
            step("ApiInformation.IsPropertyPresent(DirtyRegionMode)");
            require(
                ApiInformation::IsPropertyPresent(
                    h!("Windows.Graphics.Capture.GraphicsCaptureSession"),
                    h!("DirtyRegionMode"),
                )?,
                "WGC Dirty Regions require Windows build 26100 or newer",
            )?;
            step("GraphicsCaptureSession.IsSupported");
            require(GraphicsCaptureSession::IsSupported()?, "WGC unavailable")?;
            let ctx = context.insert(device.GetImmediateContext()?);
            step("ID3D11Multithread.QueryInterface");
            let threads = guards.threads.insert(ctx.cast::<ID3D11Multithread>()?);
            let _ = threads.SetMultithreadProtected(true);
            guards.queue = Some(device.cast()?);
            step("IDXGIDevice.QueryInterface");
            let dxgi: IDXGIDevice = device.cast()?;
            step("CreateDirect3D11DeviceFromDXGIDevice");
            let inspectable = CreateDirect3D11DeviceFromDXGIDevice(&dxgi)?;
            step("IDirect3DDevice.QueryInterface");
            let projected = wrapped.insert(inspectable.cast::<IDirect3DDevice>()?);
            for (i, monitor) in topology.monitors().iter().enumerate() {
                SCREEN.set(i + 1);
                let stream = Stream::open(monitor, projected, &wake, path == 2, &mut metrics[i])?;
                dims.add(2 * i).write(stream.damage.size.Width);
                dims.add(2 * i + 1).write(stream.damage.size.Height);
                streams.push(stream);
            }
            let states = if states.is_null() {
                None
            } else {
                Some(std::slice::from_raw_parts_mut(states, topology.count))
            };
            start_sessions(&streams, permitted, states, |_, stream| {
                Ok(stream.session()?.StartCapture()?)
            })?;
        }
        let now = Instant::now();
        Ok(Self {
            streams,
            duplicate,
            metrics,
            topology,
            wake,
            _wrapped: wrapped,
            context,
            device,
            signals: 0,
            timers: 0,
            last_check: now,
            last_pump: now,
            _guards: guards,
        })
    }

    fn check(&mut self, force: bool) -> Result<()> {
        SCREEN.set(0);
        step("Monitor session");
        require(
            !self.wake.closed.load(Ordering::Acquire),
            "Captured display closed",
        )?;
        if force || self.last_check.elapsed() > Duration::from_millis(250) {
            active_desktop()?;
            self.topology.verify()?;
            if !self.streams.is_empty() {
                step("D3D11.GetDeviceRemovedReason");
                unsafe { self.device.GetDeviceRemovedReason()? };
            }
            self.last_check = Instant::now();
        }
        Ok(())
    }

    fn pump(&mut self, wait_ms: i32) -> Result<()> {
        step("FrameArrived wait");
        let pause = self.last_pump.elapsed();
        let status = unsafe { WaitForSingleObject(self.wake.event, wait_ms.clamp(0, 250) as u32) };
        require(
            matches!(status, WAIT_OBJECT_0 | WAIT_TIMEOUT),
            "Frame wait failed",
        )?;
        if wait_ms > 0 {
            if status == WAIT_OBJECT_0 {
                self.signals += 1;
            } else {
                self.timers += 1;
            }
        }
        self.check(false)?;
        for (i, stream) in self.streams.iter_mut().enumerate() {
            SCREEN.set(i + 1);
            stream.drain(pause, &mut self.metrics[i])?;
        }
        self.last_pump = Instant::now();
        Ok(())
    }
}

/// # Safety
/// Use the owning COM thread. Device pointers must refer to live D3D11 devices.
/// Provide two writable dimensions and one optional initialized state per screen.
/// The optional error buffer must hold `cap` bytes. Close the handle on this thread.
#[no_mangle]
pub unsafe extern "C" fn capture_open(
    dev: Raw,
    second: Raw,
    single: i32,
    path: i32,
    dims: *mut i32,
    granted: i32,
    states: *mut i32,
    err: *mut u8,
    cap: i32,
) -> Raw {
    call(err, cap, null_mut(), || {
        let desktop = Desktop::open(dev, second, single, path, dims, granted == 1, states)?;
        Ok(Box::into_raw(Box::new(desktop)).cast())
    })
}

/// # Safety
/// The device, output buffers and capture thread must satisfy [`capture_open`].
#[no_mangle]
pub unsafe extern "C" fn desk_open_with_access(
    dev: Raw,
    single: i32,
    dims: *mut i32,
    granted: i32,
    states: *mut i32,
    err: *mut u8,
    cap: i32,
) -> Raw {
    capture_open(dev, null_mut(), single, 1, dims, granted, states, err, cap)
}

// The lab never requests borderless capture.
/// # Safety
/// The device, output buffers and capture thread must satisfy [`capture_open`].
#[no_mangle]
pub unsafe extern "C" fn desk_open(
    dev: Raw,
    single: i32,
    dims: *mut i32,
    err: *mut u8,
    cap: i32,
) -> Raw {
    desk_open_with_access(dev, single, dims, 0, null_mut(), err, cap)
}

/// # Safety
/// Use a live capture handle on its owner thread and space for two u64 values.
#[no_mangle]
pub unsafe extern "C" fn capture_waits(h: Raw, out: *mut u64) {
    if let Some(p) = h.cast::<Desktop>().as_ref() {
        if !out.is_null() {
            out.cast::<[u64; 2]>().write([p.signals, p.timers]);
        }
    }
}

/// # Safety
/// Use a live capture handle on its owner thread and space for thirteen u64 values.
#[no_mangle]
pub unsafe extern "C" fn capture_metrics(h: Raw, i: i32, out: *mut u64) {
    if let Some(p) = h.cast::<Desktop>().as_ref() {
        if !out.is_null() && (i as usize) < p.topology.count {
            copy_nonoverlapping(&p.metrics[i as usize], out.cast::<Metrics>(), 1);
        }
    }
}

/// # Safety
/// A non-null handle must remain live and on its owner thread.
#[no_mangle]
pub unsafe extern "C" fn duplicate_damage(h: Raw, i: i32) -> u32 {
    h.cast::<Desktop>()
        .as_ref()
        .and_then(|p| p.duplicate.get(i as usize))
        .map_or(0, DdaSession::damage)
}

/// # Safety
/// Exclusively borrow a live capture handle on its owner thread and a D3D11
/// texture on the selected output's device. Reserve `cap` bytes for errors.
#[no_mangle]
pub unsafe extern "C" fn duplicate_take(h: Raw, i: i32, tex: Raw, err: *mut u8, cap: i32) -> i32 {
    call(err, cap, -1, || {
        step("Desktop snapshot");
        let i = i as usize;
        let p = h
            .cast::<Desktop>()
            .as_mut()
            .ok_or("Missing capture context")?;
        require(i < p.duplicate.len(), "Invalid DDA lane")?;
        p.check(true)?;
        SCREEN.set(i + 1);
        p.duplicate[i].take(ID3D11Texture2D::from_raw_borrowed(&tex), &mut p.metrics[i])
    })
}

/// # Safety
/// Exclusively borrow the live handle on its owner thread. A non-null error
/// buffer must hold `cap` bytes.
#[no_mangle]
pub unsafe extern "C" fn desk_pump(h: Raw, wait_ms: i32, err: *mut u8, cap: i32) -> i32 {
    call(err, cap, -1, || {
        step("Desktop pump");
        let p = h
            .cast::<Desktop>()
            .as_mut()
            .ok_or("Missing capture context")?;
        p.pump(wait_ms)?;
        Ok(1)
    })
}

/// # Safety
/// A non-null handle must remain live and on its owner thread.
#[no_mangle]
pub unsafe extern "C" fn desk_ready(h: Raw) -> i32 {
    let Some(p) = h.cast::<Desktop>().as_ref() else {
        return 0;
    };
    (!p.wake.closed.load(Ordering::Acquire)
        && !p.streams.is_empty()
        && p.streams.iter().all(|s| s.latest.is_some())) as i32
}

/// # Safety
/// Use a live owner-thread handle and a valid destination texture on that device.
/// Provide disjoint writable outputs for `len` mask bytes, five i32 counters
/// and `cap` error bytes.
#[no_mangle]
pub unsafe extern "C" fn desk_take(
    h: Raw,
    screen: i32,
    dest: Raw,
    mask: *mut u8,
    len: i32,
    counts: *mut i32,
    err: *mut u8,
    cap: i32,
) -> i32 {
    call(err, cap, -1, || {
        step("Desktop snapshot");
        let p = h
            .cast::<Desktop>()
            .as_mut()
            .ok_or("Missing capture context")?;
        let i = screen as usize;
        require(i < p.topology.count, "Invalid monitor index")?;
        p.check(true)?;
        SCREEN.set(i + 1);
        let Some(ctx) = p.context.as_ref() else {
            return Ok(0);
        };
        p.streams[i].snapshot(ctx, dest, mask, len, counts, &mut p.metrics[i])
    })
}

/// # Safety
/// Close a non-null handle once on its owner thread before COM teardown.
#[no_mangle]
pub unsafe extern "C" fn desk_close(h: Raw) {
    if !h.is_null() {
        drop(Box::from_raw(h.cast::<Desktop>()));
    }
}

#[cfg(any(test, feature = "qa"))]
/// # Safety
/// Standalone QA entry point. No external resources are required.
#[no_mangle]
pub unsafe extern "C" fn check_session_policy() -> i32 {
    use windows::Win32::Foundation::E_FAIL;

    #[derive(Default)]
    struct Probe {
        writes: Cell<usize>,
        reads: Cell<usize>,
        disabled: Cell<bool>,
        reject: bool,
        fail: bool,
        read_error: bool,
    }
    impl Border for Probe {
        fn disable(&self) -> WinResult<()> {
            self.writes.set(self.writes.get() + 1);
            if self.fail {
                return Err(E_FAIL.into());
            }
            if !self.reject {
                self.disabled.set(true);
            }
            Ok(())
        }
        fn required(&self) -> WinResult<bool> {
            self.reads.set(self.reads.get() + 1);
            if self.read_error {
                return Err(E_FAIL.into());
            }
            Ok(!self.disabled.get())
        }
    }

    for count in 1..=2 {
        for run in 0..6 {
            let mut streams = [Probe::default(), Probe::default()];
            let allow = run != 0;
            let last = &mut streams[count - 1];
            last.reject = run == 2;
            last.fail = run == 3;
            last.read_error = run == 4;
            let mut states = [0; 2];
            let mut starts = 0;
            let active = &streams[..count];
            if start_sessions(active, allow, Some(&mut states[..count]), |i, _| {
                require(
                    i == starts && active.iter().all(|s| s.writes.get() == allow as usize),
                    "Both sessions must be configured before any start",
                )?;
                starts += 1;
                Ok(())
            })
            .is_err()
                || starts != count
            {
                return 1;
            }
            for (i, stream) in active.iter().enumerate() {
                let expected = if (run == 3 || run == 4) && i == count - 1 {
                    -1
                } else if !allow || (run == 2 && i == count - 1) {
                    1
                } else {
                    2
                };
                if states[i] != expected {
                    return 2;
                }
                if stream.writes.get() != allow as usize {
                    return 3;
                }
                if stream.reads.get() != usize::from(!stream.fail) {
                    return 5;
                }
            }
            if count == 1
                && (states[1] != 0 || streams[1].writes.get() != 0 || streams[1].reads.get() != 0)
            {
                return 4;
            }
        }
    }
    let lab = [Probe::default()];
    if start_sessions(&lab, true, None, |_, _| Ok(())).is_err()
        || lab[0].writes.get() != 0
        || lab[0].reads.get() != 0
    {
        return 6;
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_regions_force_full_copy_but_device_and_access_errors_propagate() {
        use windows::Win32::{
            Foundation::{E_ACCESSDENIED, RO_E_CLOSED},
            Graphics::Dxgi::{DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_DEVICE_REMOVED},
        };
        for code in [
            E_ACCESSDENIED,
            RO_E_CLOSED,
            DXGI_ERROR_ACCESS_LOST,
            DXGI_ERROR_DEVICE_REMOVED,
        ] {
            assert!(!metadata_missing(&Error::from(code)));
        }
        for code in [E_BOUNDS, E_CHANGED_STATE, E_NOTIMPL, DXGI_ERROR_MORE_DATA] {
            assert!(metadata_missing(&Error::from(code)));
        }
        let mut damage = Damage::new(SizeInt32 {
            Width: 96,
            Height: 32,
        });
        let mut stats = Metrics::default();
        let mut tiles = [0; 3];
        let mut counts = [0; 5];
        let pixel = RectInt32 {
            X: 1,
            Y: 0,
            Width: 1,
            Height: 1,
        };
        for count in [0, 4097, 65, 1, 4096] {
            let mut calls = 0;
            let complete = damage
                .report(count, &mut stats, |offset, slice| {
                    calls += 1;
                    slice.fill(pixel);
                    if count == 65 && offset == 64 {
                        return Ok(0);
                    }
                    Ok(slice.len() as u32)
                })
                .unwrap();
            damage.finish_frame(false, !complete, &mut stats);
            damage.consume(&mut tiles, &mut counts);
            assert_eq!(counts[0], 1);
            assert_eq!(complete, matches!(count, 1 | 4096));
            if complete {
                assert_eq!(tiles, [1, 0, 0]);
                assert_eq!(counts[1], count as i32);
            } else {
                assert_eq!(tiles, [1; 3]);
                assert_eq!(counts[3], 1);
            }
            assert_eq!(
                calls,
                match count {
                    1 => 1,
                    65 => 2,
                    4096 => 64,
                    _ => 0,
                }
            );
        }
    }

    #[test]
    fn whole_surface_union_retains_frame_counts_and_resets_at_snapshot() {
        let mut damage = Damage::new(SizeInt32 {
            Width: 64,
            Height: 32,
        });
        let mut stats = Metrics::default();
        let mut tiles = [0; 2];
        let mut counts = [0; 5];
        let pixel = RectInt32 {
            X: 0,
            Y: 0,
            Width: 1,
            Height: 1,
        };
        for rect in [
            pixel,
            RectInt32 {
                Width: 64,
                Height: 32,
                ..pixel
            },
            pixel,
        ] {
            assert!(damage.mark(rect, &mut stats));
            damage.finish_frame(false, false, &mut stats);
        }
        damage.consume(&mut tiles, &mut counts);
        assert_eq!(counts, [3, 3, 1, 0, 2]);
        assert_eq!(tiles, [1, 1]);
        assert!(damage.mark(pixel, &mut stats));
        damage.finish_frame(false, false, &mut stats);
        damage.consume(&mut tiles, &mut counts);
        assert_eq!(counts, [1, 1, 0, 0, 1]);
        assert_eq!(tiles, [1, 0]);
    }

    #[test]
    fn border_permission_controls_both_sessions() {
        assert_eq!(unsafe { check_session_policy() }, 0);
    }

    #[test]
    fn damage_unions_tiles_and_falls_back_to_full_for_uncertain_frames() {
        let mut damage = Damage::new(SizeInt32 {
            Width: 65,
            Height: 64,
        });
        let mut metrics = Metrics::default();
        let mut tiles = [0; 6];
        let mut counts = [0; 5];
        let crossing = RectInt32 {
            X: 31,
            Y: 31,
            Width: 2,
            Height: 2,
        };
        assert!(damage.mark(crossing, &mut metrics));
        damage.finish_frame(true, false, &mut metrics);
        damage.consume(&mut tiles, &mut counts);
        assert_eq!(counts, [1, 1, 0, 0, 6]);
        assert_eq!(tiles, [1; 6]);
        assert!(damage.mark(crossing, &mut metrics));
        damage.finish_frame(false, false, &mut metrics);
        assert!(damage.mark(
            RectInt32 {
                X: 64,
                Y: 63,
                Width: 1,
                Height: 1
            },
            &mut metrics
        ));
        damage.finish_frame(false, false, &mut metrics);
        damage.consume(&mut tiles, &mut counts);
        assert_eq!(tiles, [1, 1, 0, 1, 1, 1]);
        assert_eq!(counts, [2, 2, 0, 0, 5]);
        assert!(!damage.mark(
            RectInt32 {
                X: i32::MAX,
                ..crossing
            },
            &mut metrics
        ));
        damage.finish_frame(false, true, &mut metrics);
        damage.consume(&mut tiles, &mut counts);
        assert_eq!(counts, [1, 0, 0, 1, 6]);
        assert_eq!((metrics.frames, metrics.rects), (4, 3));
        damage.consume(&mut tiles, &mut counts);
        assert_eq!(counts, [0; 5]);
        assert_eq!(tiles, [0; 6]);
    }
}
