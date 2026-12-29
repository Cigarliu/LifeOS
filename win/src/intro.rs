//! Procedural rewind artwork and the temporary top-level cover. The scene has
//! no dependency on an initialized GPU or on the contents of the desktop.
type Pixel = u32;

#[inline]
fn ramp(t: f32) -> f32 {
    t.clamp(0., 1.)
}
#[inline]
fn sq(t: f32) -> f32 {
    t * t
}

#[inline]
fn mix(a: Pixel, b: Pixel, amount: f32) -> Pixel {
    let weight = (ramp(amount) * 256. + 0.5) as u32;
    let channel = |shift: u32| {
        ((((a >> shift) & 255) * (256 - weight) + ((b >> shift) & 255) * weight + 128) >> 8)
            << shift
    };
    channel(16) | channel(8) | channel(0)
}

fn wash(x: f32, y: f32) -> Pixel {
    let color = mix(mix(0xb4d3fa, 0xffe1d6, x), mix(0xb2ecff, 0xe4dbff, x), y);
    let color = mix(
        color,
        0xe0dbff,
        0.74 * ramp(1. - sq((x - 0.48) * 2.) - sq((y - 0.24) * 1.5)),
    );
    mix(
        color,
        0xf8fbff,
        0.66 * sq(ramp(1. - sq((x - 0.5) * 1.72) - sq((y - 0.55) * 1.8))),
    )
}

struct Art {
    sky: Vec<Pixel>,
    base: Vec<Pixel>,
    line: Vec<Pixel>,
    w: i32,
    h: i32,
    scale: f32,
}

impl Art {
    const W: i32 = 256;
    const H: i32 = 144;

    fn new(width: i32, height: i32) -> Self {
        let scale = (width as f32 / 1100.)
            .min(height as f32 / 740.)
            .clamp(0.4, 1.75);
        let (w, h) = ((840. * scale) as i32, (112. * scale) as i32);
        let mut sky = Vec::with_capacity((Self::W * Self::H) as usize);
        for j in 0..Self::H {
            for i in 0..Self::W {
                sky.push(wash(
                    (i as f32 + 0.5) / Self::W as f32,
                    (j as f32 + 0.5) / Self::H as f32,
                ));
            }
        }
        let mut base = Vec::with_capacity((w * h) as usize);
        for j in 0..h {
            for i in 0..w {
                let x = i as f32 + 0.5 - w as f32 * 0.5;
                let y = j as f32 + 0.5 - h as f32 * 0.5;
                let c = wash(0.5 + x / width as f32, 0.5 + y / height as f32);
                let halo = ramp(1. - sq(x / (350. * scale)) - sq(y / (54. * scale)));
                base.push(mix(c, 0xffffff, 0.58 * sq(halo)));
            }
        }
        Self {
            sky,
            line: vec![0; base.len()],
            base,
            w,
            h,
            scale,
        }
    }

    fn render(&mut self, ms: f32) {
        self.line.copy_from_slice(&self.base);
        let entry = 1. - 1. / sq(1. + ms / 165.);
        let offset = entry * 142. + ms * 0.055;
        let radius = 150. + entry * 252.;
        let (w, h, scale) = (self.w as f32, self.h as f32, self.scale);
        for tick in -90..=65 {
            let x = tick as f32 * 7. + offset;
            let distance = x.abs();
            if distance < 40. || distance >= radius {
                continue;
            }
            let strength = ramp((distance - 40.) / 45.) * sq(ramp(1. - distance / radius));
            let swell = sq(ramp(1. - sq((x + radius - ms * 0.62) / 106.)));
            let mark = if tick % 10 == 0 {
                26.
            } else if tick % 5 == 0 {
                16.
            } else {
                9.
            };
            let length = mark + (11. + 28. * swell) * strength;
            let ink = mix(0x126df9, 0x7f42f2, ramp(0.5 + x / 380.));
            let cx = w * 0.5 + x * scale;
            let dy = 0.5 * length * scale;
            let dx = if tick % 5 == 0 { 1.18 } else { 0.82 } * scale;
            for i in (cx - dx - 1.) as i32..=(cx + dx + 1.) as i32 {
                let v = strength * ramp(dx + 0.5 - (i as f32 + 0.5 - cx).abs());
                for j in (h * 0.5 - dy - 1.) as i32..=(h * 0.5 + dy + 1.) as i32 {
                    let px = &mut self.line[(j * self.w + i) as usize];
                    *px = mix(
                        *px,
                        ink,
                        v * ramp(dy + 0.5 - (j as f32 + 0.5 - h * 0.5).abs()),
                    );
                }
            }
        }
        // Rounded, overlapping rewind chevrons in the timeline colors.
        for j in (h * 0.24) as i32..(h * 0.76).ceil() as i32 {
            for i in (w * 0.45) as i32..(w * 0.55).ceil() as i32 {
                let x = (i as f32 + 0.5 - w * 0.5) / scale;
                let y = ((j as f32 + 0.5 - h * 0.5) / scale).abs();
                let coverage = |left: f32| {
                    let u = x - left;
                    let mut d = (u - 22.).max(0.8 * y - 0.6 * (u - 6.));
                    if (u - 6.) * 0.8 + y * 0.6 < 0. {
                        d = (sq(u - 6.) + sq(y)).sqrt();
                    }
                    if (u - 22.) * 0.8 + (y - 12.) * 0.6 > 0. && y > 12. {
                        d = (sq(u - 22.) + sq(y - 12.)).sqrt();
                    }
                    ramp(0.5 + (4.6 - d) * scale)
                };
                let (a, b) = (coverage(-25.), coverage(-3.));
                let px = &mut self.line[(j * self.w + i) as usize];
                *px = mix(mix(*px, 0x176ef7, a), mix(0x7851f6, 0x4237ca, a), b);
            }
        }
    }
}

