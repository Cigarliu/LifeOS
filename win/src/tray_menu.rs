//! Native owner-drawn popup with an accessible high-contrast fallback.
use std::{cell::Cell, mem::size_of, ptr};
use windows::{
    core::{w, PCWSTR, PWSTR},
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        UI::{
            HiDpi::{GetDpiForSystem, GetDpiForWindow},
            WindowsAndMessaging::*,
        },
    },
};

// Off-screen GDI surface shared by the tray and dual-screen fixtures.
#[cfg(any(test, feature = "qa", feature = "acceptance"))]
pub(crate) struct Bitmap {
    pub dc: HDC,
    pub pixels: *mut u8,
    image: HBITMAP,
    old: HGDIOBJ,
}
#[cfg(any(test, feature = "qa", feature = "acceptance"))]
impl Bitmap {
    pub unsafe fn new(width: i32, height: i32) -> Result<Self, i32> {
        let dc = CreateCompatibleDC(None);
        if dc.is_invalid() {
            return Err(1);
        }
        let mut bitmap = Self {
            dc,
            image: HBITMAP::default(),
            old: HGDIOBJ::default(),
            pixels: ptr::null_mut(),
        };
        let bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = ptr::null_mut();
        bitmap.image =
            CreateDIBSection(Some(dc), &bi, DIB_RGB_COLORS, &mut bits, None, 0).map_err(|_| 2)?;
        bitmap.old = SelectObject(dc, bitmap.image.into());
        if bits.is_null() || bitmap.old.is_invalid() {
            return Err(2);
        }
        bitmap.pixels = bits.cast();
        Ok(bitmap)
    }
}
#[cfg(any(test, feature = "qa", feature = "acceptance"))]
impl Drop for Bitmap {
    fn drop(&mut self) {
        unsafe {
            if !self.old.is_invalid() {
                SelectObject(self.dc, self.old);
            }
            if !self.image.is_invalid() {
                let _ = DeleteObject(self.image.into());
            }
            let _ = DeleteDC(self.dc);
        }
    }
}

// Only the two user32 menu message layouts and SPI_GETHIGHCONTRAST are
// needed. Preserve the native padding before pointer-sized fields.
#[repr(C)]
#[derive(Default)]
pub struct MeasureItem {
    kind: u32,
    control: u32,
    id: u32,
    width: u32,
    height: u32,
    data: usize,
}

#[repr(C)]
#[derive(Default)]
pub struct DrawItem {
    kind: u32,
    control: u32,
    id: u32,
    action: u32,
    state: u32,
    window: HWND,
    dc: HDC,
    rect: RECT,
    data: usize,
}

#[repr(C)]
struct HighContrast {
    size: u32,
    flags: u32,
    scheme: PWSTR,
}
const ODT_MENU: u32 = 1;
const ODS_SELECTED: u32 = 1;
const HCF_HIGHCONTRASTON: u32 = 1;

const fn rgb(r: u32, g: u32, b: u32) -> COLORREF {
    COLORREF(r | (g << 8) | (b << 16))
}
const PAPER: COLORREF = rgb(248, 250, 255);
const INK: COLORREF = rgb(25, 35, 56);
const MUTED: COLORREF = rgb(89, 105, 135);
const HOVER: COLORREF = rgb(230, 238, 252);
const RULE: COLORREF = rgb(221, 227, 240);
const DISABLED: COLORREF = rgb(124, 135, 155);

#[derive(Clone, Copy, PartialEq)]
enum Mark {
    Brand,
    History,
    Pause,
    Resume,
    Timer,
    Inbox,
    Bell,
    Moon,
    Adjust,
    Exit,
}

struct Item<'a> {
    id: u32,
    label: &'static str,
    shortcut: &'a str,
    mark: Mark,
    dpi: i32,
    disabled: bool,
}

