#pragma once
#include <dxgi1_2.h>
#include <winrt/base.h>
#include <vector>
#include <cstdint>
#include <cstdio>
#include <utility>
#include <d3d11.h>
#include <stdexcept>
namespace lifeos {
    // 0 extends a committed surface, 1 copies the desktop, 2 waits for a seed.
    constexpr int frame_action(bool seeded,bool presented){
        return presented?1:(seeded?0:2);
    }
    // Conservative lower bound: the largest valid rectangle. Never sum
    // overlapping boxes or count a bounding rectangle across disjoint dirt.
    // Unknown / protected / merged invalidations must not reduce quality.
    inline unsigned damage_floor(const RECT* boxes,UINT count,UINT w,UINT h) {
        if(!boxes||!count||!w||!h)return 0;
        uint64_t largest=0;
        for(UINT i=0;i<count;++i){
            const auto& r=boxes[i];
            if(r.left<0||r.top<0||r.right<=r.left||r.bottom<=r.top||
                UINT(r.right)>w||UINT(r.bottom)>h)return 0;
            const uint64_t area=uint64_t(r.right-r.left)*(r.bottom-r.top);
            if(area>largest)largest=area;
        }
        return unsigned(largest*1000/(uint64_t(w)*h));
    }
    template<class Api,class Stats>
    void regions(Api& api,const DXGI_OUTDUPL_FRAME_INFO& info,Stats& stats,
                 std::vector<DXGI_OUTDUPL_MOVE_RECT>& moves,std::vector<RECT>& dirty,
                 unsigned* damage=nullptr,UINT w=0,UINT h=0){
        if(damage)*damage=0;
        // The surface is complete. Incomplete metadata can never justify
        // skipping a desktop update. No block diff or CPU image readback.
        UINT size=info.TotalMetadataBufferSize;
        if(!size||size>4*1024*1024){++stats.missing;return;}
        // A rare large invalidation must not permanently pin up to two
        // multi-MiB buffers per screen. Keep reusing the usual small ones.
        // Process the full metadata even when we will discard the storage.
        struct Trim {
            std::vector<DXGI_OUTDUPL_MOVE_RECT>& m;
            std::vector<RECT>& d;
            ~Trim(){
                if(m.capacity()*sizeof(m[0])>65536)std::vector<DXGI_OUTDUPL_MOVE_RECT>{}.swap(m);
                if(d.capacity()*sizeof(d[0])>65536)std::vector<RECT>{}.swap(d);
            }
        } trim{moves,dirty};
        moves.resize((size+sizeof(moves[0])-1)/sizeof(moves[0]));
        UINT m=0,n=0;
        HRESULT hr=api.GetFrameMoveRects(size,moves.data(),&m);
        if(hr==DXGI_ERROR_ACCESS_LOST)winrt::check_hresult(hr);
        if(FAILED(hr)||m>size||m%sizeof(moves[0])){++stats.missing;return;}
        stats.moves+=m/sizeof(moves[0]);
        if(size>m){
            dirty.resize((size-m+sizeof(RECT)-1)/sizeof(RECT));
            hr=api.GetFrameDirtyRects(size-m,dirty.data(),&n);
            if(hr==DXGI_ERROR_ACCESS_LOST)winrt::check_hresult(hr);
            if(FAILED(hr)||n>size-m||n%sizeof(RECT)){++stats.missing;return;}
            stats.rects+=n/sizeof(RECT);
            if(damage&&!info.RectsCoalesced&&!info.ProtectedContentMaskedOut)
                *damage=damage_floor(dirty.data(),n/sizeof(RECT),w,h);
        }
        if(!m&&!n)++stats.missing;
    }
struct Metrics {
    uint64_t frames=0,copies=0,rects=0,moves=0,coalesced=0,pointer=0,missing=0,timeouts=0,
        accumulated=0,age=0,interval=0,masked=0,system=0;
    void timestamp(double seconds){
        LARGE_INTEGER q{},hz{};QueryPerformanceCounter(&q);QueryPerformanceFrequency(&hz);
        const double elapsed=(double(q.QuadPart)/hz.QuadPart-seconds)*1000.;
        age=elapsed>=0?uint64_t(elapsed+.5)+1:0;
    }
};
static_assert(sizeof(Metrics)==13*sizeof(uint64_t));

// A single owner from DuplicateOutput through final ReleaseFrame. The
// production path and QA use the same bind, take and destruction code.
class DdaSession final {
    winrt::com_ptr<IDXGIOutputDuplication> api;
    winrt::com_ptr<ID3D11DeviceContext> context;
    std::vector<DXGI_OUTDUPL_MOVE_RECT> moves;
    std::vector<RECT> dirty;
    bool held=false, seeded=false;
    unsigned recentDamage=0;
    UINT width=0,height=0;
    void validate(const char* which,UINT w,UINT h,DXGI_FORMAT format) const {
        if(w==width && h==height && format==DXGI_FORMAT_B8G8R8A8_UNORM)return;
        char detail[192]{};
        std::snprintf(detail,sizeof(detail),"%s %ux%u DXGI %u, expected %ux%u DXGI %u",
            which,w,h,unsigned(format),width,height,unsigned(DXGI_FORMAT_B8G8R8A8_UNORM));
        throw std::runtime_error(detail);
    }
public:
    unsigned damage()const{return recentDamage;}
    DdaSession()=default;
    DdaSession(const DdaSession&)=delete;
    DdaSession& operator=(const DdaSession&)=delete;
    ~DdaSession(){ if(held)api->ReleaseFrame(); }

