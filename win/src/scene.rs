//! Deterministic off-screen desktop scenes, drawn at physical resolution.
//! The OCR and motion reference crops must stay at fixed pixel coordinates.
use std::{mem::size_of, ptr::null_mut};
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{COLORREF, RECT},
        Graphics::Gdi::*,
    },
};

type Color = u32;
const INK: Color = 0x172136;
const MUTED: Color = 0x606D81;
const PEARL: Color = 0xF5F7FA;
const WHITE: Color = 0xFFFFFF;
const MINT: Color = 0x81E4C3;
const LILAC: Color = 0xC9A4FF;
const GOLD: Color = 0xFFCB80;
const SANS: PCWSTR = w!("Segoe UI");
const MONO: PCWSTR = w!("Consolas");
const CN: PCWSTR = w!("Microsoft YaHei UI");

fn color(x: Color) -> COLORREF {
    COLORREF(x.swap_bytes() >> 8)
}

pub(super) fn bitmap_info(width: i32, height: i32) -> BITMAPINFO {
    BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    }
}

// Shared with the small text-only WGC calibration chart.
pub(super) struct Canvas {
    pub dc: HDC,
    bitmap: HBITMAP,
    original: HGDIOBJ,
    pub pixel: *mut u32,
    w: i32,
    h: i32,
    ok: bool,
}

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            if !self.original.is_invalid() {
                SelectObject(self.dc, self.original);
            }
            if !self.bitmap.is_invalid() {
                let _ = DeleteObject(self.bitmap.into());
            }
            if !self.dc.is_invalid() {
                let _ = DeleteDC(self.dc);
            }
        }
    }
}

impl Canvas {
    pub unsafe fn new(w: i32, h: i32) -> Result<Self, &'static str> {
        let mut g = Self {
            dc: CreateCompatibleDC(None),
            bitmap: HBITMAP::default(),
            original: HGDIOBJ::default(),
            pixel: null_mut(),
            w,
            h,
            ok: true,
        };
        if g.dc.is_invalid() {
            return Err("Cannot create text test DC");
        }
        let mut bits = null_mut();
        g.bitmap = CreateDIBSection(
            Some(g.dc),
            &bitmap_info(w, h),
            DIB_RGB_COLORS,
            &mut bits,
            None,
            0,
        )
        .map_err(|_| "Cannot create test chart")?;
        if bits.is_null() {
            return Err("Cannot create test chart");
        }
        g.original = SelectObject(g.dc, g.bitmap.into());
        if g.original.is_invalid() {
            return Err("Cannot select test chart");
        }
        g.pixel = bits.cast();
        Ok(g)
    }

    fn pixels(&mut self) -> &mut [u32] {
        unsafe { std::slice::from_raw_parts_mut(self.pixel, (self.w * self.h) as usize) }
    }

    fn rect(&mut self, x: i32, y: i32, dx: i32, dy: i32, c: Color, radius: i32) {
        unsafe {
            SetDCBrushColor(self.dc, color(c));
            self.ok &= if radius == 0 {
                let r = RECT {
                    left: x,
                    top: y,
                    right: x + dx,
                    bottom: y + dy,
                };
                FillRect(self.dc, &r, HBRUSH(GetStockObject(DC_BRUSH).0)) != 0
            } else {
                RoundRect(self.dc, x, y, x + dx, y + dy, radius * 2, radius * 2).as_bool()
            };
        }
    }

    fn text(
        &mut self,
        x: i32,
        y: i32,
        size: i32,
        c: Color,
        text: &str,
        (name, weight): (PCWSTR, i32),
    ) {
        if y > self.h || y + size * 2 < 0 || x >= self.w {
            return;
        }
        unsafe {
            let font = CreateFontW(
                -size,
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                ANTIALIASED_QUALITY,
                DEFAULT_PITCH.0 as u32,
                name,
            );
            if font.is_invalid() {
                self.ok = false;
                return;
            }
            let old = SelectObject(self.dc, font.into());
            SetTextColor(self.dc, color(c));
            let r = RECT {
                left: x,
                top: y,
                right: x + 8192,
                bottom: y + size * 2,
            };
            let wide: Vec<u16> = text.encode_utf16().collect();
            self.ok &= ExtTextOutW(
                self.dc,
                x,
                y,
                ETO_CLIPPED,
                Some(&r),
                PCWSTR(wide.as_ptr()),
                wide.len() as u32,
                None,
            )
            .as_bool();
            SelectObject(self.dc, old);
            let _ = DeleteObject(font.into());
        }
    }
}