const ROWS: usize = 9;
#[derive(Default)]
pub struct Notices {
    pub unread: String,
    pub quiet: bool,
    pub alerts: bool,
    pub timed: bool,
}

fn rows<'a>(
    dpi: u32,
    paused: bool,
    welcome: bool,
    status: &'a str,
    toggle: &'a str,
    pause: &'a str,
    notices: &'a Notices,
) -> [Item<'a>; ROWS] {
    let item = |id, label, shortcut, mark, disabled| Item {
        id,
        label,
        shortcut,
        mark,
        dpi: dpi as i32,
        disabled,
    };
    [
        item(5, "LifeOS", status, Mark::Brand, true),
        item(1, "打开回溯", toggle, Mark::History, welcome),
        item(
            2,
            if welcome {
                "暂不记录"
            } else if paused {
                "恢复记录"
            } else {
                "暂停记录"
            },
            pause,
            if paused { Mark::Resume } else { Mark::Pause },
            false,
        ),
        item(
            6,
            "定时暂停",
            "5–60 分钟",
            Mark::Timer,
            welcome || (paused && !notices.timed),
        ),
        item(7, "关注命中", &notices.unread, Mark::Inbox, welcome),
        item(
            8,
            "命中提醒",
            if notices.alerts {
                "已开启"
            } else {
                "已关闭"
            },
            Mark::Bell,
            welcome,
        ),
        item(
            9,
            "免打扰",
            if notices.quiet {
                "已开启"
            } else {
                "已关闭"
            },
            Mark::Moon,
            welcome,
        ),
        item(4, "设置", "", Mark::Adjust, welcome),
        item(3, "退出 LifeOS", "", Mark::Exit, false),
    ]
}

struct Font {
    dc: HDC,
    font: HFONT,
    previous: HGDIOBJ,
}
impl Font {
    unsafe fn select(dc: HDC, size: i32, title: bool, text: &str) -> Self {
        let cjk = text
            .chars()
            .any(|ch| ('\u{3400}'..='\u{9fff}').contains(&ch));
        let font = CreateFontW(
            -size,
            0,
            0,
            0,
            if title { FW_SEMIBOLD } else { FW_NORMAL }.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_TT_ONLY_PRECIS,
            CLIP_DEFAULT_PRECIS,
            ANTIALIASED_QUALITY,
            DEFAULT_PITCH.0 as u32,
            if cjk {
                w!("Microsoft YaHei UI")
            } else {
                w!("Segoe UI")
            },
        );
        let previous = if font.is_invalid() {
            HGDIOBJ::default()
        } else {
            SelectObject(dc, font.into())
        };
        Self { dc, font, previous }
    }
}
impl Drop for Font {
    fn drop(&mut self) {
        unsafe {
            if !self.font.is_invalid() {
                SelectObject(self.dc, self.previous);
                let _ = DeleteObject(self.font.into());
            }
        }
    }
}

