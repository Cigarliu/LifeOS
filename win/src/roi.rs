//! A single in-flight GPU comparison per screen. The full-frame comparison
//! and the tile shader both read back just one word.
use crate::encode::write;
use std::{
    ffi::c_void,
    ptr::null_mut,
    sync::OnceLock,
    time::{Duration, Instant},
};
use windows::{
    core::{s, Interface, Result as WinResult},
    Win32::{
        Graphics::{
            Direct3D::{Fxc::*, D3D11_SRV_DIMENSION_BUFFER},
            Direct3D11::*,
            Dxgi::{Common::*, DXGI_ERROR_WAS_STILL_DRAWING},
        },
        System::Threading::{Sleep, SwitchToThread},
    },
};

type Raw = *mut c_void;
type Result<T> = std::result::Result<T, String>;

fn require(ok: bool, why: &str) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err(why.to_owned())
    }
}

fn check<T>(value: WinResult<T>, name: &str) -> Result<T> {
    value.map_err(|e| format!("{name}: 0x{:08X}", e.code().0))
}

pub(super) fn create<T>(name: &str, f: impl FnOnce(&mut Option<T>) -> WinResult<()>) -> Result<T> {
    let mut out = None;
    check(f(&mut out), name)?;
    out.ok_or_else(|| format!("{name}: missing output"))
}

// One group per 32x32 tile. Each lane checks a pixel in each quadrant.
// Bit 0 proves execution. Bit 1 reports any RGB difference.
const SOURCE: &str = r#"
Texture2D<float4> previousFrame : register(t0);
Texture2D<float4> currentFrame : register(t1);
Buffer<uint> origins : register(t2);
RWStructuredBuffer<uint> result : register(u0);
groupshared uint different;
[numthreads(16,16,1)]
void main(uint3 groupId : SV_GroupID, uint3 localId : SV_GroupThreadID,
          uint lane : SV_GroupIndex) {
    if (lane == 0) different = 0;
    GroupMemoryBarrierWithGroupSync();
    uint index = groupId.x + groupId.y * 1024u;
    uint origin = origins[index];
    uint2 base = uint2(origin & 65535u, origin >> 16) + localId.xy;
    uint w,h;
    currentFrame.GetDimensions(w,h);
    bool changed = false;
    [unroll] for (uint i=0; i<4; ++i) {
        uint2 p = base + uint2((i & 1u) * 16u, (i >> 1) * 16u);
        if (p.x < w && p.y < h) {
            float3 a = previousFrame.Load(int3(p,0)).rgb;
            float3 b = currentFrame.Load(int3(p,0)).rgb;
            changed = changed || any(a != b);
        }
    }
    if (changed) InterlockedOr(different,2u);
    GroupMemoryBarrierWithGroupSync();
    if (lane == 0 && (index == 0 || different != 0))
        InterlockedOr(result[0],different | (index == 0 ? 1u : 0u));
}"#;

unsafe fn compile(source: &str) -> Result<Vec<u8>> {
    let (mut code, mut errors) = (None, None);
    let status = D3DCompile(
        source.as_ptr().cast(),
        source.len(),
        None,
        None,
        None,
        s!("main"),
        s!("cs_5_0"),
        D3DCOMPILE_OPTIMIZATION_LEVEL3,
        0,
        &mut code,
        Some(&mut errors),
    );
    if status.is_err() {
        if let Some(errors) = errors {
            let text = std::slice::from_raw_parts(
                errors.GetBufferPointer().cast(),
                errors.GetBufferSize(),
            );
            return Err(String::from_utf8_lossy(text)
                .trim_end_matches('\0')
                .to_owned());
        }
    }
    check(status, "D3DCompile")?;
    let bytes = code.ok_or("Missing compiled shader")?;
    Ok(std::slice::from_raw_parts(bytes.GetBufferPointer().cast(), bytes.GetBufferSize()).to_vec())
}

pub(super) struct Decision {
    shader: ID3D11ComputeShader,
    output: ID3D11UnorderedAccessView,
    result: ID3D11Buffer,
    pub staging: ID3D11Buffer,
}

