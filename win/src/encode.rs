//! Asynchronous hardware MFTs. The caller owns COM, MF and D3D11 startup and
//! confines each encoder, including its shutdown and diagnostics, to one thread.
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    ffi::c_void,
    mem::ManuallyDrop,
    ptr,
    rc::{Rc, Weak},
    slice,
    time::{Duration, Instant},
};
use windows::{
    core::{s, w, Interface, Result as WinResult, GUID, HRESULT},
    Win32::{
        Foundation::*,
        Graphics::{
            Direct3D11::*,
            Dxgi::{Common::DXGI_FORMAT_NV12, IDXGIDevice, DXGI_ERROR_WAS_STILL_DRAWING},
        },
        Media::MediaFoundation::*,
        System::{
            Com::CoTaskMemFree,
            LibraryLoader::{GetModuleHandleW, GetProcAddress},
            SystemInformation::GetTickCount64,
            Threading::{Sleep, SwitchToThread},
            Variant::*,
        },
    },
};

type Handle = *mut c_void;
type Result<T> = std::result::Result<T, String>;
const GOP: u32 = 30;
const QUALITY: u32 = eAVEncCommonRateControlMode_Quality.0 as u32;

trait Check<T> {
    fn at(self, stage: &str) -> Result<T>;
}
impl<T> Check<T> for WinResult<T> {
    fn at(self, stage: &str) -> Result<T> {
        self.map_err(|e| format!("{stage} (HRESULT 0x{:08X})", e.code().0))
    }
}

pub(crate) unsafe fn write(dst: *mut u8, cap: i32, s: &str) {
    if !dst.is_null() && cap > 0 {
        let n = s.len().min(cap as usize - 1);
        ptr::copy_nonoverlapping(s.as_ptr(), dst, n);
        *dst.add(n) = 0;
    }
}

// Some hardware encoders accept only a CPU NV12 sample. Bound the wait for
// the GPU copy just as for the synthetic readback probe. Flush once and
// yield briefly before sleeping, even when a driver never becomes ready.
pub(crate) unsafe fn read_map(
    context: &ID3D11DeviceContext,
    staging: &ID3D11Resource,
) -> Result<D3D11_MAPPED_SUBRESOURCE> {
    read_map_timeout(context, staging, Duration::from_secs(2))
}
pub(crate) unsafe fn read_map_timeout(
    context: &ID3D11DeviceContext,
    staging: &ID3D11Resource,
    timeout: Duration,
) -> Result<D3D11_MAPPED_SUBRESOURCE> {
    let deadline = Instant::now() + timeout;
    let mut map = D3D11_MAPPED_SUBRESOURCE::default();
    let mut attempts = 0;
    loop {
        match context.Map(
            staging,
            0,
            D3D11_MAP_READ,
            D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32,
            Some(&mut map),
        ) {
            Err(e) if e.code() == DXGI_ERROR_WAS_STILL_DRAWING => {
                if attempts == 0 {
                    context.Flush();
                }
                if Instant::now() >= deadline {
                    return Err("D3D11 readback timeout".into());
                }
                attempts += 1;
                if attempts > 2 {
                    Sleep(1);
                } else {
                    let _ = SwitchToThread();
                }
            }
            status => {
                status.at("D3D11 readback")?;
                return Ok(map);
            }
        }
    }
}

#[derive(Default)]
pub(crate) struct Candidates {
    pub list: *mut Option<IMFActivate>,
    pub count: u32,
}
impl Drop for Candidates {
    fn drop(&mut self) {
        unsafe {
            if !self.list.is_null() {
                ptr::drop_in_place(ptr::slice_from_raw_parts_mut(
                    self.list,
                    self.count as usize,
                ));
                CoTaskMemFree(Some(self.list.cast()));
            }
        }
    }
}
impl Candidates {
    pub fn iter(&self) -> impl Iterator<Item = &IMFActivate> {
        let entries = if self.list.is_null() {
            &[][..]
        } else {
            unsafe { slice::from_raw_parts(self.list, self.count as usize) }
        };
        entries.iter().flatten()
    }

    // Pinned enumeration is optional on older Windows releases. Never include
    // software encoders, even if the adapter-specific search fails.
    unsafe fn find(&mut self, d: &ID3D11Device, hevc: bool, pinned: bool) -> WinResult<()> {
        let output = MFT_REGISTER_TYPE_INFO {
            guidMajorType: MFMediaType_Video,
            guidSubtype: subtype(hevc),
        };
        if !pinned {
            return MFTEnumEx(
                MFT_CATEGORY_VIDEO_ENCODER,
                MFT_ENUM_FLAG_HARDWARE,
                None,
                Some(&output),
                &mut self.list,
                &mut self.count,
            );
        }
        type Enum2 = unsafe extern "system" fn(
            GUID,
            u32,
            *const MFT_REGISTER_TYPE_INFO,
            *const MFT_REGISTER_TYPE_INFO,
            Handle,
            *mut *mut Option<IMFActivate>,
            *mut u32,
        ) -> HRESULT;
        let proc =
            GetProcAddress(GetModuleHandleW(w!("mfplat.dll"))?, s!("MFTEnum2")).ok_or(E_NOTIMPL)?;
        let enumerate: Enum2 = std::mem::transmute(proc);
        let luid = d
            .cast::<IDXGIDevice>()?
            .GetAdapter()?
            .GetDesc()?
            .AdapterLuid;
        let mut attr = None;
        MFCreateAttributes(&mut attr, 1)?;
        let attr = attr.ok_or(E_FAIL)?;
        attr.SetBlob(
            &MFT_ENUM_ADAPTER_LUID,
            slice::from_raw_parts(ptr::from_ref(&luid).cast(), size_of::<LUID>()),
        )?;
        enumerate(
            MFT_CATEGORY_VIDEO_ENCODER,
            MFT_ENUM_FLAG_HARDWARE.0 as _,
            ptr::null(),
            &output,
            attr.as_raw(),
            &mut self.list,
            &mut self.count,
        )
        .ok()
    }
}
pub(crate) fn subtype(hevc: bool) -> GUID {
    if hevc {
        MFVideoFormat_HEVC
    } else {
        MFVideoFormat_H264
    }
}
pub(crate) unsafe fn name<const N: usize>(a: &IMFActivate, default: &str) -> String {
    let mut buf = [0; N];
    if a.GetString(&MFT_FRIENDLY_NAME_Attribute, &mut buf, None)
        .is_ok()
    {
        let n = buf.iter().position(|&c| c == 0).unwrap_or(N);
        let value = String::from_utf16_lossy(&buf[..n]);
        if N != 128 || value.len() < 256 {
            return value;
        }
    }
    default.into()
}
pub(crate) fn packed(high: u32, low: u32) -> u64 {
    ((high as u64) << 32) | low as u64
}
pub(crate) fn pts(frame: u32) -> i64 {
    frame as i64 * 10_000_000 / 30
}
pub(crate) fn provides_samples(info: &MFT_OUTPUT_STREAM_INFO) -> bool {
    info.dwFlags
        & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0) as u32
        != 0
}

