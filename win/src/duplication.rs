//! Desktop Duplication. Each display owns its output, immediate context and
//! metadata buffers. No CPU readback is needed to decide whether to copy.
use crate::desktop::{metadata_missing, require, step, CaptureError, Result};
use std::mem::size_of;
use windows::{
    core::{Interface, Result as WinResult},
    Win32::{
        Foundation::RECT,
        Graphics::{
            Direct3D11::{
                ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11_TEXTURE2D_DESC,
            },
            Dxgi::{Common::*, *},
            Gdi::HMONITOR,
        },
        System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency},
    },
};

#[derive(Default)]
pub(super) struct Metrics {
    pub frames: u64,
    pub copies: u64,
    pub rects: u64,
    moves: u64,
    coalesced: u64,
    pointer: u64,
    pub missing: u64,
    timeouts: u64,
    accumulated: u64,
    pub age: u64,
    pub interval: u64,
    masked: u64,
    system: u64,
}

fn frequency() -> WinResult<f64> {
    let mut hz = 0;
    unsafe { QueryPerformanceFrequency(&mut hz)? };
    Ok(hz as f64)
}

impl Metrics {
    // Preserve the report schema without depending on field layout.
    pub fn values(&self) -> [u64; 13] {
        [
            self.frames,
            self.copies,
            self.rects,
            self.moves,
            self.coalesced,
            self.pointer,
            self.missing,
            self.timeouts,
            self.accumulated,
            self.age,
            self.interval,
            self.masked,
            self.system,
        ]
    }

    pub fn timestamp(&mut self, seconds: f64) -> WinResult<()> {
        let mut now = 0;
        unsafe { QueryPerformanceCounter(&mut now)? };
        let elapsed = (now as f64 / frequency()? - seconds) * 1000.;
        self.age = if elapsed >= 0. {
            (elapsed + 0.5) as u64 + 1
        } else {
            0
        };
        Ok(())
    }
}

pub(super) unsafe fn duplicate_output(
    device: &ID3D11Device,
    monitor: HMONITOR,
) -> Result<IDXGIOutputDuplication> {
    step("DDA / match monitor and adapter");
    let adapter = device.cast::<IDXGIDevice>()?.GetAdapter()?;
    for index in 0..=u32::MAX {
        let output = match adapter.EnumOutputs(index) {
            Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
            other => other?,
        };
        let desc = output.GetDesc()?;
        if !desc.AttachedToDesktop.as_bool() || desc.Monitor != monitor {
            continue;
        }
        require(
            matches!(
                desc.Rotation,
                DXGI_MODE_ROTATION_IDENTITY | DXGI_MODE_ROTATION_UNSPECIFIED
            ),
            "Rotated display requires WGC",
        )?;
        step("DDA / DuplicateOutput");
        return Ok(output.cast::<IDXGIOutput1>()?.DuplicateOutput(device)?);
    }
    Err("Monitor is on a different adapter".into())
}

// Extend a committed surface (0), copy a new presentation (1), or wait
// until the first real presentation before allowing repeats (2).
const fn frame_action(seeded: bool, presented: bool) -> i32 {
    if presented {
        1
    } else if seeded {
        0
    } else {
        2
    }
}

// A pointer-only update has all three fields clear. Some drivers omit the
// timestamp even when they report accumulated desktop updates. The full
// surface is still usable, but it cannot supply a reliable age.
fn desktop_update(info: &DXGI_OUTDUPL_FRAME_INFO) -> bool {
    info.LastPresentTime != 0 || info.AccumulatedFrames != 0 || info.TotalMetadataBufferSize != 0
}

// The largest valid rectangle is a conservative lower bound. Summing
// overlapping rectangles or bounding disjoint ones can overstate damage.
fn damage_floor(boxes: &[RECT], w: u32, h: u32) -> u32 {
    if w == 0 || h == 0 {
        return 0;
    }
    let mut largest = 0;
    for r in boxes {
        if r.left < 0
            || r.top < 0
            || r.right <= r.left
            || r.bottom <= r.top
            || r.right as u32 > w
            || r.bottom as u32 > h
        {
            return 0;
        }
        largest = largest.max((r.right - r.left) as u64 * (r.bottom - r.top) as u64);
    }
    (largest * 1000 / (w as u64 * h as u64)) as u32
}

pub(super) trait Metadata {
    fn moves(&self, bytes: u32, buffer: &mut [DXGI_OUTDUPL_MOVE_RECT]) -> WinResult<u32>;
    fn dirty(&self, bytes: u32, buffer: &mut [RECT]) -> WinResult<u32>;
}

impl Metadata for IDXGIOutputDuplication {
    fn moves(&self, bytes: u32, buffer: &mut [DXGI_OUTDUPL_MOVE_RECT]) -> WinResult<u32> {
        let mut used = 0;
        require_capacity(bytes, buffer)?;
        unsafe { self.GetFrameMoveRects(bytes, buffer.as_mut_ptr(), &mut used)? };
        Ok(used)
    }

