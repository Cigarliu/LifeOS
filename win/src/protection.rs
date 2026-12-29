//! Process-wide exclusions, local calendar calculations and the modal rules editor.
use std::{cell::RefCell, mem::size_of, ptr, slice};
use windows::{
    core::{w, Result, PCWSTR},
    Win32::{
        Foundation::*,
        Globalization::{CompareStringOrdinal, CSTR_EQUAL},
        Graphics::{
            Dwm::{DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND},
            Gdi::*,
        },
        System::{
            Com::{
                CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
                COINIT_APARTMENTTHREADED,
            },
            Diagnostics::ToolHelp::*,
            LibraryLoader::GetModuleHandleW,
        },
        UI::{
            HiDpi::GetDpiForWindow,
            Input::KeyboardAndMouse::*,
            Shell::{
                Common::COMDLG_FILTERSPEC, FileOpenDialog, IFileOpenDialog, FOS_DONTADDTORECENT,
                FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_PATHMUSTEXIST,
            },
            WindowsAndMessaging::*,
        },
    },
};

fn names(arg: &[u16]) -> impl Iterator<Item = &[u16]> {
    arg.split(|&ch| ch == b';' as u16)
        .filter(|name| !name.is_empty())
}

fn same_name(a: &[u16], b: &[u16]) -> bool {
    unsafe { CompareStringOrdinal(a, b, true) == CSTR_EQUAL }
}

// Include background processes, minimized windows and both displays. A
// partial enumeration is inconclusive and must never authorize recording.
unsafe fn inspect(snapshot: HANDLE, apps: &[&[u16]]) -> i32 {
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    if Process32FirstW(snapshot, &mut entry).is_err() {
        return -1;
    }
    loop {
        let Some(end) = entry.szExeFile.iter().position(|&c| c == 0) else {
            return -1;
        };
        if end == 0 || end >= entry.szExeFile.len() - 1 {
            return -1;
        }
        if apps
            .iter()
            .any(|name| same_name(name, &entry.szExeFile[..end]))
        {
            return 0;
        }
        if let Err(error) = Process32NextW(snapshot, &mut entry) {
            return if error.code() == ERROR_NO_MORE_FILES.to_hresult() {
                1
            } else {
                -1
            };
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn protected_processes(arg: *const u16) -> i32 {
    if arg.is_null() {
        return -1;
    }
    let raw = PCWSTR(arg);
    let apps: Vec<_> = names(raw.as_wide()).collect();
    let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
        return -1;
    };
    let result = inspect(snapshot, &apps);
    let _ = CloseHandle(snapshot);
    result
}

// Use the same Windows CRT calendar and DST normalization as the archive.
// The Windows struct tm ABI comprises nine signed ints (no zone extensions).
#[repr(C)]
#[derive(Default)]
struct LocalTime {
    sec: i32,
    min: i32,
    hour: i32,
    mday: i32,
    mon: i32,
    year: i32,
    wday: i32,
    yday: i32,
    isdst: i32,
}

extern "C" {
    fn _localtime64_s(local: *mut LocalTime, seconds: *const i64) -> i32;
    fn _mktime64(local: *mut LocalTime) -> i64;
}
// The standalone media crate can be used without a window (benchmarks
// and tests). The desktop host registers its owner for modal UI only.
static OWNER: std::sync::atomic::AtomicPtr<std::ffi::c_void> =
    std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());
#[no_mangle]
pub extern "C" fn privacy_set_owner(owner: HWND) {
    OWNER.store(owner.0, std::sync::atomic::Ordering::Release);
}

fn local_time(ms: i64) -> Option<LocalTime> {
    let mut t = LocalTime::default();
    (unsafe { _localtime64_s(&mut t, &(ms / 1000)) } == 0).then_some(t)
}

/// Calendar fields in local wall time. Months are one-based and Sunday is zero.
pub fn local_parts(ms: i64) -> Option<[i32; 7]> {
    let t = local_time(ms)?;
    Some([
        t.year + 1900,
        t.mon + 1,
        t.mday,
        t.hour,
        t.min,
        t.sec,
        t.wday,
    ])
}

/// Reject local hours that the CRT had to normalize across a DST gap.
pub fn local_instant([year, month, day, hour, min, sec]: [i32; 6]) -> Option<i64> {
    let mut t = LocalTime {
        year: year.checked_sub(1900)?,
        mon: month.checked_sub(1)?,
        mday: day,
        hour,
        min,
        sec,
        isdst: -1,
        ..Default::default()
    };
    let stamp = unsafe { _mktime64(&mut t) };
    (stamp >= 0 && t.hour == hour && t.mday == day).then_some(stamp * 1000)
}

#[no_mangle]
pub unsafe extern "C" fn calendar_bound(ms: i64, days: i32, hour: i32) -> i64 {
    if !(0..=32_503_680_000_000).contains(&ms)
        || !(-3700..=3700).contains(&days)
        || !(0..=23).contains(&hour)
    {
        return -1;
    }
    let Some(mut t) = local_time(ms) else {
        return -1;
    };
    t.mday += days;
    t.hour = hour;
    t.min = 0;
    t.sec = 0;
    t.isdst = -1;
    _mktime64(&mut t) * 1000
}

#[no_mangle]
pub unsafe extern "C" fn calendar_label(ms: i64, out: *mut u8, n: usize) -> i32 {
    if out.is_null() || n == 0 {
        return 0;
    }
    let Some(t) = local_time(ms) else { return 0 };
    let label = format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        t.year + 1900,
        t.mon + 1,
        t.mday,
        t.hour,
        t.min,
        t.sec
    );
    if label.len() >= n {
        *out = 0;
        return 0;
    }
    ptr::copy_nonoverlapping(label.as_ptr(), out, label.len());
    *out.add(label.len()) = 0;
    label.len() as i32
}