pub(crate) enum Output {
    NoSample,
    Missing,
    Sample(IMFSample),
}

// The supplied sample is borrowed by ProcessOutput. A replacement sample and
// any event collection are owned by the caller even when ProcessOutput fails.
pub(crate) unsafe fn process_output(
    mft: &IMFTransform,
    id: u32,
    mut sample: Option<IMFSample>,
    encoding: bool,
) -> WinResult<Output> {
    let mut raw = MFT_OUTPUT_DATA_BUFFER {
        dwStreamID: id,
        pSample: ManuallyDrop::new(ptr::read(&sample)),
        ..Default::default()
    };
    let result = mft.ProcessOutput(0, slice::from_mut(&mut raw), &mut 0);
    ManuallyDrop::drop(&mut raw.pEvents);
    if raw.pSample.is_some() && *raw.pSample != sample {
        sample = ManuallyDrop::take(&mut raw.pSample);
    } else if raw.pSample.is_none() && encoding {
        sample = None;
    }
    result?;
    let mask = MFT_OUTPUT_DATA_BUFFER_NO_SAMPLE.0 as u32;
    if raw.dwStatus & mask == mask {
        return Ok(Output::NoSample);
    }
    Ok(sample.map_or(Output::Missing, Output::Sample))
}

#[derive(Default, Clone, Copy)]
#[cfg(feature = "acceptance")]
struct QualityFailure {
    stage: Option<&'static str>,
    fields: [u32; 4],
}
thread_local! {
    static SHUTDOWN:Cell<[u32;3]>=const{Cell::new([0;3])};
    #[cfg(feature="acceptance")]
    static FAILURE:Cell<QualityFailure>=Cell::default();
    #[cfg(feature="acceptance")]
    static PROBE:Cell<bool>=const{Cell::new(false)};
    #[cfg(feature="acceptance")]
    static CHANGES:Cell<u32>=const{Cell::new(0)};
}
fn probing() -> bool {
    #[cfg(feature = "acceptance")]
    {
        PROBE.get()
    }
    #[cfg(not(feature = "acceptance"))]
    {
        false
    }
}
fn remember(stage: Option<&'static str>, hr: HRESULT, expected: u32, vt: u32, actual: u32) {
    #[cfg(feature = "acceptance")]
    if stage.is_some() && FAILURE.get().stage.is_none() {
        FAILURE.set(QualityFailure {
            stage,
            fields: [hr.0 as u32, expected, vt, actual],
        });
    }
    #[cfg(not(feature = "acceptance"))]
    let _ = (stage, hr, expected, vt, actual);
}

// Preserve S_FALSE on the codec interface. windows-rs Result<()> discards
// successful nonzero HRESULTs, which must not count as accepted settings.
unsafe fn control(c: Option<&ICodecAPI>, key: &GUID, v: u32, stage: Option<&'static str>) -> bool {
    let Some(c) = c else { return false };
    let value = VARIANT::from(v);
    let hr = (c.vtable().SetValue)(c.as_raw(), key, &value);
    if hr != S_OK {
        remember(stage, hr, v, 0, 0);
    }
    hr == S_OK
}
unsafe fn read_control(c: &ICodecAPI, key: &GUID) -> (HRESULT, u32, Option<u32>) {
    let mut value = VARIANT::default();
    let hr = (c.vtable().GetValue)(c.as_raw(), key, &mut value);
    let actual = match value.vt() {
        VT_UI4 => Some(value.Anonymous.Anonymous.Anonymous.ulVal),
        VT_I4 => Some(value.Anonymous.Anonymous.Anonymous.lVal as u32),
        _ => None,
    };
    (hr, value.vt().0 as _, actual)
}

unsafe fn confirms(c: &ICodecAPI, key: &GUID, v: u32, stage: Option<&'static str>) -> bool {
    let (hr, vt, actual) = read_control(c, key);
    let ok = hr.is_ok() && (!probing() || hr == S_OK) && actual == Some(v);
    if !ok {
        remember(stage, hr, v, vt, actual.unwrap_or(0));
    }
    ok
}

// A successful SetValue is not readback. The driver may change controls
// when media types are negotiated or leave a previous value in the variant.
fn confirmed(
    mode: (HRESULT, u32, Option<u32>),
    quality: (HRESULT, u32, Option<u32>),
) -> Option<u32> {
    if mode.0 == S_OK && mode.2 == Some(QUALITY) && quality.0 == S_OK {
        quality.2.filter(|v| *v <= 100)
    } else {
        None
    }
}

unsafe fn quality_readback(codec: Option<&ICodecAPI>) -> Option<u32> {
    let c = codec?;
    confirmed(
        read_control(c, &CODECAPI_AVEncCommonRateControlMode),
        read_control(c, &CODECAPI_AVEncCommonQuality),
    )
}

unsafe fn media(w: u32, h: u32, format: &GUID) -> Result<IMFMediaType> {
    let m = MFCreateMediaType().at("create media type")?;
    m.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
        .at("video type")?;
    m.SetGUID(&MF_MT_SUBTYPE, format).at("video subtype")?;
    m.SetUINT64(&MF_MT_FRAME_SIZE, packed(w, h))
        .at("frame size")?;
    m.SetUINT64(&MF_MT_FRAME_RATE, packed(30, 1))
        .at("frame rate")?;
    m.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, packed(1, 1))
        .at("aspect")?;
    m.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as _)
        .at("interlace")?;
    let _ = m.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT601.0 as _);
    let _ = m.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as _);
    Ok(m)
}