    fn dirty(&self, bytes: u32, buffer: &mut [RECT]) -> WinResult<u32> {
        let mut used = 0;
        require_capacity(bytes, buffer)?;
        unsafe { self.GetFrameDirtyRects(bytes, buffer.as_mut_ptr(), &mut used)? };
        Ok(used)
    }
}

fn require_capacity<T>(bytes: u32, buffer: &[T]) -> WinResult<()> {
    if bytes as usize > std::mem::size_of_val(buffer) {
        return Err(DXGI_ERROR_MORE_DATA.into());
    }
    Ok(())
}

#[derive(Default)]
struct Regions {
    moves: Vec<DXGI_OUTDUPL_MOVE_RECT>,
    dirty: Vec<RECT>,
    enabled: bool,
    mask: Option<u64>,
}

// A bit is a possible desktop repaint, not a click or an OCR instruction.
// Bit zero is the top-left 1/8 x 1/8 cell. Use half-open source rectangles.
// Keep the optional pass independent of the existing adaptive bitrate policy.
fn coarse(dirty: &[RECT], moved: &[DXGI_OUTDUPL_MOVE_RECT], w: u32, h: u32) -> Option<u64> {
    if w == 0 || h == 0 || dirty.len().saturating_add(moved.len()) > 256 {
        return None;
    }
    let mut bits = 0u64;
    let span = |a: i32, b: i32, n: u32| {
        if a < 0 || b <= a || b as u32 > n {
            return None;
        }
        Some((a as u64 * 8 / n as u64, (b as u64 * 8 - 1) / n as u64))
    };
    for m in moved {
        let r = m.DestinationRect;
        let source = m.SourcePoint;
        if source.x < 0
            || source.y < 0
            || source.x as i64 + r.right as i64 - r.left as i64 > w as i64
            || source.y as i64 + r.bottom as i64 - r.top as i64 > h as i64
        {
            return None;
        }
    }
    // A move writes its destination. The old source need not have changed.
    for r in dirty.iter().chain(moved.iter().map(|m| &m.DestinationRect)) {
        let (x, end) = span(r.left, r.right, w)?;
        let (y, bottom) = span(r.top, r.bottom, h)?;
        let line = ((1u64 << (end - x + 1)) - 1) << x;
        for row in y..=bottom {
            bits |= line << (8 * row);
        }
    }
    (bits != 0).then_some(bits)
}

impl Regions {
    // A missing or malformed metadata record cannot invalidate a complete
    // desktop image. Access loss, however, invalidates the duplication itself.
    fn read(
        &mut self,
        api: &impl Metadata,
        info: &DXGI_OUTDUPL_FRAME_INFO,
        stats: &mut Metrics,
        w: u32,
        h: u32,
    ) -> WinResult<u32> {
        self.mask = None;
        let result = self.collect(api, info, stats, w, h);
        // Retain ordinary scratch space, even on failure, but never pin
        // multi-MiB vectors after an unusually large desktop change.
        if self.moves.capacity() * size_of::<DXGI_OUTDUPL_MOVE_RECT>() > 65_536 {
            self.moves = Vec::new();
        }
        if self.dirty.capacity() * size_of::<RECT>() > 65_536 {
            self.dirty = Vec::new();
        }
        match result {
            Ok(Some(damage)) => Ok(damage),
            Err(error) if !metadata_missing(&error) => Err(error),
            _ => {
                stats.missing += 1;
                Ok(0)
            }
        }
    }

    fn collect(
        &mut self,
        api: &impl Metadata,
        info: &DXGI_OUTDUPL_FRAME_INFO,
        stats: &mut Metrics,
        w: u32,
        h: u32,
    ) -> WinResult<Option<u32>> {
        let size = info.TotalMetadataBufferSize;
        if !(1..=4 * 1024 * 1024).contains(&size) {
            return Ok(None);
        }
        const MOVE: u32 = size_of::<DXGI_OUTDUPL_MOVE_RECT>() as u32;
        const BOX: u32 = size_of::<RECT>() as u32;
        // The driver writes at most the supplied byte count. Keep ordinary
        // buffers initialized across samples with alternating region counts.
        let moves = size.div_ceil(MOVE) as usize;
        if self.moves.len() < moves {
            self.moves.resize(moves, Default::default());
        }
        let m = api.moves(size, &mut self.moves)?;
        if m > size || m % MOVE != 0 {
            return Ok(None);
        }
        stats.moves += (m / MOVE) as u64;
        let remaining = size - m;
        let exact = !info.RectsCoalesced.as_bool() && !info.ProtectedContentMaskedOut.as_bool();
        let moved = &self.moves[..(m / MOVE) as usize];
        if remaining == 0 {
            if self.enabled && exact {
                self.mask = coarse(&[], moved, w, h);
            }
            return Ok(Some(0));
        }
        let boxes = remaining.div_ceil(BOX) as usize;
        if self.dirty.len() < boxes {
            self.dirty.resize(boxes, RECT::default());
        }
        let n = api.dirty(remaining, &mut self.dirty)?;
        if n > remaining || n % BOX != 0 || (n == 0 && m == 0) {
            return Ok(None);
        }
        let count = (n / BOX) as usize;
        stats.rects += count as u64;
        if self.enabled && exact && n == remaining {
            self.mask = coarse(&self.dirty[..count], moved, w, h);
        }
        Ok(Some(if exact {
            damage_floor(&self.dirty[..count], w, h)
        } else {
            0
        }))
    }
}

