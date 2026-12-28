//! Per-user Win32 integration. Never use an eligible HWND as permission to
//! capture the whole monitor. Re-check the source before storing each frame.
use ::windows::{
    core::{w, BOOL, PWSTR},
    Win32::{
        Foundation::{CloseHandle, GlobalFree, FILETIME, HANDLE, HWND, LPARAM},
        Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED},
        System::{
            DataExchange::{
                CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW,
                SetClipboardData,
            },
            Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE, GMEM_ZEROINIT},
            ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX},
            RemoteDesktop::*,
            StationsAndDesktops::{GetThreadDesktop, GetUserObjectInformationW, UOI_IO},
            Threading::*,
        },
        UI::{Shell::*, WindowsAndMessaging::*},
    },
};
use std::{
    mem::{size_of, size_of_val},
    sync::Mutex,
    time::Instant,
};

type Window = (isize, String, String);

// A different input desktop (e.g. UAC) must stop capture even when the
// interactive session appears unlocked. The thread's HDESK is borrowed.
fn interactive() -> bool {
    unsafe {
        let Ok(desktop) = GetThreadDesktop(GetCurrentThreadId()) else {
            return false;
        };
        let mut active = BOOL(0);
        if GetUserObjectInformationW(
            HANDLE(desktop.0),
            UOI_IO,
            Some((&raw mut active).cast()),
            size_of::<BOOL>() as u32,
            None,
        )
        .is_err()
            || !active.as_bool()
        {
            return false;
        }
        let mut buf = PWSTR::null();
        let mut n = 0;
        if WTSQuerySessionInformationW(
            None,
            WTS_CURRENT_SESSION,
            WTSSessionInfoEx,
            &mut buf,
            &mut n,
        )
        .is_err()
            || buf.is_null()
        {
            return false;
        }
        let ok = if (n as usize) >= size_of::<WTSINFOEXW>() {
            let info = &*buf.0.cast::<WTSINFOEXW>();
            info.Level == 1
                && info.Data.WTSInfoExLevel1.SessionState == WTSActive
                && info.Data.WTSInfoExLevel1.SessionFlags == WTS_SESSIONSTATE_UNLOCK as i32
        } else {
            false
        };
        WTSFreeMemory(buf.0.cast());
        ok
    }
}

// Best-effort extra exclusions. A browser may not mark a private window in
// its caption. Never claim title heuristics can filter an arbitrary tab/URL.
fn blocked(app: &str, title: &str) -> bool {
    if title.trim().is_empty() || app.trim().is_empty() {
        return true;
    }
    let app = app.to_lowercase();
    let title = title.to_lowercase();
    matches!(
        app.as_str(),
        "lockapp.exe"
            | "logonui.exe"
            | "winlogon.exe"
            | "consent.exe"
            | "credentialuibroker.exe"
            | "creduihost.exe"
            | "shellexperiencehost.exe"
            | "startmenuexperiencehost.exe"
            | "searchhost.exe"
            | "textinputhost.exe"
            | "securityhealthsystray.exe"
            | "accountscontrolhost.exe"
            | "windowssecurity.exe"
            | "lifeos.exe"
    ) || [
        "keepass",
        "1password",
        "bitwarden",
        "lastpass",
        "dashlane",
        "enpass",
        "proton pass",
        "protonpass",
        "nordpass",
        "roboform",
        "keeperpassword",
        "password manager",
        "密码管理",
        "密碼管理",
        "密码库",
        "密碼庫",
    ]
    .iter()
    .any(|s| app.contains(s) || title.contains(s))
        || [
            "incognito",
            "inprivate",
            "private browsing",
            "private window",
            "private mode",
            "private tab",
            "private session",
            "无痕",
            "無痕",
            "隐私窗口",
            "隐私浏览",
            "隱私視窗",
            "隱私瀏覽",
            "私密浏览",
            "私密瀏覽",
            "隐身模式",
            "隐身窗口",
            "windows security",
            "windows 安全",
            "sign in",
            "log in",
            "登录",
            "登入",
            "password",
            "密码",
            "密碼",
            "验证码",
            "驗證碼",
            "one-time code",
            "recovery phrase",
            "助记词",
            "助記詞",
            "private key",
            "私钥",
            "api key",
            ".env",
            "网银",
            "网上银行",
            "網路銀行",
            "banking",
            "支付宝",
            "微信支付",
        ]
        .iter()
        .any(|s| title.contains(s))
}

