// One translation unit keeps the private encoder and decoder types internal.
// Only this executable enables the AV1 path in place of the AVC encoder.
// Do not link separate copies of bench's platform/encode/decode objects.
#define LIFEOS_COLD 1
#ifndef LIFEOS_PLAYBACK
#define LIFEOS_PLAYBACK 1
#endif
#include "../../bench/native/platform.cpp"
#include "../../bench/native/encode.cpp"
#include "../../bench/native/decode.cpp"

namespace {
// A device is owned by this thread from cold_init until cold_done. Destroy
// all MFTs first. As in the recorder, a live Platform owns COM/MF lifetimes.
thread_local Platform* owner = nullptr;
thread_local bool conservative = false;

// The source is tightly packed. D3D can pad each row, including the UV rows.
// Even on a failed layout check the caller must unmap a successful Map.
bool fill_nv12(const D3D11_MAPPED_SUBRESOURCE& mapped, const BYTE* src, UINT w, UINT h) {
    if (!mapped.pData || !src || mapped.RowPitch < w) return false;
    auto* base = static_cast<BYTE*>(mapped.pData);
    for (size_t y = 0; y < h + h / 2; ++y)
        std::memcpy(base + y * mapped.RowPitch, src + y * w, w);
    return true;
}

HRESULT upload_nv12(ID3D11DeviceContext* dc, ID3D11Texture2D* upload, const BYTE* src, UINT w, UINT h) {
    D3D11_MAPPED_SUBRESOURCE mapped{};
    HRESULT hr = dc->Map(upload, 0, D3D11_MAP_WRITE, 0, &mapped);
    if (FAILED(hr)) return hr;
    bool valid = fill_nv12(mapped, src, w, h);
    dc->Unmap(upload, 0);
    return valid ? S_OK : E_UNEXPECTED;
}

D3D11_TEXTURE2D_DESC upload_desc(UINT w, UINT h) {
    D3D11_TEXTURE2D_DESC desc{};
    desc.Width = w;
    desc.Height = h;
    desc.MipLevels = desc.ArraySize = desc.SampleDesc.Count = 1;
    desc.Format = DXGI_FORMAT_NV12;
    desc.Usage = D3D11_USAGE_STAGING;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_WRITE;
    return desc;
}

struct Writer {
    // Encoder::makeInput copies into an independently owned sample. The
    // staging resource lives until the encoder has finished shutting down.
    ComPtr<ID3D11Texture2D> upload;
    Encoder encoder;

    // Independent of the SetValue return code: some drivers reset controls
    // during type negotiation. Do not compare two nominally different Qs if
    // the encoder reports that they were overridden.
    bool confirm(const GUID& key, ULONG expected) {
        VARIANT v{};
        if (!encoder.codec) return false;
        if (FAILED(encoder.codec->GetValue(&key, &v))) {
            VariantClear(&v);
            return false;
        }
        bool known = v.vt == VT_UI4 || v.vt == VT_I4;
        ULONG actual = v.vt == VT_UI4 ? v.ulVal : v.vt == VT_I4 ? ULONG(v.lVal) : 0;
        VariantClear(&v);
        if (known && actual != expected)
            throw std::runtime_error("Quality control overridden by driver after negotiation");
        return known;
    }
    void verify(int quality) {
        ComPtr<IMFMediaType> type;
        GUID subtype{};
        check(encoder.mft->GetOutputCurrentType(encoder.outId, &type), "negotiated encoder type");
        if (!type) throw std::runtime_error("Missing negotiated encoder type");
        check(type->GetGUID(MF_MT_SUBTYPE, &subtype), "negotiated subtype");
        if (subtype != (encoder.hevc ? MFVideoFormat_HEVC : MFVideoFormat_AV1))
            throw std::runtime_error("Wrong negotiated codec");
        bool rc = confirm(CODECAPI_AVEncCommonRateControlMode, eAVEncCommonRateControlMode_Quality);
        bool q = confirm(CODECAPI_AVEncCommonQuality, quality);
        encoder.details += rc && q ? " / CQ read back" : " / CQ accepted (readback unavailable)";
    }
};

bool dimensions(int w, int h) {
    return w > 0 && h > 0 && w <= 8192 && h <= 8192 && !((w | h) & 1);
}

// ordered pump() checks PTS, corruption and discontinuities for every frame.
// ProcessInput can refuse a packet until more than one sample has been read.
// In that case keep the extra output (never drop it or the refused packet).
struct Reader : Decoder {
    using Decoder::Decoder;
    std::deque<Sample> buffered;
    bool finished = false;
    ~Reader() {
        // Drop all outstanding MFT samples and the readback resource before
        // Decoder::~Decoder detaches the device manager and shuts down the MFT.
        buffered.clear();
        staging.Reset();
    }

