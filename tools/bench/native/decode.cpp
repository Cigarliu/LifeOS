// Synchronous Windows Media Foundation decoder for the lab's Annex B segments.
// A seek supplies every access unit from an IDR to the target. Only the target
// is read back, after draining delayed output and checking the exact frame count.
#include "lab.h"
#include <windows.h>
#include <d3d11.h>
#include <mfapi.h>
#include <mfidl.h>
#include <mftransform.h>
#include <mferror.h>
#ifdef LIFEOS_PLAYBACK
#include <icodecapi.h>
#include <codecapi.h>
#endif
#include <wrl/client.h>
#include <cstdio>
#include <cstring>
#include <new>

namespace {
using Microsoft::WRL::ComPtr;
using Sample = ComPtr<IMFSample>;

#define TRY_MF(expr) do { HRESULT r_ = (expr); if (FAILED(r_)) { stage = #expr; return r_; } } while (0)

struct Activations {
    IMFActivate** items = nullptr;
    UINT32 count = 0;
    ~Activations() {
        for (UINT32 i = 0; i < count; ++i) items[i]->Release();
        CoTaskMemFree(items);
    }
};

struct Decoder {
    ComPtr<ID3D11Device> device;
    ComPtr<ID3D11Texture2D> staging;
    ComPtr<IMFDXGIDeviceManager> manager;
    ComPtr<IMFActivate> active;
    ComPtr<IMFTransform> mft;
    MFT_OUTPUT_STREAM_INFO stream{};
    UINT width, height, coded_w = 0, coded_h = 0, stride = 0;
    UINT submitted = 0, received = 0;
#ifdef LIFEOS_COLD
    bool av1 = false;
#endif
    const char* stage = "decoder initialization";
    char name[256] = "Windows Media Foundation";
    const char* output = "output untested";
#ifdef LIFEOS_PLAYBACK
    void* surface = nullptr;
    int (*publish)(void*, void*, unsigned) = nullptr;
    bool ordered = false, draining = false;
    UINT wanted = 0;
    UINT64 inputs = 0;
    HRESULT orderedStatus = S_OK;
    LONGLONG actualPts = -1;
#endif

    Decoder(void* dev, UINT w, UINT h) : device(static_cast<ID3D11Device*>(dev)), width(w), height(h) {}
    ~Decoder() { stop(); }

    void stop() {
        if (mft) {
            mft->ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
            mft->ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
            if (manager) mft->ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, 0);
            mft.Reset();
        }
        if (active) { active->ShutdownObject(); active.Reset(); }
        manager.Reset();
    }

    void describe(char* dst, int cap) const {
        if (dst && cap > 0)
            std::snprintf(dst, cap, "%s / %s / %s", name,
                manager ? "D3D11 manager accepted" : "system MFT", output);
    }

    HRESULT open(bool hevc) {
        Activations choices;
        MFT_REGISTER_TYPE_INFO input{MFMediaType_Video, hevc ? MFVideoFormat_HEVC : MFVideoFormat_H264};
#ifdef LIFEOS_COLD
        if (av1) input.guidSubtype = MFVideoFormat_AV1;
#endif
        // The synchronous system decoder can use DXVA internally. Its presence
        // alone does not prove that video-engine hardware processed a sample.
        TRY_MF(MFTEnumEx(MFT_CATEGORY_VIDEO_DECODER,
            MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_LOCALMFT | MFT_ENUM_FLAG_SORTANDFILTER,
            &input, nullptr, &choices.items, &choices.count));
        HRESULT last = MF_E_TOPO_CODEC_NOT_FOUND;
        stage = hevc ? "No Windows HEVC decoder (check HEVC Video Extensions)" : "No Windows AVC decoder";
#ifdef LIFEOS_COLD
        if (av1) stage = "No Windows AV1 decoder (check AV1 Video Extension)";
#endif
        for (int gpu = device ? 1 : 0; gpu >= 0; --gpu) {
            for (UINT32 i = 0; i < choices.count; ++i) {
                active = choices.items[i];
                last = setup(input.guidSubtype, gpu != 0);
                if (SUCCEEDED(last)) {
                    wchar_t label[128]{};
                    if (SUCCEEDED(active->GetString(MFT_FRIENDLY_NAME_Attribute, label, 128, nullptr)))
                        WideCharToMultiByte(CP_UTF8, 0, label, -1, name, sizeof name, nullptr, nullptr);
                    return S_OK;
                }
                stop();
            }
        }
        return last;
    }