// Preserve the exact authored profile constant, grain sequence and parallax.
#[allow(clippy::approx_constant)]
fn landscape(g: &mut Canvas, frame: i32, moving: bool) {
    let (w, h) = (g.w, g.h);
    let mut ridge = vec![[0i32; 4]; w as usize];
    for (x, column) in ridge.iter_mut().enumerate() {
        for (layer, y) in column.iter_mut().enumerate() {
            let t = (x as i32 + frame * (11 + layer as i32 * 16)) as f64 * 6.283185 / w as f64;
            let layer = layer as f64;
            *y = (h as f64
                * (0.40
                    + layer * 0.135
                    + 0.105 * (1.6 * t + layer).sin()
                    + 0.034 * (4.7 * t + layer * 2.).sin()
                    + 0.009 * (17. * t + layer).cos()
                    + 0.004 * (39. * t).sin())) as i32;
        }
    }
    let mut seed = 843 + frame as u32 * 37;
    let sun_x = 700 + frame * 13;
    let sun_y = 172 + frame * 5;
    let radius = 100.min(h / 10);
    let rgb = |r: i32, green: i32, b: i32| ((r << 16) | (green << 8) | b) as u32;
    let pixels = g.pixels();
    for y in 0..h {
        let v = 255.min(410 * y / h);
        let tones = [
            rgb(64 + v * 7 / 10 + frame * 2, 94 + v / 3, 194 - v / 6),
            rgb(125 + frame * 5, 65 + v / 6, 159),
            rgb(88, 49 + frame * 4, 130),
            rgb(46 + frame * 2, 36, 89),
            rgb(18, 22, 51),
        ];
        let dy = y - sun_y;
        for x in 0..w {
            let layer = ridge[x as usize].iter().filter(|&&r| y >= r).count();
            let dx = x - sun_x;
            let base = if layer == 0 && dx * dx + dy * dy < radius * radius {
                0xFFDE99
            } else {
                tones[layer]
            };
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let grain = seed >> if moving { 28 } else { 30 };
            pixels[(y * w + x) as usize] = base.wrapping_sub(grain * 0x010101);
        }
    }
}

fn chart(g: &mut Canvas, x: i32, y: i32, w: i32) {
    g.rect(x, y, w, 184, 0x153C42, 15);
    g.text(
        x + 22,
        y + 16,
        13,
        MINT,
        "WORKSPACE    /    DAILY CAPTURE",
        (MONO, 400),
    );
    g.text(x + 22, y + 43, 35, WHITE, "2,864", (SANS, 600));
    g.text(x + 140, y + 59, 14, MINT, "frames", (SANS, 400));
    for i in 0..(w - 44) / 11 {
        let n = 12 + (i * i * 17 + i * 19 + 11) % 58;
        g.rect(
            x + 22 + 11 * i,
            y + 159 - n,
            7,
            n,
            if i % 7 != 0 { 0x72CDB8 } else { 0xFFC66B },
            3,
        );
    }
}

fn notes(g: &mut Canvas, step: i32) {
    let w = g.w - 584;
    g.rect(548, 32, w, g.h - 118, 0xFCFBF7, 16);
    let state = unsafe { SaveDC(g.dc) };
    unsafe {
        IntersectClipRect(g.dc, 548, 85, g.w - 36, g.h - 92);
    }
    let articles = [
        "Keeping a desktop journal",
        "Sampling moving surfaces",
        "Writing the timeline",
        "Small text and color",
        "Restoring a keyframe",
    ];
    for i in 0..14 {
        let y = 98 + i * 302 - step * 53;
        if y + 300 < 85 || y > g.h - 92 {
            continue;
        }
        g.text(
            580,
            y,
            13,
            0x0A7668,
            &format!("{:02}     /     RESEARCH NOTE", i + 1),
            (MONO, 600),
        );
        g.text(580, y + 26, 30, INK, articles[i as usize % 5], (SANS, 600));
        g.text(
            580,
            y + 77,
            17,
            0x404C60,
            "Use the same reference frame for each evaluation. Check the",
            (SANS, 400),
        );
        g.text(
            580,
            y + 103,
            17,
            0x404C60,
            "luminance of fine strokes and match the source frame by time.",
            (SANS, 400),
        );
        g.text(
            580,
            y + 142,
            15,
            INK,
            "时间轴只记录有效变化。切换窗口后，保留切换时的画面。",
            (CN, 400),
        );
        g.text(
            580,
            y + 170,
            15,
            INK,
            "快速拖动时优先显示预览，松开鼠标后恢复细节。",
            (CN, 400),
        );
        g.rect(580, y + 212, 510.min(w - 64), 51, 0xE6EEEB, 8);
        g.text(
            599,
            y + 227,
            16,
            0x065A58,
            "frame = history.lookup(monitor_id, timestamp)?;",
            (MONO, 400),
        );
        g.rect(580, y + 282, w - 64, 1, 0xE0E2DF, 0);
    }
    unsafe {
        let _ = RestoreDC(g.dc, state);
    }
    g.rect(567, 48, 144, 26, 0xF2EDE1, 9);
    g.text(584, 51, 14, INK, "Research notes", (SANS, 500));
    g.text(
        739,
        52,
        13,
        MUTED,
        "lifeos.local   /   journals   /   gpu",
        (MONO, 400),
    );
    g.rect(550, 84, w - 4, 1, 0xE0E2DF, 0);
}

