//! Query advertised H.264 encoder registrations for this adapter. Registration
//! alone does not prove that a profile can be initialized or is being used.
//! Dynamically load the system Media Foundation DLL: a missing Media Feature
//! Pack must not make the snapshot path unloadable on Windows N editions.
use std::{ffi::c_void, mem::transmute, ptr, sync::Mutex};
use windows::{
    core::{s, w, Interface, GUID, HRESULT},
    Win32::{
        Foundation::{FreeLibrary, HMODULE},
        Graphics::Dxgi::{DXGI_ADAPTER_DESC1, DXGI_ADAPTER_FLAG_SOFTWARE},
        Media::MediaFoundation::{
            IMFActivate, IMFAttributes, MFMediaType_Video, MFVideoFormat_H264, MFSTARTUP_LITE,
            MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_ADAPTER_LUID, MFT_ENUM_FLAG_HARDWARE,
            MFT_ENUM_FLAG_SORTANDFILTER, MFT_REGISTER_TYPE_INFO, MF_VERSION,
        },
        System::{
            Com::CoTaskMemFree,
            LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32},
        },
    },
};

pub(super) fn describe(desc: &DXGI_ADAPTER_DESC1) -> (String, bool) {
    let len = desc
        .Description
        .iter()
        .position(|v| *v == 0)
        .unwrap_or(desc.Description.len());
    let name = String::from_utf16_lossy(&desc.Description[..len]);
    let software = desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0
        || (desc.VendorId, desc.DeviceId) == (0x1414, 0x008c);
    if crate::model::software_adapter(&name, software) {
        return (format!("{name} · 软件设备"), true);
    }
    let luid = ((desc.AdapterLuid.HighPart as u64) << 32) | desc.AdapterLuid.LowPart as u64;

    // Avoid loading MF on each window focus change.
    static CACHE: Mutex<Option<(u64, Option<u32>)>> = Mutex::new(None);
    let result = CACHE.lock().ok().and_then(|mut cache| {
        if let Some((id, count)) = *cache {
            if id == luid {
                return count;
            }
        }
        let count = probe(luid);
        *cache = Some((luid, count));
        count
    });
    let label = match result {
        Some(n) => format!("{name} · H.264 硬编候选 {n}（未启用）"),
        None => format!("{name} · 硬编检测不可用"),
    };
    (label, false)
}

struct Platform(HMODULE);
impl Drop for Platform {
    fn drop(&mut self) {
        unsafe {
            let _ = FreeLibrary(self.0);
        }
    }
}

type Startup = unsafe extern "system" fn(u32, u32) -> HRESULT;
type Shutdown = unsafe extern "system" fn() -> HRESULT;
type CreateAttrs = unsafe extern "system" fn(*mut *mut c_void, u32) -> HRESULT;
type EnumMfts = unsafe extern "system" fn(
    GUID,
    u32,
    *const MFT_REGISTER_TYPE_INFO,
    *const MFT_REGISTER_TYPE_INFO,
    *mut c_void,
    *mut *mut Option<IMFActivate>,
    *mut u32,
) -> HRESULT;