    void bind(winrt::com_ptr<IDXGIOutputDuplication> output,ID3D11Device* device,
              int w,int h,int* dims,Metrics& stats,const char*& step){
        step="DDA / bind output";
        if(api||!output||!device||!dims||w<=0||h<=0)throw std::runtime_error("Invalid DDA binding");
        width=UINT(w);height=UINT(h);
        DXGI_OUTDUPL_DESC fmt{};
        output->GetDesc(&fmt);
        validate("Output",fmt.ModeDesc.Width,fmt.ModeDesc.Height,fmt.ModeDesc.Format);
        device->GetImmediateContext(context.put());
        if(!context)throw std::runtime_error("Missing D3D11 context");
        api=std::move(output);
        stats.system=fmt.DesktopImageInSystemMemory?1:0;
        dims[0]=int(width);dims[1]=int(height);
    }
    int take(ID3D11Texture2D* target,Metrics& stats,const char*& step){
        if(!api||!context)throw std::runtime_error("DDA session not bound");
        auto& source=*api.get();
        recentDamage=0;
        // Keep ownership between samples per IDXGIOutputDuplication::ReleaseFrame.
        // There is no remaining texture reference past the release.
        if(held){
            step="DDA / ReleaseFrame";
            held=false;
            winrt::check_hresult(source.ReleaseFrame());
        }
        step="DDA / AcquireNextFrame";
        DXGI_OUTDUPL_FRAME_INFO info{};
        winrt::com_ptr<IDXGIResource> raw;
        HRESULT hr=source.AcquireNextFrame(seeded?0:32,&info,raw.put());
        stats.age=0;
        if(hr==DXGI_ERROR_WAIT_TIMEOUT){++stats.timeouts;return lifeos::frame_action(seeded,false);}
        winrt::check_hresult(hr);held=true;
        ++stats.frames;
        if(!info.LastPresentTime.QuadPart){++stats.pointer;return lifeos::frame_action(seeded,false);}
        stats.accumulated+=info.AccumulatedFrames;
        stats.coalesced+=!!info.RectsCoalesced;
        stats.masked+=!!info.ProtectedContentMaskedOut;
        step="DDA / update metadata";
        lifeos::regions(source,info,stats,moves,dirty,seeded?&recentDamage:nullptr,width,height);
        step="DDA / validate surface";
        if(!raw||!target)throw std::runtime_error("Missing DDA texture");
        auto frame=raw.as<ID3D11Texture2D>();
        D3D11_TEXTURE2D_DESC desc{};
        frame->GetDesc(&desc);
        validate("Source",desc.Width,desc.Height,desc.Format);
        target->GetDesc(&desc);
        validate("Destination",desc.Width,desc.Height,desc.Format);
        LARGE_INTEGER hz{};QueryPerformanceFrequency(&hz);
        stats.timestamp(info.LastPresentTime.QuadPart*1.0/hz.QuadPart);
        step="DDA / CopyResource";
        context->CopyResource(target,frame.get());++stats.copies;
        seeded=true;
        return lifeos::frame_action(seeded,true);
    }
};
}