fn gradient(a: f32, b: f32, welcome: bool) -> Pixel {
    let radial = |x: f32, y: f32, k: f32| {
        ramp(1. - ((a - x) / x.max(1. - x)).hypot((b - y) / y.max(1. - y)) / k)
    };
    let t = 0.775 * a + 0.225 * b;
    let mut p = if t < 0.43 {
        mix(0xb1cef7, 0xe3defc, t / 0.43)
    } else {
        mix(0xe3defc, 0xffddd5, (t - 0.43) / 0.52)
    };
    p = mix(p, 0xa4eaff, radial(0.02, 0.87, 0.57));
    p = mix(p, 0xded7fc, radial(1., 0.85, 0.57));
    let tint = if t < 0.43 {
        mix(0x7898bd, 0xb6aab8, t / 0.43)
    } else {
        mix(0xb6aab8, 0x7f8ba1, (t - 0.43) / 0.57)
    };
    p = mix(p, tint, 0.24);
    p = mix(p, 0xffffff, ((0.35 - b) * 0.41).max((b - 0.71) * 0.75));
    p = mix(p, 0xfff6ef, 0.44 * radial(0.96, 0.06, 0.37));
    p = mix(p, 0xf7fcff, 0.69 * radial(0.49, 0.99, 0.57));
    if welcome {
        let t = 0.65 * a + 0.35 * b;
        p = if t < 0.51 {
            mix(0xb2cff7, 0xe5e4fe, t / 0.51)
        } else {
            mix(0xe5e4fe, 0xe2d9fc, (t - 0.51) / 0.49)
        };
        p = mix(p, 0xffe1d5, radial(0.93, 0., 0.55));
        p = mix(p, 0x9ce8ff, 0.67 * radial(0.12, 0.86, 0.54));
    }
    p | 0xff000000
}

/// Fill the Direct2D backdrop in a single call.
///
/// # Safety
/// The output must hold at least `w * h` writable 32-bit pixels.
#[no_mangle]
pub unsafe extern "C" fn intro_gradient(out: *mut u32, w: i32, h: i32, welcome: i32) {
    if out.is_null() || w <= 0 || h <= 0 {
        return;
    }
    let pixels = std::slice::from_raw_parts_mut(out, w as usize * h as usize);
    for (y, row) in pixels.chunks_exact_mut(w as usize).enumerate() {
        for (x, pixel) in row.iter_mut().enumerate() {
            *pixel = gradient(x as f32 / w as f32, y as f32 / h as f32, welcome != 0);
        }
    }
}

