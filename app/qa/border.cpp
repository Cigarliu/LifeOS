#include <initializer_list>
// Linked by cargo test only. Exercise the actual production session loop.
#include "../../tools/bench/native/border.h"
struct ProbeStream {
    struct Session {
        bool required=true, reject=false, fail=false, read_error=false;
        int writes=0, reads=0;
        void IsBorderRequired(bool v) {
            ++writes;
            if(fail)throw 1;
            if(!reject) required=v;
        }
        bool IsBorderRequired(){
            ++reads;
            if(read_error) throw 2;
            return required;
        }
    } session;
};
extern "C" int check_session_policy() {
    for (int count : {1,2}) for(int run=0;run<6;run++){
        ProbeStream streams[2]{};
        bool allow=run!=0;
        auto& last=streams[count-1].session;
        last.reject=run==2;
        last.fail=run==3;
        last.read_error=run==4;
        int states[2]{},starts=0;
        bool order=true;
        lifeos::start_sessions(streams,count,allow,states,[&](int i){
            if(i!=starts++)order=false;
            for(int j=0;j<count;++j)if(streams[j].session.writes!=int(allow))order=false;
        });
        if (!order || starts!=count) return 1;
        for(int i=0;i<count;i++){
            bool error=(run==3||run==4)&&i==count-1;
            int expected=error?-1:(!allow||(run==2&&i==count-1))?1:2;
            if(states[i]!=expected)return 2;
            if(streams[i].session.writes!=int(allow))return 3;
        }
        if(count==1&&(states[1]||streams[1].session.writes||streams[1].session.reads))return 4;
    }
    return 0;
}

#ifdef _WIN32
#include "../native/settings.h"
extern "C" int test_startup_entry(){
    auto key=L"Software\\LifeOS-QA-"+std::to_wstring(GetCurrentProcessId());
    const wchar_t* exe=L"C:\\test dir\\应用\\LifeOS.exe";
    HKEY h=nullptr;DWORD disposition=0;
    if(RegCreateKeyExW(HKEY_CURRENT_USER,key.c_str(),0,nullptr,REG_OPTION_VOLATILE,KEY_ALL_ACCESS,nullptr,&h,&disposition)!=ERROR_SUCCESS)return 1;
    RegCloseKey(h);
    if(disposition!=REG_CREATED_NEW_KEY)return 2;
    auto entry=[&](int op,const wchar_t* file){return lifeos::login_entry(HKEY_CURRENT_USER,key.c_str(),file,op);};
    bool ok=entry(-1,exe)==0 && entry(1,exe)==1 && entry(-1,exe)==1 &&
        entry(-1,L"D:\\LifeOS.exe")==4 && entry(1,std::wstring(300,L'x').c_str())==-2 &&
        entry(0,exe)==0 && entry(-1,exe)==0;
    RegDeleteKeyW(HKEY_CURRENT_USER,key.c_str());return ok?0:3;
}
#endif

#ifdef _WIN32
#include "../../tools/bench/native/duplication_policy.h"
extern "C" int test_dda_policy(){
    static_assert(lifeos::frame_action(false,false)==2);
    static_assert(lifeos::frame_action(true,false)==0);
    static_assert(lifeos::frame_action(false,true)==1);
    static_assert(lifeos::frame_action(true,true)==1);
    struct Counter{unsigned moves=0,rects=0,missing=0;};
    struct Source{
        UINT move=0,rect=0,capacity=0;
        HRESULT code=S_OK;
        HRESULT GetFrameMoveRects(UINT,DXGI_OUTDUPL_MOVE_RECT*,UINT* used){*used=move;return S_OK;}
        HRESULT GetFrameDirtyRects(UINT n,RECT*,UINT* used){capacity=n;*used=rect;return code;}
    } source;
    std::vector<DXGI_OUTDUPL_MOVE_RECT> move;
    std::vector<RECT> dirty;
    DXGI_OUTDUPL_FRAME_INFO info{};
    auto run=[&](){
        Counter result;
        lifeos::regions(source,info,result,move,dirty);
        return result;
    };
    if(run().missing!=1)return 1;
    info.TotalMetadataBufferSize=source.rect=3*sizeof(RECT);
    if(run().rects!=3)return 2;
    info.TotalMetadataBufferSize+=source.move=sizeof(DXGI_OUTDUPL_MOVE_RECT);
    auto both=run();
    if(both.moves!=1||both.rects!=3||source.capacity!=source.rect)return 3;
    source.rect++;
    if(run().missing!=1)return 4;
    source.code=DXGI_ERROR_MORE_DATA;
    if(run().missing!=1)return 5;
    source.code=DXGI_ERROR_ACCESS_LOST;
    try{run();return 6;}catch(const winrt::hresult_error& e){if(e.code()!=DXGI_ERROR_ACCESS_LOST)return 7;}
    return 0;
}
#endif

