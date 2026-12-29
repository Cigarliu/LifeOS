// D3D11 conversion for the Media Foundation benchmark. The caller must copy
// the borrowed output to an encoder-owned sample before calling convert_frame
// again. All resources and commands stay on the supplied D3D11 device.
#include "lab.h"
#include <windows.h>
#include <d3d11_1.h>
#include <dxgi1_4.h>
#include <wrl/client.h>
#include <cstdio>
#include <memory>
#include <stdexcept>

namespace {
using Microsoft::WRL::ComPtr;
constexpr auto source_format = DXGI_FORMAT_B8G8R8A8_UNORM;
constexpr auto target_format = DXGI_FORMAT_NV12;
constexpr auto source_space = DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709;
constexpr auto target_space = DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P601;

void check(HRESULT hr, const char* stage) {
    if (SUCCEEDED(hr)) return;
    char message[192]{};
    std::snprintf(message,sizeof(message),"D3D11 VideoProcessor %s failed: 0x%08X",
                  stage, static_cast<unsigned>(hr));
    throw std::runtime_error(message);
}

void report(char* err, int cap) noexcept {
    if (!err || cap < 1) return;
    try { throw; }
    catch (const std::exception& e) { std::snprintf(err,cap,"%s",e.what()); }
    catch (...) { std::snprintf(err,cap,"D3D11 VideoProcessor error"); }
}

struct Converter {
    ComPtr<ID3D11VideoDevice> video;
    ComPtr<ID3D11VideoContext1> context;
    ComPtr<ID3D11VideoProcessorEnumerator> formats;
    ComPtr<ID3D11VideoProcessor> processor;
    ComPtr<ID3D11Texture2D> source, target;
    ComPtr<ID3D11VideoProcessorInputView> input;
#ifdef LIFEOS_PLAYBACK
    // A recorder with equal displays alternates between two already-live
    // BGRA surfaces. Reuse both views, not two processors and NV12 targets.
    ComPtr<ID3D11Texture2D> alternate;
    ComPtr<ID3D11VideoProcessorInputView> alternateInput;
#endif
    ComPtr<ID3D11VideoProcessorOutputView> output;
    UINT index = 0, width = 0, height = 0;

    void open(ID3D11Device* device, int w, int h) {
        if (!device || w < 2 || h < 2 || w > 8192 || h > 8192 || ((w|h)&1))
            throw std::runtime_error("D3D11 NV12 requires a device and even dimensions");
        width = UINT(w); height = UINT(h);
        check(device->QueryInterface(IID_PPV_ARGS(&video)), "device query");
        ComPtr<ID3D11DeviceContext> immediate;
        device->GetImmediateContext(&immediate);
        check(immediate.As(&context), "video context query");
        D3D11_VIDEO_PROCESSOR_CONTENT_DESC content{};
        content.InputFrameFormat = D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE;
        // Equal nominal rates, no motion adaptive processing or frame synthesis.
        // The timeline and the codec's frame rate are independent of this blit.
        content.InputFrameRate = {30,1};
        content.OutputFrameRate = content.InputFrameRate;
        content.InputWidth = content.OutputWidth = width;
        content.InputHeight = content.OutputHeight = height;
        content.Usage = D3D11_VIDEO_USAGE_PLAYBACK_NORMAL;
        check(video->CreateVideoProcessorEnumerator(&content,&formats), "format enumeration");
        UINT in_flags = 0, out_flags = 0;
        check(formats->CheckVideoProcessorFormat(source_format,&in_flags), "BGRA query");
        check(formats->CheckVideoProcessorFormat(target_format,&out_flags), "NV12 query");
        if (!(in_flags & D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT_INPUT) ||
            !(out_flags & D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT_OUTPUT))
            throw std::runtime_error("D3D11 VideoProcessor lacks BGRA input or NV12 output");
        ComPtr<ID3D11VideoProcessorEnumerator1> extended;
        if (SUCCEEDED(formats.As(&extended))) {
            BOOL supported = FALSE;
            check(extended->CheckVideoProcessorFormatConversion(source_format,source_space,
                    target_format,target_space,&supported), "BT.601 conversion query");
            if (!supported)
                throw std::runtime_error("D3D11 VideoProcessor rejects BGRA to limited BT.601 NV12");
        }
        check(video->CreateVideoProcessor(formats.Get(),0,&processor), "creation");
        auto* vp = processor.Get();
        const RECT bounds{0,0,w,h};
        context->VideoProcessorSetStreamFrameFormat(vp,0,D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE);
        context->VideoProcessorSetStreamAutoProcessingMode(vp,0,FALSE);
        context->VideoProcessorSetStreamSourceRect(vp,0,TRUE,&bounds);
        context->VideoProcessorSetStreamDestRect(vp,0,TRUE,&bounds);
        context->VideoProcessorSetOutputTargetRect(vp,TRUE,&bounds);
        context->VideoProcessorSetStreamColorSpace1(vp,0,source_space);
        context->VideoProcessorSetOutputColorSpace1(vp,target_space);
        DXGI_COLOR_SPACE_TYPE in{}, out{};
        context->VideoProcessorGetStreamColorSpace1(vp,0,&in);
        context->VideoProcessorGetOutputColorSpace1(vp,&out);
        if (in != source_space || out != target_space)
            throw std::runtime_error("D3D11 VideoProcessor color-space verification failed");
        D3D11_TEXTURE2D_DESC desc{};
        desc.Width = width;
        desc.Height = height;
        desc.ArraySize = desc.MipLevels = desc.SampleDesc.Count = 1;
        desc.Format = target_format;
        desc.Usage = D3D11_USAGE_DEFAULT;
        desc.BindFlags = D3D11_BIND_RENDER_TARGET;
        check(device->CreateTexture2D(&desc,nullptr,&target), "NV12 target");
        D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC view{};
        view.ViewDimension = D3D11_VPOV_DIMENSION_TEXTURE2D;
        check(video->CreateVideoProcessorOutputView(target.Get(),formats.Get(),&view,&output),
              "NV12 output view");
    }