    HRESULT push(const BYTE* data, int len) {
        if (draining || !data || len <= 0 || submitted >= 36) {
            stage = "invalid or overlong GOP";
            return E_INVALIDARG;
        }
        for (;;) {
            wanted = received + 1;
            UINT before = submitted;
            Sample result;
            HRESULT hr = feed(data, len, result, false);
            if (FAILED(hr)) return hr;
            if (result) buffered.emplace_back(std::move(result));
            if (submitted != before) return S_OK;
            // feed() has drained one queued frame on MF_E_NOTACCEPTING.
            if (received != wanted) {
                stage = "decoder did not consume packet";
                return E_FAIL;
            }
        }
    }

    HRESULT tail() {
        if (!submitted) { stage = "drain before first packet"; return E_UNEXPECTED; }
        if (finished || !buffered.empty()) return S_OK;
        if (!draining) {
            stage = "drain";
            HRESULT hr = mft->ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
            if (SUCCEEDED(hr)) hr = mft->ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0);
            if (FAILED(hr)) return hr;
            draining = true;
        }
        Sample result;
        wanted = received + 1;
        HRESULT hr = pump(result, false);
        if (FAILED(hr)) return hr;
        if (result) buffered.emplace_back(std::move(result));
        else if (submitted != received || !received) {
            stage = "missing decoded frame(s) at end";
            return E_FAIL;
        } else finished = true;
        return S_OK;
    }
};
} // namespace

extern "C" void* cold_init(char* info, int cap) {
    if (owner || !info || cap <= 0) {
        write(info, cap, "cold_init called twice or invalid arguments");
        return nullptr;
    }
    for (int warp : {0, 1}) {
        int mf = 0;
        void* device = nullptr;
        auto* p = static_cast<Platform*>(platform_open(warp, &device, &mf, info, cap));
        if (!p) continue;
        if (!mf) {
            platform_close(p);
            write(info, cap, "Media Foundation startup failed (requires MTA)");
            return nullptr;
        }
        owner = p;
        return device;
    }
    write(info, cap, "No usable Windows D3D11 device");
    return nullptr;
}
extern "C" void cold_done(void* device) {
    if (owner && owner->d.Get() == device) {
        platform_close(owner);
        owner = nullptr;
        conservative = false;
    }
}
extern "C" void cold_conservative() {
    conservative = true;
}
extern "C" void cold_sample(double* values) {
    if (!values) return;
    // Passing no Platform skips PDH entirely and preserves working set
    // sampling. Restore just the DXGI allocation metric on this path.
    live_sample(conservative ? nullptr : owner, values);
    if (conservative && owner && owner->adapter) {
        DXGI_QUERY_VIDEO_MEMORY_INFO v{};
        if (SUCCEEDED(owner->adapter->QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &v)))
            values[1] = v.CurrentUsage / 1048576.;
    }
}
extern "C" void* mf_open(void* device, int width, int height, int av1, int quality, char* info, int cap) {
    try {
        if (!owner || owner->d.Get() != device || !owner->adapter)
            throw std::runtime_error("No hardware video device (software encode disabled)");
        if (!dimensions(width, height) || quality < 1 || quality > 100 || (av1 != 0 && av1 != 1))
            throw std::runtime_error("Invalid encoder parameters");
        ID3D11Device* d = owner->d.Get();
        std::string error = av1 ? "No AV1 hardware MFT registered" : "No HEVC hardware MFT registered";
        for (bool pinned : {true, false}) {
            Candidates found;
            HRESULT hr = found.find(d, !av1, pinned);
            if (pinned && FAILED(hr)) continue;
            check(hr, "hardware encoder enumeration");
            for (bool dxgi : {true, false}) for (UINT i = 0; i < found.count; ++i) {
                IMFActivate* a = found.list[i];
                try {
                    auto writer = std::make_unique<Writer>();
                    auto& enc = writer->encoder;
                    enc.open(a, d, width, height, !av1, quality, pinned, dxgi);
                    writer->verify(quality);
                    auto desc = upload_desc(width, height);
                    check(d->CreateTexture2D(&desc, nullptr, &writer->upload), "NV12 staging upload texture");
                    write(info, cap, enc.details.c_str());
                    return writer.release();
                } catch (const std::exception& e) {
                    error = name(a) + (dxgi ? " / D3D11: " : " / CPU staging: ") + e.what();
                }
            }
        }
        write(info, cap, error.c_str());
    } catch (const std::exception& e) { write(info, cap, e.what()); }
    catch (...) { write(info, cap, "Encoder initialization failed"); }
    return nullptr;
}

