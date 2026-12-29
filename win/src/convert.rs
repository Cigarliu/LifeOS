//! The returned NV12 texture is borrowed until the next blit. The encoder
//! must copy it to its own sample before asking for another conversion.
use crate::encode::write;
use std::{ffi::c_void, mem::ManuallyDrop, ptr::null_mut};
use windows::{
    core::{Interface, Result as WinResult},
    Win32::{
        Foundation::RECT,
        Graphics::{Direct3D11::*, Dxgi::Common::*},
    },
};

type Handle = *mut c_void;
type Result<T> = std::result::Result<T, String>;
const SOURCE: DXGI_FORMAT = DXGI_FORMAT_B8G8R8A8_UNORM;
const TARGET: DXGI_FORMAT = DXGI_FORMAT_NV12;
const SOURCE_SPACE: DXGI_COLOR_SPACE_TYPE = DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709;
const TARGET_SPACE: DXGI_COLOR_SPACE_TYPE = DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P601;

fn check<T>(result: WinResult<T>, stage: &str) -> Result<T> {
    result.map_err(|e| format!("D3D11 VideoProcessor {stage} failed: 0x{:08X}", e.code().0))
}

struct Input {
    texture: ID3D11Texture2D,
    view: ID3D11VideoProcessorInputView,
}

struct Converter {
    video: ID3D11VideoDevice,
    context: ID3D11VideoContext1,
    formats: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
    target: ID3D11Texture2D,
    input: Option<Input>,
    // Equal-size displays alternate between two live BGRA textures.
    #[cfg(feature = "playback")]
    alternate: Option<Input>,
    output: ID3D11VideoProcessorOutputView,
    index: u32,
    width: u32,
    height: u32,
}

