//! Thread-owned D3D11 and Media Foundation runtime, with optional GPU counters.
use crate::encode::write;
use std::{ffi::c_void, mem::size_of, ptr::null_mut};
use windows::{
    core::{s, w, Interface},
    Win32::{
        Foundation::*,
        Graphics::{
            Direct3D::*,
            Direct3D10::ID3D10Multithread,
            Direct3D11::*,
            Dxgi::{Common::*, *},
            Gdi::{GetMonitorInfoW, MONITORINFO},
        },
        Media::MediaFoundation::{MFShutdown, MFStartup, MFSTARTUP_FULL, MF_VERSION},
        System::{
            LibraryLoader::{GetModuleHandleW, GetProcAddress},
            Performance::*,
            ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
            SystemInformation::{GetTickCount64, OSVERSIONINFOW},
            Threading::{GetCurrentProcess, GetCurrentProcessId, GetProcessTimes},
            WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED},
        },
        UI::WindowsAndMessaging::MONITORINFOF_PRIMARY,
    },
};

type Handle = *mut c_void;
const MIB: f64 = 1048576.0;

unsafe fn has_display(adapter: &IDXGIAdapter, lane: i32) -> bool {
    for i in 0.. {
        let Ok(output) = adapter.EnumOutputs(i) else {
            break;
        };
        let Ok(desc) = output.GetDesc() else { continue };
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if desc.AttachedToDesktop.as_bool()
            && GetMonitorInfoW(desc.Monitor, &mut info).as_bool()
            && i32::from(info.dwFlags & MONITORINFOF_PRIMARY == 0) == lane
        {
            return true;
        }
    }
    false
}

struct Runtime {
    com: bool,
    mf: bool,
}

impl Runtime {
    unsafe fn open() -> Self {
        let com = RoInitialize(RO_INIT_MULTITHREADED).is_ok();
        let mf = com && MFStartup(MF_VERSION, MFSTARTUP_FULL).is_ok();
        Self { com, mf }
    }
    unsafe fn stop_mf(&mut self) {
        if self.mf {
            let _ = MFShutdown();
            self.mf = false;
        }
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        unsafe {
            self.stop_mf();
            if self.com {
                RoUninitialize();
            }
        }
    }
}

struct Platform {
    adapter: Option<IDXGIAdapter3>,
    context: ID3D11DeviceContext,
    device: ID3D11Device,
    counters: Counters,
    copy: f64,
    // The apartment must outlive all COM interface releases.
    runtime: Runtime,
}

impl Drop for Platform {
    fn drop(&mut self) {
        unsafe {
            self.counters = Counters::default();
            self.context.ClearState();
            self.context.Flush();
            self.runtime.stop_mf();
        }
    }
}

impl Platform {
    unsafe fn device(
        adapter: Option<&IDXGIAdapter>,
    ) -> Option<(ID3D11Device, ID3D11DeviceContext)> {
        let (driver, flags) = if adapter.is_some() {
            (
                D3D_DRIVER_TYPE_UNKNOWN,
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
            )
        } else {
            (D3D_DRIVER_TYPE_WARP, D3D11_CREATE_DEVICE_BGRA_SUPPORT)
        };
        let (mut device, mut context) = (None, None);
        D3D11CreateDevice(
            adapter,
            driver,
            HMODULE::default(),
            flags,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )
        .ok()?;
        Some((device?, context?))
    }