impl Item<'_> {
    fn px(&self, n: i32) -> i32 {
        (n * self.dpi + 48) / 96
    }
    fn height(&self) -> i32 {
        self.px(match self.id {
            5 => 48,
            3 => 47,
            _ => 39,
        })
    }
    unsafe fn key_width(&self, dc: HDC) -> i32 {
        if self.shortcut.is_empty() {
            return 0;
        }
        let _font = Font::select(dc, self.px(12), false, self.shortcut);
        let mut size = SIZE::default();
        let text = self.shortcut.encode_utf16().collect::<Vec<_>>();
        let _ = GetTextExtentPoint32W(dc, &text, &mut size);
        size.cx
    }
    unsafe fn width(&self) -> i32 {
        let mut width = self.px(252);
        if !self.shortcut.is_empty() {
            let dc = CreateCompatibleDC(None);
            if !dc.is_invalid() {
                width = width.max(self.px(138) + self.key_width(dc));
                let _ = DeleteDC(dc);
            }
        }
        width
    }

    unsafe fn paint(&self, dc: HDC, mut rect: RECT, selected: bool) {
        let saved = SaveDC(dc);
        if saved == 0 {
            return;
        }
        let px = |n| self.px(n);
        let brush = GetStockObject(DC_BRUSH);
        SelectObject(dc, brush);
        SelectObject(dc, GetStockObject(NULL_PEN));
        SetDCBrushColor(dc, PAPER);
        FillRect(dc, &rect, HBRUSH(brush.0));
        let brand = self.mark == Mark::Brand;
        if brand || self.mark == Mark::Exit {
            let y = if brand {
                rect.bottom - px(4)
            } else {
                rect.top + px(3)
            };
            SetDCBrushColor(dc, RULE);
            let divider = RECT {
                left: rect.left + px(16),
                top: y,
                right: rect.right - px(16),
                bottom: y + 1,
            };
            FillRect(dc, &divider, HBRUSH(brush.0));
            if brand {
                rect.bottom -= px(7);
            } else {
                rect.top += px(7);
            }
        }
        let hot = selected && !self.disabled;
        if hot {
            SetDCBrushColor(dc, HOVER);
            let _ = RoundRect(
                dc,
                rect.left + px(6),
                rect.top + px(1),
                rect.right - px(6),
                rect.bottom - px(1),
                px(18),
                px(18),
            );
        }
        SetBkMode(dc, TRANSPARENT);
        let text = |label: &str, left: i32, right: i32, size: i32, color: COLORREF, title: bool| {
            let mut area = RECT {
                left,
                top: rect.top,
                right,
                bottom: rect.bottom,
            };
            let _font = Font::select(dc, px(size), title, label);
            SetTextColor(dc, color);
            let mut wide = label.encode_utf16().collect::<Vec<_>>();
            DrawTextW(
                dc,
                &mut wide,
                &mut area,
                DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS,
            );
        };
        let color = if self.disabled && !brand {
            DISABLED
        } else {
            INK
        };
        let mid = (rect.top + rect.bottom) / 2;
        symbol(
            dc,
            self.mark,
            rect.left + px(17),
            mid - px(9),
            px(18),
            if brand { rgb(22, 113, 245) } else { color },
            if hot { HOVER } else { PAPER },
        );
        let right = rect.right - px(18);
        let key = right - self.key_width(dc);
        text(
            self.label,
            rect.left + px(46),
            key - px(12),
            if brand { 16 } else { 14 },
            color,
            brand,
        );
        if brand {
            let dot = match self.shortcut {
                "正在记录" => rgb(18, 167, 119),
                "采集异常" => rgb(198, 67, 60),
                _ => rgb(194, 124, 26),
            };
            SetDCBrushColor(dc, dot);
            let _ = Ellipse(dc, key - px(14), mid - px(3), key - px(8), mid + px(3));
        }
        if !self.shortcut.is_empty() {
            text(
                self.shortcut,
                key,
                right + px(1),
                12,
                if self.disabled && !brand {
                    DISABLED
                } else {
                    MUTED
                },
                false,
            );
        }
        let _ = RestoreDC(dc, saved);
    }
}

