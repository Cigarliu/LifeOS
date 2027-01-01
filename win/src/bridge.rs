//! Win32 operations used by the capture engine, vault and local index.
mod title;
use std::{ffi::c_void, mem::size_of, ptr, slice};
pub use title::local_app_title;
use windows::{
    core::{Interface, BOOL, PCWSTR, PWSTR},
    Win32::{
        Foundation::*,
        Graphics::{
            Direct3D11::*,
            Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED},
            Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
            Gdi::*,
        },
        Security::Cryptography::{
            CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
        },
        System::{
            Power::{CallNtPowerInformation, SystemBatteryState, SYSTEM_BATTERY_STATE},
            ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX},
            Threading::{
                GetCurrentProcess, OpenProcess, QueryFullProcessImageNameW,
                PROCESS_QUERY_LIMITED_INFORMATION,
            },
            WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED},
        },
        UI::{
            Shell::{SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON},
            WindowsAndMessaging::*,
        },
    },
};

pub unsafe fn monitors() -> i32 {
    GetSystemMetrics(SM_CMONITORS)
}

pub unsafe fn mta() -> i32 {
    RoInitialize(RO_INIT_MULTITHREADED).is_ok().into()
}

pub unsafe fn uninit() {
    RoUninitialize();
}

// Transfer ownership of the DPAPI allocation to the caller's LocalBlob.
pub unsafe fn protect_blob(encrypt: i32, p: *const u8, len: u32, q: *mut *mut u8) -> i32 {
    if q.is_null() || (p.is_null() && len != 0) {
        return -1;
    }
    *q = ptr::null_mut();
    let src = CRYPT_INTEGER_BLOB {
        cbData: len,
        pbData: p.cast_mut(),
    };
    let mut dst = CRYPT_INTEGER_BLOB::default();
    let status = if encrypt != 0 {
        CryptProtectData(
            &src,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut dst,
        )
    } else {
        CryptUnprotectData(
            &src,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut dst,
        )
    };
    if status.is_err() {
        return -1;
    }
    if dst.cbData > i32::MAX as u32 {
        release_blob(dst.pbData);
        return -1;
    }
    *q = dst.pbData;
    dst.cbData as i32
}

pub unsafe fn release_blob(p: *mut u8) {
    if !p.is_null() {
        let _ = LocalFree(Some(HLOCAL(p.cast())));
    }
}

// The OCR worker owns just RGB24. Always unmap the staging surface on this thread.
unsafe fn read_pixels(raw: *mut c_void, out: *mut u8, w: i32, h: i32, rgb: bool) -> Option<()> {
    if out.is_null() || w <= 0 || h <= 0 {
        return None;
    }
    let texture = ID3D11Texture2D::from_raw_borrowed(&raw)?;
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    texture.GetDesc(&mut desc);
    if desc.Width != w as u32
        || desc.Height != h as u32
        || desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM
    {
        return None;
    }
    desc.Usage = D3D11_USAGE_STAGING;
    desc.BindFlags = 0;
    desc.MiscFlags = 0;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
    let device = texture.GetDevice().ok()?;
    let context = device.GetImmediateContext().ok()?;
    let mut staging = None;
    device
        .CreateTexture2D(&desc, None, Some(&mut staging))
        .ok()?;
    let staging = staging?;
    copy_pixels(&context, texture, &staging, out, w, h, rgb)
}

#[inline]
unsafe fn copy_pixels(
    context: &ID3D11DeviceContext,
    texture: &ID3D11Texture2D,
    staging: &ID3D11Texture2D,
    out: *mut u8,
    w: i32,
    h: i32,
    rgb: bool,
) -> Option<()> {
    context.CopyResource(staging, texture);
    // OCR can retry on the next sample. Do not hold the recording loop
    // indefinitely while the GPU is busy or a device is being removed.
    let pixels =
        crate::encode::read_map_timeout(context, staging, std::time::Duration::from_millis(200))
            .ok()?;
    let row = w as usize * 4;
    let pitch = pixels.RowPitch as usize;
    let valid = !pixels.pData.is_null() && pitch >= row;
    if valid {
        for y in 0..h as usize {
            let src = pixels.pData.cast::<u8>().add(y * pitch);
            if rgb {
                let len = w as usize * 3;
                let dst = slice::from_raw_parts_mut(out.add(y * len), len);
                for (bgra, rgb) in slice::from_raw_parts(src, row)
                    .chunks_exact(4)
                    .zip(dst.chunks_exact_mut(3))
                {
                    rgb.copy_from_slice(&[bgra[2], bgra[1], bgra[0]]);
                }
            } else {
                ptr::copy_nonoverlapping(src, out.add(y * row), row);
            }
        }
    }
    context.Unmap(staging, 0);
    valid.then_some(())
}