    unsafe fn open(mode: i32, name: &mut String) -> Option<Self> {
        let runtime = Runtime::open();
        let counters = Counters::default();
        if mode == 1 {
            *name = "WARP (software test device)".into();
            let (device, context) = Self::device(None)?;
            return Some(Self {
                device,
                context,
                adapter: None,
                counters,
                copy: -1.,
                runtime,
            });
        }
        let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        let preferred = factory.cast::<IDXGIFactory6>().ok();
        for i in 0.. {
            let adapter: IDXGIAdapter1 = match preferred.as_ref() {
                Some(factory) => {
                    factory.EnumAdapterByGpuPreference(i, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE)
                }
                None => factory.EnumAdapters1(i),
            }
            .ok()?;
            let Ok(desc) = adapter.GetDesc1() else {
                continue;
            };
            if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0
                || (mode >= 2 && !has_display(&adapter, mode - 2))
            {
                continue;
            }
            let Some((device, context)) = Self::device(Some(&adapter)) else {
                continue;
            };
            if let Ok(lock) = device.cast::<ID3D10Multithread>() {
                let _ = lock.SetMultithreadProtected(true);
            }
            let end = desc
                .Description
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(desc.Description.len());
            *name = String::from_utf16_lossy(&desc.Description[..end]);
            if let Ok(v) = adapter.CheckInterfaceSupport(&IDXGIDevice::IID) {
                name.push_str(&format!(
                    "  /  {}.{}.{}.{}",
                    (v >> 48) as u16,
                    (v >> 32) as u16,
                    (v >> 16) as u16,
                    v as u16
                ));
            }
            return Some(Self {
                device,
                context,
                adapter: adapter.cast().ok(),
                counters,
                copy: -1.,
                runtime,
            });
        }
        None
    }
    unsafe fn video_memory(&self) -> Option<DXGI_QUERY_VIDEO_MEMORY_INFO> {
        let mut memory = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
        self.adapter
            .as_ref()?
            .QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut memory)
            .ok()?;
        Some(memory)
    }
}

#[derive(Default)]
struct Counters {
    query: PDH_HQUERY,
    counter: PDH_HCOUNTER,
    last: u64,
    process: String,
}

impl Drop for Counters {
    fn drop(&mut self) {
        if !self.query.is_invalid() {
            unsafe {
                PdhCloseQuery(self.query);
            }
        }
    }
}

impl Counters {
    fn record(&self, name: &str, value: f64, values: &mut [f64; 6], copy: &mut f64) {
        if !name.starts_with(&self.process) {
            return;
        }
        values[3] = values[3].max(value);
        if name.contains("engtype_Copy") {
            *copy = copy.max(value);
        }
        if name.contains("engtype_VideoEncode") {
            values[4] = values[4].max(value);
        }
        if name.contains("engtype_VideoDecode") {
            values[5] = values[5].max(value);
        }
    }
    // Start the baseline after the capture sessions exist. Missing counters
    // or an allocation failure leave the optional measurements at -1.
    unsafe fn collect(&mut self, values: &mut [f64; 6], copy: &mut f64) {
        if self.query.is_invalid() {
            self.process = format!("pid_{}_", GetCurrentProcessId());
            if PdhOpenQueryW(None, 0, &mut self.query) != 0
                || PdhAddEnglishCounterW(
                    self.query,
                    w!("\\GPU Engine(*)\\Utilization Percentage"),
                    0,
                    &mut self.counter,
                ) != 0
            {
                return;
            }
            PdhCollectQueryData(self.query);
            self.last = GetTickCount64();
            return;
        }
        let now = GetTickCount64();
        if self.counter.is_invalid() || now.wrapping_sub(self.last) < 150 {
            return;
        }
        self.last = now;
        if PdhCollectQueryData(self.query) != 0 {
            return;
        }
        let (mut bytes, mut count) = (0, 0);
        if PdhGetFormattedCounterArrayW(self.counter, PDH_FMT_DOUBLE, &mut bytes, &mut count, None)
            != PDH_MORE_DATA
            || !(1..=16_000_000).contains(&bytes)
        {
            return;
        }
        // PDH stores both aligned records and trailing instance names here.
        let n = (bytes as usize).div_ceil(size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>());
        let mut memory = Vec::new();
        if memory.try_reserve_exact(n).is_err() {
            return;
        }
        memory.resize(n, PDH_FMT_COUNTERVALUE_ITEM_W::default());
        if PdhGetFormattedCounterArrayW(
            self.counter,
            PDH_FMT_DOUBLE,
            &mut bytes,
            &mut count,
            Some(memory.as_mut_ptr()),
        ) != 0
        {
            return;
        }
        for item in memory.iter().take(count as usize) {
            if item.szName.is_null() || item.FmtValue.CStatus > PDH_CSTATUS_NEW_DATA {
                continue;
            }
            self.record(
                &String::from_utf16_lossy(item.szName.as_wide()),
                item.FmtValue.Anonymous.doubleValue,
                values,
                copy,
            );
        }
    }
}

