//! Native renderer. Geometry is expressed on a logical 1440 by 900 canvas.
//! The physical viewport can extend beyond it on either axis. Pointer
//! conversion must invert the same snapped translation used by the renderer.
use super::*;
use std::{cell::RefCell, mem::ManuallyDrop, rc::Rc};
use windows::Win32::{
    Globalization::{CompareStringOrdinal, CSTR_EQUAL},
    Graphics::{DirectComposition::*, Imaging::*},
    System::{
        Com::{CoCreateInstance, CLSCTX_INPROC_SERVER},
        Threading::{
            CreateWaitableTimerExW, SetWaitableTimer, WaitForSingleObject,
            CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, SYNCHRONIZATION_SYNCHRONIZE, TIMER_MODIFY_STATE,
        },
    },
};
use windows_numerics::Vector2;

pub type Rect = D2D_RECT_F;
pub type Color = D2D1_COLOR_F;
pub type Mat = windows_numerics::Matrix3x2;
pub type LayoutKey = (String, i32, i32, i32, i32);

pub fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}
pub fn pt(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}
pub fn color(v: u32) -> Color {
    let [r, g, b, a] = v.to_be_bytes();
    Color {
        r: r as f32 / 255.,
        g: g as f32 / 255.,
        b: b as f32 / 255.,
        a: a as f32 / 255.,
    }
}

#[derive(Default)]
pub struct Shape {
    pub kind: char,
    pub r: Rect,
    pub id: String,
    pub value: String,
    pub radius: f32,
    pub stroke: f32,
    pub font: f32,
    pub weight: i32,
    pub fill: u32,
    pub edge: u32,
    pub path: Option<ID2D1PathGeometry>,
}

#[derive(Clone)]
pub struct Hit {
    pub r: Rect,
    pub id: String,
}

// Only factories and a disconnected HWND target may persist between pages.
#[derive(Default)]
pub struct Binding {
    pub comp: Option<IDCompositionDevice>,
    pub target: Option<IDCompositionTarget>,
    pub factory: Option<ID2D1Factory1>,
    pub write: Option<IDWriteFactory>,
}

pub struct Surface {
    pub comp: Option<IDCompositionDevice>,
    pub target: Option<IDCompositionTarget>,
    pub root: Option<IDCompositionVisual>,
    pub chain: Option<IDXGISwapChain1>,
    pub alpha: bool,
    pub pace: HANDLE,
    pub playTimer: HANDLE,
    pub nextPlay: f64,
    pub clocked: bool,
    pub d2: Option<ID2D1Device>,
    pub dc: Option<ID2D1DeviceContext>,
    pub factory: Option<ID2D1Factory>,
    pub write: Option<IDWriteFactory>,
    pub pen: Option<ID2D1SolidColorBrush>,
    pub frame: Option<ID3D11Texture2D>,
    pub buffer: Option<ID2D1Bitmap1>,
    pub wash: Option<ID2D1Bitmap1>,
    pub warm: Option<ID2D1Bitmap1>,
    pub style: HashMap<String, Rc<Vec<Shape>>>,
    pub formats: RefCell<HashMap<(i32, i32), IDWriteTextFormat>>,
    pub layouts: RefCell<HashMap<LayoutKey, IDWriteTextLayout>>,
    pub hits: Vec<Hit>,
    pub hover: String,
    pub tipId: String,
    pub hoverPoint: (f32, f32),
    pub tipDue: f64,
    pub windowOwner: HWND,
    pub width: i32,
    pub height: i32,
    pub scale: f32,
    pub left: f32,
    pub top: f32,
    pub offsetY: f32,
    pub base: Mat,
    pub gpu: Option<ID3D11Device>,
    pub ctx: Option<ID3D11DeviceContext>,
    pub wic: Option<IWICImagingFactory>,
    pub badges: HashMap<String, Option<ID2D1Bitmap1>>,
    pub rich: RichState,
}

impl Default for Surface {
    fn default() -> Self {
        Self {
            comp: None,
            target: None,
            root: None,
            chain: None,
            alpha: false,
            pace: HANDLE::default(),
            playTimer: HANDLE::default(),
            nextPlay: 0.,
            clocked: false,
            d2: None,
            dc: None,
            factory: None,
            write: None,
            pen: None,
            frame: None,
            buffer: None,
            wash: None,
            warm: None,
            style: HashMap::new(),
            formats: RefCell::default(),
            layouts: RefCell::default(),
            hits: Vec::new(),
            hover: String::new(),
            tipId: String::new(),
            hoverPoint: (0., 0.),
            tipDue: 0.,
            windowOwner: HWND::default(),
            width: 0,
            height: 0,
            scale: 1.,
            left: 0.,
            top: 0.,
            offsetY: 0.,
            base: Mat::identity(),
            gpu: None,
            ctx: None,
            wic: None,
            badges: HashMap::new(),
            rich: RichState::default(),
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            if !self.windowOwner.is_invalid() {
                let _ = KillTimer(Some(self.windowOwner), 141);
                let _ = KillTimer(Some(self.windowOwner), 142);
            }
            for timer in [self.pace, self.playTimer] {
                if !timer.is_invalid() {
                    let _ = CloseHandle(timer);
                }
            }
        }
    }
}

impl Surface {
    pub fn point(&self, px: i32, py: i32) -> Vector2 {
        pt(
            self.left + px as f32 / self.scale,
            self.top + py as f32 / self.scale,
        )
    }
    pub fn viewport(&self) -> Rect {
        rect(
            self.left,
            self.top,
            self.width as f32 / self.scale,
            self.height as f32 / self.scale,
        )
    }
    pub fn close(&mut self, keep: bool) -> Binding {
        let mut binding = Binding::default();
        unsafe {
            if let Some(dc) = &self.dc {
                dc.SetTarget(None);
            }
            let mut unbound = self
                .root
                .as_ref()
                .is_some_and(|r| r.SetContent(None).is_ok());
            if let Some(t) = &self.target {
                unbound &= t.SetRoot(None).is_ok();
            }
            if let Some(c) = &self.comp {
                unbound &= c.Commit().is_ok();
            }
            if keep
                && unbound
                && self.target.is_some()
                && self.comp.is_some()
                && self.write.is_some()
            {
                if let Some(factory) = self.factory.as_ref().and_then(|f| f.cast().ok()) {
                    binding = Binding {
                        comp: self.comp.take(),
                        target: self.target.take(),
                        factory: Some(factory),
                        write: self.write.take(),
                    };
                }
            }
        }
        *self = Self::default();
        binding
    }

    fn bitmap_properties(&self, dst: bool) -> D2D1_BITMAP_PROPERTIES1 {
        D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: if dst && self.alpha {
                    D2D1_ALPHA_MODE_PREMULTIPLIED
                } else {
                    D2D1_ALPHA_MODE_IGNORE
                },
            },
            bitmapOptions: if dst {
                D2D1_BITMAP_OPTIONS_TARGET
            } else {
                D2D1_BITMAP_OPTIONS_NONE
            },
            dpiX: 96.,
            dpiY: 96.,
            ..Default::default()
        }
    }

    fn bitmap(&self, t: &ID3D11Texture2D, dst: bool) -> WinResult<ID2D1Bitmap1> {
        let surface: IDXGISurface = t.cast()?;
        unsafe {
            self.dc
                .as_ref()
                .unwrap()
                .CreateBitmapFromDxgiSurface(&surface, Some(&self.bitmap_properties(dst)))
        }
    }

    pub fn texture(&self, w: u32, h: u32, staging: bool) -> WinResult<ID3D11Texture2D> {
        let mut desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            ..Default::default()
        };
        if staging {
            desc.Usage = D3D11_USAGE_STAGING;
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        } else {
            desc.BindFlags = (D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET).0 as u32;
        }
        let mut out = None;
        unsafe {
            self.gpu
                .as_ref()
                .unwrap()
                .CreateTexture2D(&desc, None, Some(&mut out))?;
        }
        out.ok_or_else(|| E_FAIL.into())
    }

    fn target_frame(&mut self) -> WinResult<()> {
        let frame = self.texture(self.width as u32, self.height as u32, false)?;
        let bitmap = self.bitmap(&frame, true)?;
        unsafe {
            self.dc.as_ref().unwrap().SetTarget(&bitmap);
        }
        self.frame = Some(frame);
        self.buffer = Some(bitmap);
        Ok(())
    }

    fn geometry(&mut self, width: i32, height: i32) {
        self.width = width;
        self.height = height;
        self.scale = (width as f32 / W).min(height as f32 / H);
        let x = ((width as f32 - W * self.scale) * 0.5).round();
        let y = ((height as f32 - H * self.scale) * 0.5).round();
        self.left = -x / self.scale;
        self.top = -y / self.scale;
        self.base = Mat::scale(self.scale, self.scale) * Mat::translation(x, y);
    }

    pub fn open(&mut self, window: HWND, gpu: &ID3D11Device, binding: Binding) -> WinResult<()> {
        let reuse = self.windowOwner == window
            && self.gpu.as_ref() == Some(gpu)
            && self.chain.is_some()
            && self.dc.is_some();
        if self.comp.is_some() && !reuse {
            self.close(false);
        }
        self.windowOwner = window;
        let mut bounds = RECT::default();
        unsafe {
            GetClientRect(window, &mut bounds)?;
        }
        if bounds.right <= 0 || bounds.bottom <= 0 {
            return Err(E_INVALIDARG.into());
        }
        self.geometry(bounds.right, bounds.bottom);
        let (width, height) = (self.width as u32, self.height as u32);
        unsafe {
            if reuse {
                // Retain the target across monitor changes. A rapid unbind
                // and rebind to the same window can race a pending DWM commit.
                let chain = self.chain.as_ref().unwrap();
                let desc = chain.GetDesc1()?;
                self.dc.as_ref().unwrap().SetTarget(None);
                self.buffer = None;
                self.frame = None;
                chain.ResizeBuffers(
                    0,
                    width,
                    height,
                    DXGI_FORMAT_UNKNOWN,
                    DXGI_SWAP_CHAIN_FLAG(desc.Flags as i32),
                )?;
                self.target_frame()?;
                self.hits.clear();
                self.hover.clear();
                return Ok(());
            }
            self.gpu = Some(gpu.clone());
            self.ctx = Some(gpu.GetImmediateContext()?);
            let dx: IDXGIDevice = gpu.cast()?;
            let adapter = dx.GetAdapter()?;
            let comp = match binding.comp {
                Some(c) => c,
                None => DCompositionCreateDevice(&dx)?,
            };
            let target = match binding.target {
                Some(t) => t,
                None => comp.CreateTargetForHwnd(window, false)?,
            };
            let root = comp.CreateVisual()?;
            let f: IDXGIFactory2 = adapter.GetParent()?;
            let mut desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: width,
                Height: height,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                Flags: DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT.0 as u32,
                ..Default::default()
            };
            let chain = match f.CreateSwapChainForComposition(gpu, &desc, None) {
                Ok(chain) => {
                    if let Ok(sync) = chain.cast::<IDXGISwapChain2>() {
                        if sync.SetMaximumFrameLatency(1).is_ok() {
                            self.pace = sync.GetFrameLatencyWaitableObject();
                        }
                    }
                    chain
                }
                Err(_) => {
                    desc.Flags = 0;
                    f.CreateSwapChainForComposition(gpu, &desc, None)
                        .or_else(|_| {
                            desc.AlphaMode = DXGI_ALPHA_MODE_IGNORE;
                            f.CreateSwapChainForComposition(gpu, &desc, None)
                        })?
                }
            };
            self.alpha = desc.AlphaMode == DXGI_ALPHA_MODE_PREMULTIPLIED;
            root.SetContent(&chain)?;
            target.SetRoot(&root)?;
            comp.Commit()?;
            self.root = Some(root);
            self.target = Some(target);
            self.comp = Some(comp);
            self.chain = Some(chain);
            let factory = match binding.factory {
                Some(f) => f,
                None => D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?,
            };
            let d2 = factory.CreateDevice(&dx)?;
            d2.SetMaximumTextureMemory(16 << 20);
            let dc = d2.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            self.factory = Some(dc.GetFactory()?);
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            self.pen = Some(dc.CreateSolidColorBrush(&color(0x000000ff), None)?);
            self.write = Some(match binding.write {
                Some(w) => w,
                None => DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?,
            });
            self.d2 = Some(d2);
            self.dc = Some(dc);
            self.target_frame()?;
            self.wash = Some(self.gradient(false)?);
            self.readStyles()?;
            Ok(())
        }
    }

    fn gradient(&self, welcome: bool) -> WinResult<ID2D1Bitmap1> {
        let size = D2D_SIZE_U {
            width: 240,
            height: 150,
        };
        let bg = intro::gradient_pixels(size.width, size.height, welcome);
        unsafe {
            self.dc.as_ref().unwrap().CreateBitmap(
                size,
                Some(bg.as_ptr().cast()),
                size.width * 4,
                &self.bitmap_properties(false),
            )
        }
    }

    fn path(&self, points: &[Vector2], closed: bool) -> WinResult<ID2D1PathGeometry> {
        unsafe {
            let geometry = self.factory.as_ref().unwrap().CreatePathGeometry()?;
            let sink = geometry.Open()?;
            sink.BeginFigure(points[0], D2D1_FIGURE_BEGIN_FILLED);
            for &p in &points[1..] {
                sink.AddLine(p);
            }
            sink.EndFigure(if closed {
                D2D1_FIGURE_END_CLOSED
            } else {
                D2D1_FIGURE_END_OPEN
            });
            sink.Close()?;
            Ok(geometry)
        }
    }

    fn readStyles(&mut self) -> WinResult<()> {
        let mut part = "";
        for line in nativeStyle().lines() {
            // Tokenize just the prefix. Text retains all spacing after the
            // field separator, and lines() removes CRLF as a unit.
            let mut rest = line.trim_start();
            fn token<'a>(rest: &mut &'a str) -> &'a str {
                let src = rest.trim_start_matches(char::is_whitespace);
                let end = src.find(char::is_whitespace).unwrap_or(src.len());
                *rest = &src[end..];
                &src[..end]
            }
            let Some(kind) = rest.chars().next() else {
                continue;
            };
            rest = &rest[kind.len_utf8()..];
            if kind == '@' {
                part = token(&mut rest);
                continue;
            }
            let mut shape = Shape {
                kind,
                ..Default::default()
            };
            let parse = |s: &str| {
                s.parse::<f32>()
                    .unwrap_or_else(|_| panic!("style parse {part}: {line}"))
            };
            let hex = |s: &str| {
                u32::from_str_radix(s.trim_start_matches("0x"), 16).expect("layout color")
            };
            if kind == 'P' {
                shape.fill = hex(token(&mut rest));
                shape.edge = hex(token(&mut rest));
                shape.stroke = parse(token(&mut rest));
                let n: usize = token(&mut rest).parse().expect("vector length");
                assert!((2..10000).contains(&n), "invalid vector");
                let points: Vec<_> = (0..n)
                    .map(|_| pt(parse(token(&mut rest)), parse(token(&mut rest))))
                    .collect();
                shape.path = Some(self.path(&points, false)?);
            } else {
                shape.r = rect(
                    parse(token(&mut rest)),
                    parse(token(&mut rest)),
                    parse(token(&mut rest)),
                    parse(token(&mut rest)),
                );
                match kind {
                    'H' => shape.id = token(&mut rest).to_owned(),
                    'S' => shape.radius = parse(token(&mut rest)),
                    'R' => {
                        shape.radius = parse(token(&mut rest));
                        shape.fill = hex(token(&mut rest));
                        shape.stroke = parse(token(&mut rest));
                    }
                    'T' => {
                        shape.font = parse(token(&mut rest));
                        shape.weight = token(&mut rest).parse().expect("font weight");
                        shape.fill = hex(token(&mut rest));
                        shape.id = token(&mut rest).to_owned();
                        shape.value = rest.chars().skip(1).collect();
                    }
                    _ => {}
                }
            }
            Rc::get_mut(self.style.entry(part.to_owned()).or_default())
                .unwrap()
                .push(shape);
        }
        Ok(())
    }
}

