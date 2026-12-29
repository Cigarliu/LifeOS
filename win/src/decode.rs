//! Synchronous Annex B decoder. A seek feeds an IDR through its target and
//! drains the MFT. Ordered playback can retain verified lookahead instead.
use crate::encode::{
    name, packed, process_output, provides_samples, pts, subtype, write, Candidates, Output,
};
use std::{ffi::c_void, ptr};
#[cfg(feature = "playback")]
use windows::Win32::System::Variant::VARIANT;
use windows::{
    core::{Interface, GUID, HRESULT},
    Win32::{
        Foundation::*,
        Graphics::{Direct3D11::*, Dxgi::Common::DXGI_FORMAT_NV12},
        Media::MediaFoundation::*,
    },
};

type Handle = *mut c_void;
type Result<T> = std::result::Result<T, HRESULT>;
#[cfg(feature = "playback")]
type Publish = Option<unsafe extern "C" fn(Handle, Handle, u32) -> i32>;

// These strings are also emitted by the archive acceptance diagnostics.
macro_rules! check {
    ($d:expr,$stage:literal,$expr:expr) => {
        match $expr {
            Ok(v) => v,
            Err(e) => {
                $d.stage = $stage;
                return Err(e.code());
            }
        }
    };
}

struct Decoder {
    mft: Option<IMFTransform>,
    active: IMFActivate,
    manager: Option<IMFDXGIDeviceManager>,
    staging: Option<ID3D11Texture2D>,
    device: Option<ID3D11Device>,
    stream: MFT_OUTPUT_STREAM_INFO,
    width: u32,
    height: u32,
    coded_w: u32,
    coded_h: u32,
    stride: u32,
    submitted: u32,
    received: u32,
    stage: &'static str,
    name: String,
    output: &'static str,
    #[cfg(feature = "playback")]
    play: Playback,
}
#[cfg(feature = "playback")]
struct Playback {
    sink: Handle,
    publish: Publish,
    ordered: bool,
    draining: bool,
    wanted: u32,
    inputs: u64,
    status: HRESULT,
    actual_pts: i64,
}

impl Drop for Decoder {
    fn drop(&mut self) {
        unsafe {
            if let Some(m) = self.mft.take() {
                let _ = m.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
                let _ = m.ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
                if self.manager.is_some() {
                    let _ = m.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, 0);
                }
            }
            let _ = self.active.ShutdownObject();
        }
    }
}

impl Decoder {
    unsafe fn open(
        device: Option<&ID3D11Device>,
        width: u32,
        height: u32,
        hevc: bool,
    ) -> std::result::Result<Self, (&'static str, HRESULT)> {
        let mut choices = Candidates::default();
        let input = MFT_REGISTER_TYPE_INFO {
            guidMajorType: MFMediaType_Video,
            guidSubtype: subtype(hevc),
        };
        MFTEnumEx(MFT_CATEGORY_VIDEO_DECODER,MFT_ENUM_FLAG_SYNCMFT|MFT_ENUM_FLAG_LOCALMFT|MFT_ENUM_FLAG_SORTANDFILTER,Some(&input),None,&mut choices.list,&mut choices.count)
            .map_err(|e|("MFTEnumEx(MFT_CATEGORY_VIDEO_DECODER, MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_LOCALMFT | MFT_ENUM_FLAG_SORTANDFILTER, &input, nullptr, &choices.items, &choices.count)",e.code()))?;
        let mut last = (
            if hevc {
                "No Windows HEVC decoder (check HEVC Video Extensions)"
            } else {
                "No Windows AVC decoder"
            },
            MF_E_TOPO_CODEC_NOT_FOUND,
        );
        for gpu in [true, false] {
            if gpu && device.is_none() {
                continue;
            }
            for a in choices.iter() {
                let mut d = Self {
                    mft: None,
                    active: a.clone(),
                    manager: None,
                    staging: None,
                    device: device.cloned(),
                    stream: Default::default(),
                    width,
                    height,
                    coded_w: 0,
                    coded_h: 0,
                    stride: 0,
                    submitted: 0,
                    received: 0,
                    stage: last.0,
                    name: String::new(),
                    output: "output untested",
                    #[cfg(feature = "playback")]
                    play: Playback {
                        sink: ptr::null_mut(),
                        publish: None,
                        ordered: false,
                        draining: false,
                        wanted: 0,
                        inputs: 0,
                        status: S_OK,
                        actual_pts: -1,
                    },
                };
                match d.setup(&input.guidSubtype, gpu) {
                    Ok(()) => {
                        d.name = name::<128>(a, "Windows Media Foundation");
                        return Ok(d);
                    }
                    Err(e) => last = (d.stage, e),
                }
            }
        }
        Err(last)
    }
    unsafe fn describe(&self, dst: *mut u8, cap: i32) {
        let mode = if self.manager.is_some() {
            "D3D11 manager accepted"
        } else {
            "system MFT"
        };
        write(
            dst,
            cap,
            &format!("{} / {mode} / {}", self.name, self.output),
        );
    }