    HRESULT setup(const GUID& subtype, bool gpu) {
        TRY_MF(active->ActivateObject(IID_PPV_ARGS(&mft)));
#ifdef LIFEOS_PLAYBACK
        // Some AVC MFTs fix their pipeline depth when the media type is set.
        // Request low latency before negotiation, including on a CPU MFT.
        // These are optional buffering hints, never enable fast/skip decoding.
        if (subtype == MFVideoFormat_H264) {
            ComPtr<IMFAttributes> hints;
            if (SUCCEEDED(mft->GetAttributes(&hints)))
                hints->SetUINT32(MF_LOW_LATENCY, TRUE);
            ComPtr<ICodecAPI> codec;
            if (SUCCEEDED(mft.As(&codec))) {
                VARIANT v{};
                v.vt = VT_BOOL; v.boolVal = VARIANT_TRUE;
                codec->SetValue(&CODECAPI_AVLowLatencyMode, &v);
            }
        }
#endif
        if (gpu) {
            ComPtr<IMFAttributes> attr;
            TRY_MF(mft->GetAttributes(&attr));
            UINT32 aware = 0;
            TRY_MF(attr->GetUINT32(MF_SA_D3D11_AWARE, &aware));
            if (!aware) return E_NOINTERFACE;
            UINT token = 0;
            TRY_MF(MFCreateDXGIDeviceManager(&token, &manager));
            TRY_MF(manager->ResetDevice(device.Get(), token));
            TRY_MF(mft->ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER,
                                       reinterpret_cast<ULONG_PTR>(manager.Get())));
        }
        ComPtr<IMFMediaType> in;
        TRY_MF(MFCreateMediaType(&in));
        TRY_MF(in->SetGUID(MF_MT_MAJOR_TYPE, MFMediaType_Video));
        TRY_MF(in->SetGUID(MF_MT_SUBTYPE, subtype));
        TRY_MF(MFSetAttributeSize(in.Get(), MF_MT_FRAME_SIZE, width, height));
        TRY_MF(MFSetAttributeRatio(in.Get(), MF_MT_FRAME_RATE, 30, 1));
        TRY_MF(MFSetAttributeRatio(in.Get(), MF_MT_PIXEL_ASPECT_RATIO, 1, 1));
        TRY_MF(in->SetUINT32(MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive));
        TRY_MF(mft->SetInputType(0, in.Get(), 0));
        HRESULT hr = negotiate();
        if (FAILED(hr)) return hr;
        TRY_MF(mft->ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0));
        return S_OK;
    }

    HRESULT negotiate() {
        stage = "negotiating NV12";
        for (DWORD i = 0; i < 128; ++i) {
            ComPtr<IMFMediaType> type;
            HRESULT hr = mft->GetOutputAvailableType(0, i, &type);
            if (FAILED(hr)) return hr;
            GUID subtype{};
            if (FAILED(type->GetGUID(MF_MT_SUBTYPE, &subtype)) || subtype != MFVideoFormat_NV12)
                continue;
            if (FAILED(mft->SetOutputType(0, type.Get(), 0))) continue;
            TRY_MF(mft->GetOutputStreamInfo(0, &stream));
            if (FAILED(MFGetAttributeSize(type.Get(), MF_MT_FRAME_SIZE, &coded_w, &coded_h))) {
                coded_w = width;
                coded_h = height;
            }
            if (FAILED(type->GetUINT32(MF_MT_DEFAULT_STRIDE, &stride))) stride = coded_w;
            return S_OK;
        }
        return MF_E_INVALIDMEDIATYPE;
    }

    HRESULT sample(DWORD bytes, DWORD alignment, Sample& s, const BYTE* input = nullptr) {
        ComPtr<IMFMediaBuffer> buf;
        TRY_MF(MFCreateAlignedMemoryBuffer(bytes, alignment, &buf));
        if (input) {
            BYTE* dst = nullptr;
            TRY_MF(buf->Lock(&dst, nullptr, nullptr));
            std::memcpy(dst, input, bytes);
            TRY_MF(buf->Unlock());
            TRY_MF(buf->SetCurrentLength(bytes));
        }
        TRY_MF(MFCreateSample(&s));
        TRY_MF(s->AddBuffer(buf.Get()));
        return S_OK;
    }

    // Caller owns the output sample only for MFTs that don't provide their own.
    HRESULT pump(Sample& last, bool keep) {
        for (int n = 0; n < 512; ++n) {
            MFT_OUTPUT_DATA_BUFFER out{};
            Sample s;
            if (!(stream.dwFlags & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES |
                                    MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES))) {
                HRESULT hr = sample(stream.cbSize, stream.cbAlignment, s);
                if (FAILED(hr)) return hr;
                out.pSample = s.Get();
            }
            DWORD flags = 0;
            HRESULT hr = mft->ProcessOutput(0, 1, &out, &flags);
            if (out.pEvents) out.pEvents->Release();
            if (out.pSample && out.pSample != s.Get()) s.Attach(out.pSample);
            if (hr == MF_E_TRANSFORM_NEED_MORE_INPUT) return S_OK;
            if (hr == MF_E_TRANSFORM_STREAM_CHANGE) {
                hr = negotiate();
                if (FAILED(hr)) return hr;
                continue;
            }
            if (FAILED(hr)) { stage = "ProcessOutput"; return hr; }
            if ((out.dwStatus & MFT_OUTPUT_DATA_BUFFER_NO_SAMPLE) == MFT_OUTPUT_DATA_BUFFER_NO_SAMPLE)
                continue;
            if (!s || ++received > submitted) { stage = "unexpected output count"; return E_FAIL; }
#ifdef LIFEOS_PLAYBACK
            if (ordered) {
                // These are our own input times, not wall-clock archive timestamps.
                // A missing/reordered sample, driver concealment, or unexpected
                // discontinuity makes retention unsafe, even on nominal success.
                actualPts = -1;
                TRY_MF(s->GetSampleTime(&actualPts));
                if (actualPts != (received-1)*10000000LL/30) { stage="PTS"; return E_FAIL; }
                if (MFGetAttributeUINT32(s.Get(), MFSampleExtension_FrameCorruption, 0)) {
                    stage="corruption"; return E_FAIL;
                }
                if (received > 1 && MFGetAttributeUINT32(s.Get(), MFSampleExtension_Discontinuity, 0)) {
                    stage="discontinuity"; return E_FAIL;
                }
                if (wanted == received) {
                    last = s;
                    return S_OK; // Leave any following samples in the MFT.
                }
                continue;
            }
#endif
            if (keep) last = s;
        }
        stage = "decoder failed to drain";
        return E_FAIL;
    }

    void planes(BYTE* dst, const BYTE* src, UINT pitch, UINT lines) {
        for (UINT y = 0; y < height; ++y)
            std::memcpy(dst + y*width, src + y*pitch, width);
        dst += width*height;
        src += static_cast<size_t>(pitch)*lines;
        for (UINT y = 0; y < height/2; ++y)
            std::memcpy(dst + y*width, src + y*pitch, width);
    }

    HRESULT texture(IMFDXGIBuffer* dxgi, BYTE* dst) {
        ComPtr<ID3D11Texture2D> tex;
        UINT index = 0;
        TRY_MF(dxgi->GetResource(IID_PPV_ARGS(&tex)));
        TRY_MF(dxgi->GetSubresourceIndex(&index));
        D3D11_TEXTURE2D_DESC desc{}, old{};
        tex->GetDesc(&desc);
        if (desc.Format != DXGI_FORMAT_NV12 || desc.Width < width || desc.Height < height) {
            stage = "unexpected DXGI surface"; return MF_E_INVALIDMEDIATYPE;
        }
#ifdef LIFEOS_PLAYBACK
        // Consume the target synchronously while its MFT sample still owns it.
        // The independent BGRA destination remains valid after sample release.
        if (publish && publish(surface, tex.Get(), index)) {
            output = "DXGI NV12 to D3D11";
            return S_OK;
        }
        if (!dst) return E_NOINTERFACE;
#endif
        ComPtr<ID3D11Device> owner;
        tex->GetDevice(&owner);
        if (staging) staging->GetDesc(&old);
        if (!staging || old.Width != desc.Width || old.Height != desc.Height) {
            staging.Reset();
            desc.ArraySize = desc.MipLevels = 1;
            desc.Usage = D3D11_USAGE_STAGING;
            desc.BindFlags = desc.MiscFlags = 0;
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
            TRY_MF(owner->CreateTexture2D(&desc, nullptr, &staging));
        }
        ComPtr<ID3D11DeviceContext> ctx;
        owner->GetImmediateContext(&ctx);
        ctx->CopySubresourceRegion(staging.Get(), 0, 0, 0, 0, tex.Get(), index, nullptr);
        D3D11_MAPPED_SUBRESOURCE mapped{};
        TRY_MF(ctx->Map(staging.Get(), 0, D3D11_MAP_READ, 0, &mapped));
        planes(dst, static_cast<const BYTE*>(mapped.pData), mapped.RowPitch, desc.Height);
        ctx->Unmap(staging.Get(), 0);
        output = "DXGI NV12 readback";
        return S_OK;
    }

    HRESULT read(IMFSample* s, BYTE* dst) {
        ComPtr<IMFMediaBuffer> buffer;
        TRY_MF(s->GetBufferByIndex(0, &buffer));
        ComPtr<IMFDXGIBuffer> dxgi;
        if (SUCCEEDED(buffer.As(&dxgi))) return texture(dxgi.Get(), dst);
        if (!dst) return E_NOINTERFACE;
        buffer.Reset();
        TRY_MF(s->ConvertToContiguousBuffer(&buffer));
        BYTE* bytes = nullptr;
        DWORD size = 0;
        TRY_MF(buffer->Lock(&bytes, nullptr, &size));
        // IMF2DBuffer::Lock can supply a contiguous, padding-free copy. Check
        // both layouts before reading. A 1088-line coded frame can display 1080.
        UINT pitch = stride, lines = coded_h;
        if (size == static_cast<UINT64>(coded_w)*coded_h*3/2) pitch = coded_w;
        if (size == static_cast<UINT64>(width)*height*3/2) { pitch = width; lines = height; }
        bool valid = pitch >= width && lines >= height && static_cast<UINT64>(pitch)*lines*3/2 <= size;
        if (valid) planes(dst, bytes, pitch, lines);
        TRY_MF(buffer->Unlock());
        if (!valid) { stage = "invalid NV12 layout"; return MF_E_BUFFERTOOSMALL; }
        output = "system-memory NV12";
        return S_OK;
    }

    HRESULT feed(const BYTE* data, int size, Sample& last, bool keep) {
        if (!data || size <= 0) { stage = "invalid access unit"; return E_INVALIDARG; }
        Sample in;
        HRESULT hr = sample(static_cast<DWORD>(size), 0, in, data);
        if (FAILED(hr)) return hr;
        if (!submitted) {
            TRY_MF(mft->ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0));
            TRY_MF(in->SetUINT32(MFSampleExtension_Discontinuity, TRUE));
            TRY_MF(in->SetUINT32(MFSampleExtension_CleanPoint, TRUE));
        }
        TRY_MF(in->SetSampleTime(submitted*10000000LL/30));
        TRY_MF(in->SetSampleDuration((submitted+1)*10000000LL/30 - submitted*10000000LL/30));
        hr = mft->ProcessInput(0, in.Get(), 0);
        if (hr == MF_E_NOTACCEPTING) {
            hr = pump(last, false);
            if (FAILED(hr) || last) return hr;
            hr = mft->ProcessInput(0, in.Get(), 0);
        }
        if (FAILED(hr)) { stage = "ProcessInput"; return hr; }
        ++submitted;