// QA substitutes just this provider. The bind/take/drop and D3D code paths
// are shared, including ownership across pointer-only and failed frames.
pub(super) trait Output: Metadata {
    fn describe(&self) -> DXGI_OUTDUPL_DESC;
    fn acquire(
        &self,
        wait: u32,
        info: &mut DXGI_OUTDUPL_FRAME_INFO,
    ) -> WinResult<Option<IDXGIResource>>;
    fn release(&self) -> WinResult<()>;
}

impl Output for IDXGIOutputDuplication {
    fn describe(&self) -> DXGI_OUTDUPL_DESC {
        unsafe { self.GetDesc() }
    }
    fn acquire(
        &self,
        wait: u32,
        info: &mut DXGI_OUTDUPL_FRAME_INFO,
    ) -> WinResult<Option<IDXGIResource>> {
        let mut resource = None;
        unsafe { self.AcquireNextFrame(wait, info, &mut resource)? };
        Ok(resource)
    }
    fn release(&self) -> WinResult<()> {
        unsafe { self.ReleaseFrame() }
    }
}

pub(super) struct DdaSession<A: Output = IDXGIOutputDuplication> {
    api: A,
    context: ID3D11DeviceContext,
    device: ID3D11Device,
    regions: Regions,
    held: bool,
    seeded: bool,
    damage: u32,
    width: u32,
    height: u32,
}

impl<A: Output> Drop for DdaSession<A> {
    fn drop(&mut self) {
        if self.held {
            let _ = self.api.release();
        }
    }
}

fn validate(
    which: &str,
    w: u32,
    h: u32,
    format: DXGI_FORMAT,
    width: u32,
    height: u32,
) -> Result<()> {
    let expected = DXGI_FORMAT_B8G8R8A8_UNORM;
    if w == width && h == height && format == expected {
        return Ok(());
    }
    Err(CaptureError::Detail(format!(
        "{which} {w}x{h} DXGI {}, expected {width}x{height} DXGI {}",
        format.0 as u32, expected.0 as u32
    )))
}

impl<A: Output> DdaSession<A> {
    pub fn bind(
        api: A,
        device: &ID3D11Device,
        w: i32,
        h: i32,
        dims: &mut [i32; 2],
        stats: &mut Metrics,
    ) -> Result<Self> {
        step("DDA / bind output");
        require(w > 0 && h > 0, "Invalid DDA binding")?;
        let (width, height) = (w as u32, h as u32);
        let desc = api.describe();
        let mode = desc.ModeDesc;
        validate(
            "Output",
            mode.Width,
            mode.Height,
            mode.Format,
            width,
            height,
        )?;
        let context = unsafe { device.GetImmediateContext() }
            .map_err(|_| CaptureError::from("Missing D3D11 context"))?;
        stats.system = desc.DesktopImageInSystemMemory.as_bool() as u64;
        *dims = [w, h];
        Ok(Self {
            api,
            context,
            device: device.clone(),
            regions: Regions::default(),
            held: false,
            seeded: false,
            damage: 0,
            width,
            height,
        })
    }

    pub fn track_regions(&mut self, enabled: bool) {
        self.regions.enabled = enabled;
        self.regions.mask = None;
    }

    pub fn region_mask(&self) -> Option<u64> {
        self.regions.mask
    }

    pub fn damage(&self) -> u32 {
        self.damage
    }

    pub fn take(&mut self, target: Option<&ID3D11Texture2D>, stats: &mut Metrics) -> Result<i32> {
        self.damage = 0;
        self.regions.mask = None;
        stats.age = 0;
        let result = self.acquire(target, stats).and_then(|action| {
            // CopyResource cannot report a device reset. Check the owning
            // adapter even on timeout, before allowing an old image to extend.
            step("DDA / GetDeviceRemovedReason");
            unsafe { self.device.GetDeviceRemovedReason()? };
            Ok(action)
        });
        if result.is_err() {
            self.seeded = false;
            self.damage = 0;
            self.regions.mask = None;
        }
        result
    }

