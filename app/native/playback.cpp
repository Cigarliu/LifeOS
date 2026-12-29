#include "playback.h"
#include <d3d10.h>
#include <mfapi.h>
#include <roapi.h>
#include <array>
#include <atomic>
#include <mutex>
#include <new>
#include <utility>
#include <algorithm>

using Microsoft::WRL::ComPtr;
extern "C" int dec_surface(void*, const unsigned char*, int, unsigned char*, char*, int,
                           void*, int (*)(void*,void*,unsigned));
namespace {
using Image = ComPtr<ID3D11Texture2D>;
using Device = ComPtr<ID3D11Device>;
struct Entry {
    int lane = 0;
    int64_t at = 0;
    bool thumb = false;
    Image texture;
    uint64_t bytes = 0, used = 0;
};
using Cache = std::array<Entry,32>;
constexpr uint64_t budget = 96ull << 20;
std::mutex guard;
Device active;
Cache cache;
uint64_t clockTick = 0;
playback::Stats counters{};
static_assert(sizeof(playback::Stats)==64);
std::atomic_uint64_t revision{0};
std::atomic_int64_t latest[2]{};

Entry* lookup(int lane, int64_t at, bool thumb) {
    for (auto& e : cache) {
        if (e.texture && e.lane == lane && e.at == at && e.thumb == thumb) {
            e.used = ++clockTick;
            return &e;
        }
    }
    return nullptr;
}
void invalidate(bool replace, Device device = {}, bool software = false) {
    // Release retired texture references OUTSIDE the presentation lock.
    Cache retired;
    std::lock_guard lock(guard);
    revision.fetch_add(1);
    for (auto& id : latest) id.store(0);
    retired.swap(cache);
    counters.bytes = 0;
    if (replace) {
        active.Swap(device);
        counters = {};
        counters.warps = software;
    }
}

// The worker is serialized, so these resources require no UI lock. Conversion
// uses the D3D11 protected immediate context shared with the compositor. No
// MFT-owned subresource or client memory escapes the callback.
struct Worker {
    Device device;
    ComPtr<ID3D11DeviceContext> context;
    ComPtr<ID3D11VideoDevice> video;
    ComPtr<ID3D11VideoContext> vctx;
    ComPtr<ID3D11VideoProcessorEnumerator> enumeration;
    ComPtr<ID3D11VideoProcessor> processor;
    Image output;
    UINT codedW=0,codedH=0, width=0,height=0, outW=0,outH=0;
    uint64_t epoch=0;
    int lane=0;
    int64_t at=0,id=0;
    bool thumb=false, direct=false, com=false, mf=false;
    HRESULT conversion=S_OK;
    ~Worker() {
        output.Reset();processor.Reset();enumeration.Reset();vctx.Reset();video.Reset();
        context.Reset();device.Reset();
        if (mf) MFShutdown();
        if (com) RoUninitialize();
    }
    bool valid() const {
        return epoch==revision.load() && (thumb || latest[lane].load()==id);
    }
    HRESULT blit(ID3D11Texture2D* in, UINT index) {
        D3D11_TEXTURE2D_DESC d{};
        in->GetDesc(&d);
        if (!video || !vctx || !d.MipLevels || index / d.MipLevels >= d.ArraySize)
            return E_NOINTERFACE;
        if (codedW!=d.Width || codedH!=d.Height || !processor) {
            codedW=d.Width;codedH=d.Height;
            enumeration.Reset();processor.Reset();
            D3D11_VIDEO_PROCESSOR_CONTENT_DESC cd{};
            cd.InputFrameFormat=D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE;
            cd.InputWidth=codedW;cd.InputHeight=codedH;
            cd.OutputWidth=outW;cd.OutputHeight=outH;
            cd.InputFrameRate=cd.OutputFrameRate={30,1};
            cd.Usage=D3D11_VIDEO_USAGE_PLAYBACK_NORMAL;
            HRESULT hr=video->CreateVideoProcessorEnumerator(&cd,&enumeration);
            if (FAILED(hr)) return hr;
            hr=video->CreateVideoProcessor(enumeration.Get(),0,&processor);
            if (FAILED(hr)) return hr;
            // Only the visible rows are valid. Some 1080p MFTs pad to 1088.
            RECT src{0,0,LONG(width),LONG(height)},dst{0,0,LONG(outW),LONG(outH)};
            vctx->VideoProcessorSetStreamSourceRect(processor.Get(),0,TRUE,&src);
            vctx->VideoProcessorSetStreamDestRect(processor.Get(),0,TRUE,&dst);
            vctx->VideoProcessorSetOutputTargetRect(processor.Get(),TRUE,&dst);
            vctx->VideoProcessorSetStreamFrameFormat(processor.Get(),0,D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE);
            D3D11_VIDEO_PROCESSOR_COLOR_SPACE cs{};
            cs.YCbCr_Matrix=0;cs.Nominal_Range=1;
            vctx->VideoProcessorSetStreamColorSpace(processor.Get(),0,&cs);
            cs.Nominal_Range=2;
            vctx->VideoProcessorSetOutputColorSpace(processor.Get(),&cs);
        }
        D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC i{};
        i.ViewDimension=D3D11_VPIV_DIMENSION_TEXTURE2D;
        i.Texture2D.ArraySlice=index/d.MipLevels;
        i.Texture2D.MipSlice=index%d.MipLevels;
        ComPtr<ID3D11VideoProcessorInputView> src;
        HRESULT hr=video->CreateVideoProcessorInputView(in,enumeration.Get(),&i,&src);
        if (FAILED(hr)) return hr;
        D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC o{};
        o.ViewDimension=D3D11_VPOV_DIMENSION_TEXTURE2D;
        ComPtr<ID3D11VideoProcessorOutputView> dst;
        hr=video->CreateVideoProcessorOutputView(output.Get(),enumeration.Get(),&o,&dst);
        if (FAILED(hr)) return hr;
        D3D11_VIDEO_PROCESSOR_STREAM stream{};
        stream.Enable=TRUE;stream.pInputSurface=src.Get();
        return vctx->VideoProcessorBlt(processor.Get(),dst.Get(),0,1,&stream);
    }
};
int convert(void* sink,void* input,unsigned index) {
    auto& w=*static_cast<Worker*>(sink);
    w.conversion=w.blit(static_cast<ID3D11Texture2D*>(input),index);
    w.direct=SUCCEEDED(w.conversion);
    return w.direct;
}
}
namespace playback {
bool attach(ID3D11Device* device) {
    if (!device || (device->GetCreationFlags() & D3D11_CREATE_DEVICE_SINGLETHREADED)) return false;
    ComPtr<ID3D11DeviceContext> ctx;
    device->GetImmediateContext(&ctx);
    ComPtr<ID3D10Multithread> protection;
    if (!ctx || (FAILED(ctx.As(&protection)) && FAILED(device->QueryInterface(IID_PPV_ARGS(&protection)))))
        return false;
    protection->SetMultithreadProtected(TRUE);
    if (!protection->GetMultithreadProtected()) return false;
    ComPtr<IDXGIDevice> dx;
    ComPtr<IDXGIAdapter> adapter;
    ComPtr<IDXGIAdapter1> a;
    DXGI_ADAPTER_DESC1 desc{};
    bool software=SUCCEEDED(device->QueryInterface(IID_PPV_ARGS(&dx))) &&
        SUCCEEDED(dx->GetAdapter(&adapter)) && SUCCEEDED(adapter.As(&a)) &&
        SUCCEEDED(a->GetDesc1(&desc)) && (desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE);
    invalidate(true,device,software);
    return true;
}
void detach() { invalidate(true); }
void clear() { invalidate(false); }
void expect(int lane,int64_t id) {
    if (lane>=0 && lane<2) latest[lane].store(id);
}
Image get(int lane,int64_t at,bool thumb) {
    std::lock_guard lock(guard);
    auto* e=lookup(lane,at,thumb);
    return e ? e->texture : Image{};
}
Stats stats() {
    std::lock_guard lock(guard);
    return counters;
}
}

