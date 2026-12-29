#include "playback.h"
#include "nv12.h"
#include <d3d10.h>
#include <dxgi1_4.h>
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
extern "C" int dec_step(void*,const BYTE*,int,UINT,UINT,BYTE*,void*,int (*)(void*,void*,unsigned));
namespace {
using Image = ComPtr<ID3D11Texture2D>;
using Device = ComPtr<ID3D11Device>;
struct Entry {
    int lane = 0;
    int64_t at = 0;
    bool thumb = false;
    playback::Picture texture;
    uint64_t bytes = 0, used = 0;
    UINT width = 0, height = 0;
    int64_t request = 0;
};
using Cache = std::array<Entry,32>;
constexpr uint64_t maxBudget = 96ull << 20;
std::mutex guard;
Device active;
Cache cache;
uint64_t clockTick = 0;
uint64_t fromKey = 0;
playback::Stats counters{};
playback::TextureStats textures{};
static_assert(sizeof(playback::Stats)==112);
std::atomic_uint64_t revision{0};
std::atomic_int64_t latest[2]{};
using Thumb = std::pair<int,int64_t>;
std::array<Thumb,12> visible{};
size_t visibleCount=0;
bool filtered=false;
Thumb pending{};
std::atomic_bool discarded{false};
bool onScreen(Thumb key) {
    return !filtered || std::find(visible.begin(),visible.begin()+visibleCount,key)!=visible.begin()+visibleCount;
}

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
    visibleCount=0;
    filtered=false;
    discarded.store(true);
    retired.swap(cache);
    counters.bytes = 0;
    if (replace) {
        active.Swap(device);
        counters = {};
        textures = {};
        counters.warps = software;
        counters.budget = maxBudget;
        fromKey = 0;
    }
}