    fn acquire(&mut self, target: Option<&ID3D11Texture2D>, stats: &mut Metrics) -> Result<i32> {
        // Retain ownership until the next sample. Texture references are
        // local to this call, so none survive ReleaseFrame.
        if self.held {
            step("DDA / ReleaseFrame");
            self.held = false;
            self.api.release()?;
        }
        step("DDA / AcquireNextFrame");
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let raw = match self
            .api
            .acquire(if self.seeded { 0 } else { 32 }, &mut info)
        {
            Err(error) if error.code() == DXGI_ERROR_WAIT_TIMEOUT => {
                stats.timeouts += 1;
                return Ok(frame_action(self.seeded, false));
            }
            result => result?,
        };
        self.held = true;
        stats.frames += 1;
        if !desktop_update(&info) {
            require(
                info.LastMouseUpdateTime != 0,
                "DDA update has no desktop or pointer data",
            )?;
            stats.pointer += 1;
            return Ok(frame_action(self.seeded, false));
        }
        stats.accumulated += info.AccumulatedFrames as u64;
        stats.coalesced += info.RectsCoalesced.as_bool() as u64;
        stats.masked += info.ProtectedContentMaskedOut.as_bool() as u64;
        step("DDA / update metadata");
        let damage = self
            .regions
            .read(&self.api, &info, stats, self.width, self.height)?;
        if self.seeded {
            self.damage = damage;
        } else {
            self.regions.mask = None;
        }
        step("DDA / validate surface");
        let (Some(raw), Some(target)) = (raw, target) else {
            return Err("Missing DDA texture".into());
        };
        let frame: ID3D11Texture2D = raw.cast()?;
        require(&frame != target, "DDA source aliases destination")?;
        for (which, texture) in [("Source", &frame), ("Destination", target)] {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            unsafe { texture.GetDesc(&mut desc) };
            validate(
                which,
                desc.Width,
                desc.Height,
                desc.Format,
                self.width,
                self.height,
            )?;
            require(
                desc.MipLevels == 1
                    && desc.ArraySize == 1
                    && desc.SampleDesc.Count == 1
                    && unsafe { texture.GetDevice()? } == self.device,
                "Incompatible DDA texture or device",
            )?;
        }
        if info.LastPresentTime > 0 {
            stats.timestamp(info.LastPresentTime as f64 / frequency()?)?;
        }
        step("DDA / CopyResource");
        unsafe { self.context.CopyResource(target, &frame) };
        stats.copies += 1;
        self.seeded = true;
        Ok(frame_action(self.seeded, true))
    }
}

#[cfg(any(test, feature = "qa"))]
pub mod qa {
    use super::*;
    use std::{
        cell::{Cell, RefCell},
        ffi::c_void,
        rc::Rc,
    };
    use windows::{
        core::{Error, HRESULT},
        Win32::{Foundation::S_OK, Graphics::Direct3D11::*},
    };
    type Raw = *mut c_void;
    const MOVE: u32 = size_of::<DXGI_OUTDUPL_MOVE_RECT>() as u32;
    const BOX: u32 = size_of::<RECT>() as u32;

    #[derive(Default)]
    struct Source {
        moved: u32,
        rect: u32,
        capacity: Cell<u32>,
        code: HRESULT,
    }

    impl Metadata for Source {
        fn moves(&self, _: u32, _: &mut [DXGI_OUTDUPL_MOVE_RECT]) -> WinResult<u32> {
            Ok(self.moved)
        }
        fn dirty(&self, bytes: u32, out: &mut [RECT]) -> WinResult<u32> {
            self.capacity.set(bytes);
            self.code.ok()?;
            if self.rect == BOX && bytes >= BOX {
                out[0] = RECT {
                    left: 0,
                    top: 0,
                    right: 80,
                    bottom: 70,
                };
            }
            Ok(self.rect)
        }
    }

    pub unsafe fn test_dda_policy() -> i32 {
        const _: () = {
            assert!(frame_action(false, false) == 2);
            assert!(frame_action(true, false) == 0);
            assert!(frame_action(false, true) == 1);
            assert!(frame_action(true, true) == 1);
        };
        let a = RECT {
            left: 0,
            top: 0,
            right: 40,
            bottom: 60,
        };
        let b = RECT {
            left: 90,
            top: 90,
            right: 100,
            bottom: 100,
        };
        if damage_floor(&[a, a, b], 100, 100) != 240 {
            return 11;
        }
        if damage_floor(&[a, RECT { right: 101, ..b }], 100, 100) != 0 {
            return 12;
        }
        if damage_floor(&[], 100, 100) != 0 {
            return 13;
        }
        let mut source = Source::default();
        let mut regions = Regions::default();
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let run = |regions: &mut Regions, source: &Source, info: &DXGI_OUTDUPL_FRAME_INFO| {
            let mut stats = Metrics::default();
            let damage = regions.read(source, info, &mut stats, 100, 100);
            (stats, damage)
        };
        macro_rules! read {
            () => {
                run(&mut regions, &source, &info)
            };
        }
        if read!().0.missing != 1 {
            return 1;
        }
        source.rect = 3 * BOX;
        info.TotalMetadataBufferSize = source.rect;
        if read!().0.rects != 3 {
            return 2;
        }
        source.moved = MOVE;
        info.TotalMetadataBufferSize += MOVE;
        let (both, _) = read!();
        if both.moves != 1 || both.rects != 3 || source.capacity.get() != source.rect {
            return 3;
        }
        source.rect += 1;
        if read!().0.missing != 1 {
            return 4;
        }
        source.code = DXGI_ERROR_MORE_DATA;
        if read!().0.missing != 1 {
            return 5;
        }
        source.code = DXGI_ERROR_ACCESS_LOST;
        match read!().1 {
            Ok(_) => return 6,
            Err(e) if e.code() != DXGI_ERROR_ACCESS_LOST => return 7,
            _ => {}
        }
        for code in [
            DXGI_ERROR_DEVICE_REMOVED,
            DXGI_ERROR_DEVICE_RESET,
            DXGI_ERROR_ACCESS_DENIED,
        ] {
            source.code = code;
            if !matches!(read!().1, Err(e) if e.code() == code) {
                return 19;
            }
        }
        source.code = S_OK;
        source.rect = 8192 * BOX;
        info.TotalMetadataBufferSize = MOVE + source.rect;
        let (big, _) = read!();
        if big.moves != 1
            || big.rects != 8192
            || big.missing != 0
            || regions.moves.capacity() != 0
            || regions.dirty.capacity() != 0
        {
            return 8;
        }
        source.code = DXGI_ERROR_MORE_DATA;
        if read!().0.missing != 1 || regions.moves.capacity() != 0 || regions.dirty.capacity() != 0
        {
            return 9;
        }
        source.code = S_OK;
        source.rect = BOX;
        info.TotalMetadataBufferSize = MOVE + BOX;
        if read!().0.rects != 1 || regions.moves.capacity() == 0 || regions.dirty.capacity() == 0 {
            return 10;
        }
        if read!().1.ok() != Some(560) {
            return 14;
        }
        info.RectsCoalesced = true.into();
        if read!().1.ok() != Some(0) {
            return 15;
        }
        info.RectsCoalesced = false.into();
        info.ProtectedContentMaskedOut = true.into();
        if read!().1.ok() != Some(0) {
            return 16;
        }
        info.ProtectedContentMaskedOut = false.into();
        source.code = DXGI_ERROR_MORE_DATA;
        if read!().1.ok() != Some(0) {
            return 17;
        }
        info.TotalMetadataBufferSize = 0;
        if read!().1.ok() != Some(0) {
            return 18;
        }
        0
    }