impl Decision {
    pub unsafe fn new(d: &ID3D11Device, cache: &OnceLock<Vec<u8>>, source: &str) -> Result<Self> {
        if cache.get().is_none() {
            let _ = cache.set(compile(source)?);
        }
        let code = cache.get().ok_or("Missing shader")?;
        let shader = create("CreateComputeShader", |p| {
            d.CreateComputeShader(code, None, Some(p))
        })?;
        let desc = D3D11_BUFFER_DESC {
            ByteWidth: 4,
            StructureByteStride: 4,
            MiscFlags: D3D11_RESOURCE_MISC_BUFFER_STRUCTURED.0 as u32,
            BindFlags: D3D11_BIND_UNORDERED_ACCESS.0 as u32,
            ..Default::default()
        };
        let result = create("decision buffer", |p| d.CreateBuffer(&desc, None, Some(p)))?;
        let mut view = D3D11_UNORDERED_ACCESS_VIEW_DESC {
            ViewDimension: D3D11_UAV_DIMENSION_BUFFER,
            ..Default::default()
        };
        view.Anonymous.Buffer.NumElements = 1;
        let output = create("decision UAV", |p| {
            d.CreateUnorderedAccessView(&result, Some(&view), Some(p))
        })?;
        let desc = D3D11_BUFFER_DESC {
            ByteWidth: 4,
            Usage: D3D11_USAGE_STAGING,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..Default::default()
        };
        let staging = create("decision readback", |p| {
            d.CreateBuffer(&desc, None, Some(p))
        })?;
        Ok(Self {
            shader,
            output,
            result,
            staging,
        })
    }

    pub unsafe fn submit<const N: usize>(
        &self,
        c: &ID3D11DeviceContext,
        views: [Option<ID3D11ShaderResourceView>; N],
        x: u32,
        y: u32,
    ) {
        c.ClearUnorderedAccessViewUint(&self.output, &[0; 4]);
        c.CSSetShaderResources(0, Some(&views));
        c.CSSetUnorderedAccessViews(0, 1, Some(&Some(self.output.clone())), None);
        c.CSSetShader(&self.shader, None);
        c.Dispatch(x, y, 1);
        c.CSSetShaderResources(0, Some(&[const { None }; N]));
        c.CSSetUnorderedAccessViews(0, 1, Some(&None), None);
        c.CSSetShader(None, None);
        c.CopyResource(&self.staging, &self.result);
    }
}

// D3D11 permits at most 65535 groups along either axis. Pad additional
// rows with origins entirely outside the texture.
fn padded(n: u32) -> u32 {
    if n <= 65535 {
        n
    } else {
        n.div_ceil(1024) * 1024
    }
}

#[derive(Default)]
struct Input {
    texture: Option<ID3D11Texture2D>,
    view: Option<ID3D11ShaderResourceView>,
}