fn probe(luid: u64) -> Option<u32> {
    // Function signatures follow mfapi.h. The DLL outlives every returned COM
    // interface and MFShutdown. Failure of an optional export is non-fatal.
    unsafe {
        let dll =
            Platform(LoadLibraryExW(w!("mfplat.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?);
        let startup: Startup = transmute(GetProcAddress(dll.0, s!("MFStartup"))?);
        let shutdown: Shutdown = transmute(GetProcAddress(dll.0, s!("MFShutdown"))?);
        let create: CreateAttrs = transmute(GetProcAddress(dll.0, s!("MFCreateAttributes"))?);
        let enumerate: EnumMfts = transmute(GetProcAddress(dll.0, s!("MFTEnum2"))?);
        startup(MF_VERSION, MFSTARTUP_LITE).ok().ok()?;
        let count = (|| {
            let mut raw = ptr::null_mut();
            create(&mut raw, 1).ok().ok()?;
            if raw.is_null() {
                return None;
            }
            let attrs = IMFAttributes::from_raw(raw);
            attrs.SetUINT64(&MFT_ENUM_ADAPTER_LUID, luid).ok()?;
            let output = MFT_REGISTER_TYPE_INFO {
                guidMajorType: MFMediaType_Video,
                guidSubtype: MFVideoFormat_H264,
            };
            let mut list = ptr::null_mut();
            let mut count = 0;
            let flags = MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER;
            enumerate(
                MFT_CATEGORY_VIDEO_ENCODER,
                flags.0 as u32,
                ptr::null(),
                &output,
                attrs.as_raw(),
                &mut list,
                &mut count,
            )
            .ok()
            .ok()?;
            if !list.is_null() {
                // MFTEnum2 transfers one reference for each activation object and
                // the CoTaskMem-allocated array. Release both without activation.
                ptr::drop_in_place(ptr::slice_from_raw_parts_mut(list, count as usize));
                CoTaskMemFree(Some(list.cast()));
            }
            Some(count)
        })();
        let _ = shutdown();
        count
    }
}

// Snapshot duplicate detection runs on the same D3D11 device as capture.
// Each 8x8 group visits all pixels in a 32x32 tile, preserving single-character
// edits. Ignore alpha, which can be undefined on the compositor surface.
use super::fail;
use std::{
    sync::OnceLock,
    time::{Duration, Instant},
};
use windows::{
    core::Result as WinResult,
    Win32::Graphics::{
        Direct3D::Fxc::D3DCompile,
        Direct3D11::*,
        Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC},
    },
};

const SHADER: &str = r#"
Texture2D<float4> sourceImage : register(t0);
RWStructuredBuffer<uint> outputTiles : register(u0);
groupshared uint partialHashes[64];
[numthreads(8,8,1)]
void main(uint3 groupID : SV_GroupID, uint3 threadID : SV_GroupThreadID, uint lane : SV_GroupIndex) {
    uint width, height;
    sourceImage.GetDimensions(width, height);
    uint h = 2166136261u;
    uint2 base = groupID.xy * 32u + threadID.xy;
    [unroll] for (uint y = 0; y < 32; y += 8) {
        [unroll] for (uint x = 0; x < 32; x += 8) {
            uint2 p = base + uint2(x,y);
            if (p.x < width && p.y < height) {
                uint3 rgb = (uint3)(sourceImage.Load(int3(p,0)).rgb * 255.0f + 0.5f);
                uint pixel = rgb.x | (rgb.y << 8) | (rgb.z << 16);
                h = (h ^ pixel) * 16777619u;
            }
        }
    }
    partialHashes[lane] = h;
    GroupMemoryBarrierWithGroupSync();
    if (lane == 0u) {
        uint v = 2166136261u;
        [loop] for (uint i = 0; i < 64; ++i) {
            v = (v ^ partialHashes[i]) * 16777619u;
        }
        outputTiles[groupID.y * ((width + 31u) / 32u) + groupID.x] = v;
    }
}
"#;

fn compile() -> WinResult<Vec<u8>> {
    let mut code = None;
    let mut log = None;
    unsafe {
        D3DCompile(
            SHADER.as_ptr().cast(),
            SHADER.len(),
            None,
            None,
            None,
            s!("main"),
            s!("cs_5_0"),
            0,
            0,
            &mut code,
            Some(&mut log),
        )?;
        let code = code.ok_or_else(|| fail("未生成计算着色器"))?;
        Ok(
            std::slice::from_raw_parts(code.GetBufferPointer().cast(), code.GetBufferSize())
                .to_vec(),
        )
    }
}

// One 256-line scratch texture accommodates WGC surfaces lacking the SRV bind
// flag. A UHD window therefore needs 3.75 MiB of extra texture space instead
// of 31.64 MiB. All stripes write into a single buffer and incur just one Map.
const BAND: u32 = 256;
pub(super) struct TileFilter {
    shader: ID3D11ComputeShader,
    texture: ID3D11Texture2D,
    source: Option<ID3D11ShaderResourceView>,
    output: ID3D11Buffer,
    views: Vec<Option<ID3D11UnorderedAccessView>>,
    stage: ID3D11Buffer,
    width: u32,
    height: u32,
    previous: Vec<u32>,
    last_refresh: Option<Instant>,
}

impl TileFilter {
    pub(super) fn new(device: &ID3D11Device, width: u32, height: u32) -> WinResult<Self> {
        static BINARY: OnceLock<Vec<u8>> = OnceLock::new();
        if BINARY.get().is_none() {
            let _ = BINARY.set(compile()?);
        }
        let binary = BINARY.get().ok_or_else(|| fail("GPU 去重不可用"))?;
        let mut shader = None;
        let mut texture = None;
        let mut source = None;
        let mut output = None;
        let mut stage = None;
        let mut views = Vec::new();
        let rows = BAND.min(height);
        let count = height.div_ceil(rows);
        let tiles = width.div_ceil(32) * rows.div_ceil(32);
        let bytes = count * tiles * 4;
        unsafe {
            device.CreateComputeShader(binary, None, Some(&mut shader))?;
            let info = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: rows,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                ..Default::default()
            };
            device.CreateTexture2D(&info, None, Some(&mut texture))?;
            let tex = texture.as_ref().ok_or_else(|| fail("GPU 分块纹理不可用"))?;
            device.CreateShaderResourceView(tex, None, Some(&mut source))?;
            let out = D3D11_BUFFER_DESC {
                ByteWidth: bytes,
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_UNORDERED_ACCESS.0 as u32,
                MiscFlags: D3D11_RESOURCE_MISC_BUFFER_STRUCTURED.0 as u32,
                StructureByteStride: 4,
                ..Default::default()
            };
            device.CreateBuffer(&out, None, Some(&mut output))?;
            for i in 0..count {
                let desc = D3D11_UNORDERED_ACCESS_VIEW_DESC {
                    ViewDimension: D3D11_UAV_DIMENSION_BUFFER,
                    Anonymous: D3D11_UNORDERED_ACCESS_VIEW_DESC_0 {
                        Buffer: D3D11_BUFFER_UAV {
                            FirstElement: i * tiles,
                            NumElements: tiles,
                            Flags: 0,
                        },
                    },
                    ..Default::default()
                };
                let mut view = None;
                device.CreateUnorderedAccessView(
                    output.as_ref().ok_or_else(|| fail("GPU 输出不可用"))?,
                    Some(&desc),
                    Some(&mut view),
                )?;
                if view.is_none() {
                    return Err(fail("GPU 输出视图不可用"));
                }
                views.push(view);
            }
            let readback = D3D11_BUFFER_DESC {
                ByteWidth: bytes,
                Usage: D3D11_USAGE_STAGING,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                ..Default::default()
            };
            device.CreateBuffer(&readback, None, Some(&mut stage))?;
        }
        if source.is_none() {
            return Err(fail("GPU 输入视图不可用"));
        }
        Ok(Self {
            shader: shader.ok_or_else(|| fail("GPU 着色器不可用"))?,
            texture: texture.ok_or_else(|| fail("GPU 分块纹理不可用"))?,
            source,
            output: output.ok_or_else(|| fail("GPU 输出不可用"))?,
            views,
            stage: stage.ok_or_else(|| fail("GPU 读回不可用"))?,
            width,
            height,
            previous: vec![0; (bytes / 4) as usize],
            last_refresh: None,
        })
    }

    /// System memory receives four bytes per tile, including the bottom
    /// overlap. Always refresh after 20s on the next WGC frame as a safeguard.
    pub(super) fn needs_readback(
        &mut self,
        ctx: &ID3D11DeviceContext,
        src: &ID3D11Texture2D,
    ) -> WinResult<bool> {
        let rows = self.height.min(BAND);
        unsafe {
            ctx.CSSetShader(&self.shader, None);
            for (index, view) in self.views.iter().enumerate() {
                // Align the last stripe to the bottom: no uninitialized GPU padding.
                let top = (index as u32 * rows).min(self.height - rows);
                let area = D3D11_BOX {
                    top,
                    bottom: top + rows,
                    right: self.width,
                    back: 1,
                    ..Default::default()
                };
                ctx.CopySubresourceRegion(&self.texture, 0, 0, 0, 0, src, 0, Some(&area));
                ctx.CSSetShaderResources(0, Some(std::slice::from_ref(&self.source)));
                ctx.CSSetUnorderedAccessViews(0, 1, Some(view), None);
                ctx.Dispatch(self.width.div_ceil(32), rows.div_ceil(32), 1);
                ctx.CSSetShaderResources(0, Some(&[None]));
            }
            ctx.CSSetUnorderedAccessViews(0, 1, Some(&None), None);
            ctx.CSSetShader(None, None);
            ctx.CopyResource(&self.stage, &self.output);
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            ctx.Map(&self.stage, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
            if m.pData.is_null() {
                ctx.Unmap(&self.stage, 0);
                return Err(fail("GPU 分块读回异常"));
            }
            let current = std::slice::from_raw_parts(m.pData.cast::<u32>(), self.previous.len());
            let must_refresh = self
                .last_refresh
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(20));
            let changed = must_refresh || self.previous.as_slice() != current;
            if changed {
                self.previous.copy_from_slice(current);
                self.last_refresh = Some(Instant::now());
            }
            ctx.Unmap(&self.stage, 0);
            Ok(changed)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_WARP;
    use windows::Win32::Graphics::Dxgi::{IDXGIAdapter1, IDXGIDevice};

    // WARP can run the production compute shader on a headless Windows CI
    // worker. No window, user data, capture session or physical GPU is needed.
    #[test]
    fn warp_detects_single_pixel_edits_in_all_bands() -> WinResult<()> {
        let mut device = None;
        let mut ctx = None;
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_WARP,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut ctx),
            )?;
        }
        let device = device.unwrap();
        let ctx = ctx.unwrap();
        let dxgi: IDXGIDevice = device.cast()?;
        let desc = unsafe { dxgi.GetAdapter()?.cast::<IDXGIAdapter1>()?.GetDesc1()? };
        assert!(describe(&desc).1, "WARP must be labeled as software");
        // Odd dimensions exercise partial tiles, overlapping stripes, and the
        // last UAV's offset. The second case is shorter than one tile.
        for (width, height) in [(131, 589), (27, 9)] {
            let mut filter = TileFilter::new(&device, width, height)?;
            let info = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                ..Default::default()
            };
            let mut image = None;
            unsafe { device.CreateTexture2D(&info, None, Some(&mut image))? };
            let image = image.unwrap();
            let mut pixels = vec![255u8; (width * height * 4) as usize];
            let upload = |bytes: &[u8]| unsafe {
                ctx.UpdateSubresource(&image, 0, None, bytes.as_ptr().cast(), width * 4, 0);
            };
            upload(&pixels);
            assert!(filter.needs_readback(&ctx, &image)?);
            assert!(!filter.needs_readback(&ctx, &image)?);
            pixels[3] = 0;
            upload(&pixels);
            assert!(
                !filter.needs_readback(&ctx, &image)?,
                "alpha should be ignored"
            );
            for p in [0, width * height / 2, width * height - 1] {
                pixels[p as usize * 4 + 1] -= 1;
                upload(&pixels);
                assert!(filter.needs_readback(&ctx, &image)?, "missed pixel {p}");
                assert!(!filter.needs_readback(&ctx, &image)?);
            }
            filter.last_refresh = Instant::now().checked_sub(Duration::from_secs(30));
            assert!(filter.needs_readback(&ctx, &image)?);
        }
        Ok(())
    }
}