// Nine samples per pixel keep the small line icons antialiased without an
// icon font. Positions are measured in the original 18-unit drawing grid.
fn coverage(mark: Mark, u: f32, v: f32) -> bool {
    let line = |a: f32, b: f32, c: f32, d: f32| {
        let (dx, dy) = (c - a, d - b);
        let t = (((u - a) * dx + (v - b) * dy) / (dx * dx + dy * dy)).clamp(0., 1.);
        let (sx, sy) = (u - a - t * dx, v - b - t * dy);
        sx * sx + sy * sy < 0.59
    };
    let distance = |a: f32, b: f32| (u - a) * (u - a) + (v - b) * (v - b);
    let ring = |a, b| (2.0..=7.0).contains(&distance(a, b));
    match mark {
        Mark::History => {
            let d = distance(9., 9.);
            (d > 30. && d < 49. && (u > 3.5 || v > 10. || v < 6.))
                || line(2., 2.5, 2., 7.)
                || line(2., 7., 6., 7.)
                || line(9., 5.5, 9., 9.)
                || line(9., 9., 12., 11.)
        }
        Mark::Pause => line(6., 3.5, 6., 14.5) || line(12., 3.5, 12., 14.5),
        Mark::Resume => line(5., 3., 5., 15.) || line(5., 3., 14., 9.) || line(5., 15., 14., 9.),
        Mark::Timer => {
            (29.0..46.).contains(&distance(9., 10.))
                || line(7., 1., 11., 1.)
                || line(9., 10., 12., 7.)
        }
        Mark::Inbox => {
            (35.0..53.).contains(&distance(9., 9.)) || (5.0..13.).contains(&distance(9., 9.))
        }
        Mark::Bell => {
            (v < 8. && (17.0..32.).contains(&distance(9., 8.)))
                || line(4., 8., 3., 13.)
                || line(14., 8., 15., 13.)
                || line(3., 13., 15., 13.)
                || line(8., 16., 10., 16.)
        }
        Mark::Moon => {
            let d = distance(9., 9.);
            let e = distance(13., 5.);
            (35.0..53.).contains(&d) && e > 30. || (28.0..45.).contains(&e) && d < 45.
        }
        Mark::Adjust => {
            ring(6., 5.)
                || ring(12., 13.)
                || line(2., 5., 4., 5.)
                || line(8., 5., 16., 5.)
                || line(2., 13., 10., 13.)
                || line(14., 13., 16., 13.)
        }
        Mark::Exit => {
            let d = distance(9., 9.5);
            line(9., 2., 9., 9.) || ((v > 9. || u < 6.5 || u > 11.5) && d > 30. && d < 49.)
        }
        Mark::Brand => false,
    }
}

fn rewind_tile(x: f32, y: f32) -> bool {
    if !(0.5..=17.8).contains(&x) {
        return false;
    }
    let d = (x - x.clamp(3.4, 15.)).abs();
    let h = y.abs();
    if d * d + h * h <= 7.84 {
        return true;
    }
    if x >= 15. {
        let h = (h - 8.8).max(0.);
        return d * d + h * h <= 7.84;
    }
    if x > 13.3 && h > 8.8 {
        return (15. - x) * (15. - x) + (h - 8.8) * (h - 8.8) <= 7.84;
    }
    x >= 1.7 && h <= 0.75 * x + 1.04
}

unsafe fn symbol(dc: HDC, mark: Mark, x: i32, y: i32, n: i32, fg: COLORREF, bg: COLORREF) {
    for j in 0..n {
        for i in 0..n {
            let (mut a, mut b, mut overlap) = (0u32, 0u32, 0u32);
            for sj in 0..3 {
                for si in 0..3 {
                    let u = ((i * 3 + si) as f32 + 0.5) * 6. / n as f32;
                    let v = ((j * 3 + sj) as f32 + 0.5) * 6. / n as f32;
                    if mark == Mark::Brand {
                        let (px, py) = (u * 32. / 18., (v - 9.) * 32. / 18.);
                        match (rewind_tile(px, py), rewind_tile(px - 12.7, py)) {
                            (true, true) => overlap += 1,
                            (true, false) => a += 1,
                            (false, true) => b += 1,
                            _ => (),
                        }
                    } else {
                        a += u32::from(coverage(mark, u, v));
                    }
                }
            }
            if a + b + overlap == 0 {
                continue;
            }
            let mix = |shift: u32, q: u32, r: u32| {
                let c = (fg.0 >> shift) & 255;
                let p = (bg.0 >> shift) & 255;
                (a * c + b * q + overlap * r + (9 - a - b - overlap) * p + 4) / 9
            };
            let _ = SetPixelV(
                dc,
                x + i,
                y + j,
                rgb(mix(0, 117, 59), mix(8, 82, 51), mix(16, 242, 183)),
            );
        }
    }
}

