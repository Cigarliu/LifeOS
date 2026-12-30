//! Foreground-only dual-display acceptance test. Synthetic fixtures reuse
//! the same glyph source without opening windows or touching the desktop.
use crate::tray_menu::Bitmap;
use std::{
    cell::Cell,
    ffi::c_void,
    mem::size_of,
    ptr,
    sync::atomic::{AtomicPtr, Ordering},
};
use windows::{
    core::{w, BOOL},
    Win32::{
        Foundation::*,
        Graphics::{Dwm::DwmFlush, Gdi::*},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            HiDpi::{SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2},
            Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE},
            WindowsAndMessaging::*,
        },
    },
};

const WIDTH: i32 = 400;
const HEIGHT: i32 = 88;

unsafe fn card(code: i32) -> Option<Bitmap> {
    let bitmap = Bitmap::new(WIDTH, HEIGHT).ok()?;
    let dc = bitmap.dc;
    let mut bounds = RECT {
        left: 0,
        top: 0,
        right: WIDTH,
        bottom: HEIGHT,
    };
    FillRect(dc, &bounds, HBRUSH(GetStockObject(WHITE_BRUSH).0));
    let font = CreateFontW(
        -48,
        0,
        0,
        0,
        FW_NORMAL.0 as i32,
        0,
        0,
        0,
        DEFAULT_CHARSET,
        OUT_DEFAULT_PRECIS,
        CLIP_DEFAULT_PRECIS,
        ANTIALIASED_QUALITY,
        FIXED_PITCH.0 as u32,
        w!("Consolas"),
    );
    if font.is_invalid() {
        return None;
    }
    let old = SelectObject(dc, font.into());
    let mut text = format!("{code:08}").encode_utf16().collect::<Vec<_>>();
    let ok = DrawTextW(
        dc,
        &mut text,
        &mut bounds,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    ) != 0;
    SelectObject(dc, old);
    let _ = DeleteObject(font.into());
    let _ = GdiFlush();
    ok.then_some(bitmap)
}

#[derive(Default, Clone, Copy)]
struct Board {
    window: HWND,
    code: i32,
    round: i32,
}

thread_local! {
    static BOARDS:Cell<[Board;2]>=Cell::new([Board::default();2]);
    static ROUNDS:Cell<i32>=const {Cell::new(50)};
    static STOPPED:Cell<bool>=const {Cell::new(false)};
}
// The capture thread may check eligibility but never owns UI state.
static LIVE: [AtomicPtr<c_void>; 2] = [const { AtomicPtr::new(ptr::null_mut()) }; 2];

#[derive(Default)]
struct Displays {
    rects: [RECT; 2],
    count: usize,
}