#ifdef _WIN32
// Feed deterministic DXGI events into the production consumer. Only the
// provider is simulated. Actual D3D11 textures and CopyResource run via WARP.
extern "C" int test_dda_textures(ID3D11Device* device,ID3D11Texture2D* src,ID3D11Texture2D* dst) noexcept {
    try{
        struct Events{
            ID3D11Texture2D* image;
            HRESULT code=DXGI_ERROR_WAIT_TIMEOUT;
            bool pointer=false,metadata=true,owned=false;
            UINT wait=0,releases=0;
            HRESULT AcquireNextFrame(UINT timeout,DXGI_OUTDUPL_FRAME_INFO* info,IDXGIResource** out){
                if(owned)return DXGI_ERROR_INVALID_CALL;
                wait=timeout;
                if(FAILED(code))return code;
                owned=true;
                if(!pointer){
                    QueryPerformanceCounter(&info->LastPresentTime);
                    info->TotalMetadataBufferSize=metadata?sizeof(RECT):0;
                    info->AccumulatedFrames=3;
                    info->RectsCoalesced=TRUE;
                }
                return image->QueryInterface(IID_PPV_ARGS(out));
            }
            HRESULT ReleaseFrame(){
                if(!owned)return DXGI_ERROR_INVALID_CALL;
                owned=false;++releases;return S_OK;
            }
            HRESULT GetFrameMoveRects(UINT,DXGI_OUTDUPL_MOVE_RECT*,UINT* used){*used=0;return S_OK;}
            HRESULT GetFrameDirtyRects(UINT,RECT* out,UINT* used){*out={0,0,4,4};*used=sizeof(RECT);return S_OK;}
        } events{src};
        lifeos::DdaState state;
        state.width=state.height=4;
        device->GetImmediateContext(state.context.put());
        lifeos::Metrics stats{};
        const char* step="";
        auto take=[&](){return state.acquire(events,dst,stats,step);};
        if(take()!=2||events.wait!=32)return 1;
        events.code=S_OK;events.pointer=true;
        if(take()!=2||stats.copies)return 2;
        events.pointer=false;
        auto paint=[&](DWORD pixel){
            DWORD pixels[16];for(auto& p:pixels)p=pixel;
            state.context->UpdateSubresource(src,0,nullptr,pixels,16,0);
        };
        D3D11_TEXTURE2D_DESC desc{};dst->GetDesc(&desc);
        desc.Usage=D3D11_USAGE_STAGING;desc.BindFlags=0;desc.CPUAccessFlags=D3D11_CPU_ACCESS_READ;
        winrt::com_ptr<ID3D11Texture2D> staging;
        winrt::check_hresult(device->CreateTexture2D(&desc,nullptr,staging.put()));
        auto read=[&](){
            state.context->CopyResource(staging.get(),dst);
            D3D11_MAPPED_SUBRESOURCE m{};
            winrt::check_hresult(state.context->Map(staging.get(),0,D3D11_MAP_READ,0,&m));
            DWORD pixel=*static_cast<DWORD*>(m.pData);
            state.context->Unmap(staging.get(),0);
            return pixel;
        };
        paint(0x11223344);
        if(take()!=1||!state.seeded||stats.rects!=1||stats.coalesced!=1||read()!=0x11223344)return 3;
        paint(0xaabbccdd);
        events.pointer=true;
        if(take()!=0||events.wait!=0||stats.pointer!=2||stats.copies!=1||read()!=0x11223344)return 4;
        events.code=DXGI_ERROR_WAIT_TIMEOUT;
        if(take()!=0||stats.timeouts!=2||state.held)return 5;
        events.code=S_OK;events.pointer=false;events.metadata=false;
        if(take()!=1||stats.missing!=1||stats.copies!=2||read()!=0xaabbccdd||stats.accumulated!=6)return 6;
        events.code=DXGI_ERROR_ACCESS_LOST;
        try{take();return 7;}catch(const winrt::hresult_error& e){if(e.code()!=DXGI_ERROR_ACCESS_LOST)return 8;}
        if(state.held||events.releases!=4)return 9;
        return 0;
    }catch(...){return 10;}
}
#endif