// WARP experiment only. Each batch owns one staging surface on this thread.
// The ordinary read_rgb and read_bgra paths never retain a surface.
#[cfg(feature = "qa")]
#[derive(Default)]
pub struct ReadbackBatch(Option<ID3D11Texture2D>);

#[cfg(feature = "qa")]
impl ReadbackBatch {
    /// # Safety
    /// raw must point to a live, single-sample texture on the calling thread.
    pub unsafe fn rgb(&mut self, raw: *mut c_void, w: i32, h: i32) -> Option<Vec<u8>> {
        if !(2..=8192).contains(&w) || !(2..=8192).contains(&h) {
            return None;
        }
        let n = w as usize * h as usize * 3;
        let mut out = Vec::new();
        out.try_reserve_exact(n).ok()?;
        let texture = ID3D11Texture2D::from_raw_borrowed(&raw)?;
        let device = texture.GetDevice().ok()?;
        let context = device.GetImmediateContext().ok()?;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        texture.GetDesc(&mut desc);
        if desc.Width != w as u32
            || desc.Height != h as u32
            || desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM
            || desc.SampleDesc.Count != 1
            || desc.ArraySize != 1
            || desc.MipLevels != 1
        {
            return None;
        }
        if let Some(stage) = &self.0 {
            let mut prev = D3D11_TEXTURE2D_DESC::default();
            stage.GetDesc(&mut prev);
            if stage.GetDevice().ok()? != device
                || prev.Width != desc.Width
                || prev.Height != desc.Height
                || prev.Format != desc.Format
            {
                return None;
            }
        } else {
            desc.Usage = D3D11_USAGE_STAGING;
            desc.BindFlags = 0;
            desc.MiscFlags = 0;
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            device
                .CreateTexture2D(&desc, None, Some(&mut self.0))
                .ok()?;
        }
        copy_pixels(
            &context,
            texture,
            self.0.as_ref()?,
            out.as_mut_ptr(),
            w,
            h,
            true,
        )?;
        // copy_pixels initialized all n bytes and unmapped the surface.
        out.set_len(n);
        Some(out)
    }
}

pub unsafe fn read_bgra(texture: *mut c_void, out: *mut u8, w: i32, h: i32) -> i32 {
    read_pixels(texture, out, w, h, false).is_some().into()
}

pub unsafe fn read_rgb(texture: *mut c_void, out: *mut u8, w: i32, h: i32) -> i32 {
    read_pixels(texture, out, w, h, true).is_some().into()
}

pub unsafe fn resident_memory(mib: *mut f64) -> i32 {
    let cb = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    let mut mem = PROCESS_MEMORY_COUNTERS_EX {
        cb,
        ..Default::default()
    };
    if mib.is_null()
        || GetProcessMemoryInfo(GetCurrentProcess(), ptr::addr_of_mut!(mem).cast(), cb).is_err()
    {
        return 0;
    }
    *mib = mem.WorkingSetSize as f64 / 1048576.;
    *mib.add(1) = mem.PrivateUsage as f64 / 1048576.;
    1
}

struct Location {
    screen: i32,
    hwnd: HWND,
}

unsafe extern "system" fn visible(h: HWND, param: LPARAM) -> BOOL {
    if !IsWindowVisible(h).as_bool()
        || IsIconic(h).as_bool()
        || GetWindow(h, GW_OWNER).is_ok()
        || GetWindowLongPtrW(h, GWL_EXSTYLE) & WS_EX_TOOLWINDOW.0 as isize != 0
    {
        return true.into();
    }
    let mut r = RECT::default();
    let mut cloaked = 0u32;
    if GetWindowRect(h, &mut r).is_err()
        || r.right.saturating_sub(r.left) < 100
        || r.bottom.saturating_sub(r.top) < 72
        || (DwmGetWindowAttribute(h, DWMWA_CLOAKED, ptr::addr_of_mut!(cloaked).cast(), 4).is_ok()
            && cloaked != 0)
    {
        return true.into();
    }
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let location = &mut *(param.0 as *mut Location);
    if !GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONULL), &mut info).as_bool()
        || i32::from(info.dwFlags & MONITORINFOF_PRIMARY == 0) != location.screen
    {
        return true.into();
    }
    location.hwnd = h;
    false.into()
}