// USER32 calls back synchronously during TrackPopupMenu. Keep the rows alive
// for exactly that scope and validate itemData before dereferencing it.
thread_local! {
    static ACTIVE:Cell<HMENU>=Cell::new(HMENU::default());
    static ITEMS:Cell<[usize;ROWS]>=const {Cell::new([0;ROWS])};
}

struct Popup<'a> {
    menu: HMENU,
    background: HBRUSH,
    rows: &'a [Item<'a>; ROWS],
}

impl<'a> Popup<'a> {
    unsafe fn new(rows: &'a [Item<'a>; ROWS]) -> Option<Self> {
        if !ACTIVE.get().is_invalid() {
            return None;
        }
        let menu = CreatePopupMenu().ok()?;
        ACTIVE.set(menu);
        ITEMS.set(rows.each_ref().map(|item| ptr::from_ref(item) as usize));
        Some(Self {
            menu,
            background: HBRUSH::default(),
            rows,
        })
    }

    unsafe fn populate(&mut self) {
        let mut hc = HighContrast {
            size: size_of::<HighContrast>() as u32,
            flags: 0,
            scheme: PWSTR::null(),
        };
        let contrast = SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            hc.size,
            Some(ptr::addr_of_mut!(hc).cast()),
            Default::default(),
        )
        .is_ok()
            && hc.flags & HCF_HIGHCONTRASTON != 0;
        if !contrast {
            self.background = CreateSolidBrush(PAPER);
            let info = MENUINFO {
                cbSize: size_of::<MENUINFO>() as u32,
                fMask: MIM_STYLE | MIM_BACKGROUND,
                dwStyle: MNS_NOCHECK,
                hbrBack: self.background,
                ..Default::default()
            };
            let _ = SetMenuInfo(self.menu, &info);
        }
        for item in self.rows {
            let sep = if item.shortcut.is_empty() { "" } else { "\t" };
            let mut name = format!("{}{sep}{}\0", item.label, item.shortcut)
                .encode_utf16()
                .collect::<Vec<_>>();
            let mut row = MENUITEMINFOW {
                cbSize: size_of::<MENUITEMINFOW>() as u32,
                fMask: MIIM_FTYPE | MIIM_ID | MIIM_DATA | MIIM_STATE | MIIM_STRING,
                fType: if contrast { MFT_STRING } else { MFT_OWNERDRAW },
                fState: if item.disabled {
                    MFS_DISABLED
                } else {
                    MFS_ENABLED
                },
                wID: item.id,
                dwItemData: ptr::from_ref(item) as usize,
                dwTypeData: PWSTR(name.as_mut_ptr()),
                ..Default::default()
            };
            if item.id == 6 {
                let Ok(duration) = CreatePopupMenu() else {
                    continue;
                };
                for (id, label) in [
                    (15, w!("5 分钟")),
                    (25, w!("15 分钟")),
                    (40, w!("30 分钟")),
                    (70, w!("60 分钟")),
                ] {
                    let _ = AppendMenuW(duration, MF_STRING, id, label);
                }
                row.fMask |= MIIM_SUBMENU;
                row.hSubMenu = duration;
            }
            if InsertMenuItemW(self.menu, u32::MAX, true, &row).is_err() {
                if !row.hSubMenu.is_invalid() {
                    let _ = DestroyMenu(row.hSubMenu);
                    continue;
                }
                let flags = if item.disabled {
                    MF_STRING | MF_GRAYED
                } else {
                    MF_STRING
                };
                let _ = AppendMenuW(self.menu, flags, item.id as usize, PCWSTR(name.as_ptr()));
            }
        }
    }
}

impl Drop for Popup<'_> {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyMenu(self.menu);
            ACTIVE.set(HMENU::default());
            ITEMS.set([0; ROWS]);
            if !self.background.is_invalid() {
                let _ = DeleteObject(self.background.into());
            }
        }
    }
}