const ADD: i32 = 0;
const CANCEL: i32 = 1;
const SAVE: i32 = 2;
const REMOVE: i32 = 3;
const VISIBLE: i32 = 5;
const MAX_RULES: usize = 64;

// Coordinates are 96-DPI units. Paint and hit testing share half-open
// rectangles, so the gap between Cancel and Save never activates a button.
#[derive(Clone, Copy)]
struct Bounds(i32, i32, i32, i32);

fn bounds(id: i32, offset: i32) -> Bounds {
    match id {
        ADD => Bounds(24, 384, 147, 42),
        CANCEL => Bounds(265, 384, 86, 42),
        SAVE => Bounds(366, 384, 108, 42),
        _ => Bounds(388, 125 + (id - REMOVE - offset) * 42, 80, 42),
    }
}

fn px(value: i32, dpi: i32) -> i32 {
    (value * dpi + if value >= 0 { 48 } else { -48 }) / 96
}

fn hit(x: i32, y: i32, offset: i32, count: i32, dpi: i32) -> i32 {
    for id in (0..REMOVE).chain(REMOVE + offset..REMOVE + count.min(offset + VISIBLE)) {
        let Bounds(left, top, width, height) = bounds(id, offset);
        if (px(left, dpi)..px(left + width, dpi)).contains(&x)
            && (px(top, dpi)..px(top + height, dpi)).contains(&y)
        {
            return id;
        }
    }
    -1
}

#[derive(Clone)]
struct Rules {
    apps: Vec<Vec<u16>>,
    result: i32,
    offset: i32,
    dpi: i32,
    focus: i32,
    hot: i32,
    pressed: i32,
}