impl Converter {
    unsafe fn open(raw: Handle, w: i32, h: i32) -> Result<Self> {
        if raw.is_null() || !(2..=8192).contains(&w) || !(2..=8192).contains(&h) || (w | h) & 1 != 0
        {
            return Err("D3D11 NV12 requires a device and even dimensions".into());
        }
        let (width, height) = (w as u32, h as u32);
        let device = ID3D11Device::from_raw_borrowed(&raw).ok_or("D3D11 device missing")?;
        let video: ID3D11VideoDevice = check(device.cast(), "device query")?;
        let context: ID3D11VideoContext1 = check(
            device.GetImmediateContext().and_then(|ctx| ctx.cast()),
            "video context query",
        )?;
        // Matching nominal rates avoid frame synthesis. The codec owns timing.
        let rate = DXGI_RATIONAL {
            Numerator: 30,
            Denominator: 1,
        };
        let content = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: rate,
            OutputFrameRate: rate,
            InputWidth: width,
            InputHeight: height,
            OutputWidth: width,
            OutputHeight: height,
            Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
        };
        let formats = check(
            video.CreateVideoProcessorEnumerator(&content),
            "format enumeration",
        )?;
        let input_flags = check(formats.CheckVideoProcessorFormat(SOURCE), "BGRA query")?;
        let output_flags = check(formats.CheckVideoProcessorFormat(TARGET), "NV12 query")?;
        if input_flags & D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT_INPUT.0 as u32 == 0
            || output_flags & D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT_OUTPUT.0 as u32 == 0
        {
            return Err("D3D11 VideoProcessor lacks BGRA input or NV12 output".into());
        }
        if let Ok(extended) = formats.cast::<ID3D11VideoProcessorEnumerator1>() {
            let supported = check(
                extended.CheckVideoProcessorFormatConversion(
                    SOURCE,
                    SOURCE_SPACE,
                    TARGET,
                    TARGET_SPACE,
                ),
                "BT.601 conversion query",
            )?;
            if !supported.as_bool() {
                return Err("D3D11 VideoProcessor rejects BGRA to limited BT.601 NV12".into());
            }
        }
        let processor = check(video.CreateVideoProcessor(&formats, 0), "creation")?;
        let bounds = RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: h,
        };
        context.VideoProcessorSetStreamFrameFormat(
            &processor,
            0,
            D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
        );
        context.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
        context.VideoProcessorSetStreamSourceRect(&processor, 0, true, Some(&bounds));
        context.VideoProcessorSetStreamDestRect(&processor, 0, true, Some(&bounds));
        context.VideoProcessorSetOutputTargetRect(&processor, true, Some(&bounds));
        context.VideoProcessorSetStreamColorSpace1(&processor, 0, SOURCE_SPACE);
        context.VideoProcessorSetOutputColorSpace1(&processor, TARGET_SPACE);
        if context.VideoProcessorGetStreamColorSpace1(&processor, 0) != SOURCE_SPACE
            || context.VideoProcessorGetOutputColorSpace1(&processor) != TARGET_SPACE
        {
            return Err("D3D11 VideoProcessor color-space verification failed".into());
        }
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Format: TARGET,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
            ..Default::default()
        };
        let mut target = None;
        check(
            device.CreateTexture2D(&desc, None, Some(&mut target)),
            "NV12 target",
        )?;
        let target = target.ok_or("D3D11 NV12 target missing")?;
        let view = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
            ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        let mut output = None;
        check(
            video.CreateVideoProcessorOutputView(&target, &formats, &view, Some(&mut output)),
            "NV12 output view",
        )?;
        Ok(Self {
            video,
            context,
            formats,
            processor,
            target,
            input: None,
            #[cfg(feature = "playback")]
            alternate: None,
            output: output.ok_or("D3D11 NV12 output view missing")?,
            index: 0,
            width,
            height,
        })
    }

    unsafe fn frame(&mut self, raw: Handle) -> Result<Handle> {
        let texture =
            ID3D11Texture2D::from_raw_borrowed(&raw).ok_or("D3D11 VideoProcessor input missing")?;
        #[cfg(feature = "playback")]
        if self
            .alternate
            .as_ref()
            .is_some_and(|input| input.texture.as_raw() == raw)
        {
            std::mem::swap(&mut self.input, &mut self.alternate);
        }
        if !self
            .input
            .as_ref()
            .is_some_and(|input| input.texture.as_raw() == raw)
        {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            texture.GetDesc(&mut desc);
            if desc.Width != self.width
                || desc.Height != self.height
                || desc.Format != SOURCE
                || desc.MipLevels != 1
                || desc.ArraySize != 1
                || desc.SampleDesc.Count != 1
            {
                return Err("D3D11 VideoProcessor expected matching BGRA texture".into());
            }
            let view = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                ..Default::default()
            };
            let mut next = None;
            check(
                self.video.CreateVideoProcessorInputView(
                    texture,
                    &self.formats,
                    &view,
                    Some(&mut next),
                ),
                "BGRA input view",
            )?;
            let input = Input {
                texture: texture.clone(),
                view: next.ok_or("D3D11 BGRA input view missing")?,
            };
            #[cfg(feature = "playback")]
            {
                self.alternate = self.input.take();
            }
            self.input = Some(input);
        }
        let input = self
            .input
            .as_ref()
            .ok_or("D3D11 VideoProcessor input missing")?;
        // The stream borrows the cached view for this call only. Its COM
        // reference stays owned by Input, including on failed blits.
        let stream = D3D11_VIDEO_PROCESSOR_STREAM {
            Enable: true.into(),
            InputFrameOrField: self.index,
            pInputSurface: ManuallyDrop::new(Some(std::ptr::read(&input.view))),
            ..Default::default()
        };
        check(
            self.context
                .VideoProcessorBlt(&self.processor, &self.output, self.index, &[stream]),
            "blit",
        )?;
        self.index = self.index.wrapping_add(1);
        Ok(self.target.as_raw())
    }
}

#[no_mangle]
pub unsafe extern "C" fn convert_new(
    device: Handle,
    w: i32,
    h: i32,
    err: *mut u8,
    cap: i32,
) -> Handle {
    match Converter::open(device, w, h) {
        Ok(converter) => Box::into_raw(Box::new(converter)).cast(),
        Err(e) => {
            write(err, cap, &e);
            null_mut()
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn convert_frame(
    ctx: Handle,
    bgra: Handle,
    err: *mut u8,
    cap: i32,
) -> Handle {
    let Some(converter) = ctx.cast::<Converter>().as_mut() else {
        write(err, cap, "D3D11 conversion context missing");
        return null_mut();
    };
    converter.frame(bgra).unwrap_or_else(|e| {
        write(err, cap, &e);
        null_mut()
    })
}

#[no_mangle]
pub unsafe extern "C" fn convert_free(ctx: Handle) {
    if !ctx.is_null() {
        drop(Box::from_raw(ctx.cast::<Converter>()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reports_invalid_input_without_overwriting_error_capacity() {
        let mut message = [255; 9];
        unsafe {
            assert!(convert_new(null_mut(), 3, 2, message.as_mut_ptr(), 8).is_null());
            assert_eq!(&message[..8], b"D3D11 N\0");
            assert_eq!(message[8], 255);
            assert!(convert_frame(null_mut(), null_mut(), null_mut(), 0).is_null());
            convert_free(null_mut());
        }
    }
}
