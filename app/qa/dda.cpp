// Only linked into Windows tests. No live screen or actual user data.
#include <windows.h>
#include <cstring>
#include "../../tools/bench/native/duplication_policy.h"
extern "C" int test_dda_policy(){
    static_assert(lifeos::frame_action(false,false)==2);
    static_assert(lifeos::frame_action(true,false)==0);
    static_assert(lifeos::frame_action(false,true)==1);
    static_assert(lifeos::frame_action(true,true)==1);
    {
        const RECT overlapping[]={{0,0,40,60},{0,0,40,60},{90,90,100,100}};
        if(lifeos::damage_floor(overlapping,3,100,100)!=240)return 11;
        const RECT invalid[]={{0,0,80,60},{90,90,101,100}};
        if(lifeos::damage_floor(invalid,2,100,100)!=0)return 12;
        if(lifeos::damage_floor(nullptr,0,100,100)!=0)return 13;
    }
    struct Counter{unsigned moves=0,rects=0,missing=0;};
    struct Source{
        UINT move=0,rect=0,capacity=0;
        HRESULT code=S_OK;
        HRESULT GetFrameMoveRects(UINT,DXGI_OUTDUPL_MOVE_RECT*,UINT* used){*used=move;return S_OK;}
        HRESULT GetFrameDirtyRects(UINT n,RECT* out,UINT* used){
            capacity=n;*used=rect;
            if(code==S_OK&&rect==sizeof(RECT)&&n>=rect)*out={0,0,80,70};
            return code;
        }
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
    source.code=S_OK;
    source.rect=8192*sizeof(RECT);
    info.TotalMetadataBufferSize=source.move+source.rect;
    auto big=run();
    if(big.moves!=1||big.rects!=8192||big.missing||move.capacity()||dirty.capacity())return 8;
    source.code=DXGI_ERROR_MORE_DATA;
    if(run().missing!=1||move.capacity()||dirty.capacity())return 9;
    source.code=S_OK;
    source.rect=sizeof(RECT);
    info.TotalMetadataBufferSize=source.move+source.rect;
    if(run().rects!=1||!move.capacity()||!dirty.capacity())return 10;
    auto damage=[&](){
        Counter result;
        unsigned value=999;
        lifeos::regions(source,info,result,move,dirty,&value,100,100);
        return value;
    };
    if(damage()!=560)return 14;
    info.RectsCoalesced=TRUE;
    if(damage()!=0)return 15;
    info.RectsCoalesced=FALSE;
    info.ProtectedContentMaskedOut=TRUE;
    if(damage()!=0)return 16;
    info.ProtectedContentMaskedOut=FALSE;
    source.code=DXGI_ERROR_MORE_DATA;
    if(damage()!=0)return 17;
    info.TotalMetadataBufferSize=0;
    if(damage()!=0)return 18;
    return 0;
}

// Only the DXGI provider is simulated. Exercise the exact production session
// from binding through destruction, using D3D11 textures on the WARP device.
namespace {
struct Events final : IDXGIOutputDuplication {
    ID3D11Texture2D* image;
    D3D11_TEXTURE2D_DESC desc{};
    HRESULT code=S_OK;
    bool pointer=false, metadata=true, owned=false;
    UINT wait=0,releases=0;
    ULONG refs=1; // The test holds the initial reference on its stack.
    explicit Events(ID3D11Texture2D* src):image(src){src->GetDesc(&desc);}
    winrt::com_ptr<IDXGIOutputDuplication> borrow(){
        winrt::com_ptr<IDXGIOutputDuplication> out;
        out.copy_from(this);
        return out;
    }
    ULONG STDMETHODCALLTYPE AddRef() override {return ++refs;}
    ULONG STDMETHODCALLTYPE Release() override {return --refs;}
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID id,void** out) override {
        if(!out)return E_POINTER;
        *out=nullptr;
        if(id!=__uuidof(IUnknown)&&id!=__uuidof(IDXGIObject)&&id!=__uuidof(IDXGIOutputDuplication))return E_NOINTERFACE;
        *out=static_cast<IDXGIOutputDuplication*>(this);
        AddRef();return S_OK;
    }
    HRESULT STDMETHODCALLTYPE SetPrivateData(REFGUID,UINT,const void*) override {return E_NOTIMPL;}
    HRESULT STDMETHODCALLTYPE SetPrivateDataInterface(REFGUID,const IUnknown*) override {return E_NOTIMPL;}
    HRESULT STDMETHODCALLTYPE GetPrivateData(REFGUID,UINT*,void*) override {return E_NOTIMPL;}
    HRESULT STDMETHODCALLTYPE GetParent(REFIID,void**) override {return E_NOTIMPL;}
    HRESULT STDMETHODCALLTYPE GetFramePointerShape(UINT,void*,UINT*,DXGI_OUTDUPL_POINTER_SHAPE_INFO*) override {return E_NOTIMPL;}
    HRESULT STDMETHODCALLTYPE MapDesktopSurface(DXGI_MAPPED_RECT*) override {return E_NOTIMPL;}
    HRESULT STDMETHODCALLTYPE UnMapDesktopSurface() override {return E_NOTIMPL;}
    void STDMETHODCALLTYPE GetDesc(DXGI_OUTDUPL_DESC* out) override {
        *out={};
        out->ModeDesc.Width=desc.Width;
        out->ModeDesc.Height=desc.Height;
        out->ModeDesc.Format=desc.Format;
    }
    HRESULT STDMETHODCALLTYPE AcquireNextFrame(UINT timeout,DXGI_OUTDUPL_FRAME_INFO* info,IDXGIResource** out) override {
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
    HRESULT STDMETHODCALLTYPE ReleaseFrame() override {
        if(!owned)return DXGI_ERROR_INVALID_CALL;
        owned=false;++releases;return S_OK;
    }
    HRESULT STDMETHODCALLTYPE GetFrameMoveRects(UINT,DXGI_OUTDUPL_MOVE_RECT*,UINT* used) override {*used=0;return S_OK;}
    HRESULT STDMETHODCALLTYPE GetFrameDirtyRects(UINT n,RECT* out,UINT* used) override {
        *used=sizeof(RECT);
        if(n<*used)return DXGI_ERROR_MORE_DATA;
        *out={0,0,LONG(desc.Width),LONG(desc.Height)};
        return S_OK;
    }
};

struct Pixel {
    winrt::com_ptr<ID3D11DeviceContext> context;
    winrt::com_ptr<ID3D11Texture2D> staging;
    D3D11_BOX corner{0,0,0,1,1,1};
    explicit Pixel(ID3D11Device* device){
        device->GetImmediateContext(context.put());
        D3D11_TEXTURE2D_DESC desc{};
        desc.Width=desc.Height=desc.MipLevels=desc.ArraySize=desc.SampleDesc.Count=1;
        desc.Format=DXGI_FORMAT_B8G8R8A8_UNORM;
        desc.Usage=D3D11_USAGE_STAGING;desc.CPUAccessFlags=D3D11_CPU_ACCESS_READ;
        winrt::check_hresult(device->CreateTexture2D(&desc,nullptr,staging.put()));
    }
    void paint(ID3D11Texture2D* src,DWORD pixel){
        context->UpdateSubresource(src,0,&corner,&pixel,4,0);
    }
    DWORD read(ID3D11Texture2D* dst){
        context->CopySubresourceRegion(staging.get(),0,0,0,0,dst,0,&corner);
        D3D11_MAPPED_SUBRESOURCE m{};
        winrt::check_hresult(context->Map(staging.get(),0,D3D11_MAP_READ,0,&m));
        DWORD pixel=*static_cast<DWORD*>(m.pData);
        context->Unmap(staging.get(),0);
        return pixel;
    }
};
}

extern "C" int test_dda_textures(ID3D11Device* device,ID3D11Texture2D* src,ID3D11Texture2D* dst) noexcept {
    try{
        Events events(src);
        Pixel pixel(device);
        lifeos::DdaSession state;
        lifeos::Metrics stats{};
        int dims[2]{};
        const char* step="";
        state.bind(events.borrow(),device,4,4,dims,stats,step);
        auto take=[&](){return state.take(dst,stats,step);};
        events.code=DXGI_ERROR_WAIT_TIMEOUT;
        if(take()!=2||events.wait!=32)return 1;
        events.code=S_OK;events.pointer=true;
        if(take()!=2||stats.copies)return 2;
        events.pointer=false;
        pixel.paint(src,0x11223344);
        if(take()!=1||stats.rects!=1||stats.coalesced!=1||pixel.read(dst)!=0x11223344)return 3;
        pixel.paint(src,0xaabbccdd);
        events.pointer=true;
        if(take()!=0||events.wait!=0||stats.pointer!=2||stats.copies!=1||pixel.read(dst)!=0x11223344)return 4;
        events.code=DXGI_ERROR_WAIT_TIMEOUT;
        if(take()!=0||stats.timeouts!=2||events.owned)return 5;
        events.code=S_OK;events.pointer=false;events.metadata=false;
        if(take()!=1||stats.missing!=1||stats.copies!=2||pixel.read(dst)!=0xaabbccdd||stats.accumulated!=6)return 6;
        events.code=DXGI_ERROR_ACCESS_LOST;
        try{take();return 7;}catch(const winrt::hresult_error& e){if(e.code()!=DXGI_ERROR_ACCESS_LOST)return 8;}
        if(events.owned||events.releases!=4)return 9;
        return 0;
    }catch(...){return 10;}
}

extern "C" int test_dda_pair(ID3D11Device* device,ID3D11Texture2D** src,
                              ID3D11Texture2D** dst,ID3D11Texture2D* mismatchedTexture) noexcept {
    try{
        Events providers[]{Events(src[0]),Events(src[1])};
        Pixel pixel(device);
        const char* step="";
        for(UINT pass=1;pass<=2;pass++){
            {
                lifeos::DdaSession screens[2];
                lifeos::Metrics stats[2]{};
                int dims[4]{};
                for(int i=0;i<2;i++){
                    screens[i].bind(providers[i].borrow(),device,1920,1080,dims+2*i,stats[i],step);
                    if(dims[i*2]!=1920||dims[i*2+1]!=1080)return 1;
                    pixel.paint(src[i],0xff004200+pass*2+i);
                }
                for(int i=0;i<2;i++){
                    if(screens[i].take(dst[i],stats[i],step)!=1||providers[i].wait!=32)return 2;
                    if(stats[i].frames!=1||stats[i].rects!=1||stats[i].copies!=1)return 3;
                }
                for(int i=0;i<2;i++)if(pixel.read(dst[i])!=0xff004200+pass*2+i)return 4;
            }
            for(auto& p:providers)if(p.refs!=1||p.owned||p.releases!=pass)return 5;
        }
        // Genuine mode changes must still fail closed and release the frame.
        {
            lifeos::DdaSession screen;
            lifeos::Metrics stats{};
            int dims[2]{};
            screen.bind(providers[0].borrow(),device,1920,1080,dims,stats,step);
            providers[0].image=mismatchedTexture;
            try{screen.take(dst[0],stats,step);return 6;}
            catch(const std::runtime_error& e){
                if(!std::strstr(e.what(),"Source 4x4")||!std::strstr(e.what(),"expected 1920x1080")||
                   !std::strstr(step,"validate surface")||stats.copies!=0)return 7;
            }
            providers[0].image=src[0];
            try{screen.take(mismatchedTexture,stats,step);return 8;}
            catch(const std::runtime_error& e){
                if(!std::strstr(e.what(),"Destination 4x4")||stats.copies!=0)return 9;
            }
        }
        if(providers[0].owned||providers[0].releases!=4||providers[0].refs!=1)return 10;
        return 0;
    }catch(...){return 11;}
}