impl Rules {
    fn new(arg: &[u16], dpi: i32) -> Self {
        Self {
            apps: names(arg).map(<[u16]>::to_vec).collect(),
            result: 0,
            offset: 0,
            dpi,
            focus: -1,
            hot: -1,
            pressed: -1,
        }
    }
    fn at(&self, pos: LPARAM) -> i32 {
        hit(
            pos.0 as i16 as i32,
            (pos.0 >> 16) as i16 as i32,
            self.offset,
            self.apps.len() as i32,
            self.dpi,
        )
    }
    fn max_offset(&self) -> i32 {
        (self.apps.len() as i32 - VISIBLE).max(0)
    }
    fn scroll(&mut self, delta: i32) {
        self.focus = -1;
        self.hot = -1;
        self.pressed = -1;
        self.offset = (self.offset + delta).clamp(0, self.max_offset());
    }
    fn step(&mut self, delta: i32) {
        let n = REMOVE + self.apps.len() as i32;
        self.focus = if self.focus < 0 {
            if delta < 0 {
                n - 1
            } else {
                0
            }
        } else {
            (self.focus + delta).rem_euclid(n)
        };
        if self.focus >= REMOVE {
            let index = self.focus - REMOVE;
            self.offset = self.offset.clamp(index - VISIBLE + 1, index);
        }
        self.hot = -1;
        self.pressed = -1;
    }
    fn remove(&mut self, id: i32) {
        if !(REMOVE..REMOVE + self.apps.len() as i32).contains(&id) {
            return;
        }
        self.apps.remove((id - REMOVE) as usize);
        self.offset = self.offset.min(self.max_offset());
        if self.focus >= REMOVE + self.apps.len() as i32 {
            self.focus = ADD;
        }
    }
    fn add(&mut self, path: &[u16]) {
        let Some(file) = path
            .rsplit(|&c| c == b'\\' as u16 || c == b'/' as u16)
            .next()
        else {
            return;
        };
        if file.len() < 5
            || file.contains(&(b';' as u16))
            || self.apps.len() >= MAX_RULES
            || !same_name(&file[file.len() - 4..], &[46, 101, 120, 101])
            || self.apps.iter().any(|existing| same_name(file, existing))
        {
            return;
        }
        self.apps.push(file.to_vec());
        self.offset = self.max_offset();
    }
}

unsafe fn pick_exe(owner: HWND) -> Result<Vec<u16>> {
    let picker: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
    picker.SetFileTypes(&[COMDLG_FILTERSPEC {
        pszName: w!("应用程序"),
        pszSpec: w!("*.exe"),
    }])?;
    let _ = picker.SetTitle(w!("选择要排除的应用程序"));
    picker.SetOptions(
        FOS_FILEMUSTEXIST | FOS_FORCEFILESYSTEM | FOS_DONTADDTORECENT | FOS_PATHMUSTEXIST,
    )?;
    picker.Show(Some(owner))?;
    let mut path = crate::settings::selected_path(&picker)?;
    path.pop();
    Ok(path)
}

// The picker, mouse capture, and DestroyWindow can all synchronously dispatch
// messages back into this window. Hold no mutable borrow across those calls.
unsafe fn invoke(state: &RefCell<Rules>, window: HWND, id: i32) {
    match id {
        SAVE | CANCEL => {
            state.borrow_mut().result = i32::from(id == SAVE);
            let _ = DestroyWindow(window);
            return;
        }
        ADD => {
            if let Ok(path) = pick_exe(window) {
                state.borrow_mut().add(&path);
            }
        }
        _ => state.borrow_mut().remove(id),
    }
    state.borrow_mut().hot = -1;
    if IsWindow(Some(window)).as_bool() {
        let _ = InvalidateRect(Some(window), None, false);
    }
}

const fn rgb(r: u32, g: u32, b: u32) -> COLORREF {
    COLORREF(r | (g << 8) | (b << 16))
}
const INK: COLORREF = rgb(24, 38, 65);
const BLUE: COLORREF = rgb(30, 103, 226);
const SUB: COLORREF = rgb(81, 100, 127);
const WHITE: COLORREF = rgb(255, 255, 255);

struct Painter {
    dc: HDC,
    dpi: i32,
}