pub unsafe fn platform_open(
    mode: i32,
    device: *mut Handle,
    mf: *mut i32,
    name: *mut u8,
    cap: i32,
) -> Handle {
    if device.is_null() || mf.is_null() || name.is_null() || cap <= 0 {
        return null_mut();
    }
    *device = null_mut();
    *mf = 0;
    let mut gpu = "DXGI unavailable".to_owned();
    let platform = Platform::open(mode, &mut gpu);
    write(name, cap, &gpu);
    let Some(platform) = platform else {
        return null_mut();
    };
    *mf = platform.runtime.mf.into();
    *device = platform.device.as_raw();
    Box::into_raw(Box::new(platform)).cast()
}

pub unsafe fn platform_close(handle: Handle) {
    if !handle.is_null() {
        drop(Box::from_raw(handle.cast::<Platform>()));
    }
}

pub unsafe fn texture_new(handle: Handle, w: i32, h: i32) -> Handle {
    let Some(platform) = handle.cast::<Platform>().as_ref() else {
        return null_mut();
    };
    if w <= 0 || h <= 0 {
        return null_mut();
    }
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w as u32,
        Height: h as u32,
        MipLevels: 1,
        ArraySize: 1,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        BindFlags: (D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET).0 as u32,
        ..Default::default()
    };
    let mut texture = None;
    if platform
        .device
        .CreateTexture2D(&desc, None, Some(&mut texture))
        .is_err()
    {
        return null_mut();
    }
    texture.map_or(null_mut(), |texture| texture.into_raw())
}

pub unsafe fn texture_upload(handle: Handle, t: Handle, pixels: *const u8, w: i32) {
    let Some(platform) = handle.cast::<Platform>().as_ref() else {
        return;
    };
    let Some(texture) = ID3D11Texture2D::from_raw_borrowed(&t) else {
        return;
    };
    if !pixels.is_null() && (1..=i32::MAX / 4).contains(&w) {
        platform
            .context
            .UpdateSubresource(texture, 0, None, pixels.cast(), w as u32 * 4, 0);
    }
}

pub unsafe fn texture_free(t: Handle) {
    if !t.is_null() {
        drop(ID3D11Texture2D::from_raw(t));
    }
}

pub unsafe fn process_ms() -> f64 {
    let (mut kernel, mut user) = (FILETIME::default(), FILETIME::default());
    if GetProcessTimes(
        GetCurrentProcess(),
        &mut FILETIME::default(),
        &mut FILETIME::default(),
        &mut kernel,
        &mut user,
    )
    .is_err()
    {
        return -1.;
    }
    let ticks = |t: FILETIME| ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64;
    (ticks(kernel) + ticks(user)) as f64 / 10000.
}

enum Sample {
    MemoryOnly,
    LiveWithEngines,
    PeakWithEngines,
}

unsafe fn sample_memory(handle: Handle, values: *mut f64, mode: Sample) {
    let Some(values) = values.cast::<[f64; 6]>().as_mut() else {
        return;
    };
    *values = [-1.; 6];
    let mut mem = PROCESS_MEMORY_COUNTERS::default();
    if GetProcessMemoryInfo(
        GetCurrentProcess(),
        &mut mem,
        size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
    )
    .is_ok()
    {
        // The process peak includes previous benchmark phases.
        values[0] = (if matches!(mode, Sample::PeakWithEngines) {
            mem.PeakWorkingSetSize
        } else {
            mem.WorkingSetSize
        }) as f64
            / MIB;
    }
    if let Some(platform) = handle.cast::<Platform>().as_mut() {
        if let Some(memory) = platform.video_memory() {
            values[1] = memory.CurrentUsage as f64 / MIB;
        }
        if !matches!(mode, Sample::MemoryOnly) {
            platform.counters.collect(values, &mut platform.copy);
        }
    }
}