    struct Events {
        image: RefCell<ID3D11Texture2D>,
        desc: D3D11_TEXTURE2D_DESC,
        code: Cell<HRESULT>,
        pointer: Cell<bool>,
        timestamp: Cell<bool>,
        metadata: Cell<bool>,
        coalesced: Cell<bool>,
        owned: Cell<bool>,
        wait: Cell<u32>,
        releases: Cell<u32>,
    }

    impl Events {
        fn new(image: &ID3D11Texture2D) -> Rc<Self> {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            unsafe { image.GetDesc(&mut desc) };
            Rc::new(Self {
                image: RefCell::new(image.clone()),
                desc,
                code: Cell::new(S_OK),
                pointer: Cell::new(false),
                timestamp: Cell::new(true),
                metadata: Cell::new(true),
                coalesced: Cell::new(true),
                owned: Cell::new(false),
                wait: Cell::new(0),
                releases: Cell::new(0),
            })
        }
    }

    impl Metadata for Rc<Events> {
        fn moves(&self, _: u32, _: &mut [DXGI_OUTDUPL_MOVE_RECT]) -> WinResult<u32> {
            Ok(0)
        }
        fn dirty(&self, bytes: u32, out: &mut [RECT]) -> WinResult<u32> {
            if bytes < BOX {
                return Err(DXGI_ERROR_MORE_DATA.into());
            }
            out[0] = RECT {
                left: 0,
                top: 0,
                right: self.desc.Width as i32,
                bottom: self.desc.Height as i32,
            };
            Ok(BOX)
        }
    }

    impl Output for Rc<Events> {
        fn describe(&self) -> DXGI_OUTDUPL_DESC {
            let mut output = DXGI_OUTDUPL_DESC::default();
            output.ModeDesc.Width = self.desc.Width;
            output.ModeDesc.Height = self.desc.Height;
            output.ModeDesc.Format = self.desc.Format;
            output
        }
        fn acquire(
            &self,
            wait: u32,
            info: &mut DXGI_OUTDUPL_FRAME_INFO,
        ) -> WinResult<Option<IDXGIResource>> {
            if self.owned.get() {
                return Err(DXGI_ERROR_INVALID_CALL.into());
            }
            self.wait.set(wait);
            self.code.get().ok()?;
            self.owned.set(true);
            if self.pointer.get() {
                unsafe { QueryPerformanceCounter(&mut info.LastMouseUpdateTime)? };
            } else {
                if self.timestamp.get() {
                    unsafe { QueryPerformanceCounter(&mut info.LastPresentTime)? };
                }
                info.TotalMetadataBufferSize = if self.metadata.get() { BOX } else { 0 };
                info.AccumulatedFrames = 3;
                info.RectsCoalesced = self.coalesced.get().into();
            }
            Ok(Some(self.image.borrow().cast()?))
        }
        fn release(&self) -> WinResult<()> {
            if !self.owned.replace(false) {
                return Err(DXGI_ERROR_INVALID_CALL.into());
            }
            self.releases.set(self.releases.get() + 1);
            Ok(())
        }
    }

    struct Pixel {
        context: ID3D11DeviceContext,
        staging: ID3D11Texture2D,
    }