impl Painter {
    fn px(&self, n: i32) -> i32 {
        px(n, self.dpi)
    }
    unsafe fn rounded(&self, left: i32, top: i32, right: i32, bottom: i32, color: COLORREF) {
        let dc = self.dc;
        let brush = CreateSolidBrush(color);
        let old = SelectObject(dc, brush.into());
        let pen = SelectObject(dc, GetStockObject(NULL_PEN));
        let _ = RoundRect(
            dc,
            self.px(left),
            self.px(top),
            self.px(right),
            self.px(bottom),
            self.px(18),
            self.px(18),
        );
        SelectObject(dc, pen);
        SelectObject(dc, old);
        let _ = DeleteObject(brush.into());
    }
    unsafe fn line(
        &self,
        Bounds(x, y, width, height): Bounds,
        text: &str,
        size: i32,
        color: COLORREF,
        center: bool,
    ) {
        let dc = self.dc;
        let font = CreateFontW(
            -self.px(size),
            0,
            0,
            0,
            if size > 15 { 600 } else { 400 },
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            0,
            w!("Microsoft YaHei UI"),
        );
        let old = SelectObject(dc, font.into());
        SetTextColor(dc, color);
        let mut rect = RECT {
            left: self.px(x),
            top: self.px(y),
            right: self.px(x + width),
            bottom: self.px(y + height),
        };
        let mut flags = DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX;
        if center {
            flags |= DT_CENTER;
        }
        let mut wide = text.encode_utf16().collect::<Vec<_>>();
        DrawTextW(dc, &mut wide, &mut rect, flags);
        SelectObject(dc, old);
        let _ = DeleteObject(font.into());
    }
    unsafe fn button(&self, state: &Rules, id: i32, label: &str) {
        let rect = bounds(id, state.offset);
        let Bounds(x, y, width, height) = rect;
        let right = x + width;
        let inset = if id >= REMOVE { 4 } else { 0 };
        let (top, bottom) = (y + inset, y + height - inset);
        let selected = id == state.hot || id == state.focus;
        if id == state.focus {
            self.rounded(x - 2, top - 2, right + 2, bottom + 2, rgb(144, 175, 254));
        }
        if id == SAVE || selected || id == ADD {
            let color = match (id, selected) {
                (SAVE, true) => rgb(27, 86, 204),
                (SAVE, false) => BLUE,
                (_, true) => rgb(228, 238, 255),
                _ => WHITE,
            };
            self.rounded(x, top, right, bottom, color);
        }
        let color = match id {
            SAVE => WHITE,
            CANCEL => SUB,
            _ => BLUE,
        };
        self.line(rect, label, if id >= REMOVE { 13 } else { 14 }, color, true);
    }
    unsafe fn draw(&self, state: &Rules) {
        SetBkMode(self.dc, TRANSPARENT);
        self.rounded(-8, -8, 506, 468, rgb(245, 248, 255));
        self.line(Bounds(26, 16, 330, 40), "排除应用", 21, INK, false);
        self.line(
            Bounds(26, 60, 450, 24),
            "列表中的程序运行时，双屏都会暂停记录，包括后台运行。",
            14,
            INK,
            false,
        );
        self.line(
            Bounds(26, 86, 450, 24),
            "同名程序一起排除。已保存的历史请单独删除。",
            13,
            SUB,
            false,
        );
        self.rounded(24, 123, 474, 337, WHITE);
        if state.apps.is_empty() {
            self.line(Bounds(28, 177, 440, 88), "尚未排除应用", 15, SUB, true);
        }
        for (i, app) in state
            .apps
            .iter()
            .skip(state.offset as usize)
            .take(VISIBLE as usize)
            .enumerate()
        {
            let y = 125 + i as i32 * 42;
            self.line(
                Bounds(40, y, 332, 42),
                &String::from_utf16_lossy(app),
                14,
                INK,
                false,
            );
            self.button(state, REMOVE + state.offset + i as i32, "移除");
        }
        let hint = if state.apps.len() > VISIBLE as usize {
            format!(
                "滚动查看更多  ·  {} / {}",
                state.offset + 1,
                state.apps.len()
            )
        } else {
            "按程序文件名匹配，最多可添加 64 个应用。".into()
        };
        self.line(Bounds(26, 340, 445, 27), &hint, 12, SUB, false);
        self.button(state, ADD, "＋ 选择程序");
        self.button(state, CANCEL, "取消");
        self.button(state, SAVE, "保存");
    }
}