// The worker is serialized, so these resources require no UI lock. Conversion
// uses the D3D11 protected immediate context shared with the compositor. No
// MFT-owned subresource or client memory escapes the callback.
struct Worker {
    Device device;
    ComPtr<IDXGIAdapter3> adapter;
    uint64_t full[2]{}, lastQuery=0, headroom=0, cacheLimit=maxBudget;
    bool budgetKnown=false, dual=false;
    ComPtr<ID3D11DeviceContext> context;
    ComPtr<ID3D11VideoDevice> video;
    ComPtr<ID3D11VideoContext> vctx;
    ComPtr<ID3D11VideoProcessorEnumerator> enumeration;
    ComPtr<ID3D11VideoProcessor> processor;
    playback::Picture output;
    UINT codedW=0,codedH=0, width=0,height=0, outW=0,outH=0;
    uint64_t epoch=0;
    int lane=0;
    int64_t at=0,id=0;
    bool thumb=false, direct=false, com=false, mf=false;
    HRESULT conversion=S_OK;
    ~Worker() {
        output.Reset();processor.Reset();enumeration.Reset();vctx.Reset();video.Reset();
        context.Reset();device.Reset();adapter.Reset();
        if (mf) MFShutdown();
        if (com) RoUninitialize();
    }
    bool valid() const {
        return epoch==revision.load() && (thumb ? !discarded.load() : latest[lane].load()==id);
    }
    void limits(uint64_t cost) {
        // Query DXGI only on the worker and outside the presentation lock.
        const auto now=GetTickCount64();
        if (adapter && (!lastQuery || now-lastQuery>=1000)) {
            lastQuery=now;
            DXGI_QUERY_VIDEO_MEMORY_INFO mem{};
            budgetKnown=SUCCEEDED(adapter->QueryVideoMemoryInfo(0,DXGI_MEMORY_SEGMENT_GROUP_LOCAL,&mem))
                        && mem.Budget;
            headroom=mem.Budget>mem.CurrentUsage ? mem.Budget-mem.CurrentUsage : 0;
        }
        if (!thumb) full[lane]=cost;
        // Normally hold three pairs. Under pressure keep sufficient room to
        // assemble a pair, but stop opening a second hardware decoder pool.
        uint64_t pair=full[0]+full[1];
        auto limit=std::min<uint64_t>(maxBudget,std::max<uint64_t>(24ull<<20,pair*3));
        if (budgetKnown) limit=std::min(limit,std::max<uint64_t>(pair,headroom/8));
        std::lock_guard lock(guard);
        if (active.Get()!=device.Get()) return;
        cacheLimit=std::max(cost,limit);
        dual=budgetKnown && headroom>=(128ull<<20) && !counters.warps;
    }
    // The history worker is serial. Reserve one slot and its bytes BEFORE
    // decoding. Move an exclusively held surface out of the cache under the
    // lookup lock: no reader can acquire the old timestamp during a write.
    // D2D submits the previous front on this same protected immediate context
    // before its UI lease is released. Thumbnails can be short-lived draws
    // within an open D2D batch, so never recycle their destination here.
    bool reserve(uint64_t cost) {
        Cache retired;
        size_t freed=0;
        std::lock_guard lock(guard);
        if (active.Get()!=device.Get() || !valid()) return false;
        counters.budget=cacheLimit;
        while (counters.bytes+cost>cacheLimit ||
               std::all_of(cache.begin(),cache.end(),[](const Entry& e){return bool(e.texture);})) {
            Entry *oldest=nullptr,*reuse=nullptr;
            for (auto& e:cache) {
                if (!e.texture) continue;
                if (!oldest || e.used<oldest->used) oldest=&e;
                if (thumb || output || e.thumb || e.width!=outW || e.height!=outH ||
                    !e.texture.exclusive()) continue;
                // The other lane may still have a completion in the UI queue.
                if (e.lane!=lane && e.request==latest[e.lane].load()) continue;
                if (!reuse || e.used<reuse->used) reuse=&e;
            }
            auto* victim=reuse ? reuse : oldest;
            if (!victim) return false;
            counters.bytes-=victim->bytes;
            if (reuse) {
                output=std::move(reuse->texture);
                ++textures.reused;
            } else {
                // Externally pinned pictures survive eviction unchanged.
                retired[freed++]=std::move(*victim);
            }
            *victim={};
        }
        return true;
    }
    HRESULT blit(ID3D11Texture2D* in, UINT index, const RECT* crop=nullptr) {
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
            vctx->VideoProcessorSetStreamSourceRect(processor.Get(),0,TRUE,crop ? crop : &src);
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

// The Ask worker owns its own decoder and device. Borrow the exact NV12
// sample only for this callback. Reuse the playback blit without touching
// the shared surface cache, the playback timeline or its accounting.
struct Inspection {
    const UINT* box; // x, y, width, height, target width, target height
    BYTE* bgr;
    bool direct=false;
};
int inspectTexture(void* sink,void* input,unsigned index) noexcept {
    auto& task=*static_cast<Inspection*>(sink);
    auto* tex=static_cast<ID3D11Texture2D*>(input);
    const UINT x=task.box[0],y=task.box[1],cw=task.box[2],ch=task.box[3];
    const UINT ow=task.box[4],oh=task.box[5];
    if (!ow || !oh || ow>2160 || oh>2160 || ow>cw || oh>ch) return 0;
    D3D11_TEXTURE2D_DESC d{};
    tex->GetDesc(&d);
    if (x>=d.Width || y>=d.Height || cw>d.Width-x || ch>d.Height-y)
        return 0;
    // NV12 video processors expect chroma-aligned boxes. For native-size
    // details align outward in the GPU scratch texture and trim the extra
    // row/column on copy. Never shift or pad what goes into the JPEG.
    const bool odd=(x|y|cw|ch)&1;
    if (odd && (ow!=cw || oh!=ch)) return 0; // Exact CPU area resampling.
    const UINT left=x&~1u, top=y&~1u;
    const UINT right=(x+cw+1)&~1u, bottom=(y+ch+1)&~1u;
    if (right>d.Width || bottom>d.Height) return 0;
    Worker w;
    tex->GetDevice(&w.device);
    w.device->GetImmediateContext(&w.context);
    if (FAILED(w.device.As(&w.video)) || FAILED(w.context.As(&w.vctx))) return 0;
    w.outW=odd ? right-left : ow;
    w.outH=odd ? bottom-top : oh;
    d={};
    d.Width=w.outW;d.Height=w.outH;
    d.ArraySize=d.MipLevels=d.SampleDesc.Count=1;
    d.Format=DXGI_FORMAT_B8G8R8A8_UNORM;
    d.BindFlags=D3D11_BIND_RENDER_TARGET;
    Image target,staging;
    if (FAILED(w.device->CreateTexture2D(&d,nullptr,&target))) return 0;
    try { w.output=playback::Picture(std::move(target)); }
    catch (const std::bad_alloc&) { return 0; }
    RECT src{LONG(left),LONG(top),LONG(right),LONG(bottom)};
    if (FAILED(w.blit(tex,index,&src))) return 0;
    d.BindFlags=0;
    d.Usage=D3D11_USAGE_STAGING;
    d.CPUAccessFlags=D3D11_CPU_ACCESS_READ;
    if (FAILED(w.device->CreateTexture2D(&d,nullptr,&staging))) return 0;
    w.context->CopyResource(staging.Get(),w.output.Get());
    D3D11_MAPPED_SUBRESOURCE map{};
    if (FAILED(w.context->Map(staging.Get(),0,D3D11_MAP_READ,0,&map))) return 0;
    if (map.pData && map.RowPitch>=w.outW*4) {
        BYTE* dst=task.bgr;
        for (unsigned row=0;row<oh;++row) {
            auto* p=static_cast<const BYTE*>(map.pData)+size_t(row+y-top)*map.RowPitch+4*(x-left);
            for (unsigned col=0;col<ow;++col,p+=4) {
                *dst++=p[0];*dst++=p[1];*dst++=p[2];
            }
        }
        task.direct=true;
    }
    w.context->Unmap(staging.Get(),0);
    return task.direct;
}
}
// 2: packed BGR from the requested rectangle, 1: full NV12 fallback,
// 0: no valid output. Both buffers belong to the synchronous Rust caller.
extern "C" int pb_inspect(void* decoder,const BYTE* data,int size,BYTE* fallback,
                          char* error,int cap,const UINT* box,BYTE* bgr) {
    if (!box || !bgr) return 0;
    Inspection task{box,bgr};
    if (!dec_surface(decoder,data,size,fallback,error,cap,&task,inspectTexture)) return 0;
    return task.direct ? 2 : 1;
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
void pruneThumbnails(const Thumb* keys, size_t n) {
    Cache retired;
    size_t freed=0;
    std::lock_guard lock(guard);
    filtered=true;
    visibleCount=keys ? std::min(n,visible.size()) : 0;
    if (visibleCount) std::copy_n(keys,visibleCount,visible.begin());
    if (!onScreen(pending)) discarded.store(true);
    for (auto& e:cache) {
        if (!e.texture || !e.thumb || onScreen({e.lane,e.at})) continue;
        counters.bytes-=e.bytes;
        retired[freed++]=std::move(e);
        e={};
    }
}
Picture get(int lane,int64_t at,bool thumb) {
    std::lock_guard lock(guard);
    auto* e=lookup(lane,at,thumb);
    return e ? e->texture : Picture{};
}
TextureStats textureStats() {
    std::lock_guard lock(guard);
    return textures;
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
    ComPtr<IDXGIDevice> dx;
    ComPtr<IDXGIAdapter> adapter;
    if (SUCCEEDED(w->device.As(&dx)) && SUCCEEDED(dx->GetAdapter(&adapter))) adapter.As(&w->adapter);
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
extern "C" uint64_t pb_epoch(Worker* w) { return w->epoch; }
extern "C" int pb_dual(Worker* w) { return w->dual; }
extern "C" void pb_archive_changed(Worker* w) {
    Cache retired;
    std::lock_guard lock(guard);
    if (w->device.Get()!=active.Get()) return;
    revision.fetch_add(1);
    retired.swap(cache);
    counters.bytes=0;
}
extern "C" void pb_opened(Worker* w,double elapsed) {
    std::lock_guard lock(guard);
    if (active.Get()==w->device.Get() && !counters.firstDecoderMs) counters.firstDecoderMs=elapsed;
}
extern "C" void pb_account(Worker* w,uint64_t inputs,uint64_t baseline,int resumed,int retried) {
    std::lock_guard lock(guard);
    if (active.Get()!=w->device.Get()) return;
    counters.submitted+=inputs;
    counters.sequential+=resumed;
    counters.retries+=retried;
    fromKey+=baseline;
    counters.avoided=fromKey>counters.submitted ? fromKey-counters.submitted : 0;
}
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
        uint64_t(outW)*outH*4>maxBudget) return 0;
    w->output.Reset();
    w->lane=lane;w->id=id;w->thumb=thumb!=0;w->at=at;
    {
        std::lock_guard lock(guard);
        w->epoch=revision.load();
        if (w->thumb) {
            pending={lane,at};
            discarded.store(!onScreen(pending));
        }
        if (w->device.Get()!=active.Get() || !w->valid()) return -1;
        if (lookup(lane,at,w->thumb)) {++counters.hits;return 2;}
    }
    if (w->outW!=outW || w->outH!=outH || w->width!=width || w->height!=height)
        w->processor.Reset();
    w->width=width;w->height=height;w->outW=outW;w->outH=outH;
    w->direct=false;w->conversion=S_OK;
    const uint64_t cost=uint64_t(outW)*outH*4;
    w->limits(cost);
    if (!w->reserve(cost)) return -1;
    const bool create=!w->output;
    if (create) {
        D3D11_TEXTURE2D_DESC d{};
        d.Width=outW;d.Height=outH;
        d.ArraySize=d.MipLevels=d.SampleDesc.Count=1;
        d.Format=DXGI_FORMAT_B8G8R8A8_UNORM;
        d.BindFlags=D3D11_BIND_RENDER_TARGET|D3D11_BIND_SHADER_RESOURCE;
        Image image;
        if (FAILED(w->device->CreateTexture2D(&d,nullptr,&image))) return 0;
        try {w->output=playback::Picture(std::move(image));}
        catch (const std::bad_alloc&) {return 0;}
    }
    std::lock_guard lock(guard);
    if (active.Get()!=w->device.Get() || w->epoch!=revision.load()) return -1;
    textures.created+=create;
    textures.peakBytes=std::max(textures.peakBytes,counters.bytes+cost);
    return w->valid() ? 1 : -1;
}
extern "C" int pb_target(Worker* w,void* decoder,const BYTE* data,int size,BYTE* fallback,
                         char* error,int cap) {
    w->direct=false;
    if (!dec_surface(decoder,data,size,fallback,error,cap,w,convert)) return 0;
    return w->direct ? 2 : 1;
}
extern "C" int pb_step(Worker* w,void* decoder,const BYTE* data,int size,UINT ordinal,
                       UINT target,BYTE* fallback) {
    if (!w->valid()) return 0;
    w->direct=false;
    int status=dec_step(decoder,data,size,ordinal,target,fallback,w,convert);
    return status==2 && !w->direct ? (fallback ? 3 : 0) : status;
}
extern "C" int pb_commit(Worker* w,const BYTE* bgra,double ms) {
    if (!w->output || (!w->direct && !bgra)) return 0;
    if (!w->valid()) return -1;
    if (!w->direct) w->context->UpdateSubresource(w->output.Get(),0,nullptr,bgra,w->outW*4,0);
    if (FAILED(w->device->GetDeviceRemovedReason())) return 0;
    uint64_t cost=uint64_t(w->outW)*w->outH*4;
    std::lock_guard lock(guard);
    if (!w->valid()) return -1;
    auto it=std::find_if(cache.begin(),cache.end(),[](const Entry& e){return !e.texture;});
    if (it==cache.end() || counters.bytes+cost>counters.budget) return 0;
    *it={w->lane,w->at,w->thumb,std::move(w->output),cost,++clockTick,w->outW,w->outH,w->id};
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
extern "C" void* pb_test_pin(int lane,int64_t at,int thumb) {
    auto pin=playback::get(lane,at,thumb!=0);
    return pin ? new(std::nothrow) playback::Picture(std::move(pin)) : nullptr;
}
extern "C" ID3D11Texture2D* pb_test_texture(playback::Picture* pin) {
    auto* image=pin->Get();
    image->AddRef();
    return image;
}
extern "C" void pb_test_unpin(playback::Picture* pin) {delete pin;}
extern "C" void pb_test_texture_stats(uint64_t* out) {
    const auto s=playback::textureStats();
    out[0]=s.created;out[1]=s.reused;out[2]=s.peakBytes;
}
extern "C" void pb_test_clear() {playback::clear();}
extern "C" void pb_test_prune() {playback::pruneThumbnails(nullptr,0);}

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