fn class_name(hwnd: HWND) -> Option<String> {
    let mut name = [0u16; 256];
    let n = unsafe { GetClassNameW(hwnd, &mut name) };
    if n <= 0 || n as usize >= name.len() - 1 {
        return None;
    }
    String::from_utf16(&name[..n as usize]).ok()
}

fn info(hwnd: HWND) -> Option<WINDOWINFO> {
    let mut value = WINDOWINFO {
        cbSize: size_of::<WINDOWINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        GetWindowInfo(hwnd, &mut value).ok()?;
    }
    Some(value)
}

fn inspect(hwnd: HWND) -> Option<Window> {
    unsafe {
        if hwnd.0.is_null()
            || hwnd == GetDesktopWindow()
            || hwnd == GetShellWindow()
            || !IsWindowVisible(hwnd).as_bool()
            || IsIconic(hwnd).as_bool()
            || GetAncestor(hwnd, GA_ROOT) != hwnd
        {
            return None;
        }
        let mut pid = 0;
        let thread = GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if thread == 0 || pid == 0 || pid == GetCurrentProcessId() {
            return None;
        }
        let meta = info(hwnd)?;
        if (meta.dwExStyle.0 & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0)) != 0
            || meta.rcWindow.right <= meta.rcWindow.left
            || meta.rcWindow.bottom <= meta.rcWindow.top
            || matches!(
                class_name(hwnd)?.as_str(),
                "Progman"
                    | "WorkerW"
                    | "Shell_TrayWnd"
                    | "Shell_SecondaryTrayWnd"
                    | "#32768"
                    | "#32770"
                    | "MultitaskingViewFrame"
            )
        {
            return None;
        }
        let mut cloaked = 0u32;
        DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4).ok()?;
        if cloaked != 0 {
            return None;
        }
        // Display affinity queries are supported only for layered windows.
        let mut affinity = 0u32;
        let queried = GetWindowDisplayAffinity(hwnd, &mut affinity).is_ok();
        if affinity != 0 || (!queried && meta.dwExStyle.contains(WS_EX_LAYERED)) {
            return None;
        }
        let mut gui = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        GetGUIThreadInfo(thread, &mut gui).ok()?;
        if gui.hwndActive == hwnd && !gui.hwndFocus.0.is_null() {
            let cls = class_name(gui.hwndFocus)?.to_ascii_lowercase();
            if (cls == "edit" || cls.starts_with("richedit"))
                && (info(gui.hwndFocus)?.dwStyle.0 & ES_PASSWORD as u32) != 0
            {
                return None;
            }
        }
        let mut title = [0u16; 2048];
        let n = GetWindowTextW(hwnd, &mut title);
        if n <= 0 || n as usize >= title.len() - 1 {
            return None;
        }
        let title = String::from_utf16(&title[..n as usize]).ok()?;
        let mut path = vec![0u16; 32768];
        let mut len = path.len() as u32;
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let status = QueryFullProcessImageNameW(
            p,
            PROCESS_NAME_FORMAT(0),
            PWSTR(path.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(p);
        status.ok()?;
        let path = String::from_utf16(path.get(..len as usize)?).ok()?;
        let app = path.rsplit(['\\', '/']).next()?;
        let mut last_pid = 0;
        if blocked(app, &title)
            || GetWindowThreadProcessId(hwnd, Some(&mut last_pid)) != thread
            || pid != last_pid
        {
            return None;
        }
        Some((hwnd.0 as isize, app.to_owned(), title))
    }
}

pub fn eligible() -> Result<Window, String> {
    let hwnd = unsafe { GetForegroundWindow() };
    if !interactive() {
        return Err("锁屏、非交互桌面或会话状态未知".into());
    }
    let item = inspect(hwnd).ok_or("前台窗口不可用或已排除")?;
    if unsafe { GetForegroundWindow() } != hwnd {
        return Err("前台窗口已切换".into());
    }
    Ok(item)
}

