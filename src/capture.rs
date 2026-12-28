//! One explicitly chosen foreground HWND per capture session. No desktop fallback.
//! The worker owns the immediate D3D context. WinRT callbacks only set atomic flags.
use std::hash::{DefaultHasher, Hasher};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::{Duration, Instant};
use windows::{
    core::{factory, Error, IInspectable, Interface, Result as WinResult},
    Foundation::{TimeSpan, TypedEventHandler},
    Graphics::{
        Capture::{
            Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem,
            GraphicsCaptureSession,
        },
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
        SizeInt32,
    },
    Win32::{
        Foundation::{E_FAIL, HMODULE, HWND},
        Graphics::{
            Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN},
            Direct3D11::*,
            Dxgi::{
                Common::DXGI_FORMAT_B8G8R8A8_UNORM, CreateDXGIFactory1, IDXGIAdapter,
                IDXGIAdapter1, IDXGIDevice, IDXGIFactory1,
            },
            Gdi::{MonitorFromWindow, MONITOR_DEFAULTTONEAREST},
        },
        System::WinRT::{
            Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess},
            Graphics::Capture::IGraphicsCaptureItemInterop,
        },
        UI::WindowsAndMessaging::{
            GetForegroundWindow, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
        },
    },
};

#[path = "gpu.rs"]
mod gpu;

const PIXEL_FORMAT: DirectXPixelFormat = DirectXPixelFormat::B8G8R8A8UIntNormalized;
const BUFFERS: i32 = 2;
const INTERVAL: Duration = Duration::from_millis(800);
type Sample = (u32, u32, Vec<u8>);

pub struct Grabber {
    hwnd: HWND,
    pid: u32,
    item: GraphicsCaptureItem,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    ready: Arc<AtomicBool>,
    closed: Arc<AtomicBool>,
    ready_token: i64,
    closed_token: i64,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    winrt_device: IDirect3DDevice,
    staging: Option<ID3D11Texture2D>,
    filter: Option<gpu::TileFilter>,
    software: bool,
    previous_cpu: Option<u64>,
    size: SizeInt32,
    next_read: Instant,
    description: String,
    sampled: u64,
    avoided: u64,
    bytes_read: u64,
}

fn fail(message: &'static str) -> Error {
    Error::new(E_FAIL, message)
}

fn foreground_pid(hwnd: HWND) -> Option<u32> {
    let mut pid = 0;
    // No window title, command line, or cross-process memory is needed here.
    unsafe {
        if hwnd.0.is_null()
            || GetForegroundWindow() != hwnd
            || !IsWindowVisible(hwnd).as_bool()
            || IsIconic(hwnd).as_bool()
            || GetWindowThreadProcessId(hwnd, Some(&mut pid)) == 0
            || pid == 0
        {
            return None;
        }
    }
    Some(pid)
}

// Prefer the adapter driving the window's monitor. Hybrid laptops may have
// no physical output on their discrete adapter. DXGI default is hardware only.
fn monitor_adapter(hwnd: HWND) -> Option<IDXGIAdapter> {
    unsafe {
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        for index in 0.. {
            let adapter = factory.EnumAdapters1(index).ok()?;
            for output_index in 0.. {
                let Ok(output) = adapter.EnumOutputs(output_index) else {
                    break;
                };
                if output.GetDesc().is_ok_and(|d| d.Monitor == monitor) {
                    return adapter.cast().ok();
                }
            }
        }
    }
    None
}

fn check_size(size: SizeInt32) -> WinResult<()> {
    // Bound both GPU allocations and CPU buffers before trusting a window size.
    if !(1..=16384).contains(&size.Width)
        || !(1..=16384).contains(&size.Height)
        || size.Width as u64 * size.Height as u64 > 7680 * 4320
    {
        return Err(fail("窗口尺寸不受支持"));
    }
    Ok(())
}

impl Grabber {
    /// Call from a WinRT-initialized worker. Recreate after any error.
    pub fn new(hwnd: isize) -> Result<Self, String> {
        Self::open(HWND(hwnd as *mut _)).map_err(|e| format!("WGC 初始化失败 · {e}"))
    }