impl Input {
    unsafe fn bind(&mut self, d: &ID3D11Device, raw: Raw, width: u32, height: u32) -> Result<()> {
        let t = ID3D11Texture2D::from_raw_borrowed(&raw).ok_or("missing texture")?;
        if Some(t) == self.texture.as_ref() {
            return Ok(());
        }
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        t.GetDesc(&mut desc);
        require(
            desc.Width == width
                && desc.Height == height
                && desc.ArraySize == 1
                && desc.MipLevels == 1
                && desc.SampleDesc.Count == 1
                && desc.Format == DXGI_FORMAT_B8G8R8A8_UNORM
                && desc.BindFlags & D3D11_BIND_SHADER_RESOURCE.0 as u32 != 0,
            "invalid BGRA8 input",
        )?;
        require(
            check(t.GetDevice(), "texture device")?.as_raw() == d.as_raw(),
            "texture device mismatch",
        )?;
        self.view = Some(create("texture SRV", |p| {
            d.CreateShaderResourceView(t, None, Some(p))
        })?);
        self.texture = Some(t.clone());
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum State {
    Idle,
    Empty,
    Submitted(Instant),
}

struct Comparison {
    width: u32,
    height: u32,
    count: u32,
    previous: Input,
    current: Input,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    gpu: Decision,
    sparse: ID3D11Buffer,
    sparse_view: ID3D11ShaderResourceView,
    full_view: ID3D11ShaderResourceView,
    origins: Vec<u32>,
    selected: Vec<u32>,
    state: State,
}

impl Comparison {
    unsafe fn new(raw: Raw, w: i32, h: i32) -> Result<Self> {
        const INVALID: &str = "invalid device or dimensions";
        require(
            (1..=16384).contains(&w) && (1..=16384).contains(&h),
            INVALID,
        )?;
        let device = ID3D11Device::from_raw_borrowed(&raw)
            .ok_or(INVALID)?
            .clone();
        let context = check(device.GetImmediateContext(), "GetImmediateContext")?;
        static CODE: OnceLock<Vec<u8>> = OnceLock::new();
        let gpu = Decision::new(&device, &CODE, SOURCE)?;
        let (width, height) = (w as u32, h as u32);
        let count = width.div_ceil(32) * height.div_ceil(32);
        let capacity = padded(count) as usize;
        let mut origins = Vec::with_capacity(capacity);
        for y in (0..height).step_by(32) {
            for x in (0..width).step_by(32) {
                origins.push((y << 16) | x);
            }
        }
        origins.resize(capacity, u32::MAX);
        let mut desc = D3D11_BUFFER_DESC {
            ByteWidth: padded(count) * 4,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            Usage: D3D11_USAGE_IMMUTABLE,
            ..Default::default()
        };
        let data = D3D11_SUBRESOURCE_DATA {
            pSysMem: origins.as_ptr().cast(),
            ..Default::default()
        };
        let full = create("full tile list", |p| {
            device.CreateBuffer(&desc, Some(&data), Some(p))
        })?;
        desc.Usage = D3D11_USAGE_DYNAMIC;
        desc.CPUAccessFlags = D3D11_CPU_ACCESS_WRITE.0 as u32;
        let sparse = create("sparse tile list", |p| {
            device.CreateBuffer(&desc, None, Some(p))
        })?;
        let mut view = D3D11_SHADER_RESOURCE_VIEW_DESC {
            Format: DXGI_FORMAT_R32_UINT,
            ViewDimension: D3D11_SRV_DIMENSION_BUFFER,
            ..Default::default()
        };
        view.Anonymous.Buffer.Anonymous2.NumElements = padded(count);
        let full_view = create("full tile SRV", |p| {
            device.CreateShaderResourceView(&full, Some(&view), Some(p))
        })?;
        let sparse_view = create("sparse tile SRV", |p| {
            device.CreateShaderResourceView(&sparse, Some(&view), Some(p))
        })?;
        Ok(Self {
            width,
            height,
            count,
            previous: Input::default(),
            current: Input::default(),
            device,
            context,
            gpu,
            sparse,
            sparse_view,
            full_view,
            origins,
            selected: Vec::with_capacity(capacity),
            state: State::Idle,
        })
    }

    unsafe fn submit(&mut self, a: Raw, b: Raw, mask: Option<&[u8]>) -> Result<()> {
        require(
            matches!(self.state, State::Idle),
            "previous decision still in flight",
        )?;
        require(
            mask.is_none_or(|m| m.len() == self.count as usize),
            "invalid tile mask size",
        )?;
        self.previous
            .bind(&self.device, a, self.width, self.height)?;
        self.current
            .bind(&self.device, b, self.width, self.height)?;
        let mut n = self.count;
        let view = if let Some(mask) = mask {
            self.selected.clear();
            self.selected.extend(
                mask.iter()
                    .zip(&self.origins)
                    .filter_map(|(&bit, &origin)| (bit != 0).then_some(origin)),
            );
            n = self.selected.len() as u32;
            if n == 0 {
                self.state = State::Empty;
                return Ok(());
            }
            self.selected.resize(padded(n) as usize, u32::MAX);
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            check(
                self.context
                    .Map(&self.sparse, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut map)),
                "tile upload",
            )?;
            std::ptr::copy_nonoverlapping(
                self.selected.as_ptr(),
                map.pData.cast(),
                self.selected.len(),
            );
            self.context.Unmap(&self.sparse, 0);
            &self.sparse_view
        } else {
            &self.full_view
        };
        let (x, y) = if n <= 65535 {
            (n, 1)
        } else {
            (1024, padded(n) / 1024)
        };
        self.gpu.submit(
            &self.context,
            [
                self.previous.view.clone(),
                self.current.view.clone(),
                Some(view.clone()),
            ],
            x,
            y,
        );
        // Queue the copy even if neither output presents another frame.
        self.context.Flush();
        self.state = State::Submitted(Instant::now() + Duration::from_secs(2));
        Ok(())
    }

    unsafe fn poll(&mut self, wait: bool) -> Result<i32> {
        let deadline = match self.state {
            State::Idle => return Err("no submitted decision".into()),
            State::Empty => {
                self.state = State::Idle;
                return Ok(1);
            }
            State::Submitted(deadline) => deadline,
        };
        let mut map = D3D11_MAPPED_SUBRESOURCE::default();
        let mut attempts = 0;
        loop {
            let status = self.context.Map(
                &self.gpu.staging,
                0,
                D3D11_MAP_READ,
                D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32,
                Some(&mut map),
            );
            match status {
                Err(e) if e.code() == DXGI_ERROR_WAS_STILL_DRAWING => {
                    require(Instant::now() < deadline, "decision timeout")?;
                    if !wait {
                        return Ok(0);
                    }
                    if attempts < 64 {
                        let _ = SwitchToThread();
                    } else {
                        Sleep(1);
                    }
                    attempts += 1;
                }
                result => {
                    check(result, "decision map")?;
                    break;
                }
            }
        }
        let value = if map.pData.is_null() {
            0
        } else {
            map.pData.cast::<u32>().read_unaligned()
        };
        self.context.Unmap(&self.gpu.staging, 0);
        self.state = State::Idle;
        match value {
            1 => Ok(1),
            3 => Ok(2),
            _ => Err("invalid GPU decision marker".into()),
        }
    }
}

unsafe fn call<T>(err: *mut u8, cap: i32, failure: T, run: impl FnOnce() -> Result<T>) -> T {
    let reason = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)) {
        Ok(Ok(value)) => return value,
        Ok(Err(reason)) => reason,
        Err(_) => "unexpected native exception".into(),
    };
    write(err, cap, &format!("ROI: {reason}"));
    failure
}