    unsafe fn setup(&mut self, format: &GUID, gpu: bool) -> Result<()> {
        self.mft = Some(check!(
            self,
            "active->ActivateObject(IID_PPV_ARGS(&mft))",
            self.active.ActivateObject()
        ));
        let m = self.mft.as_ref().ok_or(E_FAIL)?;
        #[cfg(feature = "playback")]
        if *format == MFVideoFormat_H264 {
            if let Ok(attrs) = m.GetAttributes() {
                let _ = attrs.SetUINT32(&MF_LOW_LATENCY, 1);
            }
            low_latency(m);
        }
        if gpu {
            let attr = check!(self, "mft->GetAttributes(&attr)", m.GetAttributes());
            if check!(
                self,
                "attr->GetUINT32(MF_SA_D3D11_AWARE, &aware)",
                attr.GetUINT32(&MF_SA_D3D11_AWARE)
            ) == 0
            {
                return Err(E_NOINTERFACE);
            }
            let mut token = 0;
            check!(
                self,
                "MFCreateDXGIDeviceManager(&token, &manager)",
                MFCreateDXGIDeviceManager(&mut token, &mut self.manager)
            );
            let manager = self.manager.as_ref().ok_or(E_FAIL)?;
            check!(
                self,
                "manager->ResetDevice(device.Get(), token)",
                manager.ResetDevice(self.device.as_ref().ok_or(E_FAIL)?, token)
            );
            check!(self,"mft->ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, reinterpret_cast<ULONG_PTR>(manager.Get()))",m.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER,manager.as_raw() as usize));
        }
        let input = check!(self, "MFCreateMediaType(&in)", MFCreateMediaType());
        check!(
            self,
            "in->SetGUID(MF_MT_MAJOR_TYPE, MFMediaType_Video)",
            input.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
        );
        check!(
            self,
            "in->SetGUID(MF_MT_SUBTYPE, subtype)",
            input.SetGUID(&MF_MT_SUBTYPE, format)
        );
        check!(
            self,
            "MFSetAttributeSize(in.Get(), MF_MT_FRAME_SIZE, width, height)",
            input.SetUINT64(&MF_MT_FRAME_SIZE, packed(self.width, self.height))
        );
        check!(
            self,
            "MFSetAttributeRatio(in.Get(), MF_MT_FRAME_RATE, 30, 1)",
            input.SetUINT64(&MF_MT_FRAME_RATE, packed(30, 1))
        );
        check!(
            self,
            "MFSetAttributeRatio(in.Get(), MF_MT_PIXEL_ASPECT_RATIO, 1, 1)",
            input.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, packed(1, 1))
        );
        check!(
            self,
            "in->SetUINT32(MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive)",
            input.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as _)
        );
        check!(
            self,
            "mft->SetInputType(0, in.Get(), 0)",
            m.SetInputType(0, &input, 0)
        );
        self.negotiate()?;
        self.message(
            MFT_MESSAGE_NOTIFY_BEGIN_STREAMING,
            "mft->ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)",
        )
    }
    unsafe fn message(&mut self, kind: MFT_MESSAGE_TYPE, stage: &'static str) -> Result<()> {
        self.mft
            .as_ref()
            .ok_or(E_FAIL)?
            .ProcessMessage(kind, 0)
            .map_err(|e| {
                self.stage = stage;
                e.code()
            })
    }
    unsafe fn negotiate(&mut self) -> Result<()> {
        self.stage = "negotiating NV12";
        let m = self.mft.as_ref().ok_or(E_FAIL)?;
        for i in 0..128 {
            let ty = m.GetOutputAvailableType(0, i).map_err(|e| e.code())?;
            if ty.GetGUID(&MF_MT_SUBTYPE).ok() != Some(MFVideoFormat_NV12)
                || m.SetOutputType(0, &ty, 0).is_err()
            {
                continue;
            }
            self.stream = check!(
                self,
                "mft->GetOutputStreamInfo(0, &stream)",
                m.GetOutputStreamInfo(0)
            );
            let size = ty
                .GetUINT64(&MF_MT_FRAME_SIZE)
                .unwrap_or(packed(self.width, self.height));
            self.coded_w = (size >> 32) as u32;
            self.coded_h = size as u32;
            self.stride = ty.GetUINT32(&MF_MT_DEFAULT_STRIDE).unwrap_or(self.coded_w);
            return Ok(());
        }
        Err(MF_E_INVALIDMEDIATYPE)
    }
    unsafe fn sample(&mut self, bytes: u32, alignment: u32, input: *const u8) -> Result<IMFSample> {
        let buf = check!(
            self,
            "MFCreateAlignedMemoryBuffer(bytes, alignment, &buf)",
            MFCreateAlignedMemoryBuffer(bytes, alignment)
        );
        if !input.is_null() {
            let mut dst = ptr::null_mut();
            check!(
                self,
                "buf->Lock(&dst, nullptr, nullptr)",
                buf.Lock(&mut dst, None, None)
            );
            if dst.is_null() {
                let _ = buf.Unlock();
                return Err(E_UNEXPECTED);
            }
            ptr::copy_nonoverlapping(input, dst, bytes as usize);
            check!(self, "buf->Unlock()", buf.Unlock());
            check!(
                self,
                "buf->SetCurrentLength(bytes)",
                buf.SetCurrentLength(bytes)
            );
        }
        let s = check!(self, "MFCreateSample(&s)", MFCreateSample());
        check!(self, "s->AddBuffer(buf.Get())", s.AddBuffer(&buf));
        Ok(s)
    }
    unsafe fn pump(&mut self, last: &mut Option<IMFSample>, keep: bool) -> Result<()> {
        for _ in 0..512 {
            let sample = if provides_samples(&self.stream) {
                None
            } else {
                Some(self.sample(self.stream.cbSize, self.stream.cbAlignment, ptr::null())?)
            };
            let s = match process_output(self.mft.as_ref().ok_or(E_FAIL)?, 0, sample, false) {
                Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(()),
                Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                    self.negotiate()?;
                    continue;
                }
                Err(e) => {
                    self.stage = "ProcessOutput";
                    return Err(e.code());
                }
                Ok(Output::NoSample) => continue,
                Ok(Output::Missing) => {
                    self.stage = "unexpected output count";
                    return Err(E_FAIL);
                }
                Ok(Output::Sample(s)) => s,
            };
            self.received += 1;
            if self.received > self.submitted {
                self.stage = "unexpected output count";
                return Err(E_FAIL);
            }
            #[cfg(feature = "playback")]
            if self.play.ordered {
                self.play.actual_pts = -1;
                self.play.actual_pts =
                    check!(self, "s->GetSampleTime(&actualPts)", s.GetSampleTime());
                if self.play.actual_pts != pts(self.received - 1) {
                    self.stage = "PTS";
                    return Err(E_FAIL);
                }
                if s.GetUINT32(&MFSampleExtension_FrameCorruption).unwrap_or(0) != 0 {
                    self.stage = "corruption";
                    return Err(E_FAIL);
                }
                if self.received > 1
                    && s.GetUINT32(&MFSampleExtension_Discontinuity).unwrap_or(0) != 0
                {
                    self.stage = "discontinuity";
                    return Err(E_FAIL);
                }
                if self.play.wanted == self.received {
                    *last = Some(s);
                    return Ok(());
                }
                continue;
            }
            if keep {
                *last = Some(s);
            }
        }
        self.stage = "decoder failed to drain";
        Err(E_FAIL)
    }
    unsafe fn texture(&mut self, dxgi: &IMFDXGIBuffer, dst: *mut u8) -> Result<()> {
        let mut raw = ptr::null_mut();
        check!(
            self,
            "dxgi->GetResource(IID_PPV_ARGS(&tex))",
            dxgi.GetResource(&ID3D11Texture2D::IID, &mut raw)
        );
        if raw.is_null() {
            return Err(E_UNEXPECTED);
        }
        let tex = ID3D11Texture2D::from_raw(raw);
        let index = check!(
            self,
            "dxgi->GetSubresourceIndex(&index)",
            dxgi.GetSubresourceIndex()
        );
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        tex.GetDesc(&mut desc);
        if desc.Format != DXGI_FORMAT_NV12 || desc.Width < self.width || desc.Height < self.height {
            self.stage = "unexpected DXGI surface";
            return Err(MF_E_INVALIDMEDIATYPE);
        }
        #[cfg(feature = "playback")]
        if let Some(publish) = self.play.publish {
            if publish(self.play.sink, tex.as_raw(), index) != 0 {
                self.output = "DXGI NV12 to D3D11";
                return Ok(());
            }
        }
        if dst.is_null() {
            return Err(E_NOINTERFACE);
        }
        let owner = check!(self, "tex->GetDevice(&owner)", tex.GetDevice());
        let mut old = D3D11_TEXTURE2D_DESC::default();
        if let Some(t) = &self.staging {
            t.GetDesc(&mut old);
        }
        if self.staging.is_none() || old.Width != desc.Width || old.Height != desc.Height {
            self.staging = None;
            desc.ArraySize = 1;
            desc.MipLevels = 1;
            desc.Usage = D3D11_USAGE_STAGING;
            desc.BindFlags = 0;
            desc.MiscFlags = 0;
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as _;
            check!(
                self,
                "owner->CreateTexture2D(&desc, nullptr, &staging)",
                owner.CreateTexture2D(&desc, None, Some(&mut self.staging))
            );
        }
        let t = self.staging.as_ref().ok_or(E_FAIL)?;
        let ctx = check!(
            self,
            "owner->GetImmediateContext(&ctx)",
            owner.GetImmediateContext()
        );
        ctx.CopySubresourceRegion(t, 0, 0, 0, 0, &tex, index, None);
        let mut map = D3D11_MAPPED_SUBRESOURCE::default();
        check!(
            self,
            "ctx->Map(staging.Get(), 0, D3D11_MAP_READ, 0, &mapped)",
            ctx.Map(t, 0, D3D11_MAP_READ, 0, Some(&mut map))
        );
        let valid = !map.pData.is_null() && map.RowPitch >= self.width;
        if valid {
            planes(
                dst,
                map.pData.cast(),
                self.width,
                self.height,
                map.RowPitch,
                desc.Height,
            );
        }
        ctx.Unmap(t, 0);
        if !valid {
            self.stage = "invalid NV12 layout";
            return Err(MF_E_BUFFERTOOSMALL);
        }
        self.output = "DXGI NV12 readback";
        Ok(())
    }
    unsafe fn read(&mut self, s: &IMFSample, dst: *mut u8) -> Result<()> {
        let b = check!(
            self,
            "s->GetBufferByIndex(0, &buffer)",
            s.GetBufferByIndex(0)
        );
        if let Ok(dxgi) = b.cast::<IMFDXGIBuffer>() {
            return self.texture(&dxgi, dst);
        }
        if dst.is_null() {
            return Err(E_NOINTERFACE);
        }
        drop(b);
        let b = check!(
            self,
            "s->ConvertToContiguousBuffer(&buffer)",
            s.ConvertToContiguousBuffer()
        );
        let (mut src, mut size) = (ptr::null_mut(), 0);
        check!(
            self,
            "buffer->Lock(&bytes, nullptr, &size)",
            b.Lock(&mut src, None, Some(&mut size))
        );
        let layout = layout(
            size,
            self.width,
            self.height,
            self.coded_w,
            self.coded_h,
            self.stride,
        );
        if let Some((pitch, lines)) = layout {
            if !src.is_null() {
                planes(dst, src, self.width, self.height, pitch, lines);
            }
        }
        check!(self, "buffer->Unlock()", b.Unlock());
        if src.is_null() || layout.is_none() {
            self.stage = "invalid NV12 layout";
            return Err(MF_E_BUFFERTOOSMALL);
        }
        self.output = "system-memory NV12";
        Ok(())
    }
    unsafe fn feed(
        &mut self,
        data: *const u8,
        n: i32,
        last: &mut Option<IMFSample>,
        keep: bool,
    ) -> Result<()> {
        if data.is_null() || n <= 0 {
            self.stage = "invalid access unit";
            return Err(E_INVALIDARG);
        }
        let input = self.sample(n as u32, 0, data)?;
        if self.submitted == 0 {
            self.message(
                MFT_MESSAGE_NOTIFY_START_OF_STREAM,
                "mft->ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)",
            )?;
            check!(
                self,
                "in->SetUINT32(MFSampleExtension_Discontinuity, TRUE)",
                input.SetUINT32(&MFSampleExtension_Discontinuity, 1)
            );
            check!(
                self,
                "in->SetUINT32(MFSampleExtension_CleanPoint, TRUE)",
                input.SetUINT32(&MFSampleExtension_CleanPoint, 1)
            );
        }
        check!(
            self,
            "in->SetSampleTime(submitted*10000000LL/30)",
            input.SetSampleTime(pts(self.submitted))
        );
        check!(
            self,
            "in->SetSampleDuration((submitted+1)*10000000LL/30 - submitted*10000000LL/30)",
            input.SetSampleDuration(pts(self.submitted + 1) - pts(self.submitted))
        );
        let mut r = self.mft.as_ref().ok_or(E_FAIL)?.ProcessInput(0, &input, 0);
        if matches!(&r, Err(e) if e.code()==MF_E_NOTACCEPTING) {
            self.pump(last, false)?;
            if last.is_some() {
                return Ok(());
            }
            r = self.mft.as_ref().ok_or(E_FAIL)?.ProcessInput(0, &input, 0);
        }
        check!(self, "ProcessInput", r);
        self.submitted += 1;
        #[cfg(feature = "playback")]
        {
            self.play.inputs += 1;
        }
        self.pump(last, keep)
    }
    unsafe fn drain(&mut self) -> Result<()> {
        self.message(
            MFT_MESSAGE_NOTIFY_END_OF_STREAM,
            "mft->ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0)",
        )?;
        self.message(
            MFT_MESSAGE_COMMAND_DRAIN,
            "mft->ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0)",
        )
    }
    unsafe fn frame(&mut self, data: *const u8, n: i32, dst: *mut u8) -> Result<()> {
        #[cfg(feature = "playback")]
        if self.play.ordered {
            return Err(E_UNEXPECTED);
        }
        let mut last = None;
        self.feed(data, n, &mut last, !dst.is_null())?;
        if dst.is_null() {
            return Ok(());
        }
        self.drain()?;
        self.pump(&mut last, true)?;
        if last.is_none() || self.received != self.submitted {
            self.stage = "drained frame count mismatch";
            return Err(E_FAIL);
        }
        self.read(last.as_ref().ok_or(E_FAIL)?, dst)?;
        drop(last);
        self.flush()
    }
    unsafe fn flush(&mut self) -> Result<()> {
        self.message(
            MFT_MESSAGE_COMMAND_FLUSH,
            "mft->ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0)",
        )?;
        self.submitted = 0;
        self.received = 0;
        Ok(())
    }
    #[cfg(feature = "playback")]
    unsafe fn step(
        &mut self,
        data: *const u8,
        n: i32,
        ordinal: u32,
        target: u32,
        fallback: *mut u8,
    ) -> Result<HRESULT> {
        if !fallback.is_null() && self.width * self.height > 1920 * 1200 {
            return Err(E_INVALIDARG);
        }
        if !self.play.ordered {
            if self.submitted != 0
                || self.received != 0
                || ordinal != 1
                || (self.manager.is_none() && fallback.is_null())
            {
                return Err(E_UNEXPECTED);
            }
            self.play.ordered = true;
            low_latency(self.mft.as_ref().ok_or(E_FAIL)?);
        }
        if ordinal > self.submitted + 1 || ordinal > 36 || (target != 0 && target <= self.received)
        {
            return Err(E_UNEXPECTED);
        }
        self.play.wanted = target;
        let mut out = None;
        if ordinal == 0 {
            if self.play.draining || target == 0 || target > self.submitted {
                return Err(E_UNEXPECTED);
            }
            self.drain()?;
            self.play.draining = true;
            self.pump(&mut out, false)
                .inspect_err(|_| self.stage = "pump(out, false)")?;
        } else if ordinal > self.submitted {
            if self.play.draining {
                return Err(E_UNEXPECTED);
            }
            self.feed(data, n, &mut out, false)
                .inspect_err(|_| self.stage = "feed(data, size, out, false)")?;
        } else if target != 0 && ordinal == target {
            self.pump(&mut out, false)
                .inspect_err(|_| self.stage = "pump(out, false)")?;
        }
        let Some(s) = out else {
            return if !self.play.draining || target == 0 {
                Ok(S_FALSE)
            } else {
                Err(E_FAIL)
            };
        };
        if target == 0 || self.received != target {
            return Err(E_UNEXPECTED);
        }
        self.read(&s, fallback)
            .inspect_err(|_| self.stage = "read(out.Get(), fallback)")?;
        Ok(S_OK)
    }
}