extern "C" void* pb_open(void** d) {
    auto* w=new(std::nothrow) Worker;
    if (!w) return nullptr;
    {
        std::lock_guard lock(guard);
        w->device=active;
    }
    if (w->device && SUCCEEDED(RoInitialize(RO_INIT_MULTITHREADED))) {
        w->com=true;
        w->mf=SUCCEEDED(MFStartup(MF_VERSION,MFSTARTUP_FULL));
    }
    if (!w->mf) {delete w; return nullptr;}
    w->device->GetImmediateContext(&w->context);
    w->device.As(&w->video);
    w->context.As(&w->vctx);
    *d=w->device.Get();
    return w;
}
extern "C" void pb_close(void* h) { delete static_cast<Worker*>(h); }
extern "C" int pb_bound(Worker* w) {
    std::lock_guard lock(guard);
    return active.Get()==w->device.Get();
}
extern "C" int pb_valid(Worker* w) { return w->valid(); }
extern "C" void pb_cancel(Worker* w) {
    w->output.Reset();
    std::lock_guard lock(guard);
    if (active.Get()==w->device.Get() && !w->valid()) ++counters.cancelled;
}
// 2 hit, 1 submit packets, 0 allocation/parameter failure, -1 superseded.
extern "C" int pb_begin(Worker* w,int lane,int64_t at,int64_t id,int thumb,
                        UINT width,UINT height,UINT outW,UINT outH) {
    if (lane<0 || lane>1 || !width || !height || !outW || !outH ||
        width>8192 || height>8192 || outW>width || outH>height ||
        uint64_t(outW)*outH*4>budget) return 0;
    w->output.Reset();
    w->lane=lane;w->id=id;w->thumb=thumb!=0;w->at=at;
    {
        std::lock_guard lock(guard);
        w->epoch=revision.load();
        if (w->device.Get()!=active.Get() || !w->valid()) return -1;
        if (lookup(lane,at,w->thumb)) {++counters.hits;return 2;}
    }
    if (w->outW!=outW || w->outH!=outH || w->width!=width || w->height!=height)
        w->processor.Reset();
    w->width=width;w->height=height;w->outW=outW;w->outH=outH;
    w->direct=false;w->conversion=S_OK;
    D3D11_TEXTURE2D_DESC d{};
    d.Width=outW;d.Height=outH;
    d.ArraySize=d.MipLevels=d.SampleDesc.Count=1;
    d.Format=DXGI_FORMAT_B8G8R8A8_UNORM;
    d.BindFlags=D3D11_BIND_RENDER_TARGET|D3D11_BIND_SHADER_RESOURCE;
    return SUCCEEDED(w->device->CreateTexture2D(&d,nullptr,&w->output));
}
extern "C" int pb_target(Worker* w,void* decoder,const BYTE* data,int size,BYTE* fallback,
                         char* error,int cap) {
    if (!dec_surface(decoder,data,size,fallback,error,cap,w,convert)) return 0;
    return w->direct ? 2 : 1;
}
extern "C" int pb_commit(Worker* w,const BYTE* bgra,double ms) {
    if (!w->output || (!w->direct && !bgra)) return 0;
    if (!w->valid()) return -1;
    if (!w->direct) w->context->UpdateSubresource(w->output.Get(),0,nullptr,bgra,w->outW*4,0);
    if (FAILED(w->device->GetDeviceRemovedReason())) return 0;
    Cache retired;
    size_t freed=0;
    uint64_t cost=uint64_t(w->outW)*w->outH*4;
    std::lock_guard lock(guard);
    if (!w->valid()) return -1;
    // Fixed slot count AND byte limit. The UI's pinned references survive eviction.
    for (;;) {
        auto it=std::min_element(cache.begin(),cache.end(),[](const Entry& a,const Entry& b) {
            return a.used<b.used;
        });
        if (!it->texture && counters.bytes+cost<=budget) {
            *it={w->lane,w->at,w->thumb,std::move(w->output),cost,++clockTick};
            break;
        }
        if (!it->texture) {
            it=std::min_element(cache.begin(),cache.end(),[](const Entry& a,const Entry& b) {
                return a.used && (!b.used || a.used<b.used);
            });
        }
        if (!it->texture || freed==retired.size()) return 0;
        counters.bytes-=it->bytes;
        retired[freed++]=std::move(*it);
        *it={};
    }
    counters.bytes+=cost;
    if (w->direct) ++counters.direct; else ++counters.staged;
    if (FAILED(w->conversion)) counters.failure=w->conversion;
    counters.decodeMs=ms;
    return 1;
}
extern "C" void pb_stats(playback::Stats* out) { *out=playback::stats(); }