unsafe extern "system" fn policy_window(
    window: HWND,
    message: u32,
    w: WPARAM,
    l: LPARAM,
) -> LRESULT {
    const WM_MOUSELEAVE: u32 = 0x02A3;
    let raw = GetWindowLongPtrW(window, GWLP_USERDATA) as *const RefCell<Rules>;
    let Some(state) = raw.as_ref() else {
        return DefWindowProcW(window, message, w, l);
    };
    match message {
        WM_TIMER => {
            if !GetWindow(window, GW_OWNER).is_ok_and(|owner| IsWindowVisible(owner).as_bool()) {
                let _ = DestroyWindow(window);
            }
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(window, &mut ps);
            let rules = state.borrow().clone();
            Painter { dc, dpi: rules.dpi }.draw(&rules);
            let _ = EndPaint(window, &ps);
        }
        WM_MOUSEWHEEL => {
            let delta = if (w.0 >> 16) as i16 > 0 { -1 } else { 1 };
            state.borrow_mut().scroll(delta);
            let _ = InvalidateRect(Some(window), None, false);
        }
        WM_KEYDOWN => {
            let key = VIRTUAL_KEY(w.0 as u16);
            if matches!(key, VK_TAB | VK_UP | VK_DOWN) {
                let back = key == VK_UP || (key == VK_TAB && GetKeyState(VK_SHIFT.0 as i32) < 0);
                state.borrow_mut().step(if back { -1 } else { 1 });
                let _ = InvalidateRect(Some(window), None, false);
            } else if l.0 & (1 << 30) == 0 {
                let focus = state.borrow().focus;
                if key == VK_ESCAPE {
                    invoke(state, window, CANCEL);
                } else if key == VK_RETURN || (key == VK_SPACE && focus >= 0) {
                    invoke(state, window, if focus < 0 { SAVE } else { focus });
                } else {
                    return DefWindowProcW(window, message, w, l);
                }
            }
        }
        WM_MOUSEMOVE | WM_MOUSELEAVE => {
            let item = if message == WM_MOUSEMOVE {
                state.borrow().at(l)
            } else {
                -1
            };
            if item != state.borrow().hot {
                if item >= 0 {
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: window,
                        dwHoverTime: 0,
                    };
                    let _ = TrackMouseEvent(&mut track);
                }
                state.borrow_mut().hot = item;
                let _ = InvalidateRect(Some(window), None, false);
            }
            if item >= 0 {
                SetCursor(LoadCursorW(None, IDC_HAND).ok());
            }
        }
        WM_CAPTURECHANGED | WM_CANCELMODE => {
            state.borrow_mut().pressed = -1;
            return DefWindowProcW(window, message, w, l);
        }
        WM_LBUTTONDOWN => {
            let item = state.borrow().at(l);
            {
                let mut rules = state.borrow_mut();
                rules.focus = -1;
                rules.pressed = item;
            }
            if item >= 0 {
                SetCapture(window);
            }
            let _ = InvalidateRect(Some(window), None, false);
        }
        WM_LBUTTONUP => {
            let item = std::mem::replace(&mut state.borrow_mut().pressed, -1);
            if GetCapture() == window {
                let _ = ReleaseCapture();
            }
            if item >= 0 && item == state.borrow().at(l) {
                invoke(state, window, item);
            }
        }
        _ => return DefWindowProcW(window, message, w, l),
    }
    LRESULT(0)
}

unsafe fn editor(owner: HWND, buffer: &mut [u16]) -> Result<i32> {
    let Some(end) = buffer.iter().position(|&c| c == 0) else {
        return Ok(-1);
    };
    let instance: HINSTANCE = GetModuleHandleW(None)?.into();
    let class = WNDCLASSW {
        hIcon: crate::class_icon(),
        lpfnWndProc: Some(policy_window),
        hInstance: instance,
        hCursor: LoadCursorW(None, IDC_ARROW)?,
        lpszClassName: w!("LifeOS_Exclusions"),
        ..Default::default()
    };
    if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
        return Ok(-1);
    }
    let mut rect = RECT::default();
    GetWindowRect(owner, &mut rect)?;
    let dpi = match GetDpiForWindow(owner) {
        0 => 96,
        n => n as i32,
    };
    let state = RefCell::new(Rules::new(&buffer[..end], dpi));
    let (width, height) = (px(498, dpi), px(452, dpi));
    let x = (rect.left as i64 + rect.right as i64 - width as i64) / 2;
    let y = (rect.top as i64 + rect.bottom as i64 - height as i64) / 2;
    let window = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
        class.lpszClassName,
        w!("LifeOS · 排除应用"),
        WS_POPUP | WS_BORDER,
        x as i32,
        y as i32,
        width,
        height,
        Some(owner),
        None,
        Some(instance),
        None,
    )?;
    SetWindowLongPtrW(window, GWLP_USERDATA, ptr::addr_of!(state) as isize);
    let corners = DWMWCP_ROUND;
    let _ = DwmSetWindowAttribute(
        window,
        DWMWA_WINDOW_CORNER_PREFERENCE,
        ptr::addr_of!(corners).cast(),
        4,
    );
    SetTimer(Some(window), 1, 250, None);
    let _ = EnableWindow(owner, false);
    let _ = ShowWindow(window, SW_SHOW);
    let _ = SetForegroundWindow(window);
    let mut message = MSG::default();
    while IsWindow(Some(window)).as_bool() && GetMessageW(&mut message, None, 0, 0).0 > 0 {
        let _ = TranslateMessage(&message);
        DispatchMessageW(&message);
    }
    if IsWindow(Some(window)).as_bool() {
        SetWindowLongPtrW(window, GWLP_USERDATA, 0);
        let _ = DestroyWindow(window);
    }
    if IsWindow(Some(owner)).as_bool() {
        let _ = EnableWindow(owner, true);
        if IsWindowVisible(owner).as_bool() {
            let _ = SetForegroundWindow(owner);
        }
    }
    let rules = state.into_inner();
    if rules.result != 1 {
        return Ok(rules.result);
    }
    let joined = rules.apps.join(&(b';' as u16));
    if joined.len() >= buffer.len() {
        return Ok(-1);
    }
    buffer[..joined.len()].copy_from_slice(&joined);
    buffer[joined.len()] = 0;
    Ok(1)
}

