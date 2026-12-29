#pragma once
#include <dxgi1_2.h>
#include <winrt/base.h>
#include <vector>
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
}