// Cache Annex B parameter sets, including ones supplied only in the sequence
// header. Each IDR must be independently decodable after a seek.
#[derive(Default)]
struct Headers {
    vps: Vec<u8>,
    sps: Vec<u8>,
    pps: Vec<u8>,
}
impl Headers {
    fn inspect(&mut self, b: &[u8], hevc: bool) -> bool {
        let mut idr = false;
        let mut start = 0;
        let ends = b
            .windows(4)
            .enumerate()
            .filter_map(|(i, w)| (w[..3] == [0, 0, 1]).then_some(i))
            .chain([b.len()]);
        for end in ends {
            if start != 0 && start < end {
                let kind = if hevc {
                    b[start] >> 1 & 63
                } else {
                    b[start] & 31
                };
                idr |= matches!((hevc, kind), (true, 19 | 20) | (false, 5));
                let set = match (hevc, kind) {
                    (true, 32) => Some(&mut self.vps),
                    (true, 33) | (false, 7) => Some(&mut self.sps),
                    (true, 34) | (false, 8) => Some(&mut self.pps),
                    _ => None,
                };
                if let Some(set) = set {
                    let mut tail = end;
                    while tail > start && b[tail - 1] == 0 {
                        tail -= 1;
                    }
                    set.clear();
                    set.extend_from_slice(&[0, 0, 0, 1]);
                    set.extend_from_slice(&b[start..tail]);
                }
            }
            start = end + 3;
        }
        idr
    }
    fn complete(&self, hevc: bool) -> bool {
        !self.sps.is_empty() && !self.pps.is_empty() && (!hevc || !self.vps.is_empty())
    }
    fn repair(&mut self, b: &mut Vec<u8>, hevc: bool) -> Result<()> {
        let mut packet = Self::default();
        let prefix = packet.inspect(b, hevc) && !packet.complete(hevc);
        if !packet.vps.is_empty() {
            self.vps = packet.vps;
        }
        if !packet.sps.is_empty() {
            self.sps = packet.sps;
        }
        if !packet.pps.is_empty() {
            self.pps = packet.pps;
        }
        if prefix {
            if !self.complete(hevc) {
                return Err("Hardware MFT returned an IDR without required parameter sets".into());
            }
            *b = [self.vps.as_slice(), &self.sps, &self.pps, b].concat();
        }
        Ok(())
    }
}

/// One synchronous NV12 readback slot for a serial conversion group. Only
/// CPU-input encoders hold a strong reference, never the converter or MFT.
#[derive(Default)]
pub struct CpuReadback(RefCell<Weak<ReadbackSlot>>);
struct ReadbackSlot {
    key: (Handle, u32, u32),
    texture: RefCell<Option<ID3D11Texture2D>>,
}
impl CpuReadback {
    fn acquire(&self, key: (Handle, u32, u32)) -> Rc<ReadbackSlot> {
        let mut slot = self.0.borrow_mut();
        if let Some(live) = slot.upgrade().filter(|s| s.key == key) {
            return live;
        }
        let fresh = Rc::new(ReadbackSlot {
            key,
            texture: RefCell::new(None),
        });
        *slot = Rc::downgrade(&fresh);
        fresh
    }
}

impl ReadbackSlot {
    // The caller has validated the source device and NV12 extent, and
    // sanitized desc for a single-subresource nonshared scratch texture.
    unsafe fn copy_input(
        &self,
        device: &ID3D11Device,
        dc: &ID3D11DeviceContext,
        src: &ID3D11Texture2D,
        mut desc: D3D11_TEXTURE2D_DESC,
        input: &MFT_INPUT_STREAM_INFO,
    ) -> Result<IMFMediaBuffer> {
        let (_, width, height) = self.key;
        let length = width * height * 3 / 2;
        // Keep this exclusive borrow through Unmap. Each async input
        // gets its own MF memory buffer before the slot is reused.
        let mut staging = self
            .texture
            .try_borrow_mut()
            .map_err(|_| "NV12 readback already in use")?;
        if staging.is_none() {
            desc.Usage = D3D11_USAGE_STAGING;
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as _;
            device
                .CreateTexture2D(&desc, None, Some(&mut *staging))
                .at("allocate staging NV12")?;
        }
        let t = staging.as_ref().ok_or("allocate staging NV12")?;
        let b = MFCreateAlignedMemoryBuffer(length.max(input.cbSize), input.cbAlignment)
            .at("input memory")?;
        dc.CopyResource(t, src);
        let map = match read_map(dc, t) {
            Ok(map) => map,
            Err(e) => {
                // Don't hand the peer a surface whose copy timed out.
                *staging = None;
                return Err(e);
            }
        };
        let (mut data, mut capacity) = (ptr::null_mut(), 0);
        let locked = b.Lock(&mut data, Some(&mut capacity), None).and_then(|_| {
            if data.is_null() || map.pData.is_null() || capacity < length || map.RowPitch < width {
                let _ = b.Unlock();
                return Err(E_UNEXPECTED.into());
            }
            if map.RowPitch == width {
                ptr::copy_nonoverlapping(map.pData.cast::<u8>(), data, length as usize);
            } else {
                let w = width as usize;
                for y in 0..(height as usize * 3 / 2) {
                    ptr::copy_nonoverlapping(
                        map.pData.cast::<u8>().add(y * map.RowPitch as usize),
                        data.add(y * w),
                        w,
                    );
                }
            }
            b.Unlock()
        });
        dc.Unmap(t, 0);
        locked.at("lock NV12 memory")?;
        Ok(b)
    }
}

struct Encoder {
    // Drop in this order *after* shutdown, including partially initialized MFTs.
    events: Option<IMFMediaEventGenerator>,
    codec: Option<ICodecAPI>,
    shutdown: Option<IMFShutdown>,
    mft: IMFTransform,
    activation: IMFActivate,
    manager: Option<IMFDXGIDeviceManager>,
    staging: Option<Rc<ReadbackSlot>>,
    dc: ID3D11DeviceContext,
    device: ID3D11Device,
    input: MFT_INPUT_STREAM_INFO,
    output: MFT_OUTPUT_STREAM_INFO,
    in_id: u32,
    out_id: u32,
    first_time: i64,
    w: u32,
    h: u32,
    sent: u32,
    received: u32,
    credits: u32,
    hevc: bool,
    streaming: bool,
    idle_deadline: Option<u64>,
    draining: bool,
    drained: bool,
    headers: Headers,
    ready: VecDeque<Vec<u8>>,
    packet: Vec<u8>,
}

impl Drop for Encoder {
    fn drop(&mut self) {
        unsafe {
            if self.streaming {
                if !self.drained {
                    let _ = self.mft.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
                }
                let _ = self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
            }
            let _ = self.activation.ShutdownObject();
            let mut stats = SHUTDOWN.get();
            if let Some(s) = &self.shutdown {
                let query = |state: &mut MFSHUTDOWN_STATUS| {
                    (s.vtable().GetShutdownStatus)(s.as_raw(), state)
                };
                let mut state = MFSHUTDOWN_INITIATED;
                let mut hr = query(&mut state);
                if hr == MF_E_INVALIDREQUEST {
                    let _ = s.Shutdown();
                    hr = query(&mut state);
                }
                let end = GetTickCount64() + 1500;
                while hr == S_OK && state == MFSHUTDOWN_INITIATED && GetTickCount64() < end {
                    Sleep(2);
                    hr = query(&mut state);
                }
                if self.streaming && hr == S_OK {
                    stats[if state == MFSHUTDOWN_COMPLETED { 1 } else { 2 }] += 1;
                }
            }
            if self.streaming {
                stats[0] += 1;
            }
            SHUTDOWN.set(stats);
        }
    }
}