// Icon and version lookups use a transient path, never the window title.
pub fn app_label(screen: i32) -> Option<(String, [u16; 1024])> {
    let mut file = [0u16; 1024];
    // SAFETY: both callbacks and the process query are synchronous. The
    // caller receives an owned path, with space for its terminating NUL.
    unsafe {
        let mut loc = Location {
            screen,
            hwnd: HWND::default(),
        };
        let _ = EnumWindows(Some(visible), LPARAM(ptr::addr_of_mut!(loc) as isize));
        let (mut id, mut n) = (0, 1024);
        if loc.hwnd.is_invalid() || GetWindowThreadProcessId(loc.hwnd, Some(&mut id)) == 0 {
            return None;
        }
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id) else {
            return None;
        };
        let status = QueryFullProcessImageNameW(
            process,
            Default::default(),
            PWSTR(file.as_mut_ptr()),
            &mut n,
        );
        let _ = CloseHandle(process);
        if status.is_err() || n >= 1024 {
            return None;
        }
        let path = &file[..n as usize];
        let start = path.iter().rposition(|&c| c == b'\\' as u16)?;
        let name = &path[start + 1..];
        let end = name
            .iter()
            .rposition(|&c| c == b'.' as u16)
            .unwrap_or(name.len());
        let text = String::from_utf16_lossy(&name[..end]);
        (!text.is_empty() && text.len() < 512).then_some((text, file))
    }
}

pub fn app_icon(file: &[u16], out: &mut [u8; 4096]) -> bool {
    let Some(path) = title::local_path(file) else {
        return false;
    };
    // SAFETY: the DIB is 32 x 32 x 4 bytes and out has that exact extent.
    unsafe {
        let mut info = SHFILEINFOW::default();
        if SHGetFileInfoW(
            PCWSTR(path.as_ptr()),
            Default::default(),
            Some(&mut info),
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        ) == 0
        {
            return false;
        }
        let dc = CreateCompatibleDC(None);
        let mut bi = BITMAPINFO::default();
        bi.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: 32,
            biHeight: -32,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        };
        let mut bits = ptr::null_mut();
        let mut ok = false;
        if let Ok(bitmap) = CreateDIBSection(Some(dc), &bi, DIB_RGB_COLORS, &mut bits, None, 0) {
            if !bits.is_null() && !dc.is_invalid() {
                let prev = SelectObject(dc, bitmap.into());
                ptr::write_bytes(bits.cast::<u8>(), 255, 4096);
                ok = DrawIconEx(dc, 0, 0, info.hIcon, 32, 32, 0, None, DI_NORMAL).is_ok();
                let _ = GdiFlush();
                ptr::copy_nonoverlapping(bits.cast::<u8>(), out.as_mut_ptr(), 4096);
                SelectObject(dc, prev);
            }
            let _ = DeleteObject(bitmap.into());
        }
        let _ = DeleteDC(dc);
        let _ = DestroyIcon(info.hIcon);
        ok
    }
}

// Optional whole-machine discharge rate, never a process power estimate.
pub unsafe fn battery_watts() -> f64 {
    let mut state = SYSTEM_BATTERY_STATE::default();
    if CallNtPowerInformation(
        SystemBatteryState,
        None,
        0,
        Some(ptr::addr_of_mut!(state).cast()),
        size_of::<SYSTEM_BATTERY_STATE>() as u32,
    )
    .0 != 0
        || !state.BatteryPresent
        || !state.Discharging
        || state.AcOnLine
    {
        return -1.;
    }
    let rate = state.Rate as i32;
    if rate < 0 && rate != i32::MIN {
        -(rate as f64) / 1000.
    } else {
        -1.
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::*;

    #[test]
    fn warp_readback_respects_pitch_and_channel_order() {
        unsafe {
            let (mut device, mut mf, mut name) = (ptr::null_mut(), 0, [0; 64]);
            let platform = platform_open(1, &mut device, &mut mf, name.as_mut_ptr(), 64);
            assert!(!platform.is_null());
            let texture = texture_new(platform, 2, 2);
            assert!(!texture.is_null());
            let bgra = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16];
            texture_upload(platform, texture, bgra.as_ptr(), 2);
            let mut pixels = [0; 16];
            assert_eq!(read_bgra(texture, pixels.as_mut_ptr(), 2, 2), 1);
            assert_eq!(pixels, bgra);
            assert_eq!(read_rgb(texture, pixels.as_mut_ptr(), 2, 2), 1);
            assert_eq!(&pixels[..12], &[3, 2, 1, 7, 6, 5, 11, 10, 9, 15, 14, 13]);
            assert_eq!(read_rgb(texture, pixels.as_mut_ptr(), 1, 2), 0);
            texture_free(texture);
            platform_close(platform);
        }
    }
}