// The owner becomes interactive at reveal. DWM fades the cover for 145 ms.
fn fade(age: u64) -> Option<u8> {
    let a = ramp(age as f32 / 145.);
    (a < 1.).then(|| (255. * (1. - a * a * (3. - 2. * a))) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reference values were obtained by rendering the original C++ routines
    // with contraction disabled and folding the complete 32-bit pixel vectors.
    fn checksum(pixels: &[u32]) -> u64 {
        pixels.iter().fold(14695981039346656037, |hash, &value| {
            (hash ^ value as u64).wrapping_mul(1099511628211)
        })
    }

    #[test]
    fn artwork_matches_reference_at_minimum_fractional_and_maximum_scale() {
        let cases = [
            (
                360,
                200,
                336,
                44,
                0x466a086b0743ae25,
                [
                    0xa72f6694f8211f9f,
                    0x9a523193266b551c,
                    0xcb7d85fc07050143,
                    0x5f354872346ad27a,
                ],
            ),
            (
                1440,
                900,
                1021,
                136,
                0x3507608fddc93691,
                [
                    0x582aca24f990d601,
                    0x4de3a57ea8995dfa,
                    0xb0f5e1ec79d8d6e0,
                    0xa94f4a95159b1cfd,
                ],
            ),
            (
                3840,
                2160,
                1470,
                196,
                0xcd115662370a2c8a,
                [
                    0x5f80f2d06da02dd2,
                    0xb5cf9b53e16a3f3f,
                    0x60fe7f7495fc2272,
                    0x4a46fa423a007fbf,
                ],
            ),
        ];
        for (width, height, w, h, base, frames) in cases {
            let mut art = Art::new(width, height);
            assert_eq!((art.w, art.h), (w, h));
            assert_eq!(checksum(&art.sky), 0x8e957be95fc3225b);
            assert_eq!(checksum(&art.base), base);
            for (ms, expected) in [0, 145, 300, 1200].into_iter().zip(frames) {
                art.render(ms as f32);
                assert_eq!(checksum(&art.line), expected, "{width}x{height} at {ms} ms");
            }
        }
    }

    #[test]
    fn backdrop_and_welcome_match_full_reference_images() {
        let mut pixels = vec![0; 240 * 150];
        for (welcome, expected) in [(0, 0x91258201825fbbad), (1, 0x811e4c29a3ad98fd)] {
            unsafe {
                intro_gradient(pixels.as_mut_ptr(), 240, 150, welcome);
            }
            assert_eq!(checksum(&pixels), expected);
        }
    }

    #[test]
    fn reveal_respects_endpoints_and_never_reverses() {
        assert_eq!(fade(0), Some(255));
        assert_eq!(fade(145), None);
        assert_eq!(fade(1000), None);
        for ms in 0..145 {
            assert!(fade(ms) >= fade(ms + 1));
        }
    }
}

#[cfg(windows)]
mod overlay {
    use super::{fade, Art, Pixel};
    use std::{
        cell::{Cell, RefCell},
        mem::size_of,
        time::Instant,
    };
    use windows::{
        core::{w, BOOL, PCWSTR},
        Win32::{
            Foundation::*,
            Graphics::{
                Dwm::{DwmSetWindowAttribute, DWMWA_TRANSITIONS_FORCEDISABLED},
                Gdi::*,
            },
            System::{
                LibraryLoader::GetModuleHandleW, SystemInformation::GetTickCount64,
                WindowsProgramming::MulDiv,
            },
            UI::{
                HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::VK_ESCAPE, WindowsAndMessaging::*,
            },
        },
    };

    pub const TICK: usize = 82;

    // The shell owns this process-lifetime block. Only its UI thread touches
    // these cells, including when a Win32 call re-enters the window procedure.
    #[repr(C)]
    #[derive(Default)]
    pub struct Status {
        cover: Cell<HWND>,
        started: Cell<u64>,
        reveal: Cell<u64>,
        feedback: Cell<u32>,
        ready: Cell<u32>,
        feedback_ms: Cell<f64>,
        ready_ms: Cell<f64>,
        motion: Cell<i32>,
        painted: Cell<i32>,
    }
    const _: () = assert!(size_of::<Status>() == 56);

    struct Picture {
        art: Art,
        hint: Vec<u16>,
        explicit_hint: bool,
    }

    #[derive(Default)]
    struct Overlay {
        state: Cell<Option<&'static Status>>,
        local: Status,
        owner: Cell<HWND>,
        strip: Cell<RECT>,
        picture: RefCell<Option<Picture>>,
        trigger: Cell<Option<(Instant, f64)>>,
        generation: Cell<u64>,
    }
    thread_local! { static OVERLAY: Overlay = Overlay::default(); }

    unsafe fn draw(dc: HDC, dst: RECT, width: i32, height: i32, pixels: &[Pixel]) -> bool {
        let info = BITMAPINFO {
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
        let (w, h) = (dst.right - dst.left, dst.bottom - dst.top);
        let bits = pixels.as_ptr().cast();
        if w == width && h == height {
            SetDIBitsToDevice(
                dc,
                dst.left,
                dst.top,
                w as u32,
                h as u32,
                0,
                0,
                0,
                h as u32,
                bits,
                &info,
                DIB_RGB_COLORS,
            ) > 0
        } else {
            StretchDIBits(
                dc,
                dst.left,
                dst.top,
                w,
                h,
                0,
                0,
                width,
                height,
                Some(bits),
                &info,
                DIB_RGB_COLORS,
                SRCCOPY,
            ) > 0
        }
    }

    unsafe fn hint(hwnd: HWND, dc: HDC, mut area: RECT, text: &mut [u16]) {
        area.top += (area.bottom - area.top) * 3 / 4;
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, COLORREF(0x7d4d2e));
        let font = CreateFontW(
            -MulDiv(14, GetDpiForWindow(hwnd) as i32, 96),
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
            CLEARTYPE_QUALITY,
            DEFAULT_PITCH.0 as u32,
            w!("Segoe UI"),
        );
        let old = if font.is_invalid() {
            None
        } else {
            Some(SelectObject(dc, font.into()))
        };
        DrawTextW(dc, text, &mut area, DT_SINGLELINE | DT_CENTER | DT_VCENTER);
        if let Some(old) = old {
            SelectObject(dc, old);
            let _ = DeleteObject(font.into());
        }
    }

    impl Overlay {
        fn status(&self) -> &Status {
            self.state.get().unwrap_or(&self.local)
        }

        fn elapsed(&self) -> f64 {
            self.trigger.get().map_or(0., |(start, offset)| {
                offset + start.elapsed().as_secs_f64() * 1000.
            })
        }

        unsafe fn paint(&self, hwnd: HWND, state: &Status) {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            let mut bounds = RECT::default();
            let _ = GetClientRect(hwnd, &mut bounds);
            // Do not borrow the picture across BeginPaint or EndPaint.
            if let Ok(mut slot) = self.picture.try_borrow_mut() {
                if let Some(picture) = slot.as_mut() {
                    let strip = self.strip.get();
                    let art = &mut picture.art;
                    let background = if ps.rcPaint == strip {
                        true
                    } else {
                        SetStretchBltMode(dc, HALFTONE);
                        let _ = SetBrushOrgEx(dc, 0, 0, None);
                        draw(dc, bounds, Art::W, Art::H, &art.sky)
                    };
                    let age = GetTickCount64().saturating_sub(state.started.get());
                    art.render(if state.motion.get() != 0 {
                        age as f32
                    } else {
                        300.
                    });
                    if draw(dc, strip, art.w, art.h, &art.line)
                        && background
                        && state.painted.get() == 0
                    {
                        let elapsed = self.elapsed();
                        state.painted.set(1);
                        state.feedback_ms.set(elapsed);
                        state.feedback.set((elapsed + 0.5) as u32);
                    }
                    if (age >= 1000 || picture.explicit_hint) && state.reveal.get() == 0 {
                        hint(hwnd, dc, strip, &mut picture.hint);
                    }
                }
            }
            let _ = EndPaint(hwnd, &ps);
        }

        unsafe fn finish(&self) {
            self.generation.set(self.generation.get().wrapping_add(1));
            if self.owner.get().is_invalid() {
                return;
            }
            let state = self.status();
            let _ = KillTimer(Some(self.owner.get()), TICK);
            let cover = state.cover.replace(HWND::default());
            if let Ok(mut art) = self.picture.try_borrow_mut() {
                *art = None;
            }
            if !cover.is_invalid() {
                let _ = DestroyWindow(cover);
            }
        }

        unsafe fn begin(
            &self,
            host: HWND,
            r: RECT,
            at: u64,
            progress: PCWSTR,
            external: Option<&'static Status>,
        ) {
            let generation = self.generation.get().wrapping_add(1);
            self.generation.set(generation);
            self.state.set(external);
            let state = self.status();
            self.owner.set(host);
            state.started.set(at);
            state.reveal.set(0);
            state.painted.set(0);
            state.feedback.set(0);
            state.ready.set(0);
            state.feedback_ms.set(0.);
            state.ready_ms.set(0.);
            let mut animate = BOOL(1);
            let motion = SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                Some(std::ptr::from_mut(&mut animate).cast()),
                Default::default(),
            )
            .is_ok()
                && animate.as_bool();
            state.motion.set(motion as i32);
            let Ok(instance) = GetModuleHandleW(None) else {
                return;
            };
            let class = WNDCLASSW {
                hInstance: instance.into(),
                lpfnWndProc: Some(proc),
                lpszClassName: w!("LifeOS.Rewind.Entry"),
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 {
                let mut existing = WNDCLASSW::default();
                if GetLastError() != ERROR_CLASS_ALREADY_EXISTS
                    || GetClassInfoW(Some(class.hInstance), class.lpszClassName, &mut existing)
                        .is_err()
                    || !existing
                        .lpfnWndProc
                        .is_some_and(|f| f as usize == proc as *const () as usize)
                {
                    return;
                }
            }
            let (width, height) = (r.right - r.left, r.bottom - r.top);
            if width < 360 || height < 200 {
                return;
            }
            let art = Art::new(width, height);
            let (x, y) = ((width - art.w) / 2, (height - art.h) / 2);
            self.strip.set(RECT {
                left: x,
                top: y,
                right: x + art.w,
                bottom: y + art.h,
            });
            let explicit_hint = !progress.is_null();
            let hint = if explicit_hint {
                progress.as_wide().to_vec()
            } else {
                "正在打开回溯…   Esc 取消".encode_utf16().collect()
            };
            *self.picture.borrow_mut() = Some(Picture {
                art,
                hint,
                explicit_hint,
            });
            let cover = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_TOPMOST,
                class.lpszClassName,
                w!("LifeOS"),
                WS_POPUP,
                r.left,
                r.top,
                width,
                height,
                Some(host),
                None,
                Some(class.hInstance),
                None,
            );
            let Ok(cover) = cover else {
                if self.generation.get() == generation {
                    self.picture.borrow_mut().take();
                }
                return;
            };
            if self.generation.get() != generation {
                let _ = DestroyWindow(cover);
                return;
            }
            state.cover.set(cover);
            let disabled = BOOL(1);
            let _ = DwmSetWindowAttribute(
                cover,
                DWMWA_TRANSITIONS_FORCEDISABLED,
                std::ptr::from_ref(&disabled).cast(),
                size_of::<BOOL>() as u32,
            );
            // The archive opacity is not available before the first commit.
            let _ = SetLayeredWindowAttributes(cover, COLORREF(0), 255, LWA_ALPHA);
            let _ = ShowWindow(cover, SW_SHOWNOACTIVATE);
            let _ = UpdateWindow(cover);
            if self.generation.get() != generation {
                return;
            }
            let _ = SetForegroundWindow(cover);
            if self.generation.get() == generation
                && SetTimer(Some(host), TICK, if motion { 16 } else { 1050 }, None) == 0
            {
                self.finish();
            }
        }

        unsafe fn behind(&self) {
            if self.owner.get().is_invalid() {
                return;
            }
            let state = self.status();
            let cover = state.cover.get();
            let after = if cover.is_invalid() {
                HWND_TOPMOST
            } else {
                cover
            };
            let _ = SetWindowPos(
                self.owner.get(),
                Some(after),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }

        unsafe fn enter(&self) {
            if self.owner.get().is_invalid() {
                return;
            }
            let state = self.status();
            let generation = self.generation.get();
            state.reveal.set(GetTickCount64());
            let elapsed = self.elapsed();
            state.ready_ms.set(elapsed);
            state.ready.set((elapsed + 0.5) as u32);
            let cover = state.cover.get();
            if !cover.is_invalid() {
                SetWindowLongPtrW(
                    cover,
                    GWL_EXSTYLE,
                    GetWindowLongPtrW(cover, GWL_EXSTYLE) | WS_EX_TRANSPARENT.0 as isize,
                );
            }
            let _ = SetForegroundWindow(self.owner.get());
            if self.generation.get() == generation
                && (state.motion.get() == 0
                    || cover.is_invalid()
                    || SetTimer(Some(self.owner.get()), TICK, 16, None) == 0)
            {
                self.finish();
            }
        }

        unsafe fn update(&self) {
            if self.owner.get().is_invalid() {
                return;
            }
            let state = self.status();
            let cover = state.cover.get();
            if cover.is_invalid() {
                return;
            }
            let now = GetTickCount64();
            let reveal = state.reveal.get();
            if reveal != 0 {
                if let Some(alpha) = fade(now.saturating_sub(reveal)) {
                    let _ = SetLayeredWindowAttributes(cover, COLORREF(0), alpha, LWA_ALPHA);
                } else {
                    self.finish();
                }
            } else {
                let _ = InvalidateRect(Some(cover), Some(&self.strip.get()), false);
                if now.saturating_sub(state.started.get()) >= 1200 || state.motion.get() == 0 {
                    let _ = KillTimer(Some(self.owner.get()), TICK);
                }
            }
        }
    }

    unsafe extern "system" fn proc(hwnd: HWND, msg: u32, a: WPARAM, b: LPARAM) -> LRESULT {
        OVERLAY.with(|overlay| {
            if msg == WM_CLOSE || (msg == WM_KEYDOWN && a.0 == VK_ESCAPE.0 as usize) {
                let _ = PostMessageW(Some(overlay.owner.get()), WM_CLOSE, WPARAM(0), LPARAM(0));
                return LRESULT(0);
            }
            if msg == WM_ERASEBKGND {
                return LRESULT(1);
            }
            if msg == WM_PAINT {
                let state = overlay.status();
                if state.cover.get() == hwnd {
                    overlay.paint(hwnd, state);
                    return LRESULT(0);
                }
            }
            DefWindowProcW(hwnd, msg, a, b)
        })
    }

    #[no_mangle]
    pub extern "C" fn intro_trigger(offset_ms: f64) {
        OVERLAY.with(|overlay| overlay.trigger.set(Some((Instant::now(), offset_ms))));
    }

    #[no_mangle]
    pub extern "C" fn intro_elapsed() -> f64 {
        OVERLAY.with(Overlay::elapsed)
    }

    /// # Safety
    /// The UI thread owns the host and the process-lifetime status block.
    /// Bounds must be readable. A non-null hint must be NUL-terminated UTF-16.
    #[no_mangle]
    pub unsafe extern "C" fn intro_begin(
        host: HWND,
        r: *const RECT,
        at: u64,
        hint: PCWSTR,
        state: *const Status,
    ) {
        if let (Some(r), Some(state)) = (r.as_ref(), state.as_ref()) {
            OVERLAY.with(|overlay| overlay.begin(host, *r, at, hint, Some(state)));
        }
    }

    #[no_mangle]
    pub extern "C" fn intro_finish() {
        OVERLAY.with(|overlay| unsafe { overlay.finish() });
    }
    #[no_mangle]
    pub extern "C" fn intro_behind() {
        OVERLAY.with(|overlay| unsafe { overlay.behind() });
    }
    #[no_mangle]
    pub extern "C" fn intro_enter() {
        OVERLAY.with(|overlay| unsafe { overlay.enter() });
    }
    #[no_mangle]
    pub extern "C" fn intro_update() {
        OVERLAY.with(|overlay| unsafe { overlay.update() });
    }

    pub fn begin(host: HWND, bounds: RECT, at: u64, hint: Option<&str>) {
        let wide = hint.map(|s| s.encode_utf16().chain(Some(0)).collect::<Vec<_>>());
        let hint = wide
            .as_ref()
            .map_or(PCWSTR::null(), |wide| PCWSTR(wide.as_ptr()));
        OVERLAY.with(|overlay| unsafe { overlay.begin(host, bounds, at, hint, None) });
    }

    pub fn trigger() {
        intro_trigger(0.);
    }
    pub fn elapsed() -> f64 {
        intro_elapsed()
    }
    pub fn finish() {
        intro_finish();
    }
    pub fn behind() {
        intro_behind();
    }
    pub fn enter() {
        intro_enter();
    }
    pub fn update() {
        intro_update();
    }
    pub fn motion() -> bool {
        OVERLAY.with(|o| o.status().motion.get() != 0)
    }
    pub fn painted() -> bool {
        OVERLAY.with(|o| o.status().painted.get() != 0)
    }
    pub fn cover() -> bool {
        OVERLAY.with(|o| !o.status().cover.get().is_invalid())
    }
    pub fn started() -> u64 {
        OVERLAY.with(|o| o.status().started.get())
    }
    pub fn reveal() -> u64 {
        OVERLAY.with(|o| o.status().reveal.get())
    }
    pub fn feedback() -> u32 {
        OVERLAY.with(|o| o.status().feedback.get())
    }
    pub fn ready() -> u32 {
        OVERLAY.with(|o| o.status().ready.get())
    }
    pub fn feedback_ms() -> f64 {
        OVERLAY.with(|o| o.status().feedback_ms.get())
    }
    pub fn ready_ms() -> f64 {
        OVERLAY.with(|o| o.status().ready_ms.get())
    }
}

#[cfg(windows)]
pub use overlay::{
    begin, behind, cover, elapsed, enter, feedback, feedback_ms, finish, motion, painted, ready,
    ready_ms, reveal, started, trigger, update, TICK,
};