    impl Pixel {
        const CORNER: D3D11_BOX = D3D11_BOX {
            left: 0,
            top: 0,
            front: 0,
            right: 1,
            bottom: 1,
            back: 1,
        };
        unsafe fn new(device: &ID3D11Device) -> WinResult<Self> {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: 1,
                Height: 1,
                MipLevels: 1,
                ArraySize: 1,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                Usage: D3D11_USAGE_STAGING,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                ..Default::default()
            };
            let mut staging = None;
            device.CreateTexture2D(&desc, None, Some(&mut staging))?;
            Ok(Self {
                context: device.GetImmediateContext()?,
                staging: staging.ok_or_else(Error::empty)?,
            })
        }
        unsafe fn paint(&self, src: &ID3D11Texture2D, pixel: u32) {
            self.context.UpdateSubresource(
                src,
                0,
                Some(&Self::CORNER),
                (&pixel as *const u32).cast(),
                4,
                0,
            );
        }
        unsafe fn read(&self, dst: &ID3D11Texture2D) -> Result<u32> {
            self.context.CopySubresourceRegion(
                &self.staging,
                0,
                0,
                0,
                0,
                dst,
                0,
                Some(&Self::CORNER),
            );
            let map = crate::encode::read_map(&self.context, &self.staging)
                .map_err(CaptureError::Detail)?;
            let pixel = map.pData.cast::<u32>().read();
            self.context.Unmap(&self.staging, 0);
            Ok(pixel)
        }
    }

    unsafe fn textures(
        device: &ID3D11Device,
        src: &ID3D11Texture2D,
        dst: &ID3D11Texture2D,
    ) -> Result<i32> {
        let events = Events::new(src);
        let pixel = Pixel::new(device)?;
        let mut stats = Metrics::default();
        let mut session = DdaSession::bind(events.clone(), device, 4, 4, &mut [0; 2], &mut stats)?;
        let mut take = |stats: &mut Metrics| session.take(Some(dst), stats);
        events.code.set(DXGI_ERROR_WAIT_TIMEOUT);
        if take(&mut stats)? != 2 || events.wait.get() != 32 {
            return Ok(1);
        }
        events.code.set(S_OK);
        events.pointer.set(true);
        if take(&mut stats)? != 2 || stats.copies != 0 {
            return Ok(2);
        }
        events.pointer.set(false);
        pixel.paint(src, 0x11223344);
        if take(&mut stats)? != 1
            || stats.rects != 1
            || stats.coalesced != 1
            || pixel.read(dst)? != 0x11223344
        {
            return Ok(3);
        }
        pixel.paint(src, 0xaabbccdd);
        events.pointer.set(true);
        if take(&mut stats)? != 0
            || events.wait.get() != 0
            || stats.pointer != 2
            || stats.copies != 1
            || pixel.read(dst)? != 0x11223344
        {
            return Ok(4);
        }
        events.code.set(DXGI_ERROR_WAIT_TIMEOUT);
        if take(&mut stats)? != 0 || stats.timeouts != 2 || events.owned.get() {
            return Ok(5);
        }
        events.code.set(S_OK);
        events.pointer.set(false);
        events.metadata.set(false);
        if take(&mut stats)? != 1
            || stats.missing != 1
            || stats.copies != 2
            || pixel.read(dst)? != 0xaabbccdd
            || stats.accumulated != 6
        {
            return Ok(6);
        }
        events.code.set(DXGI_ERROR_ACCESS_LOST);
        match take(&mut stats) {
            Ok(_) => return Ok(7),
            Err(CaptureError::Windows(code)) if code == DXGI_ERROR_ACCESS_LOST => {}
            _ => return Ok(8),
        }
        if events.owned.get() || events.releases.get() != 4 {
            return Ok(9);
        }
        // An invalidated run cannot extend the previous surface on a
        // timeout. A desktop update with only an accumulation count still
        // supplies complete pixels. Never interpret it as a pointer event.
        events.code.set(DXGI_ERROR_WAIT_TIMEOUT);
        if take(&mut stats)? != 2 || events.wait.get() != 32 {
            return Ok(11);
        }
        events.code.set(S_OK);
        events.timestamp.set(false);
        pixel.paint(src, 0xff817263);
        if take(&mut stats)? != 1
            || stats.age != 0
            || stats.missing != 2
            || pixel.read(dst)? != 0xff817263
        {
            return Ok(12);
        }
        events.metadata.set(true);
        if session.take(Some(src), &mut stats).is_ok() || stats.copies != 3 {
            return Ok(13);
        }
        Ok(0)
    }

    pub unsafe fn test_dda_textures(device: Raw, src: Raw, dst: Raw) -> i32 {
        match (
            ID3D11Device::from_raw_borrowed(&device),
            ID3D11Texture2D::from_raw_borrowed(&src),
            ID3D11Texture2D::from_raw_borrowed(&dst),
        ) {
            (Some(dev), Some(src), Some(dst)) => textures(dev, src, dst).unwrap_or(10),
            _ => 10,
        }
    }

    unsafe fn pair(
        device: &ID3D11Device,
        src: [&ID3D11Texture2D; 2],
        dst: [&ID3D11Texture2D; 2],
        small: &ID3D11Texture2D,
    ) -> Result<i32> {
        let providers = src.map(Events::new);
        let pixel = Pixel::new(device)?;
        for pass in 1..=2 {
            {
                let mut screens = Vec::new();
                let mut stats = [Metrics::default(), Metrics::default()];
                let mut dims = [[0; 2]; 2];
                for i in 0..2 {
                    screens.push(DdaSession::bind(
                        providers[i].clone(),
                        device,
                        1920,
                        1080,
                        &mut dims[i],
                        &mut stats[i],
                    )?);
                    if dims[i] != [1920, 1080] {
                        return Ok(1);
                    }
                    pixel.paint(src[i], 0xff004200 + pass * 2 + i as u32);
                }
                for i in 0..2 {
                    if screens[i].take(Some(dst[i]), &mut stats[i])? != 1
                        || providers[i].wait.get() != 32
                    {
                        return Ok(2);
                    }
                    let s = &stats[i];
                    if (s.frames, s.rects, s.copies) != (1, 1, 1) {
                        return Ok(3);
                    }
                }
                for (i, image) in dst.iter().enumerate() {
                    if pixel.read(image)? != 0xff004200 + pass * 2 + i as u32 {
                        return Ok(4);
                    }
                }
            }
            for p in &providers {
                if Rc::strong_count(p) != 1 || p.owned.get() || p.releases.get() != pass {
                    return Ok(5);
                }
            }
        }
        {
            let mut stats = Metrics::default();
            let mut screen = DdaSession::bind(
                providers[0].clone(),
                device,
                1920,
                1080,
                &mut [0; 2],
                &mut stats,
            )?;
            providers[0].image.replace(small.clone());
            match screen.take(Some(dst[0]), &mut stats) {
                Ok(_) => return Ok(6),
                Err(CaptureError::Detail(s))
                    if s.contains("Source 4x4")
                        && s.contains("expected 1920x1080")
                        && crate::desktop::STEP.get().contains("validate surface")
                        && stats.copies == 0 => {}
                _ => return Ok(7),
            }
            providers[0].image.replace(src[0].clone());
            match screen.take(Some(small), &mut stats) {
                Ok(_) => return Ok(8),
                Err(CaptureError::Detail(s))
                    if s.contains("Destination 4x4") && stats.copies == 0 => {}
                _ => return Ok(9),
            }
        }
        let p = &providers[0];
        if p.owned.get() || p.releases.get() != 4 || Rc::strong_count(p) != 1 {
            return Ok(10);
        }
        Ok(0)
    }

    pub unsafe fn test_dda_pair(device: Raw, src: *const Raw, dst: *const Raw, small: Raw) -> i32 {
        let Some(device) = ID3D11Device::from_raw_borrowed(&device) else {
            return 11;
        };
        let Some(small) = ID3D11Texture2D::from_raw_borrowed(&small) else {
            return 11;
        };
        let (Some(src), Some(dst)) = (
            src.cast::<[Raw; 2]>().as_ref(),
            dst.cast::<[Raw; 2]>().as_ref(),
        ) else {
            return 11;
        };
        let [Some(a), Some(b)] = src
            .each_ref()
            .map(|p| ID3D11Texture2D::from_raw_borrowed(p))
        else {
            return 11;
        };
        let [Some(c), Some(d)] = dst
            .each_ref()
            .map(|p| ID3D11Texture2D::from_raw_borrowed(p))
        else {
            return 11;
        };
        pair(device, [a, b], [c, d], small).unwrap_or(11)
    }

    #[test]
    fn seed_move_dirty_and_access_loss() {
        assert_eq!(unsafe { test_dda_policy() }, 0);
    }

    #[test]
    fn optional_region_grid_half_open_moves_and_limits() {
        let corner = RECT {
            left: 0,
            top: 0,
            right: 10,
            bottom: 10,
        };
        let far = RECT {
            left: 70,
            top: 70,
            right: 80,
            bottom: 80,
        };
        let moving = DXGI_OUTDUPL_MOVE_RECT {
            DestinationRect: far,
            ..Default::default()
        };
        assert_eq!(coarse(&[corner], &[], 80, 80), Some(1));
        assert_eq!(coarse(&[corner], &[moving], 80, 80), Some(1 | (1u64 << 63)));
        assert_eq!(coarse(&[], &[moving], 80, 80), Some(1u64 << 63));
        let mut invalid = moving;
        invalid.SourcePoint.x = 71;
        assert_eq!(coarse(&[corner], &[invalid], 80, 80), None);
        assert_eq!(
            coarse(
                &[RECT {
                    right: 11,
                    bottom: 11,
                    ..corner
                }],
                &[],
                80,
                80
            ),
            Some(0x303)
        );
        assert_eq!(
            coarse(
                &[RECT {
                    right: 81,
                    ..corner
                }],
                &[],
                80,
                80
            ),
            None
        );
        assert_eq!(
            coarse(
                &[RECT {
                    right: 80,
                    bottom: 80,
                    ..corner
                }],
                &[],
                80,
                80
            ),
            Some(u64::MAX)
        );
        assert_eq!(coarse(&[corner; 257], &[], 80, 80), None);
        assert_eq!(coarse(&[corner], &[], 0, 80), None);
        assert_eq!(coarse(&[], &[], 80, 80), None);
    }

    #[test]
    fn optional_hints_never_change_damage_or_reuse_stale_masks() {
        let mut regions = Regions::default();
        let mut source = Source {
            rect: BOX,
            ..Default::default()
        };
        let mut info = DXGI_OUTDUPL_FRAME_INFO {
            TotalMetadataBufferSize: BOX,
            ..Default::default()
        };
        let mut stats = Metrics::default();
        assert_eq!(
            regions.read(&source, &info, &mut stats, 100, 100).unwrap(),
            560
        );
        assert!(regions.mask.is_none());
        regions.enabled = true;
        assert_eq!(
            regions.read(&source, &info, &mut stats, 100, 100).unwrap(),
            560
        );
        assert!(regions.mask.is_some());
        info.RectsCoalesced = true.into();
        assert_eq!(
            regions.read(&source, &info, &mut stats, 100, 100).unwrap(),
            0
        );
        assert!(regions.mask.is_none());
        info.RectsCoalesced = false.into();
        info.ProtectedContentMaskedOut = true.into();
        assert_eq!(
            regions.read(&source, &info, &mut stats, 100, 100).unwrap(),
            0
        );
        assert!(regions.mask.is_none());
        info.ProtectedContentMaskedOut = false.into();
        assert_eq!(
            regions.read(&source, &info, &mut stats, 100, 100).unwrap(),
            560
        );
        assert!(regions.mask.is_some());
        source.code = DXGI_ERROR_MORE_DATA;
        assert_eq!(
            regions.read(&source, &info, &mut stats, 100, 100).unwrap(),
            0
        );
        assert!(regions.mask.is_none());
    }

    #[test]
    fn any_desktop_signal_prevents_pointer_reuse() {
        let mut info = DXGI_OUTDUPL_FRAME_INFO {
            LastMouseUpdateTime: 1,
            ..Default::default()
        };
        assert!(!desktop_update(&info));
        for field in 1..8 {
            info.LastPresentTime = field & 1;
            info.AccumulatedFrames = (field & 2) as u32;
            info.TotalMetadataBufferSize = (field & 4) as u32;
            assert!(desktop_update(&info));
        }
    }

    #[test]
    fn warp_d3d11_copies_and_dual_display_reopen() {
        use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_WARP;
        unsafe {
            let new_device = || {
                let mut device = None;
                D3D11CreateDevice(
                    None,
                    D3D_DRIVER_TYPE_WARP,
                    Default::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    None,
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    None,
                )
                .unwrap();
                device.unwrap()
            };
            let device = new_device();
            let alloc = |width, height| {
                let desc = D3D11_TEXTURE2D_DESC {
                    Width: width,
                    Height: height,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    ..Default::default()
                };
                let mut texture = None;
                device
                    .CreateTexture2D(&desc, None, Some(&mut texture))
                    .unwrap();
                texture.unwrap()
            };
            let small = alloc(4, 4);
            assert_eq!(textures(&device, &small, &alloc(4, 4)).unwrap(), 0);
            // Same WARP surface and synthetic metadata in both arms. The
            // optional mask must not cause a texture copy or survive reuse.
            for enabled in [false, true] {
                let events = Events::new(&small);
                events.coalesced.set(false);
                let dst = alloc(4, 4);
                let mut stats = Metrics::default();
                let mut stream =
                    DdaSession::bind(events.clone(), &device, 4, 4, &mut [0; 2], &mut stats)
                        .unwrap();
                stream.track_regions(enabled);
                assert_eq!(stream.take(Some(&dst), &mut stats).unwrap(), 1);
                assert_eq!(stream.region_mask(), None);
                assert_eq!(stream.take(Some(&dst), &mut stats).unwrap(), 1);
                assert_eq!(stream.region_mask(), enabled.then_some(u64::MAX));
                events.pointer.set(true);
                assert_eq!(stream.take(Some(&dst), &mut stats).unwrap(), 0);
                assert_eq!(stream.region_mask(), None);
                events.pointer.set(false);
                assert_eq!(stream.take(Some(&dst), &mut stats).unwrap(), 1);
                assert_eq!(stream.region_mask(), enabled.then_some(u64::MAX));
                stream.track_regions(false);
                assert_eq!(stream.region_mask(), None);
                assert_eq!((stats.frames, stats.copies, stats.pointer), (4, 3, 1));
            }
            let mut stats = Metrics::default();
            let mut other = DdaSession::bind(
                Events::new(&small),
                &new_device(),
                4,
                4,
                &mut [0; 2],
                &mut stats,
            )
            .unwrap();
            assert!(other.take(Some(&alloc(4, 4)), &mut stats).is_err());
            assert_eq!(stats.copies, 0);
            assert_eq!(
                pair(
                    &device,
                    [&alloc(1920, 1080), &alloc(1920, 1080)],
                    [&alloc(1920, 1080), &alloc(1920, 1080)],
                    &small
                )
                .unwrap(),
                0
            );
        }
    }
}