extern "C" int mf_frame(void* handle, const BYTE* nv12, const BYTE** data, int* len, char* info, int cap) {
    if (!handle || !nv12 || !data || !len) {
        write(info, cap, "Invalid encoder input");
        return -1;
    }
    auto& w = *static_cast<Writer*>(handle);
    *data = nullptr;
    *len = 0;
    HRESULT hr = upload_nv12(w.encoder.dc.Get(), w.upload.Get(), nv12, w.encoder.w, w.encoder.h);
    if (FAILED(hr)) {
        if (info && cap > 0) std::snprintf(info, cap, "NV12 staging upload (0x%08lX)", (ULONG)hr);
        return -1;
    }
    int r = enc_frame(&w.encoder, w.upload.Get(), data, len, info, cap);
    return r == 2 ? 0 : r ? 1 : -1;
}
extern "C" int mf_flush(void* handle, const BYTE** data, int* len, char* info, int cap) {
    if (!handle) return -1;
    int r = enc_flush(&static_cast<Writer*>(handle)->encoder, data, len, info, cap);
    return r == 2 ? 0 : r ? 1 : -1;
}
extern "C" void mf_close(void* handle) { delete static_cast<Writer*>(handle); }

// 0 HEVC, 1 AV1, 2 AVC for the CI fixture only. The decoder on a WARP-only
// machine is explicitly negotiated in system memory.
extern "C" void* read_open(void* device, int width, int height, int av1, char* info, int cap) {
    if (!owner || owner->d.Get() != device || !dimensions(width, height) || av1 < 0 || av1 > 2) {
        write(info, cap, "Invalid decoder parameters");
        return nullptr;
    }
    try {
        auto d = std::make_unique<Reader>(!conservative && owner->adapter ? device : nullptr, width, height);
        d->av1 = av1 == 1;
        HRESULT hr = d->open(av1 == 0);
        if (FAILED(hr)) {
            if (info && cap > 0) std::snprintf(info, cap, "MF %s (0x%08lX)", d->stage, (ULONG)hr);
            return nullptr;
        }
        d->ordered = true;
        // Match the recorder's sequential decoder: a buffering hint only.
        if (!conservative) {
            ComPtr<ICodecAPI> codec;
            if (SUCCEEDED(d->mft.As(&codec))) control(codec.Get(), CODECAPI_AVLowLatencyMode, 1, true);
        }
        d->describe(info, cap);
        return d.release();
    } catch (...) { write(info, cap, "Decoder initialization failed"); }
    return nullptr;
}