pub fn valid(hwnd: isize, app: &str) -> bool {
    hwnd != 0
        && !app.is_empty()
        && unsafe { GetForegroundWindow() }.0 as isize == hwnd
        && eligible()
            .is_ok_and(|(current, exe, _)| current == hwnd && exe.eq_ignore_ascii_case(app))
}

pub fn windows() -> Vec<Window> {
    unsafe extern "system" fn visit(hwnd: HWND, p: LPARAM) -> BOOL {
        // EnumWindows is synchronous and the vector stays live during enumeration.
        unsafe {
            (*(p.0 as *mut Vec<HWND>)).push(hwnd);
        }
        BOOL(1)
    }
    let mut handles: Vec<HWND> = Vec::new();
    if !interactive()
        || unsafe { EnumWindows(Some(visit), LPARAM((&raw mut handles) as isize)) }.is_err()
    {
        return Vec::new();
    }
    let mut items: Vec<_> = handles.into_iter().filter_map(inspect).collect();
    items.sort_by_cached_key(|(_, app, title)| (app.to_lowercase(), title.to_lowercase()));
    items
}

fn icon_data(hwnd: isize) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: HWND(hwnd as _),
        uID: 1,
        ..Default::default()
    }
}

fn tip(s: &str) -> [u16; 128] {
    let mut out = [0u16; 128];
    let mut pos = 0;
    for c in s.chars() {
        if c == '\0' || pos + c.len_utf16() >= out.len() {
            break;
        }
        pos += c.encode_utf16(&mut out[pos..]).len();
    }
    out
}

/// A two-chevron mark on teal, kept independent of package resources so
/// unpacked developer builds have the same recognizable notification icon.
fn rewind_icon() -> Option<HICON> {
    const N: usize = 32;
    let mut mask = [0u8; N * N / 8];
    let mut pixels = [0u8; N * N * 4];
    for y in 0..N {
        for x in 0..N {
            let i = y * N + x;
            let dx = (2 * x as i32 - 31).abs();
            let dy = (2 * y as i32 - 31).abs();
            if dx * dx + dy * dy > 31 * 31 {
                mask[i / 8] |= 128 >> (i % 8);
                continue;
            }
            let mark = [6, 16]
                .iter()
                .any(|left| x >= *left && x < *left + 10 && dy < 2 * (x - left) as i32 + 2);
            let bgra = if mark {
                [255, 255, 255, 255]
            } else {
                [131, 151, 8, 255]
            };
            pixels[i * 4..i * 4 + 4].copy_from_slice(&bgra);
        }
    }
    unsafe {
        CreateIcon(
            None,
            N as i32,
            N as i32,
            1,
            32,
            mask.as_ptr(),
            pixels.as_ptr(),
        )
        .ok()
    }
}

pub fn tray(hwnd: isize, tooltip: &str, add: bool) -> bool {
    unsafe {
        let mut data = icon_data(hwnd);
        data.uFlags = NIF_ICON | NIF_TIP | NIF_MESSAGE;
        data.uCallbackMessage = WM_APP + 1;
        data.szTip = tip(tooltip);
        let owned_icon = rewind_icon();
        data.hIcon =
            owned_icon.unwrap_or_else(|| LoadIconW(None, IDI_APPLICATION).unwrap_or_default());
        // Keep legacy callback semantics (lParam is the mouse message).
        let (first, retry) = if add {
            (NIM_ADD, NIM_MODIFY)
        } else {
            (NIM_MODIFY, NIM_ADD)
        };
        let ok =
            Shell_NotifyIconW(first, &data).as_bool() || Shell_NotifyIconW(retry, &data).as_bool();
        if let Some(icon) = owned_icon {
            let _ = DestroyIcon(icon);
        }
        ok
    }
}

pub fn remove_tray(hwnd: isize) {
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &icon_data(hwnd));
    }
}

// Do not put OCR excerpts into Windows clipboard history or cloud sync.
// This marker does not prevent other apps from reading the live clipboard.
fn exclude_history() -> bool {
    unsafe {
        let format = RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing"));
        if format == 0 {
            return false;
        }
        let Ok(marker) = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, 4) else {
            return false;
        };
        if SetClipboardData(format, Some(HANDLE(marker.0))).is_err() {
            let _ = GlobalFree(Some(marker));
            return false;
        }
        true
    }
}

