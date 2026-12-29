#pragma once
#include <dxgi1_2.h>
#include <winrt/base.h>
#include <vector>
#include <cstdint>
#include <d3d11.h>
#include <stdexcept>
namespace lifeos {
    // 0 extends a committed surface, 1 copies the desktop, 2 waits for a seed.
    constexpr int frame_action(bool seeded,bool presented){
        return presented?1:(seeded?0:2);
    }
    template<class Api,class Stats>
    void regions(Api& api,const DXGI_OUTDUPL_FRAME_INFO& info,Stats& stats,
                 std::vector<DXGI_OUTDUPL_MOVE_RECT>& moves,std::vector<RECT>& dirty){
        // The surface is complete. Incomplete metadata can never justify
        // skipping a desktop update. No block diff or CPU image readback.
        UINT size=info.TotalMetadataBufferSize;
        if(!size||size>4*1024*1024){++stats.missing;return;}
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

struct DdaState {
    winrt::com_ptr<ID3D11DeviceContext> context;
    std::vector<DXGI_OUTDUPL_MOVE_RECT> moves;
    std::vector<RECT> dirty;
    bool held=false, seeded=false;
    int width=0,height=0;
    template<class Api>
    int acquire(Api& source,ID3D11Texture2D* target,Metrics& stats,const char*& step){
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
        lifeos::regions(source,info,stats,moves,dirty);
        if(!raw||!target)throw std::runtime_error("Missing DDA texture");
        auto frame=raw.as<ID3D11Texture2D>();
        D3D11_TEXTURE2D_DESC desc{};
        frame->GetDesc(&desc);
        if(desc.Width!=UINT(width)||desc.Height!=UINT(height)||
            desc.Format!=DXGI_FORMAT_B8G8R8A8_UNORM)throw std::runtime_error("DDA mode changed");
        LARGE_INTEGER hz{};QueryPerformanceFrequency(&hz);
        stats.timestamp(info.LastPresentTime.QuadPart*1.0/hz.QuadPart);
        context->CopyResource(target,frame.get());++stats.copies;
        seeded=true;
        return lifeos::frame_action(seeded,true);
    }
};
}
