//! One embedded artwork for Explorer, windows and the notification area.
use super::*;
use lifeos_win::APP_ICON;
use windows::Win32::{
    System::LibraryLoader::{
        FindResourceW, GetModuleHandleW, LoadResource, LockResource, SizeofResource,
    },
    UI::HiDpi::{GetDpiForSystem, GetDpiForWindow, GetSystemMetricsForDpi},
};

// LR_SHARED would allow Windows to reuse a cached handle of a different size.
// Each LoadImageW icon is owned by the calling window or notification entry.
unsafe fn load(size: i32) -> Option<HICON> {
    let module = GetModuleHandleW(None).ok()?;
    let handle = LoadImageW(
        Some(module.into()),
        APP_ICON,
        IMAGE_ICON,
        size,
        size,
        LR_DEFAULTCOLOR,
    )
    .ok()?;
    Some(HICON(handle.0))
}

#[derive(Default)]
pub(super) struct WindowIcons([HICON; 2]);
impl WindowIcons {
    pub unsafe fn apply(&mut self, hwnd: HWND, dpi: u32) {
        for (index, metric) in [(ICON_SMALL, SM_CXSMICON), (ICON_BIG, SM_CXICON)] {
            let size = GetSystemMetricsForDpi(metric, dpi.max(96));
            if let Some(icon) = load(size) {
                SendMessageW(
                    hwnd,
                    WM_SETICON,
                    Some(WPARAM(index as usize)),
                    Some(LPARAM(icon.0 as isize)),
                );
                let old = std::mem::replace(&mut self.0[index as usize], icon);
                if !old.is_invalid() {
                    let _ = DestroyIcon(old);
                }
            }
        }
    }
}
impl Drop for WindowIcons {
    fn drop(&mut self) {
        for h in self.0 {
            if !h.is_invalid() {
                unsafe {
                    let _ = DestroyIcon(h);
                }
            }
        }
    }
}

pub(super) unsafe fn tray(idle: bool, failed: bool, unread: bool) -> HICON {
    let dpi = FindWindowW(w!("Shell_TrayWnd"), None)
        .map(|w| GetDpiForWindow(w))
        .unwrap_or_else(|_| GetDpiForSystem());
    let size = GetSystemMetricsForDpi(SM_CXSMICON, dpi.max(96)).clamp(16, 128);
    if idle || failed || unread {
        if let Some(h) = badged(size, idle, failed, unread) {
            return h;
        }
    }
    load(size).unwrap_or_default()
}

// Patch a private copy of the small DIB. The executable and normal icon never
// change. This is performed only when the status changes, with no animation.
unsafe fn badged(size: i32, idle: bool, failed: bool, unread: bool) -> Option<HICON> {
    let sizes = [16usize, 20, 24, 32, 40, 48];
    let index = sizes
        .iter()
        .position(|&n| n >= size as usize)
        .unwrap_or(sizes.len() - 1);
    let n = sizes[index];
    let module = Some(GetModuleHandleW(None).ok()?);
    let handle = FindResourceW(module, PCWSTR((index + 1) as *const u16), RT_ICON);
    if handle.is_invalid() {
        return None;
    }
    let bytes = SizeofResource(module, handle) as usize;
    let addr = LockResource(LoadResource(module, handle).ok()?).cast::<u8>();
    let mask_stride = n.div_ceil(32) * 4;
    if addr.is_null() || bytes != 40 + 4 * n * n + mask_stride * n {
        return None;
    }
    // The resource belongs to the running module and stays mapped for its lifetime.
    let mut dib = std::slice::from_raw_parts(addr, bytes).to_vec();
    let word = |i: usize| u32::from_le_bytes(dib[i..i + 4].try_into().unwrap()) as usize;
    if word(0) != 40 || word(4) != n || word(8) != 2 * n || word(12) != 0x00200001 || word(16) != 0
    {
        return None;
    }
    let r = n as f32 * 0.21875;
    for row in 0..n {
        for x in 0..n {
            let dx = n as f32 - x as f32 - 0.5 - r;
            let dy = row as f32 + 0.5 - r;
            let distance = (dx * dx + dy * dy).sqrt();
            let dist =
                ((dx + r * 0.32).powi(2) + (n as f32 - row as f32 - 0.5 - r * 0.68).powi(2)).sqrt();
            let dot = unread && dist <= r * 0.68;
            if !dot && (distance > r || !(idle || failed)) {
                continue;
            }
            let symbol = if failed {
                dx.abs() < 0.16 * r && (dy.abs() < 0.50 * r) && !(dy > -0.22 * r && dy < 0.)
            } else {
                (dx.abs() - 0.29 * r).abs() < 0.17 * r && dy.abs() < 0.44 * r
            };
            let color: u32 = if dot {
                if dist > r * 0.68 - 1.0 {
                    0xffffffff
                } else {
                    0xff306eed
                }
            } else if distance > r - 1.0 || symbol {
                0xffffffff
            } else if failed {
                0xffd52f43
            } else {
                0xffbf5706
            };
            let offset = 40 + (row * n + x) * 4;
            dib[offset..offset + 4].copy_from_slice(&color.to_le_bytes());
            dib[40 + 4 * n * n + row * mask_stride + x / 8] &= !(0x80 >> (x % 8));
        }
    }
    CreateIconFromResourceEx(&dib, true, 0x30000, size, size, LR_DEFAULTCOLOR).ok()
}

#[test]
fn embedded_icons_load_at_all_shell_sizes_with_owned_status_variants() {
    use windows::Win32::Graphics::Gdi::{DeleteObject, GetObjectW, BITMAP};
    unsafe {
        assert!(!lifeos_win::class_icon().is_invalid());
        for size in [16, 20, 24, 32, 40, 48, 64, 96, 128, 256] {
            let mut icons = vec![load(size).expect("missing icon group")];
            if size <= 64 {
                icons.push(badged(size, false, false, true).expect("unread icon"));
                for failure in [false, true] {
                    icons.push(badged(size, true, failure, false).expect("invalid tray resource"));
                }
            }
            for icon in icons {
                let mut info = ICONINFO::default();
                GetIconInfo(icon, &mut info).unwrap();
                let mut bitmap = BITMAP::default();
                let bytes = std::mem::size_of::<BITMAP>() as i32;
                assert_eq!(
                    GetObjectW(
                        info.hbmColor.into(),
                        bytes,
                        Some(std::ptr::from_mut(&mut bitmap).cast())
                    ),
                    bytes
                );
                assert_eq!((bitmap.bmWidth, bitmap.bmHeight), (size, size));
                let _ = DeleteObject(info.hbmMask.into());
                let _ = DeleteObject(info.hbmColor.into());
                DestroyIcon(icon).unwrap();
            }
        }
    }
}