extern "C" int read_packet(void* handle, const BYTE* data, int len, BYTE* nv12, char* info, int cap) {
    if (!handle || !nv12 || (!data && len)) {
        write(info, cap, "Invalid decoder input");
        return -1;
    }
    try {
        auto& d = *static_cast<Reader*>(handle);
        HRESULT hr = data ? d.push(data, len) : d.tail();
        if (SUCCEEDED(hr)) {
            if (d.buffered.empty()) return 0;
            hr = d.read(d.buffered.front().Get(), nv12);
            d.buffered.pop_front();
            if (SUCCEEDED(hr)) {
                d.describe(info, cap);
                return 1;
            }
        }
        if (info && cap > 0) std::snprintf(info, cap, "MF %s (0x%08lX; %u/%u; PTS %lld)",
            d.stage, (ULONG)hr, d.received, d.submitted, d.actualPts);
    } catch (...) { write(info, cap, "Decode buffer failed"); }
    return -1;
}
extern "C" void read_close(void* handle) { delete static_cast<Reader*>(handle); }

extern "C" void cold_reset() {
    if (owner && !conservative) live_reset(owner);
}

// A deterministic pitch and plane check that runs even without a hardware MFT.
extern "C" int cold_upload_test() {
    if (!owner) return 0;
    try {
        constexpr UINT w = 318, h = 180, rows = h + h / 2, pitch = 384;
        Bytes src(w * rows), padded(pitch * rows, 0xcc);
        for (size_t i = 0; i < src.size(); ++i) src[i] = BYTE(i % 251);
        D3D11_MAPPED_SUBRESOURCE map{padded.data(), w - 1, 0};
        if (fill_nv12(map, src.data(), w, h)) return 0;
        map.RowPitch = pitch;
        if (!fill_nv12(map, src.data(), w, h)) return 0;
        for (UINT y = 0; y < rows; ++y) {
            if (std::memcmp(padded.data() + y * pitch, src.data() + y * w, w)) return 0;
            for (UINT x = w; x < pitch; ++x)
                if (padded[y * pitch + x] != 0xcc) return 0;
        }

        ComPtr<ID3D11Device> d;
        ComPtr<ID3D11DeviceContext> dc;
        if (FAILED(D3D11CreateDevice(nullptr, D3D_DRIVER_TYPE_WARP, nullptr,
            D3D11_CREATE_DEVICE_BGRA_SUPPORT, nullptr, 0, D3D11_SDK_VERSION, &d, nullptr, &dc))) return 0;
        auto desc = upload_desc(w, h);
        UINT support = 0;
        if (FAILED(d->CheckFormatSupport(desc.Format, &support)) || !(support & D3D11_FORMAT_SUPPORT_TEXTURE2D)) {
            // Older WARP lacks planar textures. Still run the real Map,
            // CopyResource and readback with the same number of byte rows.
            desc.Format = DXGI_FORMAT_R8_UNORM;
            desc.Height = rows;
        }
        ComPtr<ID3D11Texture2D> upload, sample, readback;
        if (FAILED(d->CreateTexture2D(&desc, nullptr, &upload))) return 0;
        desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
        if (FAILED(d->CreateTexture2D(&desc, nullptr, &readback))) return 0;
        desc.Usage = D3D11_USAGE_DEFAULT;
        desc.CPUAccessFlags = 0;
        if (FAILED(d->CreateTexture2D(&desc, nullptr, &sample))) return 0;
        for (int pass = 0; pass < 2; ++pass) {
            if (FAILED(upload_nv12(dc.Get(), upload.Get(), src.data(), w, h))) return 0;
            dc->CopyResource(sample.Get(), upload.Get());
            dc->CopyResource(readback.Get(), sample.Get());
            if (FAILED(dc->Map(readback.Get(), 0, D3D11_MAP_READ, 0, &map))) return 0;
            bool ok = map.pData && map.RowPitch >= w;
            for (size_t y = 0; ok && y < rows; ++y)
                ok = !std::memcmp(static_cast<const BYTE*>(map.pData) + y * map.RowPitch, src.data() + y * w, w);
            dc->Unmap(readback.Get(), 0);
            if (!ok) return 0;
            std::reverse(src.begin(), src.end());
        }
        return 1;
    } catch (...) { return 0; }
}