/// # Safety
/// Supply a live D3D11 device and a writable error buffer of `cap` bytes.
#[no_mangle]
pub unsafe extern "C" fn roi_open(dev: Raw, w: i32, h: i32, err: *mut u8, cap: i32) -> Raw {
    call(err, cap, null_mut(), || {
        Ok(Box::into_raw(Box::new(Comparison::new(dev, w, h)?)).cast())
    })
}

/// # Safety
/// Use an exclusive live comparison and textures from its device. The optional
/// mask must hold `len` readable bytes. Reserve `cap` bytes for errors.
#[no_mangle]
pub unsafe extern "C" fn roi_submit(
    r: Raw,
    a: Raw,
    b: Raw,
    mask: *const u8,
    len: i32,
    err: *mut u8,
    cap: i32,
) -> i32 {
    call(err, cap, -1, || {
        let r = r.cast::<Comparison>().as_mut().ok_or("null comparison")?;
        let tiles = if mask.is_null() {
            None
        } else {
            require(len == r.count as i32, "invalid tile mask size")?;
            Some(std::slice::from_raw_parts(mask, len as usize))
        };
        r.submit(a, b, tiles)?;
        Ok(1)
    })
}

/// # Safety
/// Use an exclusive live comparison and a writable error buffer of `cap` bytes.
#[no_mangle]
pub unsafe extern "C" fn roi_poll(r: Raw, wait: i32, err: *mut u8, cap: i32) -> i32 {
    call(err, cap, -1, || {
        r.cast::<Comparison>()
            .as_mut()
            .ok_or("null comparison")?
            .poll(wait != 0)
    })
}

/// # Safety
/// Release a non-null result of [`roi_open`] exactly once.
#[no_mangle]
pub unsafe extern "C" fn roi_close(r: Raw) {
    if !r.is_null() {
        drop(Box::from_raw(r.cast::<Comparison>()));
    }
}