// Invoked only by Rust's Windows integration test. Keep the handles opaque.
extern "C" int pb_test_attach(ID3D11Device* device) {
    if (!device) {playback::detach();return 1;}
    return playback::attach(device);
}
extern "C" void pb_test_expect(int lane,int64_t id) {playback::expect(lane,id);}
extern "C" ID3D11Texture2D* pb_test_pin(int lane,int64_t at,int thumb) {
    return playback::get(lane,at,thumb!=0).Detach();
}
extern "C" void pb_test_clear() {playback::clear();}

// Keep existing archive icon blobs readable by 0.4.5 and avoid bundling
// another JPEG encoder. Never called for replay frames. Only on first seeing
// a new app name, with a white-backed 32px icon from DrawIconEx.
#include <wincodec.h>
#include <wincrypt.h>
extern "C" DWORD pb_encode_icon(const BYTE* bgra, char* text, DWORD capacity) {
    struct Apartment {
        HRESULT hr=CoInitializeEx(nullptr,COINIT_MULTITHREADED);
        ~Apartment(){if(SUCCEEDED(hr))CoUninitialize();}
    } com;
    // A thread already in an STA can also use the inbox WIC codecs.
    if ((FAILED(com.hr) && com.hr!=RPC_E_CHANGED_MODE) || !bgra || !text || !capacity)
        return 0;
    ComPtr<IWICImagingFactory> factory;
    ComPtr<IStream> stream;
    ComPtr<IWICBitmapEncoder> jpeg;
    ComPtr<IWICBitmapFrameEncode> frame;
    ComPtr<IPropertyBag2> properties;
    if (FAILED(CoCreateInstance(CLSID_WICImagingFactory,nullptr,CLSCTX_INPROC_SERVER,IID_PPV_ARGS(&factory))) ||
        FAILED(CreateStreamOnHGlobal(nullptr,TRUE,&stream)) ||
        FAILED(factory->CreateEncoder(GUID_ContainerFormatJpeg,nullptr,&jpeg)) ||
        FAILED(jpeg->Initialize(stream.Get(),WICBitmapEncoderNoCache)) ||
        FAILED(jpeg->CreateNewFrame(&frame,&properties)))return 0;
    if (properties) {
        wchar_t quality[]=L"ImageQuality",sampling[]=L"JpegYCrCbSubsampling";
        PROPBAG2 opts[2]{};opts[0].pstrName=quality;opts[1].pstrName=sampling;
        VARIANT values[2]{};
        values[0].vt=VT_R4;values[0].fltVal=.91f;
        values[1].vt=VT_UI1;values[1].bVal=WICJpegYCrCbSubsampling444;
        properties->Write(2,opts,values); // Older WIC versions can use defaults.
    }
    BYTE bgr[32*32*3];
    for(int i=0;i<32*32;++i)for(int k=0;k<3;++k)bgr[3*i+k]=bgra[4*i+k];
    WICPixelFormatGUID fmt=GUID_WICPixelFormat24bppBGR;
    if (FAILED(frame->Initialize(properties.Get())) || FAILED(frame->SetSize(32,32)) ||
        FAILED(frame->SetPixelFormat(&fmt)) || fmt!=GUID_WICPixelFormat24bppBGR ||
        FAILED(frame->WritePixels(32,96,sizeof bgr,bgr)) || FAILED(frame->Commit()) ||
        FAILED(jpeg->Commit()))return 0;
    STATSTG stat{};BYTE data[8192];ULONG bytes=0;
    if (FAILED(stream->Stat(&stat,STATFLAG_NONAME)) || stat.cbSize.QuadPart>sizeof data ||
        !stat.cbSize.QuadPart || FAILED(stream->Seek({},STREAM_SEEK_SET,nullptr)) ||
        FAILED(stream->Read(data,stat.cbSize.LowPart,&bytes)) || bytes!=stat.cbSize.LowPart ||
        !CryptBinaryToStringA(data,bytes,CRYPT_STRING_BASE64|CRYPT_STRING_NOCRLF,text,&capacity))
        return 0;
    return capacity;
}