impl Ui {
    // Resolve the actual header fonts (including CJK fallback) while the
    // worker opens the first decoder. No extra draw or swap-chain present.
    pub(super) fn prepareHeader(&self) {
        let head = format!("head{}", self.model.player.lane);
        if let Some(shapes) = self.surface.style.get(&head) {
            for a in shapes
                .iter()
                .filter(|a| a.kind == 'T' && !a.value.is_empty())
            {
                let r = a.r;
                let layout = self.layout(
                    &a.value,
                    a.font,
                    a.weight,
                    r.right - r.left + 10.,
                    r.bottom - r.top,
                    false,
                );
                self.textMetrics(&layout);
            }
        }
    }

    pub fn openSurface(&mut self) {
        let binding = std::mem::take(&mut self.graphics.resuming);
        self.surface
            .open(self.host, self.gpu.as_ref().expect("missing GPU"), binding)
            .expect("native surface");
    }

    // Frame latency indicates queue depth, not a clock. Pace 60 Hz play
    // using a private timer while still servicing decode completions.
    pub fn waitForPlay(&mut self) -> bool {
        let s = &mut self.surface;
        s.clocked = false;
        if !self.model.player.playing || self.model.player.rate != 60 || s.pace.is_invalid() {
            s.nextPlay = 0.;
            return false;
        }
        unsafe {
            if s.playTimer.is_invalid() {
                let Ok(timer) = CreateWaitableTimerExW(
                    None,
                    None,
                    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                    (TIMER_MODIFY_STATE | SYNCHRONIZATION_SYNCHRONIZE).0,
                ) else {
                    return false;
                };
                s.playTimer = timer;
            }
            const PERIOD: f64 = 1000. / 60.;
            let now = ms();
            if s.nextPlay == 0. || now - s.nextPlay >= PERIOD {
                s.nextPlay = now;
            }
            if s.nextPlay > now {
                let due = -((s.nextPlay - now) * 10000.).ceil() as i64;
                if SetWaitableTimer(s.playTimer, &due, 0, None, None, false).is_err() {
                    return false;
                }
                let result = MsgWaitForMultipleObjectsEx(
                    Some(&[s.playTimer]),
                    40,
                    QS_ALLINPUT,
                    MWMO_INPUTAVAILABLE,
                );
                if result.0 == WAIT_OBJECT_0.0 + 1 {
                    return true;
                }
                if result != WAIT_OBJECT_0 {
                    return false;
                }
            }
            if PeekMessageW(&mut MSG::default(), None, SEND, SEND, PM_NOREMOVE).as_bool() {
                return true;
            }
            s.nextPlay += PERIOD;
            let now = ms();
            if s.nextPlay - now < PERIOD * 0.5 {
                s.nextPlay = now + PERIOD;
            }
            s.clocked = true;
            WaitForSingleObject(s.pace, 0);
        }
        false
    }

    pub fn dc(&self) -> &ID2D1DeviceContext {
        self.surface.dc.as_ref().expect("closed drawing target")
    }
    pub fn brush(&self, c: u32) -> &ID2D1SolidColorBrush {
        let pen = self.surface.pen.as_ref().unwrap();
        unsafe {
            pen.SetColor(&color(c));
        }
        pen
    }
    pub fn viewport(&self) -> Rect {
        self.surface.viewport()
    }
    pub fn line(&self, x: f32, y: f32, x2: f32, y2: f32, c: u32, width: f32) {
        unsafe {
            self.dc()
                .DrawLine(pt(x, y), pt(x2, y2), self.brush(c), width, None);
        }
    }
    pub fn clip(&self, r: Rect) {
        unsafe {
            self.dc()
                .PushAxisAlignedClip(&r, D2D1_ANTIALIAS_MODE_ALIASED);
        }
    }
    pub fn unclip(&self) {
        unsafe {
            self.dc().PopAxisAlignedClip();
        }
    }
    pub fn round(&self, r: Rect, radius: f32, fill: u32, border: f32) {
        let rr = D2D1_ROUNDED_RECT {
            rect: r,
            radiusX: radius,
            radiusY: radius,
        };
        unsafe {
            if border > 0. {
                self.dc()
                    .DrawRoundedRectangle(&rr, self.brush(fill), border, None);
            } else {
                self.dc().FillRoundedRectangle(&rr, self.brush(fill));
            }
        }
    }

    pub fn shadow(&self, r: Rect, radius: f32) {
        for i in (1..=14).rev() {
            let i = i as f32 * 2.;
            self.round(
                Rect {
                    left: r.left - i,
                    top: r.top - i * 0.48,
                    right: r.right + i,
                    bottom: r.bottom + 1.45 * i,
                },
                radius + i,
                0x23376204,
                0.,
            );
        }
    }
    fn hero(&self, r: Rect) {
        let (x, y) = ((r.left + r.right) / 2., r.top + 78.);
        for j in -25..=25 {
            self.round(
                rect(
                    x + j as f32 * 8.,
                    y + 24. - if j % 5 == 0 { 4. } else { 0. },
                    1.,
                    19.,
                ),
                0.,
                0x597dc650,
                0.,
            );
        }
        unsafe {
            let mut previous = Mat::default();
            self.dc().GetTransform(&mut previous);
            for i in [-1, 1, 0] {
                let m = x + i as f32 * 55.;
                self.dc().SetTransform(
                    &(Mat::rotation_around(i as f32 * 13., pt(m, y)) * self.surface.base),
                );
                if i != 0 {
                    self.round(
                        rect(m - 36., y - 36., 72., 72.),
                        19.,
                        if i == 1 { 0x986af6ff } else { 0x589bfcff },
                        0.,
                    );
                    for dy in [-23., 22.] {
                        self.round(rect(m - 27., y + dy, 54., 2.), 1., 0xffffff9f, 0.);
                    }
                } else {
                    self.shadow(rect(x - 47., y - 47., 94., 94.), 24.);
                    self.round(rect(x - 47., y - 47., 94., 94.), 25., 0xfbfcffff, 0.);
                    for (j, c) in [0x1671f5ff, 0x7552f2ff].into_iter().enumerate() {
                        let x = x + 22. * j as f32;
                        let g = self
                            .surface
                            .path(
                                &[pt(x - 26., y), pt(x + 3., y - 20.), pt(x + 3., y + 20.)],
                                true,
                            )
                            .unwrap();
                        self.dc().FillGeometry(&g, self.brush(c), None);
                    }
                }
            }
            self.dc().SetTransform(&previous);
        }
    }