unsafe extern "system" fn screen(monitor: HMONITOR, _: HDC, _: *mut RECT, arg: LPARAM) -> BOOL {
    let displays = &mut *(arg.0 as *mut Displays);
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !GetMonitorInfoW(monitor, &mut info).as_bool() || displays.count >= 2 {
        return false.into();
    }
    displays.count += 1;
    displays.rects[usize::from(info.dwFlags & MONITORINFOF_PRIMARY == 0)] = info.rcMonitor;
    true.into()
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_DISPLAYCHANGE
        || msg == WM_CLOSE
        || (msg == WM_KEYDOWN && wp.0 == VK_ESCAPE.0 as usize)
    {
        STOPPED.set(true);
        return LRESULT(0);
    }
    if msg == WM_PAINT {
        if let Some(board) = BOARDS.get().into_iter().find(|b| b.window == hwnd) {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            let mut rect = RECT::default();
            let _ = GetClientRect(hwnd, &mut rect);
            FillRect(dc, &rect, HBRUSH(GetStockObject(WHITE_BRUSH).0));
            let stage = if board.code != 0 {
                if !card(board.code).is_some_and(|card| {
                    BitBlt(
                        dc,
                        (rect.right - WIDTH) / 2,
                        (rect.bottom - HEIGHT) / 2,
                        WIDTH,
                        HEIGHT,
                        Some(card.dc),
                        0,
                        0,
                        SRCCOPY,
                    )
                    .is_ok()
                }) {
                    STOPPED.set(true);
                }
                format!("{:02} / {}", board.round, ROUNDS.get())
            } else if board.round != 0 {
                "正在核对索引".into()
            } else {
                "正在准备".into()
            };
            let mut text = format!("LifeOS    {stage}    ·    Esc 结束双屏测试")
                .encode_utf16()
                .collect::<Vec<_>>();
            SetTextColor(dc, COLORREF(93 | (107 << 8) | (133 << 16)));
            rect.top += 48;
            DrawTextW(dc, &mut text, &mut rect, DT_CENTER | DT_TOP | DT_SINGLELINE);
            let _ = EndPaint(hwnd, &ps);
            return LRESULT(0);
        }
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

#[no_mangle]
pub unsafe extern "C" fn qa_close() {
    for slot in &LIVE {
        slot.store(ptr::null_mut(), Ordering::Release);
    }
    for board in BOARDS.replace([Board::default(); 2]) {
        if !board.window.is_invalid() {
            let _ = DestroyWindow(board.window);
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn qa_open() -> i32 {
    open_rounds(50)
}
pub unsafe fn open_rounds(rounds: i32) -> i32 {
    if !matches!(rounds, 12 | 50) {
        return 7;
    }
    ROUNDS.set(rounds);
    let _ = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    STOPPED.set(false);
    let mut displays = Displays::default();
    if !EnumDisplayMonitors(
        None,
        None,
        Some(screen),
        LPARAM(ptr::addr_of_mut!(displays) as isize),
    )
    .as_bool()
        || displays.count != 2
    {
        return 5;
    }
    let prompt = if rounds == 12 {
        w!("将全屏显示 12 轮测试数字，临时采集两块真实桌面约 2 分钟。请关掉敏感窗口和通知，保持桌面解锁。\n\n遵守排除规则。只用内存测试库，报告只写测试数字和统计。按 Esc 中止。开始快速测试？")
    } else {
        w!("将全屏显示 50 轮测试数字，临时采集两块真实桌面约 7 分钟。请关掉敏感窗口和通知，保持桌面解锁。\n\n遵守排除规则。只用内存测试库，报告只写测试数字和统计。按 Esc 中止。开始测试？")
    };
    if MessageBoxW(
        None,
        prompt,
        w!("LifeOS · 双屏记录与检索验证"),
        MB_OKCANCEL | MB_DEFBUTTON2 | MB_ICONINFORMATION | MB_TOPMOST,
    ) != IDOK
    {
        return 6;
    }
    let Ok(instance) = GetModuleHandleW(None) else {
        return 7;
    };
    let class = WNDCLASSW {
        hInstance: instance.into(),
        lpfnWndProc: Some(window_proc),
        lpszClassName: w!("LifeOS.QA.Evidence"),
        hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
        ..Default::default()
    };
    if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
        return 7;
    }
    for (i, r) in displays.rects.iter().enumerate() {
        let (width, height) = (r.right - r.left, r.bottom - r.top);
        if width < 640 || height < 480 {
            return 5;
        }
        let Ok(window) = CreateWindowExW(
            WS_EX_TOPMOST,
            class.lpszClassName,
            w!("LifeOS QA"),
            WS_POPUP,
            r.left,
            r.top,
            width,
            height,
            None,
            None,
            Some(class.hInstance),
            None,
        ) else {
            return 7;
        };
        let mut boards = BOARDS.get();
        boards[i].window = window;
        BOARDS.set(boards);
        let _ = ShowWindow(window, SW_SHOW);
        let _ = UpdateWindow(window);
    }
    let _ = SetForegroundWindow(BOARDS.get()[0].window);
    for (slot, board) in LIVE.iter().zip(BOARDS.get()) {
        slot.store(board.window.0, Ordering::Release);
    }
    if DwmFlush().is_err() || STOPPED.get() {
        7
    } else {
        0
    }
}

#[no_mangle]
pub unsafe extern "C" fn qa_draw(a: i32, b: i32, round: i32) -> i32 {
    let mut boards = BOARDS.get();
    for (board, code) in boards.iter_mut().zip([a, b]) {
        board.code = code;
        board.round = round;
    }
    BOARDS.set(boards);
    for board in boards {
        if board.window.is_invalid()
            || !RedrawWindow(
                Some(board.window),
                None,
                None,
                RDW_INVALIDATE | RDW_UPDATENOW,
            )
            .as_bool()
        {
            return 0;
        }
    }
    (DwmFlush().is_ok() && !STOPPED.get()).into()
}

#[no_mangle]
pub unsafe extern "C" fn qa_foreground() -> i32 {
    let front = GetForegroundWindow();
    let mut ours = false;
    for slot in &LIVE {
        let window = HWND(slot.load(Ordering::Acquire));
        if window.is_invalid() || !IsWindowVisible(window).as_bool() || IsIconic(window).as_bool() {
            return 0;
        }
        ours |= front == window;
    }
    (ours && GetAsyncKeyState(VK_ESCAPE.0 as i32) >= 0).into()
}

#[no_mangle]
pub unsafe extern "C" fn qa_active() -> i32 {
    let mut message = MSG::default();
    while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
        let _ = TranslateMessage(&message);
        DispatchMessageW(&message);
    }
    (!STOPPED.get() && qa_foreground() != 0).into()
}

// Check glyph overlap before computing PSNR. Blank pages must never pass.
#[no_mangle]
pub unsafe extern "C" fn qa_match(data: *const u8, w: i32, h: i32, code: i32) -> f64 {
    if data.is_null() || w < WIDTH || h < HEIGHT {
        return 0.;
    }
    let Some(reference) = card(code) else {
        return 0.;
    };
    let (mut ink, mut delta, mut squared) = (0, 0, 0f64);
    for y in 0..HEIGHT {
        let start = ((y + (h - HEIGHT) / 2) as usize * w as usize + (w - WIDTH) as usize / 2) * 4;
        for x in 0..WIDTH {
            let a = *reference.pixels.add(((y * WIDTH + x) * 4) as usize);
            let b = *data.add(start + x as usize * 4 + 1);
            ink += i32::from(a < 128);
            delta += i32::from((a < 128) != (b < 128));
            squared += (a as f64 - b as f64).powi(2);
        }
    }
    if ink < 500 || delta as f64 > ink as f64 * 0.055 {
        return 0.;
    }
    10. * (255. * 255. * (WIDTH * HEIGHT) as f64 / squared.max(1.)).log10()
}

#[no_mangle]
pub unsafe extern "C" fn qa_reference_test() -> i32 {
    let Some(bitmap) = card(37462982) else {
        return 0;
    };
    if qa_match(bitmap.pixels, WIDTH, HEIGHT, 37462982) < 60.
        || qa_match(bitmap.pixels, WIDTH, HEIGHT, 37462983) > 0.
    {
        return 0;
    }
    ptr::write_bytes(bitmap.pixels, 255, (WIDTH * HEIGHT * 4) as usize);
    (qa_match(bitmap.pixels, WIDTH, HEIGHT, 37462982) == 0.).into()
}

#[no_mangle]
pub unsafe extern "C" fn qa_fixture(frame: *mut u8, code: i32) -> i32 {
    if frame.is_null() {
        return 0;
    }
    let Some(bitmap) = card(code) else { return 0 };
    for y in 0..HEIGHT {
        let offset = ((480 - HEIGHT) / 2 + y) * 640 + (640 - WIDTH) / 2;
        ptr::copy_nonoverlapping(
            bitmap.pixels.add((y * WIDTH * 4) as usize),
            frame.add((offset * 4) as usize),
            (WIDTH * 4) as usize,
        );
    }
    1
}

#[cfg(test)]
#[test]
fn reference_rejects_blank_and_wrong_code() {
    unsafe {
        assert_eq!(qa_reference_test(), 1);
        let mut frame = vec![255; 640 * 480 * 4];
        assert_eq!(qa_fixture(frame.as_mut_ptr(), 37462982), 1);
        assert!(qa_match(frame.as_ptr(), 640, 480, 37462982) >= 60.);
    }
}