#ifdef LIFEOS_PLAYBACK
        ++inputs;
#endif
        return pump(last, keep);
    }

    HRESULT frame(const BYTE* data, int size, BYTE* target) {
#ifdef LIFEOS_PLAYBACK
        if (ordered) return E_UNEXPECTED;
#endif
        Sample last;
        HRESULT hr = feed(data, size, last, target != nullptr);
        if (FAILED(hr) || !target) return hr;
        TRY_MF(mft->ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0));
        TRY_MF(mft->ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0));
        hr = pump(last, true);
        if (FAILED(hr)) return hr;
        if (!last || received != submitted) { stage = "drained frame count mismatch"; return E_FAIL; }
        hr = read(last.Get(), target);
        if (FAILED(hr)) return hr;
        last.Reset();
        TRY_MF(mft->ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0));
        submitted = received = 0;
        return S_OK;
    }
#ifdef LIFEOS_PLAYBACK
    HRESULT reset() {
        TRY_MF(mft->ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0));
        submitted = received = wanted = 0;
        ordered = draining = false;
        actualPts = -1;
        return S_OK;
    }

    // Consume a one-based input ordinal. A bounded number of later inputs
    // can release the requested output. Ordinal zero drains at the GOP tail.
    // S_FALSE means more input, never publish a different buffered picture.
    HRESULT step(const BYTE* data, int size, UINT ordinal, UINT target, BYTE* fallback) {
        // Staging is opt-in and uses the same PTS, discontinuity and corruption
        // checks as direct output. Read back only the exact target picture.
        if (fallback && UINT64(width)*height > 1920u*1200u) return E_INVALIDARG;
        if (!ordered) {
            if (submitted || received || ordinal != 1 || (!manager && !fallback))
                return E_UNEXPECTED;
            ordered = true;
            ComPtr<ICodecAPI> codec;
            if (SUCCEEDED(mft.As(&codec))) {
                VARIANT v{};
                v.vt = VT_BOOL; v.boolVal = VARIANT_TRUE;
                // Optional hint. Never rely on this being honored.
                codec->SetValue(&CODECAPI_AVLowLatencyMode, &v);
            }
        }
        if (ordinal > submitted+1 || ordinal > 36 || (target && target <= received))
            return E_UNEXPECTED;
        wanted = target;
        Sample out;
        if (!ordinal) {
            if (draining || !target || target > submitted) return E_UNEXPECTED;
            TRY_MF(mft->ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0));
            TRY_MF(mft->ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0));
            draining = true;
            TRY_MF(pump(out, false));
        } else if (ordinal > submitted) {
            if (draining) return E_UNEXPECTED;
            TRY_MF(feed(data, size, out, false));
        } else if (target && ordinal == target) {
            // Probe an already queued target once. Repeating ProcessOutput for
            // each already submitted lookahead cannot release another sample
            // after NEED_MORE_INPUT. A new input or a tail drain can.
            TRY_MF(pump(out, false));
        }
        if (!out) return !draining || !target ? S_FALSE : E_FAIL;
        if (!target || received != target) return E_UNEXPECTED;
        TRY_MF(read(out.Get(), fallback));
        out.Reset();
        // A drain may expose several remaining display samples. Keep them in
        // the MFT and validate each one only when requested. A seek, new IDR,
        // invalidation or dropped decoder still flushes the entire queue.
        return S_OK;
    }