#[no_mangle]
pub unsafe extern "C" fn edit_protection(buf: *mut u16, len: usize) -> i32 {
    if buf.is_null() || len == 0 || len > isize::MAX as usize / 2 {
        return -1;
    }
    let owner = HWND(OWNER.load(std::sync::atomic::Ordering::Acquire));
    if !IsWindow(Some(owner)).as_bool() {
        return -1;
    }
    // Runs on its own STA with recording stopped.
    if CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_err() {
        return -1;
    }
    let result = editor(owner, slice::from_raw_parts_mut(buf, len)).unwrap_or(-1);
    CoUninitialize();
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancel_save_gap_and_visible_row_boundaries() {
        assert_eq!(hit(350, 400, 0, 0, 96), CANCEL);
        assert_eq!(hit(351, 400, 0, 0, 96), -1);
        assert_eq!(hit(365, 400, 0, 0, 96), -1);
        assert_eq!(hit(366, 400, 0, 0, 96), SAVE);
        assert_eq!(hit(720, 820, 0, 1, 192), -1);
        assert_eq!(hit(640, 200, 5, 6, 144), REMOVE + 5);
        assert_eq!(hit(405, 180, 0, 1, 96), -1);
        assert_eq!(hit(405, 330, 0, 5, 96), REMOVE + 4);
    }
    #[test]
    fn keyboard_scroll_and_removal_keep_the_selected_rule_visible() {
        let mut state = Rules::new(&[], 96);
        for path in [
            "a.exe",
            "B.exe",
            "C.exe",
            "D.exe",
            "E.exe",
            r"C:\路径\f.exe",
            "F.EXE",
            "g.pdf",
            "a;b.exe",
        ] {
            state.add(&path.encode_utf16().collect::<Vec<_>>());
        }
        assert_eq!((state.apps.len(), state.offset), (6, 1));
        state.step(-1);
        assert_eq!(state.focus, REMOVE + 5);
        state.remove(state.focus);
        assert_eq!((state.offset, state.focus), (0, ADD));
        state.step(-1);
        assert_eq!(state.focus, REMOVE + 4);
        state.scroll(1);
        assert_eq!((state.offset, state.focus), (0, -1));
    }
    #[test]
    fn local_day_boundary_and_invalid_parameters() {
        unsafe {
            assert_eq!(calendar_bound(-1, 0, 0), -1);
            assert_eq!(calendar_bound(0, 3701, 0), -1);
            assert_eq!(calendar_bound(0, 0, 24), -1);
            let midnight = calendar_bound(1_700_000_000_000, 0, 0);
            let mut label = [0; 20];
            assert_eq!(calendar_label(midnight, label.as_mut_ptr(), 20), 19);
            assert_eq!(&label[10..], b" 00:00:00\0");
            assert_eq!(calendar_label(midnight, label.as_mut_ptr(), 19), 0);
        }
    }
}