#[cfg(feature = "playback")]
unsafe fn low_latency(m: &IMFTransform) {
    if let Ok(codec) = m.cast::<ICodecAPI>() {
        let _ = codec.SetValue(&CODECAPI_AVLowLatencyMode, &VARIANT::from(true));
    }
}

// IMF2DBuffer can remove row padding or crop a coded 1088-line buffer to 1080.
fn layout(size: u32, w: u32, h: u32, cw: u32, ch: u32, stride: u32) -> Option<(u32, u32)> {
    let extent = |x: u32, y: u32| x as u128 * y as u128 * 3 / 2;
    let (pitch, lines) = if size as u128 == extent(w, h) {
        (w, h)
    } else if size as u128 == extent(cw, ch) {
        (cw, ch)
    } else {
        (stride, ch)
    };
    (pitch >= w && lines >= h && extent(pitch, lines) <= size as u128).then_some((pitch, lines))
}
unsafe fn planes(dst: *mut u8, src: *const u8, w: u32, h: u32, pitch: u32, lines: u32) {
    let (w, h, pitch, lines) = (w as usize, h as usize, pitch as usize, lines as usize);
    for y in 0..h {
        ptr::copy_nonoverlapping(src.add(y * pitch), dst.add(y * w), w);
    }
    for y in 0..h / 2 {
        ptr::copy_nonoverlapping(src.add((lines + y) * pitch), dst.add((h + y) * w), w);
    }
}