#endif
};
#undef TRY_MF
} // namespace

extern "C" void* dec_open(void* device, int width, int height, int hevc, char* info, int cap) {
    if (width <= 0 || height <= 0 || width > 16384 || height > 16384 || ((width | height) & 1)) {
        if (info && cap > 0) std::snprintf(info, cap, "Invalid NV12 dimensions");
        return nullptr;
    }
    auto* d = new (std::nothrow) Decoder(device, width, height);
    if (!d) return nullptr;
    HRESULT hr = d->open(hevc != 0);
    if (FAILED(hr)) {
        if (info && cap > 0) std::snprintf(info, cap, "MF decode %s (0x%08lX)", d->stage, (ULONG)hr);
        delete d;
        return nullptr;
    }
    d->describe(info, cap);
    return d;
}

extern "C" int dec_frame(void* handle, const unsigned char* data, int size,
                         unsigned char* nv12_or_null, char* err, int cap) {
    auto* d = static_cast<Decoder*>(handle);
    if (!d) return 0;
    HRESULT hr = d->frame(data, size, nv12_or_null);
    if (FAILED(hr)) {
        if (err && cap > 0) std::snprintf(err, cap, "MF decode %s (0x%08lX, %u/%u)",
                                          d->stage, (ULONG)hr, d->received, d->submitted);
        return 0;
    }
    if (nv12_or_null) d->describe(err, cap);
    return 1;
}