fn editor(g: &mut Canvas, step: i32) {
    let w = g.w - 584;
    g.rect(548, 32, w, g.h - 118, 0x151C2C, 16);
    g.text(574, 48, 14, MINT, "src  /  capture.rs", (MONO, 400));
    g.rect(548, 84, w, 1, 0x283249, 0);
    let code = [
        "pub fn record(screen: &Display) -> Result<()> {",
        "    let mut track = Track::new(screen.id());",
        "    let mut sample = screen.capture()?;",
        "    if sample.is_dirty() {",
        "        let clock = Instant::now();",
        "",
        "        track.push(frame, clock)?;",
        "    }",
        "    Ok(())",
        "}",
        "// Keep screen updates on the same clock.",
    ];
    let typed = "        let frame = encoder.push(sample)?;";
    for i in 0..(g.h - 210) / 26 {
        let y = 98 + i * 26;
        let row = i as usize % 11;
        if i == 5 {
            g.rect(552, y - 2, w - 8, 25, 0x24324F, 0);
        }
        g.text(
            563,
            y + 2,
            14,
            0x7F8EAB,
            &format!("{:3}", i + 1),
            (MONO, 400),
        );
        let c = if i == 5 {
            GOLD
        } else if row == 10 {
            0x8D9DB2
        } else if row % 3 == 0 {
            LILAC
        } else {
            MINT
        };
        let line = if i == 5 {
            &typed[..14 + step as usize * 2]
        } else if row == 5 {
            typed
        } else {
            code[row]
        };
        g.text(610, y, 17, c, line, (MONO, 400));
    }
}

fn chat(g: &mut Canvas, step: i32) {
    g.rect(548, 32, g.w - 584, g.h - 118, PEARL, 16);
    g.text(574, 47, 20, INK, "LifeOS Lab", (SANS, 600));
    g.text(711, 53, 13, MUTED, "4 members", (SANS, 400));
    g.rect(548, 84, g.w - 584, 1, 0xDDE2EA, 0);
    let messages = [
        "早上好，今天跑一轮桌面回放。",
        "收到，监视器已经接好。",
        "编码器初始化完成，开始采样。",
        "先看中文小字，再看滚动画面。",
        "请检查色彩、细线和渐变。",
        "我来核对时间轴和采集数量。",
        "等会儿一起复查关键帧位置。",
        "第二块屏幕保持静止。",
        "切换窗口时请保留原始画面。",
        "还需要测一下列表的滚动效果。",
        "正在回放高分辨率场景。",
        "好的，我会整理测试结果。",
    ];
    for i in 0..(g.h - 245) / 72 {
        let y = 102 + i * 72;
        let j = (i + step) as usize % 12;
        let outgoing = j % 3 == 1;
        let x = if outgoing { 665 } else { 573 };
        g.rect(
            x,
            y + 1,
            38,
            38,
            if outgoing { 0x187F71 } else { 0x6954A8 },
            18,
        );
        g.text(
            x + 12,
            y + 8,
            16,
            WHITE,
            if outgoing { "L" } else { "Q" },
            (SANS, 600),
        );
        g.rect(
            x + 49,
            y,
            312,
            44,
            if outgoing { 0xB4F0D7 } else { WHITE },
            11,
        );
        g.text(x + 64, y + 10, 15, INK, messages[j], (CN, 400));
    }
    g.rect(572, g.h - 157, g.w - 632, 50, WHITE, 14);
    g.text(588, g.h - 144, 15, MUTED, "输入消息…", (CN, 400));
}