pub fn copy(text: &str) -> bool {
    if text.is_empty() || text.contains('\0') {
        return false;
    }
    let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
    unsafe {
        // EmptyClipboard requires an actual owner. Never borrow another app's
        // foreground HWND. Data is rendered immediately (no delayed callback).
        let Ok(owner) = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            w!(""),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            None,
            None,
        ) else {
            return false;
        };
        let mut done = false;
        if let Ok(mem) = GlobalAlloc(GMEM_MOVEABLE, size_of_val(&units[..])) {
            let dst = GlobalLock(mem).cast::<u16>();
            if !dst.is_null() {
                std::ptr::copy_nonoverlapping(units.as_ptr(), dst, units.len());
                let _ = GlobalUnlock(mem);
                if OpenClipboard(Some(owner)).is_ok() {
                    const CF_UNICODETEXT: u32 = 13;
                    done = EmptyClipboard().is_ok()
                        && exclude_history()
                        && SetClipboardData(CF_UNICODETEXT, Some(HANDLE(mem.0))).is_ok();
                    let _ = CloseClipboard();
                }
            }
            // Ownership transfers to Windows only on successful SetClipboardData.
            if !done {
                let _ = GlobalFree(Some(mem));
            }
        }
        let _ = DestroyWindow(owner);
        done
    }
}

fn ticks(t: FILETIME) -> u64 {
    ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64
}

pub fn stats() -> String {
    static LAST: Mutex<Option<(Instant, u64)>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    let mut ram = "—".to_string();
    let mut cpu = "—".to_string();
    unsafe {
        let proc = GetCurrentProcess();
        let mut counters = PROCESS_MEMORY_COUNTERS_EX::default();
        let cb = size_of_val(&counters) as u32;
        counters.cb = cb;
        if GetProcessMemoryInfo(proc, (&raw mut counters).cast(), cb).is_ok() {
            ram = format!("{:.1} MiB", counters.PrivateUsage as f64 / 1048576.);
        }
        let [mut born, mut exit, mut kernel, mut user] = [FILETIME::default(); 4];
        if GetProcessTimes(proc, &mut born, &mut exit, &mut kernel, &mut user).is_ok() {
            let now = Instant::now();
            let used = ticks(kernel) + ticks(user);
            if let Some((then, prior)) = last.replace((now, used)) {
                let wall = now.duration_since(then).as_secs_f64();
                if let Ok(logical) = std::thread::available_parallelism() {
                    if wall > 0.0 {
                        let fraction = used.saturating_sub(prior) as f64
                            / 10_000_000.
                            / wall
                            / logical.get() as f64;
                        cpu = format!("{:.1}%", (fraction * 100.).min(100.));
                    }
                }
            }
        }
    }
    format!("CPU {cpu}  ·  专用内存 {ram}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn excludes_private_titles_and_tools() {
        for (exe, title) in [
            ("KEYPASS.exe", "密码"),
            ("KeePassXC.exe", "Database"),
            ("bitWARden.exe", "Vault"),
            ("msedge.exe", "News - InPrivate"),
            ("chrome.exe", "新建无痕窗口"),
            ("firefox.exe", "Private Browsing"),
            ("notepad.exe", "   "),
            ("lockapp.exe", "Screen"),
        ] {
            assert!(blocked(exe, title));
        }
        assert!(!blocked("Code.exe", "src/host.rs - LifeOS"));
    }

    #[test]
    fn tooltip_reserves_nul_and_preserves_pairs() {
        let t = tip(&format!("{}🚀", "中".repeat(126)));
        assert_eq!(t[126], 0);
        let t = tip(&format!("{}🚀", "中".repeat(125)));
        assert_eq!(
            String::from_utf16(&t[..127]).unwrap().chars().last(),
            Some('🚀')
        );
        assert_eq!(t[127], 0);
    }

    #[test]
    fn invalid_clipboard_input_is_rejected_before_touching_the_os() {
        assert!(!copy(""));
        assert!(!copy("safe\0hidden"));
    }

    #[test]
    fn combines_process_time_halves() {
        assert_eq!(
            ticks(FILETIME {
                dwLowDateTime: 1,
                dwHighDateTime: 2
            }),
            (2u64 << 32) + 1
        );
    }
}