extern "C" void dec_close(void* handle) {
    delete static_cast<Decoder*>(handle);
}

#ifdef LIFEOS_PLAYBACK
// Only the final packet in an archive seek has a texture destination. Leave
// OCR and the older standalone codec benchmark on their explicit CPU paths.
extern "C" int dec_surface(void* handle, const unsigned char* data, int size,
                           unsigned char* fallback, char* err, int cap,
                           void* sink, int (*publish)(void*,void*,unsigned)) {
    auto* d = static_cast<Decoder*>(handle);
    if (!d || !fallback) return 0;
    d->surface = sink;
    d->publish = publish;
    int result = dec_frame(handle, data, size, fallback, err, cap);
    d->surface = nullptr;
    d->publish = nullptr;
    return result;
}

extern "C" int dec_cancel(void* handle) {
    auto* d = static_cast<Decoder*>(handle);
    return d && SUCCEEDED(d->reset());
}

extern "C" UINT64 dec_inputs(void* handle) {
    return static_cast<Decoder*>(handle)->inputs;
}
extern "C" void dec_issue(void* handle, char* out, int cap) {
    auto* d = static_cast<Decoder*>(handle);
    std::snprintf(out, cap, "%s hr=0x%08lX in=%u out=%u want=%u pts=%lld", d->stage,
        static_cast<ULONG>(d->orderedStatus), d->submitted, d->received, d->wanted, d->actualPts);
}
extern "C" int dec_step(void* handle, const BYTE* data, int size, UINT ordinal, UINT target,
                         BYTE* fallback, void* sink, int (*publish)(void*,void*,unsigned)) {
    auto* d = static_cast<Decoder*>(handle);
    d->surface = sink;
    d->publish = publish;
    d->stage = "ordinal";
    HRESULT hr = d->step(data, size, ordinal, target, fallback);
    d->orderedStatus = hr;
    d->surface = nullptr;
    d->publish = nullptr;
    return FAILED(hr) ? 0 : hr == S_FALSE ? 1 : 2;
}
#endif