    fn open(hwnd: HWND) -> WinResult<Self> {
        let pid = foreground_pid(hwnd).ok_or_else(|| fail("请将所选窗口切到前台"))?;
        if !GraphicsCaptureSession::IsSupported()? {
            return Err(fail("系统不支持 Windows Graphics Capture"));
        }
        let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        let item: GraphicsCaptureItem = unsafe { interop.CreateForWindow(hwnd)? };
        let size = item.Size()?;
        check_size(size)?;

        let adapter = monitor_adapter(hwnd);
        let mut device = None;
        let mut context = None;
        unsafe {
            D3D11CreateDevice(
                adapter.as_ref(),
                if adapter.is_some() {
                    D3D_DRIVER_TYPE_UNKNOWN
                } else {
                    D3D_DRIVER_TYPE_HARDWARE
                },
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
        }
        let device = device.ok_or_else(|| fail("D3D11 设备不可用"))?;
        let context = context.ok_or_else(|| fail("D3D11 上下文不可用"))?;
        // The frame pool may access the same device on a WinRT thread.
        if let Ok(sync) = context.cast::<ID3D11Multithread>() {
            unsafe {
                let _ = sync.SetMultithreadProtected(true);
            }
        }
        let dxgi: IDXGIDevice = device.cast()?;
        let desc = unsafe { dxgi.GetAdapter()?.cast::<IDXGIAdapter1>()?.GetDesc1()? };
        let (gpu, software) = gpu::describe(&desc);
        let winrt_device: IDirect3DDevice =
            unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi)? }.cast()?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &winrt_device,
            PIXEL_FORMAT,
            BUFFERS,
            size,
        )?;
        let session = pool.CreateCaptureSession(&item)?;
        // Keep OS capture indicators. Cursor movement should not create memories.
        let _ = session.SetIsCursorCaptureEnabled(false);
        let pacing = if session
            .SetMinUpdateInterval(TimeSpan {
                Duration: INTERVAL.as_millis() as i64 * 10_000,
            })
            .is_ok()
        {
            "WGC 限频"
        } else {
            "应用限频"
        };
        let ready = Arc::new(AtomicBool::new(false));
        let event = ready.clone();
        let ready_token = pool.FrameArrived(&TypedEventHandler::<
            Direct3D11CaptureFramePool,
            IInspectable,
        >::new(move |_, _| {
            event.store(true, Ordering::Release);
            Ok(())
        }))?;
        let closed = Arc::new(AtomicBool::new(false));
        let event = closed.clone();
        let closed_token = item.Closed(
            &TypedEventHandler::<GraphicsCaptureItem, IInspectable>::new(move |_, _| {
                event.store(true, Ordering::Release);
                Ok(())
            }),
        )?;
        let this = Self {
            hwnd,
            pid,
            item,
            pool,
            session,
            ready,
            closed,
            ready_token,
            closed_token,
            device: device.clone(),
            context,
            winrt_device,
            staging: None,
            previous_cpu: None,
            sampled: 0,
            avoided: 0,
            bytes_read: 0,
            filter: gpu::TileFilter::new(&device, size.Width as u32, size.Height as u32).ok(),
            software,
            size,
            next_read: Instant::now(),
            description: format!("WGC · D3D11 · {gpu} · {pacing} 800 ms"),
        };
        this.verify()?;
        this.session.StartCapture()?;
        Ok(this)
    }

    fn verify(&self) -> WinResult<()> {
        if self.closed.load(Ordering::Acquire) || foreground_pid(self.hwnd) != Some(self.pid) {
            return Err(fail("所选窗口已关闭或离开前台"));
        }
        Ok(())
    }

    pub fn uses_compute(&self) -> bool {
        self.filter.is_some()
    }

    pub fn status(&self) -> String {
        let mode = match (&self.filter, self.software) {
            (None, _) => "CPU 去重",
            (Some(_), true) => "软件 D3D11 分块去重",
            (Some(_), false) => "GPU 分块去重",
        };
        format!("{} · {mode}\n最近窗口会话  {}×{}   /   采样 {}   /   跳过读回 {}   /   图像读回 {:.1} MiB",self.description,self.size.Width,self.size.Height,self.sampled,self.avoided,self.bytes_read as f64/1048576.)
    }

    pub fn poll(&mut self) -> Result<Option<Sample>, String> {
        self.sample().map_err(|e| {
            self.closed.store(true, Ordering::Release);
            let _ = self.session.Close();
            format!("WGC 已暂停 · {e}")
        })
    }

    fn sample(&mut self) -> WinResult<Option<Sample>> {
        self.verify()?;
        if Instant::now() < self.next_read || !self.ready.swap(false, Ordering::AcqRel) {
            return Ok(None);
        }
        // Drain at most a pool's worth of pending frames. Empty success is
        // projected as Error::empty by windows-rs for a null WinRT object.
        let mut newest: Option<Direct3D11CaptureFrame> = None;
        for _ in 0..BUFFERS {
            match self.pool.TryGetNextFrame() {
                Ok(frame) => {
                    if let Some(old) = newest.replace(frame) {
                        old.Close()?;
                    }
                }
                Err(e) if e.code() == Error::empty().code() => break,
                Err(e) => return Err(e),
            }
        }
        let Some(frame) = newest else { return Ok(None) };
        let size = frame.ContentSize()?;
        if size != self.size {
            frame.Close()?;
            drop(frame);
            check_size(size)?;
            self.staging = None;
            self.previous_cpu = None;
            self.filter = None;
            self.pool
                .Recreate(&self.winrt_device, PIXEL_FORMAT, BUFFERS, size)?;
            self.size = size;
            self.filter =
                gpu::TileFilter::new(&self.device, size.Width as u32, size.Height as u32).ok();
            return Ok(None);
        }
        self.next_read = Instant::now() + INTERVAL;
        let sample = self.read(&frame);
        frame.Close()?;
        // A switch during synchronous GPU readback must discard this frame.
        self.verify()?;
        sample
    }

    fn read(&mut self, frame: &Direct3D11CaptureFrame) -> WinResult<Option<Sample>> {
        let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
        let src: ID3D11Texture2D = unsafe { access.GetInterface()? };
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { src.GetDesc(&mut desc) };
        if desc.Width != self.size.Width as u32
            || desc.Height != self.size.Height as u32
            || desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM
            || desc.SampleDesc.Count != 1
            || desc.ArraySize != 1
            || desc.MipLevels != 1
        {
            return Err(fail("WGC 返回的纹理格式或尺寸异常"));
        }

        self.sampled += 1;
        if let Some(filter) = &mut self.filter {
            match filter.needs_readback(&self.context, &src) {
                Ok(false) => {
                    self.avoided += 1;
                    return Ok(None);
                }
                Ok(true) => (),
                // Keep the full image on failure, never a duplicate veto.
                Err(_) => self.filter = None,
            }
        }
        if self.staging.is_none() {
            desc.Usage = D3D11_USAGE_STAGING;
            desc.BindFlags = 0;
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            desc.MiscFlags = 0;
            unsafe {
                self.device
                    .CreateTexture2D(&desc, None, Some(&mut self.staging))?
            };
        }
        let stage = self
            .staging
            .as_ref()
            .ok_or_else(|| fail("D3D11 读回纹理不可用"))?;
        let row = desc.Width as usize * 4;
        let height = desc.Height as usize;
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(row * height)
            .map_err(|_| fail("内存不足"))?;
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // Only accepted samples are read back. Both textures live through the
        // copy and Map. Do not expose undefined D3D row padding to the encoder.
        unsafe {
            self.context.CopyResource(stage, &src);
            self.context
                .Map(stage, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            let pitch = mapped.RowPitch as usize;
            if mapped.pData.is_null() || pitch < row {
                self.context.Unmap(stage, 0);
                return Err(fail("D3D11 返回的行跨度异常"));
            }
            for y in 0..height {
                let start = mapped.pData.cast::<u8>().add(y * pitch);
                bytes.extend_from_slice(std::slice::from_raw_parts(start, row));
            }
            self.context.Unmap(stage, 0);
        }
        // Confirm periodic full refreshes and provide a duplicate guard when
        // compute shaders are unavailable. Keep only a digest, not a CPU frame.
        self.bytes_read += bytes.len() as u64;
        let mut digest = DefaultHasher::new();
        digest.write(&bytes);
        let key = digest.finish();
        if self.previous_cpu.replace(key) == Some(key) {
            return Ok(None);
        }
        Ok(Some((desc.Width, desc.Height, bytes)))
    }
}

impl Drop for Grabber {
    fn drop(&mut self) {
        let _ = self.item.RemoveClosed(self.closed_token);
        let _ = self.pool.RemoveFrameArrived(self.ready_token);
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}