pub unsafe fn tray_measure(raw: *mut MeasureItem) -> bool {
    if ACTIVE.get().is_invalid() {
        return false;
    }
    let Some(m) = raw.as_mut() else { return false };
    if m.kind != ODT_MENU || m.data == 0 || !ITEMS.get().contains(&m.data) {
        return false;
    }
    let item = &*(m.data as *const Item<'_>);
    m.width = item.width() as u32;
    m.height = item.height() as u32;
    true
}

pub unsafe fn tray_draw(raw: *const DrawItem) -> bool {
    if ACTIVE.get().is_invalid() {
        return false;
    }
    let Some(d) = raw.as_ref() else { return false };
    if d.kind != ODT_MENU
        || d.window.0 != ACTIVE.get().0
        || d.data == 0
        || !ITEMS.get().contains(&d.data)
    {
        return false;
    }
    let item = &*(d.data as *const Item<'_>);
    item.paint(d.dc, d.rect, d.state & ODS_SELECTED != 0);
    true
}

pub fn is_active() -> bool {
    !ACTIVE.get().is_invalid()
}

pub unsafe fn show(
    host: HWND,
    paused: bool,
    welcome: bool,
    status: &str,
    toggle: &str,
    pause: &str,
    notices: &Notices,
) -> i32 {
    if is_active() {
        return 0;
    }
    let mut point = POINT::default();
    let _ = GetCursorPos(&mut point);
    let dpi = match GetDpiForWindow(WindowFromPoint(point)) {
        0 => GetDpiForSystem(),
        n => n,
    };
    let items = rows(dpi, paused, welcome, status, toggle, pause, notices);
    let Some(mut popup) = Popup::new(&items) else {
        return 0;
    };
    popup.populate();
    let _ = SetForegroundWindow(host);
    let result = TrackPopupMenu(
        popup.menu,
        TPM_RETURNCMD | TPM_RIGHTBUTTON,
        point.x,
        point.y,
        None,
        host,
        None,
    )
    .0;
    drop(popup);
    let _ = PostMessageW(Some(host), WM_NULL, WPARAM(0), LPARAM(0));
    result
}

#[cfg(any(test, feature = "qa"))]
pub mod qa {
    use super::*;
    use windows::Win32::{Graphics::Imaging::*, System::Com::*};

    // The QA PNG contains just the synthetic popup, never screen content.
    unsafe fn save(width: u32, height: u32, stride: u32, pixels: *mut u8) -> Option<()> {
        let pixels = std::slice::from_raw_parts_mut(pixels, (height * stride) as usize);
        for row in pixels.chunks_exact_mut(stride as usize) {
            for pixel in row[..width as usize * 4].chunks_exact_mut(4) {
                pixel[3] = 255;
            }
        }
        std::fs::create_dir_all("target").ok()?;
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let stream = factory.CreateStream().ok()?;
        stream
            .InitializeFromFilename(w!("target\\tray.png"), GENERIC_WRITE.0)
            .ok()?;
        let encoder = factory
            .CreateEncoder(&GUID_ContainerFormatPng, ptr::null())
            .ok()?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache).ok()?;
        let mut frame = None;
        encoder.CreateNewFrame(&mut frame, ptr::null_mut()).ok()?;
        let frame = frame?;
        frame.Initialize(None).ok()?;
        frame.SetSize(width, height).ok()?;
        let mut format = GUID_WICPixelFormat32bppBGRA;
        frame.SetPixelFormat(&mut format).ok()?;
        if format != GUID_WICPixelFormat32bppBGRA {
            return None;
        }
        frame.WritePixels(height, stride, pixels).ok()?;
        frame.Commit().ok()?;
        encoder.Commit().ok()
    }

    unsafe fn render(surface: &Bitmap) -> i32 {
        let dc = surface.dc;
        let font = GetCurrentObject(dc, OBJ_FONT);
        for dpi in (96..=192).step_by(24) {
            let toggle = if dpi == 144 {
                "Ctrl + Alt + Shift + Backspace"
            } else {
                "Ctrl + Alt + Space"
            };
            let notices = Notices {
                unread: "3 条未读".into(),
                alerts: true,
                ..Default::default()
            };
            let items = rows(
                dpi,
                dpi == 120,
                dpi == 168,
                "正在记录",
                toggle,
                "Ctrl + Alt + P",
                &notices,
            );
            let Some(mut popup) = Popup::new(&items) else {
                return 3;
            };
            popup.populate();
            let durations = GetSubMenu(popup.menu, 3);
            if GetMenuItemCount(Some(popup.menu)) != ROWS as i32
                || durations.is_invalid()
                || GetMenuItemCount(Some(durations)) != 4
                || [15, 25, 40, 70]
                    .into_iter()
                    .enumerate()
                    .any(|(i, id)| GetMenuItemID(durations, i as i32) != id)
            {
                return 9;
            }
            let mut width = 0;
            for item in &items {
                let mut measure = MeasureItem {
                    kind: ODT_MENU,
                    data: ptr::from_ref(item) as usize,
                    ..Default::default()
                };
                if !tray_measure(&mut measure)
                    || measure.height != item.height() as u32
                    || (measure.width as i32) < item.px(138) + item.key_width(dc)
                {
                    return 3;
                }
                width = width.max(measure.width as i32);
            }
            if width > 800 {
                return 3;
            }
            let mut y = 0;
            for item in &items {
                let mut draw = DrawItem {
                    kind: ODT_MENU,
                    data: ptr::from_ref(item) as usize,
                    window: HWND(popup.menu.0),
                    dc,
                    rect: RECT {
                        left: 0,
                        top: y,
                        right: width,
                        bottom: y + item.height(),
                    },
                    ..Default::default()
                };
                if !tray_draw(&draw) || GetPixel(dc, item.px(14), y + item.px(20)) != PAPER {
                    return 4;
                }
                if item.id == 5 || item.id == 3 {
                    let line = if item.id == 5 {
                        draw.rect.bottom - item.px(4)
                    } else {
                        y + item.px(3)
                    };
                    if GetPixel(dc, width / 2, line) != RULE
                        || GetPixel(dc, width / 2, line + 1) != PAPER
                    {
                        return 8;
                    }
                }
                if item.id == 1 {
                    draw.state = ODS_SELECTED;
                    let color = if item.disabled { PAPER } else { HOVER };
                    if !tray_draw(&draw) || GetPixel(dc, item.px(14), y + item.px(20)) != color {
                        return 5;
                    }
                }
                if font != GetCurrentObject(dc, OBJ_FONT) {
                    return 6;
                }
                y += item.height();
            }
            if dpi == 192 {
                let _ = GdiFlush();
                if save(width as u32, y as u32, 800 * 4, surface.pixels).is_none() {
                    return 7;
                }
            }
        }
        0
    }

    pub unsafe fn test_tray_render() -> i32 {
        let surface = match Bitmap::new(800, 800) {
            Ok(surface) => surface,
            Err(code) => return code,
        };
        let init = CoInitializeEx(None, COINIT_MULTITHREADED);
        let result = render(&surface);
        if init.is_ok() {
            CoUninitialize();
        }
        result
    }

    #[test]
    fn offscreen_popup_at_five_dpis() {
        assert_eq!(unsafe { test_tray_render() }, 0);
    }

    #[test]
    fn win64_menu_message_layout() {
        #[cfg(target_pointer_width = "64")]
        {
            assert_eq!(size_of::<DrawItem>(), 64);
            assert_eq!(size_of::<MeasureItem>(), 32);
            assert_eq!(size_of::<HighContrast>(), 16);
        }
    }
}