#[no_mangle]
pub unsafe extern "C" fn dec_open(
    device: Handle,
    w: i32,
    h: i32,
    hevc: i32,
    info: *mut u8,
    cap: i32,
) -> Handle {
    if !(1..=16384).contains(&w) || !(1..=16384).contains(&h) || (w | h) & 1 != 0 {
        write(info, cap, "Invalid NV12 dimensions");
        return ptr::null_mut();
    }
    match Decoder::open(
        ID3D11Device::from_raw_borrowed(&device),
        w as _,
        h as _,
        hevc != 0,
    ) {
        Ok(d) => {
            d.describe(info, cap);
            Box::into_raw(Box::new(d)).cast()
        }
        Err((stage, hr)) => {
            write(info, cap, &format!("MF decode {stage} (0x{:08X})", hr.0));
            ptr::null_mut()
        }
    }
}
#[no_mangle]
pub unsafe extern "C" fn dec_frame(
    h: Handle,
    data: *const u8,
    n: i32,
    dst: *mut u8,
    err: *mut u8,
    cap: i32,
) -> i32 {
    let Some(d) = h.cast::<Decoder>().as_mut() else {
        return 0;
    };
    if let Err(hr) = d.frame(data, n, dst) {
        write(
            err,
            cap,
            &format!(
                "MF decode {} (0x{:08X}, {}/{})",
                d.stage, hr.0, d.received, d.submitted
            ),
        );
        return 0;
    }
    if !dst.is_null() {
        d.describe(err, cap);
    }
    1
}
#[no_mangle]
pub unsafe extern "C" fn dec_close(h: Handle) {
    if !h.is_null() {
        drop(Box::from_raw(h.cast::<Decoder>()));
    }
}