    ID3D11Texture2D* frame(ID3D11Texture2D* texture) {
        if (!texture) throw std::runtime_error("D3D11 VideoProcessor input missing");
#ifdef LIFEOS_PLAYBACK
        if (alternate.Get() == texture) {
            source.Swap(alternate);
            input.Swap(alternateInput);
        }
#endif
        if (source.Get() != texture) {
            D3D11_TEXTURE2D_DESC desc{};
            texture->GetDesc(&desc);
            if (desc.Width != width || desc.Height != height || desc.Format != source_format ||
                desc.MipLevels != 1 || desc.ArraySize != 1 || desc.SampleDesc.Count != 1)
                throw std::runtime_error("D3D11 VideoProcessor expected matching BGRA texture");
            D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC view{};
            view.ViewDimension = D3D11_VPIV_DIMENSION_TEXTURE2D;
            ComPtr<ID3D11VideoProcessorInputView> next;
            check(video->CreateVideoProcessorInputView(texture,formats.Get(),&view,&next),
                  "BGRA input view");
#ifdef LIFEOS_PLAYBACK
            source.Swap(alternate);
            input.Swap(alternateInput);
#endif
            input = next;
            source = texture;
        }
        D3D11_VIDEO_PROCESSOR_STREAM stream{};
        stream.Enable = TRUE;
        stream.InputFrameOrField = index;
        stream.pInputSurface = input.Get();
        check(context->VideoProcessorBlt(processor.Get(),output.Get(),index,1,&stream), "blit");
        ++index;
        return target.Get();
    }
};
} // namespace

extern "C" void* convert_new(void* device,int w,int h,char* err,int cap) {
    try {
        auto p = std::make_unique<Converter>();
        p->open(static_cast<ID3D11Device*>(device),w,h);
        return p.release();
    } catch (...) { report(err,cap); return nullptr; }
}

extern "C" void* convert_frame(void* ctx,void* bgra,char* err,int cap) {
    try {
        if (!ctx) throw std::runtime_error("D3D11 conversion context missing");
        return static_cast<Converter*>(ctx)->frame(static_cast<ID3D11Texture2D*>(bgra));
    } catch (...) { report(err,cap); return nullptr; }
}

extern "C" void convert_free(void* ctx) { delete static_cast<Converter*>(ctx); }