impl Encoder {
    unsafe fn activate(
        a: &IMFActivate,
        d: &ID3D11Device,
        w: u32,
        h: u32,
        hevc: bool,
    ) -> Result<Self> {
        let dc = d.GetImmediateContext().at("D3D11 immediate context")?;
        let mft = match a
            .ActivateObject::<IMFTransform>()
            .at("activate hardware MFT")
        {
            Ok(m) => m,
            Err(e) => {
                let _ = a.ShutdownObject();
                return Err(e);
            }
        };
        Ok(Self {
            events: None,
            codec: None,
            shutdown: mft.cast().ok(),
            mft,
            activation: a.clone(),
            manager: None,
            staging: None,
            dc,
            device: d.clone(),
            input: Default::default(),
            output: Default::default(),
            in_id: 0,
            out_id: 0,
            first_time: 0,
            w,
            h,
            sent: 0,
            received: 0,
            credits: 0,
            hevc,
            streaming: false,
            idle_deadline: None,
            draining: false,
            drained: false,
            headers: Headers::default(),
            ready: VecDeque::new(),
            packet: Vec::new(),
        })
    }
    unsafe fn read_header(&mut self) {
        let key = &MF_MT_MPEG_SEQUENCE_HEADER;
        let Ok(m) = self.mft.GetOutputCurrentType(self.out_id) else {
            return;
        };
        let Ok(n @ 1..=65536) = m.GetBlobSize(key) else {
            return;
        };
        let mut b = vec![0; n as usize];
        if m.GetBlob(key, &mut b, None).is_ok() {
            self.headers.inspect(&b, self.hevc);
        }
    }
    unsafe fn open(&mut self, quality: u32, pinned: bool, dxgi: bool) -> Result<EncoderInfo> {
        let m = &self.mft;
        let attrs = m.GetAttributes().at("MFT attributes")?;
        if attrs.GetUINT32(&MF_TRANSFORM_ASYNC).unwrap_or(0) == 0 {
            return Err("MFT did not declare asynchronous hardware operation".into());
        }
        attrs
            .SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)
            .at("MF_TRANSFORM_ASYNC_UNLOCK")?;
        self.events = Some(m.cast().at("hardware MFT event interface")?);
        let _ = attrs.SetUINT32(&MF_LOW_LATENCY, 1);
        self.codec = m.cast().ok();
        let (mut ni, mut no) = (0, 0);
        m.GetStreamCount(&mut ni, &mut no).at("MFT stream count")?;
        if (ni, no) != (1, 1) {
            return Err("Unexpected multi-stream encoder".into());
        }
        if let Err(e) = m.GetStreamIDs(
            slice::from_mut(&mut self.in_id),
            slice::from_mut(&mut self.out_id),
        ) {
            if e.code() != E_NOTIMPL {
                return Err(e).at("stream identifiers");
            }
        }
        if dxgi {
            if attrs.GetUINT32(&MF_SA_D3D11_AWARE).unwrap_or(0) == 0 {
                return Err("No D3D11 texture input on this MFT".into());
            }
            let mut token = 0;
            MFCreateDXGIDeviceManager(&mut token, &mut self.manager).at("create DXGI manager")?;
            let mgr = self.manager.as_ref().ok_or("create DXGI manager")?;
            mgr.ResetDevice(&self.device, token)
                .at("attach D3D11 device")?;
            m.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, mgr.as_raw() as usize)
                .at("attach DXGI manager")?;
        }
        let codec = self.codec.as_ref();
        if let Some(c) = codec {
            let _ = c.SetValue(&CODECAPI_AVLowLatencyMode, &VARIANT::from(true));
        }
        let (w, h) = (self.w, self.h);
        let out = media(w, h, &subtype(self.hevc))?;
        let bitrate = w * h * 45 / 10;
        out.SetUINT32(&MF_MT_AVG_BITRATE, bitrate)
            .at("target bitrate")?;
        let _ = out.SetUINT32(&MF_MT_MPEG2_PROFILE, if self.hevc { 1 } else { 100 });
        let input = media(w, h, &MFVideoFormat_NV12)?;
        let _ = input.SetUINT32(&MF_MT_DEFAULT_STRIDE, w);
        let _ = input.SetUINT32(&MF_MT_SAMPLE_SIZE, w * h * 3 / 2);
        let _ = input.SetUINT32(&MF_MT_ALL_SAMPLES_INDEPENDENT, 1);
        let _ = input.SetUINT32(&MF_MT_FIXED_SIZE_SAMPLES, 1);
        let controls = || {
            let mode = control(codec, &CODECAPI_AVEncCommonRateControlMode, QUALITY, None);
            (
                mode,
                mode && control(codec, &CODECAPI_AVEncCommonQuality, quality, None),
            )
        };
        let mut rc = controls();
        let mut b0 = control(codec, &CODECAPI_AVEncMPVDefaultBPictureCount, 0, None);
        let mut g = control(codec, &CODECAPI_AVEncMPVGOPSize, GOP, None);
        let set_input = || m.SetInputType(self.in_id, &input, 0).at("NV12 input type");
        let mut r = m.SetOutputType(self.out_id, &out, 0);
        let input_first = matches!(&r,Err(e) if e.code()==MF_E_TRANSFORM_TYPE_NOT_SET);
        if input_first {
            set_input()?;
            r = m.SetOutputType(self.out_id, &out, 0);
        }
        if r.is_err() {
            let _ = out.DeleteItem(&MF_MT_MPEG2_PROFILE);
            m.SetOutputType(self.out_id, &out, 0)
                .at("video output type")?;
        }
        if !input_first {
            set_input()?;
        }
        b0 = b0 || control(codec, &CODECAPI_AVEncMPVDefaultBPictureCount, 0, None);
        g = g || control(codec, &CODECAPI_AVEncMPVGOPSize, GOP, None);
        if !rc.1 {
            rc = controls();
        }
        m.GetInputStreamInfo(self.in_id, &mut self.input)
            .at("input stream info")?;
        self.output = m
            .GetOutputStreamInfo(self.out_id)
            .at("output stream info")?;
        self.read_header();
        self.mft
            .ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)
            .at("begin stream")?;
        self.streaming = true;
        self.mft
            .ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)
            .at("start stream")?;
        self.wait(true)?;
        Ok(EncoderInfo {
            // Both the pinned and fallback enumerators are hardware-only.
            hardware: true,
            hevc: self.hevc,
            name: name::<256>(&self.activation, "unnamed hardware MFT"),
            adapter_pinned: pinned,
            dxgi: self.manager.is_some(),
            requested_bitrate: bitrate,
            requested_quality: quality,
            quality_mode_set: rc.0,
            quality_set: rc.1,
            confirmed_quality: quality_readback(self.codec.as_ref()),
            gop_set: g,
            b0_set: b0,
        })
    }

    // The processor reuses its texture. The input must remain independent
    // while a driver retains the submitted sample.
    unsafe fn make_input(&mut self, src: &ID3D11Texture2D) -> Result<IMFMediaBuffer> {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        src.GetDesc(&mut desc);
        if desc.Width != self.w
            || desc.Height != self.h
            || desc.Format != DXGI_FORMAT_NV12
            || desc.MipLevels != 1
            || desc.ArraySize != 1
            || desc.SampleDesc.Count != 1
            || src.GetDevice().at("NV12 device")? != self.device
        {
            return Err("Unexpected encoder texture format, size or device".into());
        }
        let length = self.w * self.h * 3 / 2;
        desc.BindFlags = 0;
        desc.MiscFlags = 0;
        desc.CPUAccessFlags = 0;
        desc.Usage = D3D11_USAGE_DEFAULT;
        let buf = if self.manager.is_some() {
            let mut own = None;
            self.device
                .CreateTexture2D(&desc, None, Some(&mut own))
                .at("allocate NV12 sample")?;
            let own = own.ok_or("allocate NV12 sample")?;
            self.dc.CopyResource(&own, src);
            self.device.GetDeviceRemovedReason().at("copy NV12 input")?;
            MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, &own, 0, false)
                .at("wrap NV12 sample")?
        } else {
            self.staging
                .as_ref()
                .ok_or("missing CPU readback slot")?
                .copy_input(&self.device, &self.dc, src, desc, &self.input)?
        };
        buf.SetCurrentLength(length).at("input length")?;
        Ok(buf)
    }
    unsafe fn output_one(&mut self) -> Result<()> {
        let mut sample = None;
        if !provides_samples(&self.output) {
            let s = MFCreateSample().at("output sample")?;
            let b = MFCreateAlignedMemoryBuffer(
                self.output.cbSize.max(self.w * self.h * 2),
                self.output.cbAlignment,
            )
            .at("output memory")?;
            s.AddBuffer(&b).at("add output buffer")?;
            sample = Some(s);
        }
        let s = match process_output(&self.mft, self.out_id, sample, true) {
            Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                let available = self
                    .mft
                    .GetOutputAvailableType(self.out_id, 0)
                    .at("stream change")?;
                self.mft
                    .SetOutputType(self.out_id, &available, 0)
                    .at("renegotiate output")?;
                self.output = self
                    .mft
                    .GetOutputStreamInfo(self.out_id)
                    .at("new stream info")?;
                self.read_header();
                return Ok(());
            }
            Ok(Output::NoSample) => return Ok(()),
            Ok(Output::Missing) => {
                return Err("Hardware MFT returned an empty output sample".into())
            }
            Ok(Output::Sample(s)) => s,
            Err(e) => return Err(e).at("hardware ProcessOutput"),
        };
        if self.received >= self.sent {
            return Err("Hardware MFT returned an unrequested picture".into());
        }
        if let Ok(time) = s.GetSampleTime() {
            if self.received == 0 {
                self.first_time = time;
            }
            if (time as i128 - self.first_time as i128 - pts(self.received) as i128).abs() > 160000
            {
                return Err("MFT reordered or dropped frames; aborting timeline comparison".into());
            }
        }
        let buf = s.ConvertToContiguousBuffer().at("video packet")?;
        let n = buf.GetCurrentLength().at("video packet length")?;
        if n == 0 || n > 128 * 1024 * 1024 {
            return Err("Invalid hardware packet length".into());
        }
        let mut bytes = vec![0; n as usize];
        let (mut data, mut capacity, mut actual) = (ptr::null_mut(), 0, 0);
        buf.Lock(&mut data, Some(&mut capacity), Some(&mut actual))
            .at("lock encoded bytes")?;
        if data.is_null() || actual != n || actual > capacity {
            let _ = buf.Unlock();
            return Err("Invalid encoded sample extent".into());
        }
        ptr::copy_nonoverlapping(data, bytes.as_mut_ptr(), n as usize);
        buf.Unlock().at("unlock encoded bytes")?;
        if bytes.len() < 4 || !(bytes.starts_with(&[0, 0, 1]) || bytes.starts_with(&[0, 0, 0, 1])) {
            return Err("Hardware MFT did not produce an Annex B stream".into());
        }
        if self.received == 0 {
            self.read_header();
        }
        self.headers.repair(&mut bytes, self.hevc)?;
        self.ready.push_back(bytes);
        self.received += 1;
        Ok(())
    }
    unsafe fn pump(&mut self) -> Result<bool> {
        let ev = match self
            .events
            .as_ref()
            .ok_or("hardware MFT event interface")?
            .GetEvent(MF_EVENT_FLAG_NO_WAIT)
        {
            Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => return Ok(false),
            r => r.at("encoder event queue")?,
        };
        let kind = ev.GetType().at("event type")?;
        ev.GetStatus()
            .at("event status")?
            .ok()
            .at("hardware encoder event")?;
        if kind == METransformNeedInput.0 as u32 {
            self.credits += 1;
        } else if kind == METransformHaveOutput.0 as u32 {
            self.output_one()?;
        } else if kind == METransformDrainComplete.0 as u32 {
            self.drained = true;
        } else if kind == MEError.0 as u32 {
            return Err("Media Foundation encoder error event".into());
        }
        Ok(true)
    }
    unsafe fn poll(&mut self) -> Result<()> {
        for _ in 0..32 {
            if !self.pump()? {
                break;
            }
        }
        Ok(())
    }
    unsafe fn wait(&mut self, input: bool) -> Result<()> {
        let until = self
            .idle_deadline
            .unwrap_or_else(|| GetTickCount64() + 5000);
        while if input {
            self.credits == 0
        } else {
            !self.drained && self.ready.is_empty()
        } {
            if GetTickCount64() >= until {
                return Err(if input {
                    "MFT input event timeout"
                } else {
                    "MFT drain timeout"
                }
                .into());
            }
            if !self.pump()? {
                Sleep(1);
            }
        }
        Ok(())
    }
    unsafe fn force(&self) {
        control(
            self.codec.as_ref(),
            &CODECAPI_AVEncVideoForceKeyFrame,
            1,
            None,
        );
    }
    unsafe fn submit(&mut self, t: &ID3D11Texture2D) -> Result<()> {
        if self.draining {
            return Err("Cannot submit after drain".into());
        }
        self.wait(true)?;
        let sample = MFCreateSample().at("input sample")?;
        let buf = self.make_input(t)?;
        sample.AddBuffer(&buf).at("add NV12 buffer")?;
        sample
            .SetSampleTime(pts(self.sent))
            .at("sample timestamp")?;
        sample
            .SetSampleDuration(pts(self.sent + 1) - pts(self.sent))
            .at("sample duration")?;
        if self.sent.is_multiple_of(GOP) {
            self.force();
        }
        self.mft
            .ProcessInput(self.in_id, &sample, 0)
            .at("hardware ProcessInput")?;
        self.sent += 1;
        self.credits -= 1;
        self.poll()
    }
    unsafe fn drain(&mut self) -> Result<()> {
        if !self.draining {
            self.mft
                .ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, self.in_id as usize)
                .at("end of input")?;
            self.mft
                .ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0)
                .at("drain hardware MFT")?;
            self.draining = true;
        }
        self.wait(false)?;
        if self.drained && self.sent != self.received {
            return Err("MFT output count differs from submitted frames".into());
        }
        if self.drained && self.ready.is_empty() {
            // Drain is terminal. Release only this lane's readback lease.
            // Shutdown may block the other lane and stays on the restart path.
            self.staging = None;
        }
        Ok(())
    }
}