#[cfg(feature = "playback")]
#[no_mangle]
pub unsafe extern "C" fn dec_surface(
    h: Handle,
    data: *const u8,
    n: i32,
    fallback: *mut u8,
    err: *mut u8,
    cap: i32,
    sink: Handle,
    publish: Publish,
) -> i32 {
    if h.is_null() || fallback.is_null() {
        return 0;
    }
    let d = h.cast::<Decoder>();
    (*d).play.sink = sink;
    (*d).play.publish = publish;
    let r = dec_frame(h, data, n, fallback, err, cap);
    (*d).play.sink = ptr::null_mut();
    (*d).play.publish = None;
    r
}
#[cfg(feature = "playback")]
#[no_mangle]
pub unsafe extern "C" fn dec_cancel(h: Handle) -> i32 {
    let Some(d) = h.cast::<Decoder>().as_mut() else {
        return 0;
    };
    if d.flush().is_err() {
        return 0;
    }
    d.play.wanted = 0;
    d.play.ordered = false;
    d.play.draining = false;
    d.play.actual_pts = -1;
    1
}
#[cfg(feature = "playback")]
#[no_mangle]
pub unsafe extern "C" fn dec_inputs(h: Handle) -> u64 {
    h.cast::<Decoder>().as_ref().map_or(0, |d| d.play.inputs)
}
#[cfg(feature = "playback")]
#[no_mangle]
pub unsafe extern "C" fn dec_issue(h: Handle, out: *mut u8, cap: i32) {
    if let Some(d) = h.cast::<Decoder>().as_ref() {
        write(
            out,
            cap,
            &format!(
                "{} hr=0x{:08X} in={} out={} want={} pts={}",
                d.stage, d.play.status.0, d.submitted, d.received, d.play.wanted, d.play.actual_pts
            ),
        );
    }
}
#[cfg(feature = "playback")]
#[no_mangle]
pub unsafe extern "C" fn dec_step(
    h: Handle,
    data: *const u8,
    n: i32,
    ordinal: u32,
    target: u32,
    fallback: *mut u8,
    sink: Handle,
    publish: Publish,
) -> i32 {
    let Some(d) = h.cast::<Decoder>().as_mut() else {
        return 0;
    };
    d.play.sink = sink;
    d.play.publish = publish;
    d.stage = "ordinal";
    d.play.status = d
        .step(data, n, ordinal, target, fallback)
        .unwrap_or_else(|e| e);
    d.play.sink = ptr::null_mut();
    d.play.publish = None;
    match d.play.status {
        S_FALSE => 1,
        hr if hr.is_err() => 0,
        _ => 2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nv12_padded_and_cropped_layouts() {
        assert_eq!(layout(24, 4, 4, 4, 6, 8), Some((4, 4)));
        assert_eq!(layout(36, 4, 4, 4, 6, 8), Some((4, 6)));
        assert_eq!(layout(72, 4, 4, 4, 6, 8), Some((8, 6)));
        assert_eq!(layout(71, 4, 4, 4, 6, 8), None);
        assert_eq!(layout(32, 4, 4, 4, 6, 3), None);
        let mut dst = [0u8; 6];
        let src = [
            1, 2, 0, 0, 3, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 5, 6, 0, 0, 0, 0, 0, 0,
        ];
        unsafe {
            planes(dst.as_mut_ptr(), src.as_ptr(), 2, 2, 4, 4);
        }
        assert_eq!(dst, [1, 2, 3, 4, 5, 6]);
    }
}