    // Cache short-lived text by all layout-affecting inputs. An upper
    // bound prevents rapid scrubbing and search input from retaining text.
    pub fn layout(
        &self,
        t: &str,
        sz: f32,
        weight: i32,
        w: f32,
        h: f32,
        wrap: bool,
    ) -> IDWriteTextLayout {
        let mut layouts = self.surface.layouts.borrow_mut();
        if layouts.len() >= 320 {
            layouts.clear();
        }
        let font = (sz * 10.) as i32;
        let height = (h * 10.) as i32;
        let key = (
            t.to_owned(),
            font,
            weight,
            (w * 10.) as i32,
            if wrap { -height } else { height },
        );
        layouts
            .entry(key)
            .or_insert_with(|| unsafe {
                let write = self.surface.write.as_ref().unwrap();
                let mut formats = self.surface.formats.borrow_mut();
                let fmt = formats.entry((font, weight)).or_insert_with(|| {
                    let fmt = write
                        .CreateTextFormat(
                            w!("Segoe UI"),
                            None,
                            DWRITE_FONT_WEIGHT(weight),
                            DWRITE_FONT_STYLE_NORMAL,
                            DWRITE_FONT_STRETCH_NORMAL,
                            sz,
                            w!("zh-CN"),
                        )
                        .unwrap();
                    fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP).unwrap();
                    fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)
                        .unwrap();
                    fmt
                });
                let text = t.encode_utf16().collect::<Vec<_>>();
                let layout = write
                    .CreateTextLayout(&text, &*fmt, w.max(1.), h.max(1.))
                    .unwrap();
                if wrap {
                    layout.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP).unwrap();
                    layout
                        .SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR)
                        .unwrap();
                }
                layout
            })
            .clone()
    }

    pub fn textMetrics(&self, l: &IDWriteTextLayout) -> DWRITE_TEXT_METRICS {
        let mut metrics = DWRITE_TEXT_METRICS::default();
        unsafe {
            l.GetMetrics(&mut metrics).unwrap();
        }
        metrics
    }
    pub fn measure(&self, s: &str, sz: f32, weight: i32) -> f32 {
        self.textMetrics(&self.layout(s, sz, weight, 2048., 30., false))
            .widthIncludingTrailingWhitespace
    }

    pub fn fitLabel(&self, original: &str, width: f32, size: f32, weight: i32) -> String {
        let mut line = String::new();
        let mut units = 0;
        for c in original.chars() {
            units += c.len_utf16();
            if units > 512 {
                break;
            }
            line.push(if matches!(c, '\r' | '\n' | '\t') {
                ' '
            } else {
                c
            });
        }
        if original.len() == line.len() && self.measure(&line, size, weight) <= width {
            return line;
        }
        let ellipsis = self.measure("…", size, weight);
        let mut boundaries: Vec<_> = line.char_indices().map(|(i, _)| i).collect();
        boundaries.push(line.len());
        let (mut lo, mut hi) = (0, boundaries.len() - 1);
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            if self.measure(&line[..boundaries[mid]], size, weight) + ellipsis <= width {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        line.truncate(boundaries[lo]);
        line.push('…');
        line
    }

    pub fn chevron(&self, x: f32, y: f32, up: bool, fill: u32) {
        let d = if up { -1.75 } else { 1.75 };
        self.line(x - 3.5, y - d, x, y + d, fill, 1.25);
        self.line(x, y + d, x + 3.5, y - d, fill, 1.25);
    }
    pub fn text(&self, r: Rect, t: &str, sz: f32, weight: i32, fill: u32, align: i32) {
        if t.is_empty() {
            return;
        }
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let l = self.layout(t, sz, weight, w + 10., h, false);
        let x = if align != 0 {
            r.left + ((w - self.textMetrics(&l).width) * if align == 1 { 0.5 } else { 1. }).max(0.)
        } else {
            r.left
        };
        unsafe {
            self.dc().DrawTextLayout(
                pt(x, r.top),
                &l,
                self.brush(fill),
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
        }
    }

    pub fn hit(&mut self, r: Rect, id: &str, feedback: bool) {
        let dy = self.surface.offsetY;
        self.surface.hits.push(Hit {
            r: Rect {
                top: r.top + dy,
                bottom: r.bottom + dy,
                ..r
            },
            id: id.to_owned(),
        });
        if self.surface.hover != id || !feedback || matches!(id, "query" | "appFilter" | "status") {
            return;
        }
        let h = r.bottom - r.top;
        let top_button = matches!(id, "screens" | "more" | "closeView");
        let capsule = top_button
            || matches!(id, "when" | "speed" | "scale" | "indexing" | "login")
            || id.starts_with("filter")
            || (r.right - r.left - h).abs() < 1.;
        let corner = if capsule {
            h * 0.5
        } else if id == "all" || id.starts_with("app/") {
            13.
        } else {
            10.
        };
        let pressed = self.model.pointer.pressed == id;
        if top_button || self.model.sheet == "-" {
            self.round(r, corner, if pressed { 0xffffff90 } else { 0xffffffc4 }, 0.);
        } else if id.starts_with("filter")
            || id.starts_with("app/")
            || matches!(id, "all" | "appSelect")
        {
            self.round(r, corner, 0xffffffef, 1.5);
        } else if matches!(id, "login" | "indexing") {
            self.round(r, corner, 0xffffffaf, 1.4);
        } else {
            self.round(r, corner, if pressed { 0x2573db20 } else { 0x4286db12 }, 0.);
        }
    }
    pub fn closeButton(&mut self, r: Rect, id: &str) {
        let (x, y) = ((r.left + r.right) * 0.5, (r.top + r.bottom) * 0.5);
        let hot = self.surface.hover == id;
        if hot {
            self.round(r, 10., 0x4268de12, 0.);
        }
        let c = if hot { 0x3565d8ff } else { 0x566b8fff };
        self.line(x - 4., y - 4., x + 4., y + 4., c, 1.35);
        self.line(x + 4., y - 4., x - 4., y + 4., c, 1.35);
        self.hit(r, id, false);
    }
    pub fn button(&mut self, r: Rect, id: &str, title: &str, primary: bool) {
        let hot = self.surface.hover == id;
        let pressed = hot && self.model.pointer.pressed == id;
        let c = if primary && id == "confirm" && title == "永久删除" {
            if hot {
                0xab3024ff
            } else {
                0xc34031ff
            }
        } else {
            match (primary, pressed, hot) {
                (true, true, _) => 0x174fc7ff,
                (true, false, true) => 0x195feaff,
                (true, false, false) => 0x236ef6ff,
                (false, true, _) => 0xdde9ffff,
                (false, false, true) => 0xffffffff,
                _ => 0xffffffaf,
            }
        };
        self.round(r, 11., c, 0.);
        if hot && !primary {
            self.round(r, 11., 0x8eb0ff8c, 1.);
        }
        self.hit(r, id, false);
        self.text(
            r,
            title,
            13.,
            550,
            if primary { 0xffffffff } else { 0x245eaaff },
            1,
        );
    }

    pub fn accent(app: &str) -> u32 {
        const COLORS: [u32; 7] = [
            0x5864eeff, 0x12b887ff, 0x3188ebff, 0xf5ab2cff, 0xc55bddff, 0x12bac4ff, 0xfb7d76ff,
        ];
        const KNOWN: [&str; 7] = [
            "code", "wechat", "msedge", "explorer", "photos", "notepad", "weixin",
        ];
        if let Some(i) = KNOWN.iter().position(|name| app.eq_ignore_ascii_case(name)) {
            return COLORS[if i == 6 { 1 } else { i }];
        }
        let hash = app
            .bytes()
            .fold(0u32, |h, c| h.wrapping_add(c.to_ascii_lowercase() as u32));
        COLORS[(hash % 7) as usize]
    }

    // Only small application icons are decoded on the CPU. The video path
    // keeps its textures on the playback device from decoder to compositor.
    fn decodeIcon(&mut self, value: &str) -> Option<ID2D1Bitmap1> {
        use windows::Win32::Security::Cryptography::{CryptStringToBinaryA, CRYPT_STRING_BASE64};
        if value.is_empty() || value.len() > 32768 {
            return None;
        }
        let mut data = vec![0u8; 24576];
        let mut bytes = data.len() as u32;
        unsafe {
            CryptStringToBinaryA(
                value.as_bytes(),
                CRYPT_STRING_BASE64,
                Some(data.as_mut_ptr()),
                &mut bytes,
                None,
                None,
            )
            .ok()?;
            if self.surface.wic.is_none() {
                self.surface.wic =
                    CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok();
            }
            let wic = self.surface.wic.as_ref()?;
            let stream = wic.CreateStream().ok()?;
            stream.InitializeFromMemory(&data[..bytes as usize]).ok()?;
            let decoder = wic
                .CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnLoad)
                .ok()?;
            let image = decoder.GetFrame(0).ok()?;
            let (mut w, mut h) = (0, 0);
            image.GetSize(&mut w, &mut h).ok()?;
            if w != 32 || h != 32 {
                return None;
            }
            let converter = wic.CreateFormatConverter().ok()?;
            converter
                .Initialize(
                    &image,
                    &GUID_WICPixelFormat32bppPBGRA,
                    WICBitmapDitherTypeNone,
                    None,
                    0.,
                    WICBitmapPaletteTypeCustom,
                )
                .ok()?;
            self.dc().CreateBitmapFromWicBitmap(&converter, None).ok()
        }
    }

    pub fn icon(&mut self, r: Rect, app: &str) {
        if self.surface.badges.len() >= 256 {
            self.surface.badges.clear();
        }
        if !self.surface.badges.contains_key(app) {
            let value = self.model.timeline.icons.get(app).cloned();
            let bitmap = value.and_then(|v| self.decodeIcon(&v));
            self.surface.badges.insert(app.to_owned(), bitmap);
        }
        if let Some(icon) = self.surface.badges[app].as_ref() {
            unsafe {
                self.dc().DrawBitmap(
                    icon,
                    Some(&r),
                    1.,
                    D2D1_INTERPOLATION_MODE_LINEAR,
                    None,
                    None,
                );
            }
        } else {
            self.round(r, 5., Self::accent(app), 0.);
            let name = Model::title(app);
            if let Some(c) = name.chars().next() {
                self.text(
                    r,
                    &c.to_string(),
                    (r.bottom - r.top) * 0.57,
                    650,
                    0xffffffff,
                    1,
                );
            }
        }
    }

    pub fn highlight(&self, r: Rect, lane: i32, at: i64, marks: &[Mark], thumb: bool) {
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let pad = if thumb { 1.35 } else { 2.2 };
        for m in marks.iter().filter(|m| m.lane == lane && m.at == at) {
            let ink = Rect {
                left: r.left.max(r.left + m.x * w - pad),
                top: r.top.max(r.top + m.y * h - pad),
                right: r.right.min(r.left + m.right * w + pad),
                bottom: r.bottom.min(r.top + m.bottom * h + pad),
            };
            let curve = ((ink.bottom - ink.top) / 3.).min(if thumb { 2. } else { 4. });
            self.round(ink, curve, if thumb { 0xffcd2795 } else { 0xffdc485e }, 0.);
            self.round(ink, curve, 0xee9905f0, if thumb { 1.35 } else { 1.65 });
        }
    }

    // DirectWrite resolves ligatures and bidi text in the actual snippet.
    // Archived image highlights always use the recorded OCR coordinates.
    pub fn snippet(&self, r: Rect, prefix: &str, value: &str) {
        let label = format!("{prefix}{value}");
        let query = self
            .model
            .resultsView
            .query
            .trim_matches([' ', '\r', '\n', '\t']);
        if query.is_empty() {
            self.text(r, &label, 12., 400, 0x42516eff, 0);
            return;
        }
        let layout = self.layout(
            &label,
            12.,
            400,
            r.right - r.left + 10.,
            r.bottom - r.top,
            false,
        );
        let label: Vec<_> = label.encode_utf16().collect();
        let query: Vec<_> = query.encode_utf16().collect();
        self.clip(r);
        let mut i = utf16_len(prefix);
        unsafe {
            while i + query.len() <= label.len() {
                if CompareStringOrdinal(&label[i..i + query.len()], &query, true) != CSTR_EQUAL {
                    i += 1;
                    continue;
                }
                let mut parts = [DWRITE_HIT_TEST_METRICS::default(); 16];
                let mut n = 0;
                if layout
                    .HitTestTextRange(
                        i as u32,
                        query.len() as u32,
                        r.left,
                        r.top,
                        Some(&mut parts),
                        &mut n,
                    )
                    .is_ok()
                {
                    for part in parts.iter().take(n as usize) {
                        self.round(
                            rect(part.left - 1., r.top, part.width + 2., 16.),
                            3.,
                            0xffdb65af,
                            0.,
                        );
                    }
                }
                i += query.len();
            }
            self.dc().DrawTextLayout(
                pt(r.left, r.top),
                &layout,
                self.brush(0x293c58ff),
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
        }
        self.unclip();
    }

    fn mapVideo(&mut self, lane: usize, tex: &playback::Picture, thumb: bool) -> ID2D1Bitmap1 {
        if thumb {
            return self.surface.bitmap(tex, false).unwrap();
        }
        let display = &mut self.presenter.displays[lane];
        if display.mapped.as_deref() != Some(tex.as_ref()) || display.bitmap.is_none() {
            display.bitmap = Some(self.surface.bitmap(tex, false).unwrap());
            display.mapped = Some(tex.clone());
        }
        display.bitmap.as_ref().unwrap().clone()
    }

    fn paintVideo(
        &self,
        pic: &ID2D1Bitmap1,
        r: Rect,
        radius: f32,
        lane: i32,
        at: i64,
        thumb: bool,
        item: Option<&SearchResult>,
    ) {
        let rr = D2D1_ROUNDED_RECT {
            rect: r,
            radiusX: radius,
            radiusY: radius,
        };
        unsafe {
            let dc = self.dc();
            // A clamped bitmap brush avoids a full-size intermediate mask
            // for every monitor on every frame. Highlights retain clipping.
            if radius > 0. && !thumb && self.model.player.pinned.is_empty() {
                let sz = pic.GetSize();
                let r = self.followImage(r, lane, at);
                let transform = Mat::scale(
                    (r.right - r.left) / sz.width,
                    (r.bottom - r.top) / sz.height,
                ) * Mat::translation(r.left, r.top);
                let bp = D2D1_BRUSH_PROPERTIES {
                    opacity: 1.,
                    transform,
                };
                let props = D2D1_BITMAP_BRUSH_PROPERTIES1 {
                    extendModeX: D2D1_EXTEND_MODE_CLAMP,
                    extendModeY: D2D1_EXTEND_MODE_CLAMP,
                    interpolationMode: D2D1_INTERPOLATION_MODE_LINEAR,
                };
                let fill = dc.CreateBitmapBrush(pic, Some(&props), Some(&bp)).unwrap();
                dc.FillRoundedRectangle(&rr, &fill);
                return;
            }
            if radius > 0. {
                let shape = self
                    .surface
                    .factory
                    .as_ref()
                    .unwrap()
                    .CreateRoundedRectangleGeometry(&rr)
                    .unwrap();
                let mut props = D2D1_LAYER_PARAMETERS1 {
                    contentBounds: Rect {
                        left: f32::MIN,
                        top: f32::MIN,
                        right: f32::MAX,
                        bottom: f32::MAX,
                    },
                    geometricMask: ManuallyDrop::new(Some(shape.into())),
                    maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                    maskTransform: Mat::identity(),
                    opacity: 1.,
                    ..Default::default()
                };
                dc.PushLayer(&props, None);
                ManuallyDrop::drop(&mut props.geometricMask);
            }
            // Keep OCR highlights, bitmap and outline in the same camera
            // transform. The rounded layer clips them to the viewport.
            let r = if radius > 0. && !thumb && item.is_none() {
                self.followImage(r, lane, at)
            } else {
                r
            };
            dc.DrawBitmap(
                pic,
                Some(&r),
                1.,
                D2D1_INTERPOLATION_MODE_LINEAR,
                None,
                None,
            );
            if let Some(item) = item {
                self.highlight(r, lane, at, &item.marks, true);
            } else if !thumb
                && self.presenter.displays[lane as usize].frontAt == at
                && !self.model.player.pinned.is_empty()
            {
                self.highlight(r, lane, at, &self.model.player.pinned, false);
            }
            if radius > 0. {
                dc.PopLayer();
            }
        }
    }

    fn missingVideo(&mut self, r: Rect, lane: i32, moment: i64, at: i64, radius: f32, thumb: bool) {
        self.round(r, radius, 0xf5f8ffdd, 0.);
        let (x, y) = ((r.left + r.right) / 2., (r.top + r.bottom) / 2.);
        let error = &self.model.player.frameError[lane as usize];
        let title = if !self.model.timeline.timelineReady {
            "正在打开回溯…".to_string()
        } else if at < 0 {
            self.model.gap(lane, moment)
        } else if thumb || error.is_empty() {
            "正在载入画面…".to_string()
        } else {
            error.clone()
        };
        if !thumb || radius >= 10. {
            self.text(
                rect(r.left + 12., y - 32., r.right - r.left - 24., 32.),
                &title,
                if thumb { 13. } else { 18. },
                550,
                0x233659ff,
                1,
            );
        }
        if !thumb && at < 0 && self.model.timeline.timelineReady && !self.model.outside(moment) {
            let line = &self.model.timeline.runs[lane as usize];
            let next = line.partition_point(|s| s.a <= moment);
            let stamp = |time| format!("{} {}", dayLabel(time), clockLabel(time, true));
            let mut range = String::new();
            if next > 0 {
                range = stamp(line[next - 1].b);
                range.push_str(if next == line.len() {
                    " 之后"
                } else {
                    "  –  "
                });
            }
            if next < line.len() {
                range.push_str(&stamp(line[next].a));
                if next == 0 {
                    range.push_str(" 之前");
                }
            }
            self.text(
                rect(x - 200., y + 2., 400., 24.),
                &range,
                13.,
                450,
                0x41577dff,
                1,
            );
            let prev = line.first().is_some_and(|s| s.a < moment);
            let next = line.last().is_some_and(|s| s.b > moment);
            if prev {
                self.button(
                    rect(x - 116., y + 37., 110., 32.),
                    &format!("gapPrev{lane}"),
                    "上一个片段",
                    false,
                );
            }
            if next {
                self.button(
                    rect(x + 6., y + 37., 110., 32.),
                    &format!("gapNext{lane}"),
                    "下一个片段",
                    false,
                );
            }
        }
    }

    // Preserve aspect ratio on mixed-DPI, rotated or uneven displays.
    pub fn video(
        &mut self,
        area: Rect,
        lane: i32,
        moment: i64,
        radius: f32,
        thumb: bool,
        item: Option<&SearchResult>,
    ) -> Rect {
        let at = if thumb {
            self.model.thumbAt(lane, moment)
        } else {
            self.model.frameAt(lane, moment)
        };
        let stale = !thumb
            && self.model.followStep().is_some_and(|s| {
                s.focus.lane == lane
                    && (at != s.focus.start || self.presenter.displays[lane as usize].frontAt != at)
            });
        let texture = if at >= 0 && !stale {
            self.picture(lane, at, thumb)
        } else {
            None
        };
        let mut r = area;
        if let Some(tex) = &texture {
            let mut d = D3D11_TEXTURE2D_DESC::default();
            unsafe {
                tex.GetDesc(&mut d);
            }
            let (w, h) = (d.Width as f32, d.Height as f32);
            let k = ((r.right - r.left) / w).min((r.bottom - r.top) / h);
            r = rect(
                (r.left + r.right - k * w) * 0.5,
                (r.top + r.bottom - k * h) * 0.5,
                k * w,
                k * h,
            );
        }
        let snap = |v: f32| (v * self.surface.scale).round() / self.surface.scale;
        r = Rect {
            left: snap(r.left),
            top: snap(r.top),
            right: snap(r.right),
            bottom: snap(r.bottom),
        };
        if thumb && radius >= 10. {
            for i in (1..=15).rev() {
                let i = i as f32 * 3.;
                self.round(
                    Rect {
                        left: r.left - i,
                        top: r.top - i * 0.7 + 10.,
                        right: r.right + i,
                        bottom: r.bottom + 1.35 * i,
                    },
                    radius + i,
                    0x192a5302,
                    0.,
                );
            }
        } else if !thumb && radius > 0. {
            // Stroke only the penumbra, avoiding repeated full-screen fills.
            for n in 0..8 {
                let i = 1.5 + n as f32 * 3.;
                let dy = 3. + i * 0.20;
                self.round(
                    Rect {
                        left: r.left - i,
                        top: r.top - i + dy,
                        right: r.right + i,
                        bottom: r.bottom + i + dy,
                    },
                    radius + i,
                    0x192a5300 + if n == 0 { 24 } else { 19 - n * 2 },
                    4.5,
                );
            }
        }
        if !thumb {
            self.hit(r, &format!("video{lane}"), false);
        }
        if let Some(tex) = texture {
            let pic = self.mapVideo(lane as usize, &tex, thumb);
            self.paintVideo(&pic, r, radius, lane, at, thumb, item);
            if !thumb && !self.model.ask.chatOpen && self.model.ask.region.export.is_some() {
                self.regionOverlay(r, lane);
            }
        } else {
            self.missingVideo(r, lane, moment, at, radius, thumb);
        }
        if radius > 0. {
            self.round(
                Rect {
                    left: r.left - 0.5,
                    top: r.top - 0.5,
                    right: r.right + 0.5,
                    bottom: r.bottom + 0.5,
                },
                radius,
                0xffffffff,
                1.,
            );
        }
        r
    }

    pub fn monitors(&mut self) {
        let (lane, pos) = (self.model.player.lane, self.model.player.pos);
        let (left, top) = (self.surface.left, self.surface.top);
        let stacked = self.surface.height > self.surface.width;
        if self.model.player.large {
            let r = self.viewport();
            if lane < 2 {
                self.video(r, lane, pos, 0., false, None);
            } else {
                for i in 0..2 {
                    let mut area = r;
                    if stacked {
                        if i == 1 {
                            area.top = 450.;
                        } else {
                            area.bottom = 450.;
                        }
                    } else if i == 1 {
                        area.left = 720.;
                    } else {
                        area.right = 720.;
                    }
                    self.video(area, i, pos, 0., false, None);
                }
            }
            return;
        }
        if self.model.ask.chatOpen {
            self.askMonitors();
            return;
        }
        if lane != 2 {
            self.video(
                Rect {
                    left: left + 35.,
                    top: top + 84.,
                    right: W - left - 35.,
                    bottom: H - top - 142.,
                },
                lane,
                pos,
                14.4,
                false,
                None,
            );
            return;
        }
        for i in 0..2 {
            let area = if stacked {
                Rect {
                    left: 32.,
                    top: if i == 1 { 439. } else { top + 84. },
                    right: W - 32.,
                    bottom: if i == 1 { H - top - 182. } else { 376. },
                }
            } else {
                Rect {
                    left: if i == 1 { 729.72 } else { left + 23. },
                    top: top + 105.,
                    right: if i == 1 { W - left - 23. } else { 710.28 },
                    bottom: H - top - 163.,
                }
            };
            let r = self.video(area, i, pos, 10., false, None);
            let app = self.model.segment(i, pos).map(|s| s.app.clone());
            let name = app.as_deref().map(Model::title).unwrap_or_default();
            let w = self.measure(&name, 13., 500).min(300.);
            let x = (r.left + r.right - w - if app.is_some() { 80. } else { 36. }) * 0.5;
            let y = r.bottom + 20.;
            self.text(
                rect(x, y, 40., 22.),
                if i == 1 { "副屏 2" } else { "主屏 1" },
                12.,
                500,
                0x263750ff,
                0,
            );
            if let Some(app) = app {
                self.icon(rect(x + 52., y + 1., 20., 20.), &app);
                self.text(rect(x + 80., y, w, 22.), &name, 13., 500, 0x283857ff, 0);
            }
        }
    }
}

impl Ui {
    fn searchField(&self, r: Rect, a: &Shape) {
        let m = &self.model;
        let mut value = m.resultsView.query.clone();
        let i = byte_at(&value, m.caret);
        if !m.resultsView.appsOpen {
            value.insert_str(i, &m.composition);
        }
        let offset = self.measure(&value[..i], 14., 400);
        let after = offset
            + if m.resultsView.appsOpen {
                0.
            } else {
                self.measure(&m.composition, 14., 400)
            };
        let x = r.left - (after - (r.right - r.left) + 6.).max(0.);
        self.clip(r);
        if value.is_empty() {
            self.text(r, &a.value, a.font, a.weight, a.fill, 0);
        } else {
            if m.selecting {
                self.round(
                    rect(x, r.top + 9., self.measure(&value, 14., 400), 23.),
                    2.,
                    0x2176f729,
                    0.,
                );
            }
            self.text(rect(x, r.top, 8192., 41.), &value, 14., 400, 0x192338ff, 0);
            if after > offset {
                self.round(
                    rect(x + offset, r.top + 32., after - offset, 1.),
                    0.,
                    0x2176f7ff,
                    0.,
                );
            }
        }
        if !m.resultsView.appsOpen {
            self.round(rect(x + after, r.top + 11., 1.4, 19.), 0.5, 0x2176f7ff, 0.);
        }
        self.unclip();
    }

    pub fn registeredChord(&self, k: usize) -> String {
        if self.model.player.failed[k] {
            "未注册".into()
        } else {
            shortcuts::label(self.model.prefs.keys[k] as u32)
        }
    }
    pub fn customWelcomeKeys(&self) -> bool {
        self.model.player.failed.iter().any(|&v| v)
            || self.model.prefs.keys.map(|v| v as u32) != shortcuts::DEFAULTS
    }
    fn welcomeKeys(&self) {
        let label = format!(
            "回溯   {}        暂停   {}",
            self.registeredChord(0),
            self.registeredChord(1)
        );
        let mut size = 12.;
        while size > 9. && self.measure(&label, size, 450) > 416. {
            size -= 0.5;
        }
        self.text(
            rect(510., 672., 420., 22.),
            &label,
            size,
            450,
            0x53658aff,
            1,
        );
    }

    fn fitChord(&self, t: &mut String, sz: &mut f32, weight: i32, space: f32) {
        if self.measure(t, *sz, weight) <= space {
            return;
        }
        // Preserve every modifier and the final key, even for long OEM names.
        *t = t.replace(" + ", "+");
        while *sz > 8. && self.measure(t, *sz, weight) > space {
            *sz -= 0.5;
        }
    }

    fn binding(&self, name: &str, a: &Shape, mut r: Rect, option: i32) {
        let m = &self.model;
        let mut t = a.value.clone();
        let id = a.id.as_str();
        let (mut fill, mut align, mut sz) = (a.fill, 0, a.font);
        if matches!(name, "welcome" | "compatible") && t.starts_with("本机加密保存。") {
            align = 1;
        }
        match id {
            "time" => t = clockLabel(m.player.pos, true),
            "day" => {
                t = dayLabel(m.player.pos);
                align = 1;
            }
            "speed" => {
                t = format!("{}×", m.player.rate);
                r.right = r.left + 29.;
            }
            "query" if m.onSearch() => {
                self.searchField(r, a);
                return;
            }
            "scale" => {
                let labels = [
                    "10 分钟",
                    "30 分钟",
                    "1 小时",
                    "全部",
                    "30 秒",
                    "2 分钟",
                    "5 分钟",
                    "10 分钟",
                ];
                t = labels[m.player.zoom as usize + if m.shortHistory() { 4 } else { 0 }]
                    .to_string();
                align = 1;
            }
            _ => {}
        }
        if name == "calendar" {
            match id {
                "month" => {
                    t = format!("{} 年 {} 月", m.calendarView.year, m.calendarView.month);
                    align = 1;
                }
                "t0" | "t1" | "t2" => {
                    let i = (id.as_bytes()[1] - b'0') as usize;
                    if i as i32 == m.calendarView.field {
                        self.round(r, 7., 0x176affff, 1.5);
                    }
                    t = format!("{:02}", m.calendarView.entered[i]);
                    align = 1;
                }
                _ => {}
            }
            if r.left > 795. && r.top > 670. {
                r.left -= 24.;
                align = 2;
                t = if r.top > 700. {
                    clockLabel(m.timeline.last, true)
                } else {
                    dayLabel(m.timeline.first)
                };
            }
        }
        if matches!(name, "settings" | "expanded" | "warning") || name.starts_with("hotkey") {
            if t.starts_with("历史保存在本机，") {
                t = "本机保存，自动清理保留收藏。".into();
            }
            if id == "pathNote" {
                t = if m.prefs.backend == 0 {
                    "请从托盘恢复记录"
                } else if m.prefs.backend == 3 {
                    "所有屏幕，无黄边"
                } else if m.prefs.border == "allowed" {
                    "已申请无黄边"
                } else {
                    "默认显示系统黄边"
                }
                .into();
                r.right = 658.;
            }
            if id == "folder" {
                t = m.prefs.folder.clone();
                r.right = 868.;
                let length = utf16_len(&t);
                if self.measure(&t, 12., 400) > 365. && length > 32 {
                    t = format!(
                        "{}…{}",
                        &t[..byte_at(&t, 7)],
                        &t[byte_at(&t, length - 25)..]
                    );
                }
            }
            if t.contains("MiB") || id == "history" {
                r.left = 620.;
                align = 2;
                t = m.prefs.history.clone();
            }
            if id == "days" || t.ends_with(" 天") {
                t = format!("{} 天", m.prefs.days);
                r.right = r.left + 53.;
            }
            if id == "gib" || t.ends_with(" GiB") {
                t = format!("{} GiB", m.prefs.gib);
                r.right = r.left + 60.;
            }
            if id == "backend" || t.starts_with("DDA") {
                t = match m.prefs.backend {
                    3 => "DDA · 桌面复制",
                    2 => "WGC · 限频",
                    1 => "WGC · 原速",
                    _ => "尚未确认",
                }
                .into();
                r.right = r.left + 105.;
            }
            if matches!(id, "hot0" | "hot1") {
                let k = usize::from(id == "hot1");
                if !m.prefs.watch || k as i32 != m.prefs.hot {
                    t = shortcuts::label(m.prefs.keys[k] as u32);
                }
                if m.player.failed[k] {
                    fill = 0xb34e2fff;
                }
                r.left = 782.;
                r.right = 910.;
                align = 1;
                self.fitChord(&mut t, &mut sz, a.weight, r.right - r.left - 2.);
            }
            if (t == "呼出或收回回溯" && m.player.failed[0])
                || (t == "暂停或恢复记录" && m.player.failed[1])
            {
                t.push_str("    注册失败");
                r.right += 121.;
                fill = 0xb34e2fff;
            }
        }
        if name == "menu" {
            if r.left < 1200. && r.top > 120. {
                r.top += 1.;
                r.bottom += 1.;
            }
            if r.left > 1220. && r.top > 122. && r.top < 148. {
                t = self.registeredChord(1);
                r.left = 1213.;
                align = 2;
                self.fitChord(&mut t, &mut sz, a.weight, r.right - r.left - 2.);
            }
            if r.left > 1250. && r.top > 236. && r.top < 266. {
                t = format!("{} 个", m.timeline.stars.len());
                r.left = 1218.;
                align = 2;
            }
            match t.as_str() {
                "已开启" if !m.prefs.ocr => t = "已关闭".into(),
                "暂停自动记录" if m.prefs.paused => t = "恢复自动记录".into(),
                "回溯期间暂停" if m.prefs.restored => t = "恢复核对中".into(),
                "回溯期间暂停" if m.prefs.paused => t = "记录已暂停".into(),
                _ => {}
            }
        }
        if name == "keys" {
            if !(r.left < 700. && t.contains('/')) {
                r.top += 1.;
                r.bottom += 1.;
            }
            if r.left > 700. && r.top < 305. {
                t = self.registeredChord(usize::from(r.top > 260.));
                let width = self.measure(&t, sz, a.weight);
                r.left = r.right - 1. - width.min(216.);
                if width > 216. {
                    self.fitChord(&mut t, &mut sz, a.weight, r.right - r.left - 2.);
                }
            }
        }
        if option >= 0 && a.weight >= 500 {
            fill = if option == m.option {
                0x165fdaff
            } else {
                0x253857ff
            };
        }
        if id == "toast" {
            r.top += 1.;
            r.bottom += 1.;
        }
        self.text(r, &t, sz, a.weight, fill, align);
    }

    pub fn widget(&mut self, name: &str) {
        let shapes = self
            .surface
            .style
            .get(name)
            .unwrap_or_else(|| panic!("unknown widget {name}"))
            .clone();
        let picker = matches!(name, "picker" | "days" | "gib");
        let primary = name == "screens0" && self.model.timeline.runs[1].is_empty();
        let custom = matches!(name, "welcome" | "compatible") && self.customWelcomeKeys();
        let mut disabled = false;
        let mut option = -1;
        for a in shapes.iter() {
            let mut r = a.r;
            let id = a.id.as_str();
            if custom && r.top > 670. && matches!(a.kind, 'R' | 'T') {
                continue;
            }
            if primary {
                if id == "@1" {
                    break;
                }
                if matches!(a.kind, 'S' | 'R') {
                    r.bottom -= 78.;
                }
            }
            if name == "search" && r.top >= 87. {
                break;
            }
            if name == "calendar" && r.top > 435. && r.top < 607. {
                continue;
            }
            match a.kind {
                'P' => {
                    if picker && a.edge == 0x165fdaff {
                        continue;
                    }
                    let tint = |v: u32| {
                        if disabled {
                            (v & 0xffffff00) | ((v & 255) * 38 / 100)
                        } else {
                            v
                        }
                    };
                    let path = a.path.as_ref().unwrap();
                    unsafe {
                        if a.fill & 255 != 0 {
                            self.dc().FillGeometry(path, self.brush(tint(a.fill)), None);
                        }
                        if a.edge & 255 != 0 {
                            self.dc()
                                .DrawGeometry(path, self.brush(tint(a.edge)), a.stroke, None);
                        }
                    }
                }
                'R' => {
                    let mut fill = a.fill;
                    if fill == 0x12a777ff {
                        if !self.model.prefs.error.is_empty() {
                            fill = 0xe67355ff;
                        } else if self.model.prefs.paused || self.model.prefs.privacyBlocked {
                            fill = 0x8392aeff;
                        }
                    }
                    if r.right == W && r.bottom == H {
                        r = self.viewport();
                    }
                    if picker && fill == 0xd9e7ffff {
                        continue;
                    }
                    if name == "keys" && r.top > 220. {
                        if r.left < 700. {
                            r.top += 0.5;
                            r.bottom += 0.5;
                        }
                        if r.left > 700. && r.top < 300. {
                            let label = self.registeredChord(usize::from(r.top > 265.));
                            r.left = r.right - (self.measure(&label, 12., 500) + 14.).min(230.);
                        }
                    }
                    self.round(r, a.radius, fill, a.stroke);
                }
                'S' => self.shadow(r, a.radius),
                'L' => self.hero(r),
                'H' => {
                    let id = match id {
                        "earlier" => "monthPrev",
                        "later" => "monthNext",
                        "copyText" => "textCopy",
                        _ => id,
                    };
                    disabled = !self.model.enabled(id);
                    if disabled {
                        continue;
                    }
                    if picker && id.starts_with("opt") {
                        option = (*id.as_bytes().last().unwrap() as i32) - b'0' as i32;
                        if option == self.model.option {
                            self.round(r, 11., 0xd9e7ffff, 0.);
                            self.text(
                                rect(r.right - 29., (r.top + r.bottom) / 2. - 12., 24., 24.),
                                "✓",
                                14.,
                                600,
                                0x165fdaff,
                                1,
                            );
                        }
                    }
                    self.hit(r, id, true);
                }
                'T' => self.binding(name, a, r, option),
                _ => {}
            }
        }
        if custom {
            self.welcomeKeys();
        }
    }

    fn calendar(&mut self) {
        self.widget("calendar");
        let (year, month) = (self.model.calendarView.year, self.model.calendarView.month);
        let start = (clockParts(asLocal(year, month, 1, 12, 0, 0)).weekday + 6) % 7;
        let total = monthLength(year, month);
        let h = if start + total > 35 { 28. } else { 34. };
        for i in 0..total {
            let n = start + i;
            let r = rect(
                576. + 41.42 * (n % 7) as f32,
                436.44 + h * (n / 7) as f32,
                39.42,
                h - 2.,
            );
            let a = asLocal(year, month, i + 1, 0, 0, 0);
            let b = if i + 1 == total {
                asLocal(
                    year + i32::from(month == 12),
                    if month == 12 { 1 } else { month + 1 },
                    1,
                    0,
                    0,
                    0,
                )
            } else {
                asLocal(year, month, i + 2, 0, 0, 0)
            };
            let state = self.model.calendarDay(a, b);
            if self.model.calendarView.day == i + 1 {
                self.round(r, 10., 0x166bf3ff, 0.);
            }
            if state != DayState::Empty {
                self.hit(r, &format!("date{}", i + 1), true);
            }
            let fill = match state {
                DayState::Recorded => 0x182744ff,
                DayState::Unknown => 0x50678fff,
                DayState::Empty => 0x18274461,
            };
            self.text(
                r,
                &(i + 1).to_string(),
                13.,
                400,
                if self.model.calendarView.day == i + 1 {
                    0xffffffff
                } else {
                    fill
                },
                1,
            );
        }
    }

    fn exclusionTitle(&self) -> String {
        if self.model.prefs.excludedCount != 0 {
            format!("排除应用 · {}", self.model.prefs.excludedCount)
        } else {
            "排除应用  ›".into()
        }
    }

    fn settings(&mut self) {
        let m = &self.model;
        let changed = m.prefs.days != m.prefs.originalDays || m.prefs.gib != m.prefs.originalGib;
        let reduced = m.prefs.days < m.prefs.originalDays || m.prefs.gib < m.prefs.originalGib;
        let name = if m.prefs.watch {
            if m.prefs.hot != 0 {
                "hotkey1"
            } else {
                "hotkey"
            }
        } else if !changed {
            "settings"
        } else if reduced {
            "warning"
        } else {
            "expanded"
        };
        self.widget(name);
        let mut login_row = None;
        let (mut y, mut header) = (345., 176.22);
        for h in &self.surface.hits {
            if matches!(h.id.as_str(), "login" | "indexing") {
                let v = if h.id == "login" {
                    login_row = Some(h.r);
                    self.model.prefs.login
                } else {
                    self.model.prefs.ocr
                };
                let hot = self.surface.hover == h.id;
                let fill = match (v, hot) {
                    (true, true) => 0x1269ebff,
                    (true, false) => 0x2176f7ff,
                    (false, true) => 0x94a8c6ff,
                    (false, false) => 0xaebbd0ff,
                };
                self.round(h.r, 12., fill, 0.);
                self.round(
                    rect(h.r.left + if v { 19. } else { 3. }, h.r.top + 3., 18., 18.),
                    9.,
                    0xffffffff,
                    0.,
                );
            }
            if h.id == "backend" {
                y = h.r.top;
            }
            if h.id == "esc" {
                header = h.r.top;
            }
        }
        if let Some(r) = login_row {
            let (status, action) = match self.model.prefs.startup {
                2 => ("Windows 已禁用", "系统设置  ›"),
                3 => ("系统策略已启用", ""),
                4 => ("指向其他位置", "改用当前程序"),
                5 => ("需核对系统状态", "系统设置  ›"),
                -2 => ("程序路径过长", "重新检查"),
                -1 => ("读取失败", "重新检查"),
                _ => ("", ""),
            };
            if !status.is_empty() {
                let end = r.left - if action.is_empty() { 18. } else { 133. };
                self.text(
                    rect(end - 115., r.top, 115., 24.),
                    status,
                    12.,
                    450,
                    0x566882ff,
                    2,
                );
                if !action.is_empty() {
                    self.button(
                        rect(r.left - 118., r.top - 3., 102., 30.),
                        "loginAction",
                        action,
                        false,
                    );
                }
            }
        }
        // The retention warning shifts the footer down by half its height.
        let footer = if matches!(name, "warning" | "expanded") {
            731.
        } else {
            698.
        };
        self.button(
            rect(709., footer, 118., 30.),
            "mcp/open",
            "连接 AI 助手  ›",
            false,
        );
        self.button(
            rect(836., footer, 113., 30.),
            "about/open",
            "关于 LifeOS  ›",
            false,
        );
        self.button(
            rect(545., header, 81., 30.),
            "cfg/open",
            "模型配置  ›",
            false,
        );
        self.button(
            rect(805., header + 121., 88., 31.),
            "watch/open",
            "后台关注  ›",
            false,
        );
        self.button(
            rect(633., header, 94., 30.),
            "excludeApps",
            &self.exclusionTitle(),
            false,
        );
        self.text(
            rect(740., header, 50., 30.),
            "桌面透出",
            12.,
            450,
            0x536784ff,
            2,
        );
        self.round(rect(799., header, 106., 30.), 15., 0xffffffb0, 0.);
        self.text(
            rect(826., header, 52., 30.),
            &format!("{}%", self.model.prefs.transparency),
            13.,
            500,
            0x243752ff,
            1,
        );
        for k in 0..2 {
            let r = rect(799. + 76. * k as f32, header, 30., 30.);
            let enabled = if k == 1 {
                self.model.prefs.transparency < 35
            } else {
                self.model.prefs.transparency > 0
            };
            if enabled {
                self.hit(r, if k == 1 { "glassMore" } else { "glassLess" }, true);
            }
            self.text(
                r,
                if k == 1 { "+" } else { "−" },
                16.,
                450,
                if enabled { 0x235bb5ff } else { 0x74819a72 },
                1,
            );
        }
        if matches!(self.model.prefs.backend, 1 | 2) {
            let label = match self.model.prefs.border.as_str() {
                "allowed" => "恢复黄边",
                "pending" => "正在申请",
                _ => "申请无黄边",
            };
            self.button(rect(678., y, 116., 31.), "access", label, false);
        }
        if self.model.prefs.busy {
            let banner = rect(533., header + 37., 374., 34.);
            self.round(banner, 12., 0xe9f1ffff, 0.);
            self.text(banner, "正在迁移本地历史…", 13., 500, 0x1767e7ff, 1);
        }
        if self.model.picker != "-" {
            self.surface.hits.clear();
            if self.model.picker == "backend" {
                self.widget("picker");
                return;
            }
            let day = self.model.picker == "days";
            let count = if day {
                Model::dayCount
            } else {
                Model::capacityCount
            };
            let menu = rect(
                if day { 743. } else { 839. },
                y + 297. - 36. * count as f32 - 12.,
                110.,
                36. * count as f32 + 12.,
            );
            self.shadow(menu, 15.);
            self.round(menu, 15., 0xf8faffff, 0.);
            self.round(menu, 15., 0xffffffef, 1.);
            for i in 0..count {
                let id = format!("opt{i}");
                let row = rect(menu.left + 5., menu.top + 6. + i as f32 * 36., 100., 35.);
                let label = if day {
                    format!("{} 天", Model::dayOptions[i as usize])
                } else {
                    format!("{} GiB", 1 << i)
                };
                if self.surface.hover == id || i == self.model.option {
                    self.round(
                        row,
                        10.,
                        if i == self.model.option {
                            0xdceaffff
                        } else {
                            0x2374ec13
                        },
                        0.,
                    );
                }
                self.text(
                    row,
                    &label,
                    13.,
                    500,
                    if i == self.model.option {
                        0x215cbfff
                    } else {
                        INK
                    },
                    1,
                );
                self.hit(row, &id, false);
            }
        }
    }
}

impl Ui {
    fn rail(&mut self) {
        let dual = self.model.player.lane == 2;
        let left = self.surface.left;
        let y = 826. - self.surface.top;
        let span = self.model.span().max(1);
        let unit = (W - 2. * left) / span as f32;
        let delta = ((W / 2. - left + 50.) / unit) as i64;
        let pos = self.model.followRail();
        let (low, high) = (pos - delta, pos + delta);
        let at = |t: i64| W * 0.5 + (t - pos) as f32 * unit;
        for m in 0..2 {
            if !dual && m as i32 != self.model.player.lane {
                continue;
            }
            let yy = y + if dual { 6. + 19. * m as f32 } else { 14. };
            let h = if dual { 7. } else { 10. };
            self.round(rect(left, yy, W - 2. * left, h), 4., 0x6b759d21, 0.);
            let runs = &self.model.timeline.runs[m];
            let begin = runs.partition_point(|s| s.b <= low);
            let mut end = left - 40.;
            for index in begin..runs.len() {
                let segment = &self.model.timeline.runs[m][index];
                if segment.a >= high {
                    break;
                }
                if segment.app == "idle" {
                    continue;
                }
                let (x, x2) = (at(segment.a), at(segment.b));
                if x < end && x2 < end + 2. {
                    continue;
                }
                end = x + 1.4;
                let (a, b) = (x.max(left - 12.), x2.min(W - left + 12.));
                if b < a {
                    continue;
                }
                self.round(
                    rect(a + 1., yy, (b - a - 2.).max(2.), h),
                    4.,
                    Self::accent(&segment.app),
                    0.,
                );
                if b - a > 8. {
                    self.round(rect(a + 2., yy, b - a - 4., 1.), 1., 0xffffff36, 0.);
                }
                let c = (x + x2) / 2. + 2.;
                if x2 - x >= if dual { 23. } else { 31. } && c >= left - 12. && c < W - left + 12. {
                    self.round(
                        rect(c - 13., yy + (h - 26.) / 2., 26., 26.),
                        7.,
                        if dual { 0xffffff7a } else { 0xfffffff0 },
                        0.,
                    );
                    let app = segment.app.clone();
                    self.icon(rect(c - 11., yy + (h - 22.) / 2. + 1., 22., 22.), &app);
                }
            }
        }
        let major = match (self.model.shortHistory(), self.model.player.zoom) {
            (true, 0) => 5000,
            (true, 1) => 15000,
            (true, 2) => 30000,
            (true, _) => 60000,
            (false, 0) => 60000,
            (false, 1) => 180000,
            (false, 2) => 300000,
            (false, _) => ((span + 599999) / 600000) * 60000,
        };
        let part = major / 10;
        let begin = low.max(self.model.timeline.first) / part * part;
        for t in (begin..=high.min(self.model.timeline.last)).step_by(part as usize) {
            if t < self.model.timeline.first {
                continue;
            }
            let x = at(t);
            self.round(
                rect(x, y + 39., 1., if t % major != 0 { 4. } else { 7. }),
                0.,
                0x39456350,
                0.,
            );
            if t % major == 0 {
                let mut label = clockLabel(t, span < 600000);
                if span > 86400000 {
                    label = format!("{}  {label}", dayLabel(t));
                }
                self.text(
                    rect(x - 58., y + 50., 116., 17.),
                    &label,
                    12.,
                    500,
                    0x374564c9,
                    1,
                );
            }
        }
        self.round(rect(W / 2. - 2., y - 7., 4., 39.), 2., 0x27426026, 0.);
        self.round(rect(W / 2. - 1., y - 7., 2., 39.), 1., 0xffffffff, 0.);
        self.round(rect(W / 2. - 4., y - 10., 8., 8.), 4., 0xffffffff, 0.);
        self.followPlayhead(y - 6.);
        if self.model.pointer.hoverTime >= 0
            && self.model.sheet == "-"
            && !self.model.player.playing
        {
            let x = self
                .model
                .pointer
                .hoverX
                .clamp(left + 130., W - left - 130.);
            let r = rect(x - 124., y - 198., 248., 177.);
            self.shadow(r, 15.);
            self.round(r, 15., 0xf6f9fffa, 0.);
            let time = self.model.pointer.hoverTime;
            self.video(
                rect(x - 116., y - 190., 232., 130.5),
                self.model.pointer.hoverLane,
                time,
                11.,
                true,
                None,
            );
            self.text(
                rect(x - 110., y - 54., 220., 25.),
                &format!("{}    {}", dayLabel(time), clockLabel(time, true)),
                13.,
                500,
                0x263958ff,
                1,
            );
        }
    }

    fn searchToggle(&mut self, x: f32, w: f32, id: &str, label: &str, active: bool) {
        let r = rect(x, 90., w, 34.);
        let hot = self.surface.hover == id;
        let fill = match (active, hot) {
            (true, true) => 0x2e436aff,
            (true, false) => 0x22304cff,
            (false, true) => 0xffffffe6,
            _ => 0xffffff69,
        };
        self.round(r, 17., fill, 0.);
        let mut bounds = r;
        if id == "timeSearch" {
            bounds.right -= 14.;
            self.chevron(
                r.right - 15.,
                r.top + 17.,
                self.model.picker == "range",
                if active { 0xffffffff } else { 0x536785ff },
            );
        }
        let label = self.fitLabel(label, bounds.right - bounds.left - 12., 13., 400);
        self.text(
            bounds,
            &label,
            13.,
            400,
            if active { 0xffffffff } else { 0x192338ff },
            1,
        );
        self.hit(r, id, false);
    }

    fn appChip(&mut self, x: f32, label: &str, name: &str, index: i32) -> f32 {
        let w = (self.measure(label, 13., 500) + if index < 0 { 53. } else { 54. }).min(182.);
        let r = rect(x, 147.14, w, 38.);
        let on = self.model.resultsView.app == name;
        self.round(r, 13., if on { 0xffffffff } else { 0xffffff7d }, 0.);
        self.round(
            rect(x + 0.5, 147.5, w - 1., 37.),
            13.,
            if on { 0x4f91ffff } else { 0xffffff90 },
            1.,
        );
        if index >= 0 {
            self.icon(rect(x + 14., 157.14, 18., 18.), name);
        } else {
            self.text(rect(x + 13., 156., 17., 20.), "▦", 16., 500, 0x1463dbff, 1);
        }
        let text = self.fitLabel(label, w - 48., 13., 500);
        self.text(
            rect(x + if index < 0 { 39. } else { 40. }, 157.64, w - 48., 17.),
            &text,
            13.,
            500,
            if on { 0x1463dbff } else { 0x263958ff },
            0,
        );
        if index >= 0 {
            self.hit(r, &format!("app/{index}"), true);
        } else {
            self.hit(r, "all", true);
        }
        x + w + 8.
    }

    fn search(&mut self) {
        self.widget("search");
        let active = if self.model.resultsView.filter.ends_with('0') {
            1
        } else if self.model.resultsView.filter.ends_with('1') {
            2
        } else {
            0
        };
        for (n, label) in ["全部", "主屏", "副屏"].iter().enumerate() {
            self.searchToggle(
                170. + 62. * n as f32,
                54.,
                &format!("filter{n}"),
                label,
                n == active,
            );
        }
        self.searchToggle(
            356.,
            54.,
            "favoriteFilter",
            "收藏",
            self.model.resultsView.filter.starts_with("star"),
        );
        self.searchToggle(
            418.,
            83.,
            "textOnly",
            "仅查文字",
            self.model.resultsView.textOnly,
        );
        let range = !self.model.resultsView.rangeLabel.is_empty();
        let scope = if range {
            self.model.resultsView.rangeLabel.clone()
        } else {
            Model::periods[self.model.resultsView.period as usize].to_owned()
        };
        let w = (self.measure(&scope, 13., 400) + 47.).min(200.);
        self.searchToggle(
            509.,
            w,
            "timeSearch",
            &scope,
            self.model.resultsView.period != 0 || range,
        );
        if self.model.resultsView.literal || range {
            self.searchToggle(
                517. + w,
                95.,
                "literal",
                if self.model.resultsView.literal {
                    "按时间解析"
                } else {
                    "整串搜索"
                },
                self.model.resultsView.literal,
            );
        }
        let count = self.model.resultsView.results.len() as i32;
        let summary = if self.model.resultsView.searching {
            "正在搜索…".to_owned()
        } else {
            format!(
                "{count}{}",
                if self.model.resultsView.nextPage.is_empty() {
                    " 个时刻"
                } else {
                    "+ 个时刻"
                }
            )
        };
        self.text(
            rect(1010., 90., 260., 34.),
            &summary,
            13.,
            400,
            0x505c77ff,
            2,
        );
        let mut x = self.appChip(170., "全部应用", "", -1);
        // Keep a selected app visible even if chosen from the overflow menu.
        if let Some(i) = self
            .model
            .timeline
            .apps
            .iter()
            .position(|a| a == &self.model.resultsView.app)
        {
            let app = self.model.timeline.apps[i].clone();
            x = self.appChip(x, &Model::title(&app), &app, i as i32);
        }
        for i in 0..self.model.timeline.apps.len().min(5) {
            let name = self.model.timeline.apps[i].clone();
            if name == self.model.resultsView.app {
                continue;
            }
            let label = Model::title(&name);
            if x + (self.measure(&label, 13., 500) + 54.).min(182.) > 1126. {
                break;
            }
            x = self.appChip(x, &label, &name, i as i32);
        }
        let more = rect(1148., 147., 122., 38.);
        self.round(more, 13., 0xffffff7d, 0.);
        self.round(more, 13., 0xffffff90, 1.);
        self.text(
            rect(more.left, more.top, 103., 38.),
            &format!("更多应用 · {}", self.model.timeline.apps.len()),
            13.,
            500,
            0x263958ff,
            1,
        );
        self.chevron(
            more.right - 16.,
            more.top + 19.,
            self.model.resultsView.appsOpen,
            0x627799ff,
        );
        self.hit(more, "appSelect", true);
        self.model.resultsView.cols = 3;
        self.model.resultsView.visibleApps = 8;
        let (top, bottom) = (Model::clipTop, self.model.resultsView.clipBottom);
        self.clip(Rect {
            left: 127.,
            top,
            right: 1313.,
            bottom,
        });
        if count == 0 && !self.model.resultsView.searching {
            let error = &self.model.resultsView.searchError;
            self.text(
                rect(250., 390., 940., 40.),
                if error.is_empty() {
                    "可检索的记录中没有匹配的时刻"
                } else {
                    error
                },
                17.,
                500,
                0x40567bff,
                1,
            );
            if error.is_empty() {
                let hint = if self.model.prefs.ocr {
                    "尚未完成文字识别的画面可能未显示。可回到原画面右键识别。"
                } else {
                    "文字索引已暂停，仍可搜索已有文字。"
                };
                self.text(rect(250., 431., 940., 31.), hint, 13., 400, MUTED, 1);
            }
        }
        for j in 0..self
            .model
            .resultsView
            .visibleResults
            .min(count - self.model.resultsView.resultOffset)
        {
            let i = self.model.resultsView.resultOffset + j;
            let x = 170. + 373. * (j % 3) as f32;
            let y =
                Model::firstRow + Model::rowPitch * (i / 3) as f32 - self.model.resultsView.scrollY;
            let mut r = rect(x, y, 354., 249.);
            r.top = r.top.max(top);
            r.bottom = r.bottom.min(bottom);
            if r.bottom <= r.top {
                continue;
            }
            // Borrow only the visible item across a presenter request.
            let item = self.model.resultsView.results[i as usize].clone();
            let lane = item.thumbLane;
            let app = self
                .model
                .segment(lane, item.t)
                .map(|s| s.app.clone())
                .unwrap_or_else(|| item.app.clone());
            let id = format!("hit{i}");
            self.hit(r, &id, false);
            let view = self.video(
                rect(x, y, 354., 199.125),
                lane,
                item.t,
                12.,
                true,
                Some(&item),
            );
            if self.surface.hover == id {
                self.round(view, 12., 0xffffffef, 3.);
            } else if self.model.resultsView.selected == i && self.model.focus == "results" {
                self.round(view, 12., 0x2779f6cf, 2.5);
            }
            if item.count > 1 {
                let label = format!(
                    "{} – {}  ·  {} 帧",
                    clockLabel(item.oldest, true),
                    clockLabel(item.t, true),
                    item.count
                );
                let group = rect(x + 10., y + 10., 207., 26.);
                self.round(group, 12., 0x1e3158d9, 0.);
                self.text(group, &label, 12., 500, 0xffffffff, 1);
            }
            if !item.line.is_empty() {
                let mut c = rect(x + 267., y + 161., 77., 28.);
                let key = format!("line/{i}");
                self.round(
                    c,
                    13.,
                    if self.surface.hover == key {
                        0x456bfeff
                    } else {
                        0x243a60df
                    },
                    0.,
                );
                self.text(c, "复制此行", 12., 500, 0xffffffff, 1);
                c.top = c.top.max(top);
                c.bottom = c.bottom.min(bottom);
                if c.bottom > c.top {
                    self.hit(c, &key, false);
                }
            }
            self.icon(rect(x + 1., y + 209., 18., 18.), &app);
            self.text(
                rect(x + 27., y + 210.13, 192., 17.),
                &self.fitLabel(&Model::title(&app), 187., 13., 550),
                13.,
                550,
                0x192338ff,
                0,
            );
            self.text(
                rect(x + 219., y + 210.63, 134., 16.),
                &format!("{} {}", dayLabel(item.t), clockLabel(item.t, true)),
                12.,
                500,
                0x3b4c67ff,
                2,
            );
            let prefix = match item.lane {
                0 => "主屏 · ",
                1 => "副屏 · ",
                _ => "双屏 · ",
            };
            let value = if item.text.is_empty() {
                format!("应用名称 · {app}")
            } else {
                item.text[..byte_at(&item.text, 120)].to_string()
            };
            self.snippet(rect(x + 27., y + 232.13, 314., 16.), prefix, &value);
        }
        self.unclip();
        if self.model.maxScroll() > 0. {
            let active = self.surface.hover == "resultBar" || self.model.resultsView.slidingBar;
            self.round(
                rect(
                    if active { 1284. } else { 1286. },
                    self.model.barY(),
                    if active { 6. } else { 4. },
                    self.model.barSize(),
                ),
                3.,
                if active { 0x24385765 } else { 0x24385732 },
                0.,
            );
            self.hit(
                Rect {
                    left: 1278.,
                    top,
                    right: 1298.,
                    bottom,
                },
                "resultBar",
                false,
            );
        }
        if self.model.resultsView.appsOpen {
            self.appPicker();
        }
    }

    fn appPicker(&mut self) {
        self.surface.hits.clear();
        let matches = self.model.resultsView.appMatches.len() as i32;
        let visible = self.model.resultsView.visibleApps;
        let r = rect(
            990.,
            195.,
            280.,
            36. * matches.clamp(1, visible) as f32 + 65.,
        );
        self.shadow(r, 18.);
        self.round(r, 18., 0xf6f9fffc, 0.);
        self.round(r, 18., 0xffffffff, 1.);
        let field = rect(1007., 203., 220., 31.);
        self.hit(field, "appFilter", false);
        let term = format!(
            "{}{}",
            self.model.resultsView.appTerm, self.model.composition
        );
        let len = self.measure(&term, 13., 400);
        let tx = field.left - (len - 208.).max(0.);
        self.clip(field);
        if self.model.resultsView.appSelected {
            self.round(rect(tx, 208., len, 21.), 2., 0x2176f729, 0.);
        }
        if term.is_empty() {
            self.text(
                rect(1012., 203., 210., 31.),
                "搜索应用",
                13.,
                400,
                0x65708bff,
                0,
            );
        } else {
            self.text(rect(tx, 203., 4500., 31.), &term, 13., 400, 0x192338ff, 0);
        }
        if !self.model.composition.is_empty() {
            self.round(
                rect(
                    tx + self.measure(&self.model.resultsView.appTerm, 13., 400),
                    228.,
                    self.measure(&self.model.composition, 13., 400),
                    1.,
                ),
                0.,
                0x2176f7ff,
                0.,
            );
        }
        self.round(rect(tx + len, 210., 1.4, 17.), 0.5, 0x2176f7ff, 0.);
        self.unclip();
        self.round(rect(1006., 237., 244., 1.), 0., 0x34487621, 0.);
        if matches == 0 {
            self.text(
                rect(1007., 243., 240., 36.),
                "没有匹配的应用",
                13.,
                400,
                0x637595ff,
                1,
            );
        }
        self.closeButton(rect(1230., 203., 30., 30.), "appSelect");
        for n in 0..visible.min(matches - self.model.resultsView.appOffset) {
            let i =
                self.model.resultsView.appMatches[(self.model.resultsView.appOffset + n) as usize];
            let Some(key) = self.model.timeline.apps.get(i as usize).cloned() else {
                continue;
            };
            let row = rect(999., 243. + n as f32 * 36., 260., 36.);
            if key == self.model.resultsView.app {
                self.round(row, 10., 0xd9e7ffff, 0.);
            }
            self.hit(row, &format!("app/{i}"), true);
            self.icon(rect(1010., row.top + 8., 20., 20.), &key);
            self.text(
                rect(1043., row.top, 189., 36.),
                &Model::title(&key),
                13.,
                400,
                0x192338ff,
                0,
            );
        }
        if matches > visible {
            let k = 36. * visible as f32 / matches as f32;
            self.round(
                rect(
                    1260.,
                    243. + self.model.resultsView.appOffset as f32 * k,
                    3.,
                    (visible as f32 * k).max(4.),
                ),
                2.,
                0x39456350,
                0.,
            );
        }
    }

    fn searchPeriod(&mut self) {
        self.surface.hits.clear();
        let menu = rect(509., 131., 185., 228.);
        self.shadow(menu, 15.);
        self.round(menu, 15., 0xf8faffff, 0.);
        self.round(menu, 15., 0xffffffef, 1.);
        for i in 0..6 {
            let id = format!("opt{i}");
            let row = rect(514., 137. + 36. * i as f32, 175., 35.);
            if self.surface.hover == id || self.model.option == i {
                self.round(row, 10., 0x297bf721, 0.);
            }
            self.text(
                rect(row.left + 14., row.top, 145., 35.),
                Model::periods[i as usize],
                13.,
                500,
                if i == self.model.resultsView.period {
                    INDIGO
                } else {
                    INK
                },
                0,
            );
            if self.model.resultsView.period == i {
                self.askIcon(row.right - 15., row.top + 18., "check", INDIGO);
            }
            self.hit(row, &id, false);
        }
    }

    fn searchReturn(&mut self) {
        if !self.model.resultsView.saved.valid {
            return;
        }
        let Some(item) = self
            .model
            .resultsView
            .saved
            .results
            .get(self.model.resultsView.saved.selected as usize)
        else {
            return;
        };
        let group = item.count > 1
            && self.model.player.pos >= item.oldest
            && self.model.player.pos <= item.t;
        let line = !item.line.is_empty() && self.model.player.pos == item.t;
        self.button(rect(198., 24., 112., 36.), "esc", "‹  返回结果", false);
        if group {
            self.button(rect(316., 24., 72., 36.), "groupBack", "‹  上一帧", false);
            self.button(
                rect(394., 24., 72., 36.),
                "groupForward",
                "下一帧  ›",
                false,
            );
        }
        if line {
            self.button(rect(958., 24., 96., 36.), "previewLine", "复制此行", false);
        }
    }
}

impl Ui {
    pub fn paragraph(&mut self, r: Rect, body: &str, size: f32, scroll: bool) {
        if body.is_empty() {
            return;
        }
        let p = self.layout(body, size, 400, r.right - r.left - 9., 800000., true);
        let height = self.textMetrics(&p).height;
        let h = r.bottom - r.top;
        let mut dy = 0.;
        if scroll {
            self.model.scrollMax = ((height - h) / 20.).ceil().max(0.) as i32;
            self.model.scroll = self.model.scroll.clamp(0, self.model.scrollMax);
            dy = (height - h).max(0.).min(20. * self.model.scroll as f32);
            if self.model.scrollMax > 0 {
                self.round(
                    rect(
                        r.right - 3.,
                        r.top + dy * h / height,
                        3.,
                        (h * h / height).max(4.),
                    ),
                    1.5,
                    0x37477750,
                    0.,
                );
            }
        }
        self.clip(r);
        unsafe {
            self.dc().DrawTextLayout(
                pt(r.left, r.top - dy),
                &p,
                self.brush(0x283954ff),
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
        }
        self.unclip();
    }

    pub fn card(&mut self, r: Rect, title: &str, modal: bool) {
        if modal {
            self.round(self.viewport(), 0., 0x2a325524, 0.);
        }
        self.shadow(r, 24.);
        self.round(r, 24., 0xf6f9fff6, 0.);
        self.round(r, 24., 0xffffffee, 1.);
        self.text(
            rect(r.left + 27., r.top + 20., r.right - r.left - 100., 32.),
            title,
            19.,
            620,
            0x192338ff,
            0,
        );
        if self.model.sheet != "confirm" {
            self.closeButton(rect(r.right - 53., r.top + 21., 30., 30.), "esc");
        }
    }

    fn dialog(&mut self) {
        if self.model.previewing() {
            self.card(rect(425., 247., 590., 406.), "命中行", true);
            self.paragraph(
                rect(453., 328., 532., 204.),
                &self.model.resultsView.fullLine.clone(),
                15.,
                true,
            );
            self.text(
                rect(453., 548., 510., 23.),
                "仅复制上方完整文字，成功后返回桌面。",
                12.,
                400,
                MUTED,
                0,
            );
            self.button(rect(700., 591., 106., 36.), "esc", "取消", false);
            self.button(
                rect(819., 591., 165., 36.),
                "copyLine",
                "复制此行  Ctrl + Enter",
                true,
            );
        } else {
            match self.model.sheet.as_str() {
                "diag" => self.diagnosticPanel(),
                "privacy" => self.privacyPanel(),
                "historyTools" => self.historyPanel(),
                "confirm" => {
                    let (title, action) = match self.model.confirmAction.as_str() {
                        cmd if cmd.contains("\"cmd\":\"continuity\"") => {
                            ("开启本次操作线索", "允许并开启")
                        }
                        "discardNote" => ("放弃备注修改", "放弃修改"),
                        "backupApproved" => ("备份本地历史", "开始备份"),
                        "moveApproved" => ("迁移本地历史", "确认迁移"),
                        cmd if cmd.contains("\"cmd\":\"erase\"") => ("永久删除记录", "永久删除"),
                        _ => ("请确认", "确认"),
                    };
                    if self.model.previousSheet == "historyTools"
                        && self.model.confirmAction != "discardNote"
                    {
                        self.card(rect(415., 291., 610., 318.), title, true);
                        self.paragraph(
                            rect(442., 357., 556., 176.),
                            &self.model.confirmation.clone(),
                            14.,
                            true,
                        );
                        self.button(rect(766., 544., 105., 37.), "cancel", "取消", false);
                        self.button(rect(883., 544., 105., 37.), "confirm", action, true);
                        return;
                    }
                    self.card(rect(460., 307., 520., 286.), title, true);
                    self.paragraph(
                        rect(487., 380., 466., 120.),
                        &self.model.confirmation.clone(),
                        14.,
                        true,
                    );
                    self.button(rect(731., 527., 105., 37.), "cancel", "取消", false);
                    self.button(rect(848., 527., 105., 37.), "confirm", action, true);
                }
                "text" => {
                    self.widget("text");
                    self.paragraph(
                        rect(533., 307., 374., 277.),
                        &self.model.ocrText.clone(),
                        14.,
                        true,
                    );
                }
                _ => {}
            }
        }
    }

    // Run Gaussian blur on a quarter-size GPU surface. No staging texture
    // or CPU image transfer is needed by the transition.
    fn blur(&self) {
        let s = &self.surface;
        let dc = self.dc();
        let (sw, sh) = ((s.width / 4).max(1) as u32, (s.height / 4).max(1) as u32);
        let buffer = s.buffer.as_ref().unwrap();
        unsafe {
            dc.EndDraw(None, None).unwrap();
            let small = s.bitmap(&s.texture(sw, sh, false).unwrap(), true).unwrap();
            dc.SetTransform(&Mat::identity());
            dc.SetTarget(&small);
            dc.BeginDraw();
            let dest = rect(0., 0., sw as f32, sh as f32);
            dc.DrawBitmap(
                buffer,
                Some(&dest),
                1.,
                D2D1_INTERPOLATION_MODE_LINEAR,
                None,
                None,
            );
            dc.EndDraw(None, None).unwrap();
            let effect = dc.CreateEffect(&CLSID_D2D1GaussianBlur).unwrap();
            effect.SetInput(0, &small, true);
            effect
                .SetValue(
                    D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32,
                    D2D1_PROPERTY_TYPE_FLOAT,
                    &(4.25 * s.scale).to_ne_bytes(),
                )
                .unwrap();
            effect
                .SetValue(
                    D2D1_GAUSSIANBLUR_PROP_BORDER_MODE.0 as u32,
                    D2D1_PROPERTY_TYPE_ENUM,
                    &D2D1_BORDER_MODE_HARD.0.to_ne_bytes(),
                )
                .unwrap();
            dc.SetTarget(buffer);
            dc.BeginDraw();
            dc.SetTransform(&Mat::scale(
                s.width as f32 / sw as f32,
                s.height as f32 / sh as f32,
            ));
            dc.DrawImage(
                &effect.GetOutput().unwrap(),
                None,
                None,
                D2D1_INTERPOLATION_MODE_LINEAR,
                D2D1_COMPOSITE_MODE_SOURCE_OVER,
            );
            dc.SetTransform(&s.base);
        }
    }

    fn tipLabel(id: &str) -> Option<&'static str> {
        Some(match id {
            "about/badge" => "关于 LifeOS 与版本更新",
            "ask/toggle" => "Ask LifeOS · Ctrl + J",
            "ask/track" => "查找时自动定位时间与屏幕，拖动时间轴可接管",
            "ask/trackResume" => "继续跟随当前查找或回放",
            "ask/replay" => "在本机按查找顺序回看，不请求模型",
            "ask/trackReturn" => "返回跟随前的屏幕与时刻",
            "ask/region" => "拖动框选画面中的一处细节",
            "ask/history" => "对话与跟进",
            "ask/new" => "新对话",
            "ask/help" => "检索与隐私",
            "ask/attach" => "添加画面、文字或工作回顾",
            "ask/detach" => "移除附件",
            "ask/scope" => "历史检索范围",
            "ask/stop" => "停止生成",
            "ask/copy" => "复制回答与时间",
            "ask/retry" => "从这里重新提问，保留原对话",
            "ask/edit" => "编辑问题并创建分支",
            "ask/context" => "查看接收速度、输出量和上下文用量",
            "ask/latest" => "返回最新消息",
            "ask/steer" => "补充当前问题 · Enter",
            "ask/queue" => "回答完成后继续 · Ctrl + Enter",
            "ask/send" => "发送问题 · Enter　换行 · Shift + Enter",
            "status" => "回溯期间暂停记录，返回桌面后继续",
            "screens" => "切换显示器 · Tab",
            "more" => "更多操作",
            "closeView" => "返回桌面 · Esc",
            "previous" => "上一段 · ←",
            "play" => "播放回溯 · 空格",
            "next" => "下一段 · →",
            "speed" => "每秒回放的历史时间",
            "when" => "跳转时间",
            "star" => "收藏此刻 · F",
            "fit" => "放大画面 · 双击",
            "out" => "缩小时间轴",
            "scale" => "时间轴可见跨度",
            "in" => "放大时间轴",
            _ => return None,
        })
    }

    fn tooltip(&mut self) {
        let hover = &self.surface.hover;
        let lookup = hover
            .strip_prefix("ask/at/")
            .and_then(|s| s.split_once('/'))
            .map(|(_, key)| format!("ask/{key}"));
        let key = lookup.as_deref().unwrap_or(hover);
        let m = &self.model;
        let reference = key.strip_prefix("ask/ref").and_then(|n| {
            let index = n.parse::<usize>().ok()?;
            let t = if let Some(rest) = hover.strip_prefix("ask/at/") {
                m.chatTurn(rest.split_once('/')?.0.parse().ok()?)?
            } else {
                m.turn()?
            };
            let source = t.refs.get(index)?;
            let screen = if source.lane == 0 { "主屏" } else { "副屏" };
            Some(format!(
                "{}  ·  {screen}    {}  {}    点击回看",
                index + 1,
                dayLabel(source.t),
                clockLabel(source.t, true)
            ))
        });
        let label = reference.as_deref().or_else(|| Self::tipLabel(key));
        if m.sheet != "-"
            || m.player.large
            || !m.pointer.pressed.is_empty()
            || label.is_none()
            || (!m.ask.chatPop.is_empty() && hover.starts_with("ask/"))
        {
            if !self.surface.tipId.is_empty() {
                self.surface.tipId.clear();
                unsafe {
                    let _ = KillTimer(Some(self.surface.windowOwner), 141);
                }
            }
            return;
        }
        if hover != &self.surface.tipId {
            self.surface.tipId = hover.clone();
            self.surface.tipDue = ms() + 430.;
            unsafe {
                SetTimer(Some(self.surface.windowOwner), 141, 460, None);
            }
            return;
        }
        if ms() < self.surface.tipDue {
            return;
        }
        // Repeated citations and their card share an action id. Anchor the
        // tooltip to the specific inline number under the pointer.
        let (px, py) = self.surface.hoverPoint;
        let Some(hit) = self.surface.hits.iter().rev().find(|hit| {
            hit.id == *hover
                && (reference.is_none()
                    || (hit.r.right - hit.r.left < 40.
                        && (hit.r.left..hit.r.right).contains(&px)
                        && (hit.r.top..hit.r.bottom).contains(&py)))
        }) else {
            return;
        };
        let label = match hover.as_str() {
            "ask/attach" if !m.cfg.historyTools => "添加截图",
            "ask/attach" if !m.cfg.visionEnabled => "添加附近文字或工作回顾",
            "ask/stop" if m.ask.chatState == "confirm" => "取消发送",
            "ask/detach" if !m.ask.chatImage => "移除所选范围",
            "ask/send"
                if m.ask
                    .chatDraft
                    .trim_matches([' ', '\r', '\n', '\t'])
                    .is_empty() =>
            {
                "请先输入问题"
            }
            "status" if !m.prefs.error.is_empty() => m.prefs.error.as_str(),
            "status" if m.prefs.restored => {
                "核对副本中。恢复录制或应用保留设置会按规则清理过期记录"
            }
            "status" if m.prefs.paused => "已暂停记录",
            "status" if m.prefs.privacyBlocked => crate::privacy::BLOCKED,
            "star" if m.starred() => "取消收藏 · F",
            "play" if m.player.playing => "暂停回溯 · 空格",
            _ => label.unwrap(),
        };
        let w = (self.measure(label, 12., 500) + 24.).min(540.);
        let x = ((hit.r.left + hit.r.right - w) * 0.5)
            .clamp(self.surface.left + 8., W - self.surface.left - 8. - w);
        let dst = rect(
            x,
            if hit.r.top > 85. {
                hit.r.top - 38.
            } else {
                hit.r.bottom + 8.
            },
            w,
            30.,
        );
        self.round(dst, 10., 0x23304af1, 0.);
        self.text(
            dst,
            &self.fitLabel(label, w - 20., 12., 500),
            12.,
            500,
            0xffffffff,
            1,
        );
    }

    fn notice(&mut self) {
        let m = &self.model;
        if m.toast.is_empty() || ms() >= m.expiry {
            return;
        }
        if matches!(m.toast.as_str(), "duplicate" | "reserved" | "saved") {
            let toast = m.toast.clone();
            self.widget(&toast);
            return;
        }
        let t = &m.message;
        let w = (self.measure(t, 13., 400) + 36.).clamp(134., 820.);
        let r = rect(720. - w / 2., 711., w, 39.);
        self.shadow(r, 18.);
        self.round(r, 18., 0x23304af1, 0.);
        self.text(
            r,
            &self.fitLabel(t, w - 26., 13., 450),
            13.,
            450,
            0xffffffff,
            1,
        );
    }

    // Only the main backdrop can reveal the live desktop. The swap chain
    // itself never contains desktop pixels, and video inputs ignore alpha.
    pub fn washOpacity(&self) -> f32 {
        let m = &self.model;
        if !self.surface.alpha
            || m.sheet != "-"
            || m.player.large
            || self.welcoming
            || self.locked
            || self.dialogOpen
            || !m.timeline.timelineReady
            || !m.prefs.error.is_empty()
            || m.prefs.privacyBlocked
        {
            return 1.;
        }
        #[cfg(feature = "acceptance")]
        if !self.testDir.is_empty() && !self.checkTransparency {
            return 1.;
        }
        for (i, d) in self.presenter.displays.iter().enumerate() {
            if (m.player.lane == 2 || m.player.lane == i as i32) && d.front.is_none() {
                return 1.;
            }
        }
        1. - m.prefs.transparency.clamp(0, 35) as f32 * 0.01
    }

    fn sheet(&mut self, name: &str, show: f32) {
        if self.model.modal() && name != "diag" {
            self.blur();
        }
        self.surface.hits.clear();
        let top = self.surface.top;
        let dy = match name {
            "main" | "screens" if !self.model.onSearch() => top,
            "time" => -top,
            _ => 0.,
        };
        let dx = if name == "main" && self.model.statusLeft {
            43.19 - 1078.81
        } else {
            0.
        };
        let anchor = match name {
            "main" if self.model.statusLeft => pt(1078.81, 70.56),
            "main" | "diag" | "privacy" => pt(1350.81, 70.56),
            "screens" => pt(1304.81, 70.56),
            "time" => pt(720., 764.),
            _ => pt(720., 450.),
        };
        let mut z = 0.98 + 0.02 * show.clamp(0., 1.);
        if name == "about" {
            z *= self.aboutZoom();
        } else if name == "mcp" {
            z *= self.assistantZoom();
        }
        let transform =
            Mat::scale_around(z, z, anchor) * Mat::translation(dx, dy) * self.surface.base;
        unsafe {
            self.dc().SetTransform(&transform);
        }
        match name {
            "main" => self.widget("menu"),
            "screens" => self.widget(&format!("screens{}", self.model.player.lane)),
            "help" => {
                self.widget("keys");
                self.button(rect(758., 179., 116., 31.), "tour", "快速体验", false);
            }
            "frameExport" => self.framePanel(),
            "time" => self.calendar(),
            "settings" => self.settings(),
            "about" => self.aboutPanel(),
            "mcp" => self.assistantPanel(),
            "model" => self.modelEditor(),
            "watch" => self.watchPanel(),
            _ => self.dialog(),
        }
        // Keep pointer and keyboard targets aligned throughout the opening.
        let x = dx + anchor.X * (1. - z);
        let y = dy + anchor.Y * (1. - z);
        for hit in &mut self.surface.hits {
            let r = hit.r;
            hit.r = Rect {
                left: r.left * z + x,
                top: r.top * z + y,
                right: r.right * z + x,
                bottom: r.bottom * z + y,
            };
        }
        unsafe {
            self.dc().SetTransform(&self.surface.base);
        }
    }

    fn controls(&mut self) {
        let top = self.surface.top;
        let base = self.surface.base;
        self.surface.offsetY = top;
        unsafe {
            self.dc().SetTransform(&(Mat::translation(0., top) * base));
        }
        self.widget(&format!("head{}", self.model.player.lane));
        self.updateBadge();
        self.askLaunch();
        self.searchReturn();
        self.surface.offsetY = -top;
        unsafe {
            self.dc().SetTransform(&(Mat::translation(0., -top) * base));
        }
        self.widget("controls");
        if self.model.haveFrames() && self.model.ask.chatState != "confirm" {
            self.button(rect(1039., 775., 111., 34.), "frames", "导出画面", false);
        }
        self.widget(if self.model.starred() {
            "marked"
        } else {
            "star"
        });
        self.widget(if self.model.player.playing {
            "pause"
        } else {
            "play"
        });
        self.surface.offsetY = 0.;
        unsafe {
            self.dc().SetTransform(&base);
        }
        if self.model.ask.chatOpen {
            self.askPane();
        }
        self.rail();
    }

    pub fn native(&mut self, show: f32) {
        let opacity = self.washOpacity();
        self.surface.hits.clear();
        let sheet = self.model.sheet.clone();
        unsafe {
            self.dc().BeginDraw();
            self.dc().SetTransform(&self.surface.base);
            self.dc()
                .Clear(Some(&color(if opacity < 1. { 0 } else { 0x101421ff })));
            if !self.model.player.large || sheet != "-" {
                let dest = self.viewport();
                if sheet == "welcome" && self.surface.warm.is_none() {
                    self.surface.warm = Some(self.surface.gradient(true).unwrap());
                }
                let image = if sheet == "welcome" {
                    &self.surface.warm
                } else {
                    &self.surface.wash
                };
                self.dc().DrawBitmap(
                    image.as_ref().unwrap(),
                    Some(&dest),
                    opacity,
                    D2D1_INTERPOLATION_MODE_LINEAR,
                    None,
                    None,
                );
            }
        }
        if self.model.tools.tour != 0 {
            self.tourPage();
        } else if sheet == "welcome" {
            self.widget(if self.model.prefs.wgc {
                "compatible"
            } else {
                "welcome"
            });
            self.button(
                rect(501., 199., 115., 30.),
                "excludeApps",
                &self.exclusionTitle(),
                false,
            );
            self.button(rect(793., 199., 107., 30.), "tour", "快速体验", false);
            self.hit(rect(511., 607., 166., 44.), "cancel", true);
            self.hit(rect(687., 607., 242., 44.), "start", true);
        } else {
            if self.model.onSearch() {
                self.search();
            } else {
                self.monitors();
            }
            if !self.model.onSearch() && !self.model.player.large {
                self.controls();
            }
            if self.model.picker == "range" && self.model.editingSearch() {
                self.searchPeriod();
            }
            if sheet != "-" && !self.model.editingSearch() {
                self.sheet(&sheet, show);
            }
        }
        if !self.model.focus.is_empty()
            && !self.model.focus.starts_with("cfg/field")
            && !self.model.editingMirror()
            && !self.model.editingAssistant()
        {
            for hit in &self.surface.hits {
                if hit.id == self.model.focus {
                    self.round(hit.r, 8., 0x3487fcb0, 1.4);
                }
            }
        }
        self.tooltip();
        self.notice();
        let s = &self.surface;
        unsafe {
            self.dc().EndDraw(None, None).expect("Direct2D draw");
            let chain = s.chain.as_ref().unwrap();
            let dst: ID3D11Texture2D = chain.GetBuffer(0).unwrap();
            s.ctx
                .as_ref()
                .unwrap()
                .CopyResource(&dst, s.frame.as_ref().unwrap());
            let sync = if s.clocked && self.model.player.playing && self.model.player.rate == 60 {
                0
            } else {
                1
            };
            chain
                .Present(sync, DXGI_PRESENT(0))
                .ok()
                .expect("composition present");
        }
        self.presentCount += 1;
    }

    // Explicit test evidence only. The playback loop never reads pixels back.
    #[cfg(feature = "acceptance")]
    pub fn read(&self, flatten: bool) -> Vec<u8> {
        let s = &self.surface;
        let ctx = s.ctx.as_ref().unwrap();
        let t = s.texture(s.width as u32, s.height as u32, true).unwrap();
        let row_bytes = s.width as usize * 4;
        let mut pixels = vec![0; row_bytes * s.height as usize];
        unsafe {
            ctx.CopyResource(&t, s.frame.as_ref().unwrap());
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            ctx.Map(&t, 0, D3D11_MAP_READ, 0, Some(&mut map)).unwrap();
            for (i, row) in pixels.chunks_exact_mut(row_bytes).enumerate() {
                std::ptr::copy_nonoverlapping(
                    map.pData.cast::<u8>().add(i * map.RowPitch as usize),
                    row.as_mut_ptr(),
                    row_bytes,
                );
            }
            ctx.Unmap(&t, 0);
        }
        if flatten {
            for alpha in pixels.iter_mut().skip(3).step_by(4) {
                *alpha = 255;
            }
        }
        pixels
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pointer_is_inverse_of_snapped_canvas_on_different_aspect_ratios() {
        let mut surface = Surface::default();
        for (w, h) in [
            (1440, 900),
            (1920, 1080),
            (1080, 1920),
            (1919, 1041),
            (830, 517),
        ] {
            surface.geometry(w, h);
            let m = surface.base;
            assert_eq!((m.M31.fract(), m.M32.fract()), (0., 0.));
            let viewport = surface.viewport();
            assert_eq!((viewport.left, viewport.top), (surface.left, surface.top));
            assert!(viewport.right >= W - 1. && viewport.bottom >= H - 1.);
            for (x, y) in [(0, 0), (w / 2, h / 2), (1, h - 1), (w, h)] {
                let p = surface.point(x, y);
                assert!((p.X * m.M11 + p.Y * m.M21 + m.M31 - x as f32).abs() < 0.001);
                assert!((p.X * m.M12 + p.Y * m.M22 + m.M32 - y as f32).abs() < 0.001);
            }
        }
    }

    #[test]
    fn embedded_layout_loads_complete_paths_hits_and_single_line_labels() {
        let mut surface = Surface::default();
        surface.factory =
            Some(unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).unwrap() });
        surface.readStyles().unwrap();
        assert_eq!(surface.style.len(), 29);
        let mut paths = 0;
        let mut hits = 0;
        let mut labels = 0;
        for shape in surface.style.values().flat_map(|group| group.iter()) {
            match shape.kind {
                'P' => {
                    let path = shape.path.as_ref().unwrap();
                    assert!(unsafe { path.GetSegmentCount() }.unwrap() > 0);
                    paths += 1;
                }
                'H' => {
                    assert!(!shape.id.is_empty());
                    hits += 1;
                }
                'T' => {
                    assert!(!shape.value.contains(['\r', '\n']));
                    labels += 1;
                }
                _ => {}
            }
        }
        assert_eq!((paths, hits, labels), (211, 137, 295));
        assert!(surface.style["controls"]
            .iter()
            .any(|s| s.kind == 'T' && s.id == "scale" && s.value == "30 分钟" && s.weight == 550));
    }
}