/// Session properties from the selected MFT. *_set reflects S_OK from
/// SetValue. Only confirmed_quality represents readback after startup.
#[derive(Debug, Clone)]
pub struct EncoderInfo {
    pub hardware: bool,
    pub hevc: bool,
    pub name: String,
    pub adapter_pinned: bool,
    pub dxgi: bool,
    pub requested_bitrate: u32,
    pub requested_quality: u32,
    pub quality_mode_set: bool,
    pub quality_set: bool,
    pub confirmed_quality: Option<u32>,
    pub gop_set: bool,
    pub b0_set: bool,
}
impl std::fmt::Display for EncoderInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} / {} / {} / {} / ",
            if self.hardware {
                "HW MFT"
            } else {
                "closed MFT"
            },
            self.name,
            if self.adapter_pinned {
                "adapter LUID"
            } else {
                "system hardware list (adapter unverified)"
            },
            if self.dxgi {
                "D3D11 NV12"
            } else {
                "NV12 CPU staging"
            }
        )?;
        match self.confirmed_quality {
            Some(q) if q == self.requested_quality => write!(f, "Q{q}")?,
            Some(q) => write!(f, "Q{q} (requested Q{})", self.requested_quality)?,
            None if self.quality_set => {
                write!(f, "requested Q{} (unverified)", self.requested_quality)?
            }
            None if self.quality_mode_set => write!(f, "quality mode (driver level)")?,
            None => write!(f, "driver RC, requested {} bps", self.requested_bitrate)?,
        }
        write!(
            f,
            " / {} / {}",
            if self.gop_set { "GOP30" } else { "driver GOP" },
            if self.b0_set { "B0" } else { "driver B" }
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QualityChange {
    Applied,
    Unsupported,
    RestartRequired,
}

/// Keep the exclusive encoder borrow until the consumer finishes with its
/// packet. No pointer, reallocation or copy is needed across the crate boundary.
pub struct Packet<'a>(&'a mut Vec<u8>);
impl AsRef<[u8]> for Packet<'_> {
    fn as_ref(&self) -> &[u8] {
        self.0
    }
}
impl Packet<'_> {
    pub fn bytes(&self) -> &[u8] {
        self.as_ref()
    }
    #[cfg(feature = "bench")]
    pub fn into_vec(self) -> Vec<u8> {
        std::mem::take(self.0)
    }
}
impl Drop for Packet<'_> {
    fn drop(&mut self) {
        *self.0 = Vec::new();
    }
}