pub unsafe fn sample(handle: Handle, values: *mut f64) {
    sample_memory(handle, values, Sample::PeakWithEngines);
}

pub unsafe fn live_sample(handle: Handle, values: *mut f64) {
    sample_memory(handle, values, Sample::LiveWithEngines);
}

/// The recording path never opens the system-wide GPU Engine wildcard.
pub unsafe fn live_memory(handle: Handle, values: *mut f64) {
    sample_memory(handle, values, Sample::MemoryOnly);
}

pub unsafe fn win_build() -> i32 {
    let Ok(module) = GetModuleHandleW(w!("ntdll.dll")) else {
        return 0;
    };
    let Some(raw) = GetProcAddress(module, s!("RtlGetVersion")) else {
        return 0;
    };
    let get_version: unsafe extern "system" fn(*mut OSVERSIONINFOW) -> i32 =
        std::mem::transmute(raw);
    let mut version = OSVERSIONINFOW {
        dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    if get_version(&mut version) == 0 {
        version.dwBuildNumber as i32
    } else {
        0
    }
}

pub unsafe fn gpu_headroom(handle: Handle) -> f64 {
    handle
        .cast::<Platform>()
        .as_ref()
        .and_then(|p| p.video_memory())
        .map_or(-1., |m| {
            m.Budget.saturating_sub(m.CurrentUsage) as f64 / MIB
        })
}

pub unsafe fn live_reset(handle: Handle) {
    if let Some(platform) = handle.cast::<Platform>().as_mut() {
        platform.counters = Counters::default();
    }
}

pub unsafe fn shares_display(handle: Handle, lane: i32) -> i32 {
    handle
        .cast::<Platform>()
        .as_ref()
        .and_then(|p| p.adapter.as_ref())
        .is_some_and(|a| has_display(a, lane))
        .into()
}

pub unsafe fn gpu_copy(handle: Handle) -> f64 {
    handle.cast::<Platform>().as_ref().map_or(-1., |p| p.copy)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn memory_samples_do_not_initialize_pdh() {
        unsafe {
            let mut p = Platform::open(1, &mut String::new()).expect("WARP test device");
            let handle = std::ptr::addr_of_mut!(p).cast();
            let mut values = [0.; 6];
            for _ in 0..2 {
                live_memory(handle, values.as_mut_ptr());
                assert!(values[0] > 0.);
                // WARP has no adapter. No missing measurement is a zero.
                assert_eq!(&values[1..], &[-1.; 5]);
                assert!(p.counters.query.is_invalid());
                assert!(p.counters.process.is_empty());
            }
            // The PID filter is initialized even if PDH is unavailable.
            live_sample(handle, values.as_mut_ptr());
            assert_eq!(
                p.counters.process,
                format!("pid_{}_", GetCurrentProcessId())
            );
        }
    }

    #[test]
    fn gpu_peaks_only_include_this_pid() {
        let counters = Counters {
            process: "pid_42_".into(),
            ..Default::default()
        };
        let (mut v, mut copy) = ([-1.; 6], -1.);
        for (name, value) in [
            ("pid_420_engtype_Copy", 98.),
            ("pid_42_engtype_Copy", 8.),
            ("pid_42_engtype_Copy", 4.),
            ("pid_42_engtype_VideoEncode", 3.),
            ("pid_42_engtype_VideoDecode", 15.),
        ] {
            counters.record(name, value, &mut v, &mut copy);
        }
        assert_eq!(copy, 8.);
        assert_eq!(v, [-1., -1., -1., 15., 3., 15.]);
    }
}