fn reference(g: &mut Canvas, phase: i32, step: i32) {
    g.rect(58, 58, 492, 204, 0xDCE6EF, 10);
    g.rect(64, 64, 480, 192, WHITE, 0);
    g.text(80, 72, 26, INK, "LifeOS Windows 2026", (SANS, 600));
    g.text(
        80,
        117,
        16,
        0x1036AA,
        "let t = frame.timestamp() + Duration::ZERO;",
        (MONO, 400),
    );
    g.text(
        80,
        144,
        15,
        0xB12058,
        "硬件加速  ·  屏幕回放     细节与色彩  01 / 60",
        (CN, 500),
    );
    g.text(
        80,
        172,
        12,
        INK,
        "0O1Il   .,:;!?   [x,y]   <RGBA>   4:2:0   @60 Hz",
        (MONO, 400),
    );
    let line = "let sample = capture.next_frame()?;";
    let text = if phase == 1 {
        &line[..12 + step as usize * 2]
    } else {
        line
    };
    g.text(80, 197, 14, 0x00776A, text, (MONO, 400));
    let bars = [0x172136, 0xF13655, 0x164CE6, 0x168761];
    for i in 0..222 {
        g.rect(81 + 2 * i, 229, 1, 13, bars[i as usize / 56], 0);
    }
}

fn desktop(g: &mut Canvas, phase: i32, step: i32) {
    let app = if phase == 4 { (step + 1) % 4 } else { phase };
    if app == 5 {
        landscape(g, step, true);
        g.rect(580, g.h - 80, g.w - 620, 5, 0x534D70, 2);
        g.rect(580, g.h - 80, (g.w - 620) * (step + 1) / 12, 5, 0xFFBA75, 2);
        g.text(72, g.h - 112, 35, WHITE, "Violet Hour", (SANS, 600));
        g.text(
            74,
            g.h - 64,
            15,
            MINT,
            "LAB   /   SYNTHETIC MOTION",
            (MONO, 400),
        );
    } else {
        let (w, h) = (g.w as usize, g.h as usize);
        for (y, row) in g.pixels().chunks_exact_mut(w).enumerate() {
            row.fill(0x25365B + (28 * y / h) as u32 * 0x010101);
        }
        let name = match app {
            0 => {
                landscape(g, 0, false);
                chart(g, 565, 88, 466);
                "Overview"
            }
            1 => {
                editor(g, step);
                "Workspace"
            }
            2 => {
                notes(g, step);
                "Reading"
            }
            _ => {
                chat(g, step);
                "Messages"
            }
        };
        g.text(66, 301, 14, MINT, "LIFEOS    /    DESKTOP LAB", (MONO, 600));
        g.text(64, 333, 42, WHITE, name, (SANS, 600));
        g.text(
            68,
            409,
            16,
            WHITE,
            "Local recording    •    GPU diagnostics",
            (SANS, 400),
        );
        g.rect(66, g.h - 114, g.w - 132, 52, 0x131D32, 17);
        g.text(
            92,
            g.h - 99,
            15,
            WHITE,
            "LifeOS      /      Editor      /      Notes      /      Team      /      Studio",
            (SANS, 500),
        );
        g.text(g.w - 190, g.h - 98, 15, MINT, "14:06   MON", (MONO, 400));
    }
    reference(g, phase, step);
}

/// # Safety
/// The destination must hold at least `w * h * 4` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn render(bgra: *mut u8, w: i32, h: i32, phase: i32, step: i32) -> i32 {
    if bgra.is_null()
        || !(1280..=8192).contains(&w)
        || !(720..=8192).contains(&h)
        || !(0..=5).contains(&phase)
        || !(0..=11).contains(&step)
    {
        return 0;
    }
    let Ok(mut g) = Canvas::new(w, h) else {
        return 0;
    };
    SelectObject(g.dc, GetStockObject(NULL_PEN));
    SelectObject(g.dc, GetStockObject(DC_BRUSH));
    SetBkMode(g.dc, TRANSPARENT);
    desktop(&mut g, phase, step);
    if !GdiFlush().as_bool() || !g.ok {
        return 0;
    }
    // GDI can leave the unused high byte of a 32-bit DIB unset.
    for pixel in g.pixels() {
        *pixel |= 0xff000000;
    }
    std::ptr::copy_nonoverlapping(g.pixel.cast(), bgra, (w * h * 4) as usize);
    1
}