/// The optional core permits releasing a drained MFT before attempting a
/// replacement. A failed restart cannot accidentally submit to the old MFT.
pub struct Session {
    encoder: Option<Box<Encoder>>,
    info: EncoderInfo,
}
impl Session {
    /// # Safety
    /// The caller must own a live ID3D11Device on a thread with COM and
    /// Media Foundation initialized until all sessions have been dropped.
    pub unsafe fn open(device: Handle, w: i32, h: i32, hevc: bool, cq: u32) -> Result<Self> {
        Self::open_with_readback(device, w, h, hevc, cq, &CpuReadback::default())
    }
    /// # Safety
    /// Same as [Self::open]. Encoders sharing a slot must run on the same
    /// COM owner thread. A different device or size gets a separate slot.
    pub unsafe fn open_with_readback(
        device: Handle,
        w: i32,
        h: i32,
        hevc: bool,
        cq: u32,
        readback: &CpuReadback,
    ) -> Result<Self> {
        if device.is_null()
            || !(2..=8192).contains(&w)
            || !(2..=8192).contains(&h)
            || (w | h) & 1 != 0
            || !(1..=100).contains(&cq)
        {
            return Err("MFT requires a D3D11 device, even dimensions and quality 1..100".into());
        }
        let d = ID3D11Device::from_raw_borrowed(&device).ok_or("D3D11 device missing")?;
        let mut fault = format!(
            "No {} hardware MFT registered",
            if hevc { "HEVC" } else { "H.264" }
        );
        for pinned in [true, false] {
            let mut found = Candidates::default();
            if let Err(e) = found.find(d, hevc, pinned).at("MFTEnumEx hardware") {
                if pinned {
                    continue;
                }
                fault = e;
                break;
            }
            for dxgi in [true, false] {
                for a in found.iter() {
                    let attempt =
                        Encoder::activate(a, d, w as _, h as _, hevc).and_then(|mut enc| {
                            let info = enc.open(cq, pinned, dxgi)?;
                            if !info.dxgi {
                                enc.staging = Some(readback.acquire((device, enc.w, enc.h)));
                            }
                            Ok(Self {
                                encoder: Some(Box::new(enc)),
                                info,
                            })
                        });
                    match attempt {
                        Ok(session) => return Ok(session),
                        Err(e) => {
                            fault = format!(
                                "{} / {}: {e}",
                                name::<256>(a, "unnamed hardware MFT"),
                                if dxgi { "DXGI" } else { "CPU staging" }
                            )
                        }
                    }
                }
            }
        }
        Err(fault)
    }
    pub fn info(&self) -> &EncoderInfo {
        &self.info
    }
    pub fn close(&mut self) {
        self.encoder = None;
        self.info.hardware = false;
        self.info.confirmed_quality = None;
    }
    pub fn limit_idle_drain(&mut self) {
        if let Some(enc) = &mut self.encoder {
            enc.idle_deadline = Some(unsafe { GetTickCount64() } + 350);
        }
    }
    pub fn force_key(&mut self) {
        if let Some(enc) = &self.encoder {
            unsafe { enc.force() }
        }
    }
    pub fn quality(&mut self, q: u32) -> QualityChange {
        let Some(enc) = &self.encoder else {
            return QualityChange::RestartRequired;
        };
        self.info.requested_quality = q;
        self.info.quality_set = false;
        let outcome = unsafe { apply_quality(enc, q, &mut self.info.quality_set) };
        self.info.confirmed_quality = unsafe { quality_readback(enc.codec.as_ref()) };
        outcome
    }
    pub fn submit(&mut self, t: &ID3D11Texture2D) -> Result<Option<Packet<'_>>> {
        let enc = self.encoder.as_mut().ok_or("MFT closed")?;
        unsafe {
            enc.submit(t)?;
        }
        Ok(enc.packet())
    }
    pub fn poll(&mut self, drain: bool) -> Result<Option<Packet<'_>>> {
        let enc = self.encoder.as_mut().ok_or("MFT closed")?;
        unsafe {
            if drain {
                enc.drain()?
            } else {
                enc.poll()?
            }
        }
        Ok(enc.packet())
    }
}
impl Encoder {
    fn packet(&mut self) -> Option<Packet<'_>> {
        self.packet = self.ready.pop_front()?;
        Some(Packet(&mut self.packet))
    }
}