/// # Safety
/// Supply a live D3D11 device and a writable error buffer of `cap` bytes.
#[no_mangle]
pub unsafe extern "C" fn roi_test(dev: Raw, err: *mut u8, cap: i32) -> i32 {
    call(err, cap, -1, || {
        // Odd dimensions exercise both partial edge tiles, including a
        // one-level change in a single channel at the final pixel.
        const W: usize = 67;
        const H: usize = 35;
        const N: usize = W * H * 4;
        let mut r = Comparison::new(dev, W as i32, H as i32)?;
        let desc = D3D11_TEXTURE2D_DESC {
            Width: W as u32,
            Height: H as u32,
            MipLevels: 1,
            ArraySize: 1,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            ..Default::default()
        };
        let a = create("test frame A", |p| {
            r.device.CreateTexture2D(&desc, None, Some(p))
        })?;
        let b = create("test frame B", |p| {
            r.device.CreateTexture2D(&desc, None, Some(p))
        })?;
        let mut pixels = vec![0u8; N];
        let mut mask = [0u8; 6];
        r.context
            .UpdateSubresource(&a, 0, None, pixels.as_ptr().cast(), (W * 4) as u32, 0);
        let mut verify =
            |pixels: &[u8], mask: Option<&[u8]>, expected: i32, what: &str| -> Result<()> {
                r.context
                    .UpdateSubresource(&b, 0, None, pixels.as_ptr().cast(), (W * 4) as u32, 0);
                r.submit(a.as_raw(), b.as_raw(), mask)?;
                let status = r.poll(false)?;
                require(
                    (if status == 0 { r.poll(true)? } else { status }) == expected,
                    what,
                )
            };
        verify(&pixels, None, 1, "identical frames")?;
        pixels[N - 1] = 255;
        verify(&pixels, None, 1, "alpha ignored")?;
        pixels[N - 3] = 1;
        verify(&pixels, None, 2, "single green at image edge")?;
        verify(&pixels, Some(&mask), 1, "empty mask")?;
        mask[0] = 1;
        verify(&pixels, Some(&mask), 1, "unselected tile must be ignored")?;
        mask[5] = 1;
        verify(&pixels, Some(&mask), 2, "sparse bottom right")?;
        mask[5] = 0;
        verify(&pixels, Some(&mask), 1, "previous mask leaked")?;
        pixels[N - 3] = 0;
        pixels[4 * (31 * W + 63) + 2] = 1;
        verify(&pixels, Some(&mask), 1, "unselected second tile")?;
        mask[1] = 1;
        verify(
            &pixels,
            Some(&mask),
            2,
            "lower right quadrant of second tile",
        )?;
        mask.fill(1);
        verify(&pixels, Some(&mask), 2, "all tiles")?;
        pixels[4 * (31 * W + 63) + 2] = 0;
        verify(&pixels, Some(&mask), 1, "alpha only in all tiles")?;
        pixels[0] = 1;
        verify(&pixels, None, 2, "single blue at origin")?;

        // Both screens must submit before either decision is consumed.
        let mut other = Comparison::new(dev, W as i32, H as i32)?;
        mask.fill(0);
        mask[5] = 1;
        let mut scratch = [0u8; 128];
        let (a_raw, b_raw) = (a.as_raw(), b.as_raw());
        require(
            roi_submit(
                std::ptr::from_mut(&mut r).cast(),
                a_raw,
                b_raw,
                mask.as_ptr(),
                5,
                scratch.as_mut_ptr(),
                128,
            ) == -1,
            "short mask accepted",
        )?;
        r.submit(a_raw, b_raw, Some(&mask))?;
        mask[0] = 255;
        other.submit(a_raw, b_raw, Some(&mask))?;
        require(
            roi_submit(
                std::ptr::from_mut(&mut r).cast(),
                a_raw,
                b_raw,
                std::ptr::null(),
                0,
                scratch.as_mut_ptr(),
                128,
            ) == -1,
            "in-flight decision overwritten",
        )?;
        require(
            other.poll(true)? == 2 && r.poll(true)? == 1,
            "cross-monitor decision leak",
        )?;
        require(
            roi_poll(
                std::ptr::from_mut(&mut r).cast(),
                0,
                scratch.as_mut_ptr(),
                128,
            ) == -1,
            "stale decision reused",
        )?;
        Ok(1)
    })
}