// Preserve the verified Q82 fallback and the terminal drain on failed restore.
unsafe fn apply_quality(enc: &Encoder, q: u32, accepted: &mut bool) -> QualityChange {
    use QualityChange::*;
    if !enc.hevc || enc.draining || !matches!(q, 70 | 82) {
        return RestartRequired;
    }
    let reject = if q == 70 {
        Unsupported
    } else {
        RestartRequired
    };
    let Some(c) = enc.codec.as_ref() else {
        remember(Some("ICodecAPI.unavailable"), S_OK, 0, 0, 0);
        return reject;
    };
    let key = &CODECAPI_AVEncCommonQuality;
    let verified = |v, mode, quality| {
        confirms(c, &CODECAPI_AVEncCommonRateControlMode, QUALITY, mode)
            && confirms(c, key, v, quality)
    };
    if !verified(
        if q == 70 { 82 } else { 70 },
        Some("GetValue.initial.rateControl"),
        Some("GetValue.initial.quality"),
    ) {
        return reject;
    }
    let hr = (c.vtable().IsModifiable)(c.as_raw(), key);
    if probing() && hr == E_NOTIMPL {
        #[cfg(feature = "acceptance")]
        CHANGES.set(CHANGES.get() + 1);
    } else if hr != S_OK {
        remember(Some("IsModifiable.quality"), hr, 0, 0, 0);
        return reject;
    }
    *accepted = control(Some(c), key, q, Some("SetValue.quality"));
    if *accepted
        && verified(
            q,
            Some("GetValue.changed.rateControl"),
            Some("GetValue.changed.quality"),
        )
        && control(
            Some(c),
            &CODECAPI_AVEncVideoForceKeyFrame,
            1,
            Some("SetValue.forceKeyFrame"),
        )
    {
        return Applied;
    }
    if q == 70
        && (verified(82, None, None) || control(Some(c), key, 82, None) && verified(82, None, None))
    {
        return Unsupported;
    }
    RestartRequired
}
#[cfg(feature = "acceptance")]
pub fn enc_shutdown_stats() -> [u32; 3] {
    SHUTDOWN.get()
}
#[cfg(feature = "acceptance")]
pub fn enc_probe_unknown_quality() {
    PROBE.set(true);
}
#[cfg(feature = "acceptance")]
pub fn enc_probe_count() -> u32 {
    CHANGES.get()
}
#[cfg(feature = "acceptance")]
pub fn enc_take_quality_failure() -> Option<(&'static str, [u32; 4])> {
    let failure = FAILURE.take();
    Some((failure.stage?, failure.fields))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn warp_shared_readback_keeps_both_mf_inputs_independent() {
        use crate::platform::{platform_close, platform_open};
        use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R8_UNORM, DXGI_SAMPLE_DESC};
        struct Runtime(Handle);
        impl Drop for Runtime {
            fn drop(&mut self) {
                unsafe {
                    platform_close(self.0);
                }
            }
        }
        unsafe {
            let (mut raw, mut mf, mut label) = (ptr::null_mut(), 0, [0u8; 128]);
            let runtime = Runtime(platform_open(1, &mut raw, &mut mf, label.as_mut_ptr(), 128));
            assert!(!runtime.0.is_null() && mf == 1);
            let device = ID3D11Device::from_raw_borrowed(&raw).unwrap();
            let dc = device.GetImmediateContext().unwrap();
            let (w, h) = (130, 96);
            let n = (w * h * 3 / 2) as usize;
            let make = |seed: u8| (0..n).map(|i| seed ^ (i as u8)).collect::<Vec<_>>();
            let left = make(0x23);
            let right = make(0xce);
            let alloc = |desc: &D3D11_TEXTURE2D_DESC, bytes: &[u8]| {
                let data = D3D11_SUBRESOURCE_DATA {
                    pSysMem: bytes.as_ptr().cast(),
                    SysMemPitch: w,
                    SysMemSlicePitch: n as u32,
                };
                let mut tex = None;
                device.CreateTexture2D(desc, Some(&data), Some(&mut tex))?;
                tex.ok_or_else(windows::core::Error::empty)
            };
            let mut desc = D3D11_TEXTURE2D_DESC {
                Width: w,
                Height: h,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_NV12,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                ..Default::default()
            };
            // WARP drivers without planar texture support can still exercise
            // both planes and row padding as H + H/2 rows of single bytes.
            let a = alloc(&desc, &left).unwrap_or_else(|_| {
                desc.Format = DXGI_FORMAT_R8_UNORM;
                desc.Height = h * 3 / 2;
                alloc(&desc, &left).unwrap()
            });
            let b = alloc(&desc, &right).unwrap();
            println!(
                "WARP NV12 readback, native planar format: {}",
                desc.Format == DXGI_FORMAT_NV12
            );
            let group = CpuReadback::default();
            let first = group.acquire((raw, w, h));
            let second = group.acquire((raw, w, h));
            let input = MFT_INPUT_STREAM_INFO::default();
            let one = first.copy_input(device, &dc, &a, desc, &input).unwrap();
            let tex = first.texture.borrow().as_ref().unwrap().clone();
            drop(first);
            let two = second.copy_input(device, &dc, &b, desc, &input).unwrap();
            assert_eq!(
                tex.as_raw(),
                second.texture.borrow().as_ref().unwrap().as_raw()
            );
            drop(tex);
            drop(second);
            assert!(group.0.borrow().upgrade().is_none());
            // Neither encoder has consumed its IMFMediaBuffer yet.
            for (sample, expected) in [(one, left), (two, right)] {
                sample.SetCurrentLength(n as u32).unwrap();
                let (mut data, mut actual) = (ptr::null_mut(), 0);
                sample.Lock(&mut data, None, Some(&mut actual)).unwrap();
                assert_eq!(actual as usize, n);
                assert!(!data.is_null());
                let bytes = slice::from_raw_parts(data, n).to_vec();
                sample.Unlock().unwrap();
                assert_eq!(bytes, expected);
            }
        }
    }
    #[test]
    fn cpu_readback_is_exclusive_and_expires_after_last_lane() {
        let group = CpuReadback::default();
        let mut d = 1u32;
        let key = (ptr::from_mut(&mut d).cast(), 1920, 1080);
        let first = group.acquire(key);
        let second = group.acquire(key);
        assert!(Rc::ptr_eq(&first, &second));
        let mapped = first.texture.borrow_mut();
        assert!(second.texture.try_borrow_mut().is_err());
        drop(mapped);
        assert!(second.texture.try_borrow_mut().is_ok());
        // Draining a single lane must not reclaim the peer's staging. The
        // replacement can use that same slot, with no MFT or converter reset.
        let previous = Rc::downgrade(&first);
        drop(first);
        let replacement = group.acquire(key);
        assert!(Rc::ptr_eq(&second, &replacement));
        drop(second);
        drop(replacement);
        assert!(previous.upgrade().is_none());
        let next = group.acquire(key);
        assert!(!previous.ptr_eq(&Rc::downgrade(&next)));
    }
    #[test]
    fn cpu_readback_never_crosses_devices_or_extents() {
        let mut a = 0u32;
        let mut b = 0u32;
        let primary = ptr::from_mut(&mut a).cast();
        let other = ptr::from_mut(&mut b).cast();
        for key in [
            (other, 1920, 1080),
            (primary, 1280, 1080),
            (primary, 1920, 720),
        ] {
            let group = CpuReadback::default();
            let first = group.acquire((primary, 1920, 1080));
            let second = group.acquire(key);
            assert!(!Rc::ptr_eq(&first, &second));
        }
    }
    #[test]
    fn readback_requires_active_quality_mode_and_successful_queries() {
        let mode = (S_OK, 19, Some(QUALITY));
        let level = (S_OK, 19, Some(70));
        assert_eq!(confirmed(mode, level), Some(70));
        assert_eq!(confirmed((S_FALSE, 19, Some(QUALITY)), level), None);
        assert_eq!(confirmed((S_OK, 19, Some(QUALITY + 1)), level), None);
        assert_eq!(confirmed(mode, (E_FAIL, 19, Some(82))), None);
        assert_eq!(confirmed(mode, (S_FALSE, 19, Some(82))), None);
        assert_eq!(confirmed(mode, (S_OK, 19, Some(101))), None);
        assert_eq!(confirmed(mode, (S_OK, 0, None)), None);
    }
    #[test]
    fn verified_quality_and_input_path_do_not_depend_on_driver_name() {
        let mut info = EncoderInfo {
            hardware: true,
            hevc: false,
            name: "DXGI Q82 / driver".to_owned(),
            adapter_pinned: false,
            dxgi: false,
            requested_bitrate: 1000,
            requested_quality: 82,
            quality_mode_set: true,
            quality_set: true,
            confirmed_quality: None,
            gop_set: true,
            b0_set: true,
        };
        assert!(info
            .to_string()
            .contains("NV12 CPU staging / requested Q82 (unverified)"));
        info.confirmed_quality = Some(70);
        assert!(info.to_string().contains("Q70 (requested Q82)"));
        info.confirmed_quality = Some(82);
        assert!(info.to_string().contains(" / Q82 / GOP30 / B0"));
    }
    #[test]
    fn packet_borrows_existing_allocation_and_releases_on_drop() {
        let mut input = vec![0u8, 0, 0, 1, 101];
        let address = input.as_ptr();
        let packet = Packet(&mut input);
        assert_eq!(packet.bytes().as_ptr(), address);
        assert_eq!(packet.as_ref(), &[0, 0, 0, 1, 101]);
        drop(packet);
        assert_eq!(input.capacity(), 0);
    }
    #[test]
    fn avc_replaces_partial_sets_and_normalizes_prefixes() {
        let mut cache = Headers::default();
        cache.inspect(&[0, 0, 1, 103, 2, 0, 0, 0, 1, 104, 4, 0, 0], false);
        let mut frame = vec![0, 0, 1, 103, 6, 0, 0, 1, 101, 8];
        cache.repair(&mut frame, false).unwrap();
        assert_eq!(
            frame,
            [0, 0, 0, 1, 103, 6, 0, 0, 0, 1, 104, 4, 0, 0, 1, 103, 6, 0, 0, 1, 101, 8]
        );
    }
    #[test]
    fn hevc_requires_vps_for_both_idr_types_only() {
        let mut cache = Headers::default();
        cache.inspect(&[0, 0, 1, 66, 1, 0, 0, 1, 68, 1], true);
        let mut non_idr = vec![0, 0, 1, 42, 1];
        cache.repair(&mut non_idr, true).unwrap();
        assert_eq!(non_idr, [0, 0, 1, 42, 1]);
        for kind in [38, 40] {
            assert!(cache.repair(&mut vec![0, 0, 1, kind, 1], true).is_err());
        }
        cache.inspect(&[0, 0, 0, 1, 64, 1], true);
        for kind in [38, 40] {
            let mut frame = vec![0, 0, 1, kind, 1];
            cache.repair(&mut frame, true).unwrap();
            let full = frame.clone();
            cache.repair(&mut frame, true).unwrap();
            assert_eq!(frame, full);
            assert_eq!(
                frame,
                [0, 0, 0, 1, 64, 1, 0, 0, 0, 1, 66, 1, 0, 0, 0, 1, 68, 1, 0, 0, 1, kind, 1]
            );
        }
    }
    #[test]
    fn thirty_frames_span_one_second() {
        assert_eq!(
            [pts(0), pts(1), pts(2), pts(3), pts(30)],
            [0, 333333, 666666, 1000000, 10000000]
        );
    }
}
