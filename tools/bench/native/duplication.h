// Included by desktop.cpp inside its private namespace. One consumer and one
// duplication object per display. A borrowed desktop surface is never encoded.
struct Duplicate {
    com_ptr<IDXGIOutputDuplication> api;
    com_ptr<ID3D11DeviceContext> context;
    std::vector<DXGI_OUTDUPL_MOVE_RECT> moves;
    std::vector<RECT> dirty;
    bool held=false, seeded=false;
    int width=0,height=0;
    ~Duplicate(){ if(held)api->ReleaseFrame(); }

    void open(ID3D11Device* d,const Monitor& m,Metrics& stats){
        step="DDA / match monitor and adapter";
        com_ptr<IDXGIDevice> device;
        check_hresult(d->QueryInterface(__uuidof(IDXGIDevice),device.put_void()));
        com_ptr<IDXGIAdapter> adapter;
        check_hresult(device->GetAdapter(adapter.put()));
        for(UINT i=0;;i++){
            com_ptr<IDXGIOutput> out;
            HRESULT hr=adapter->EnumOutputs(i,out.put());
            require(hr!=DXGI_ERROR_NOT_FOUND,"Monitor is on a different adapter");
            check_hresult(hr);
            DXGI_OUTPUT_DESC desc{};
            check_hresult(out->GetDesc(&desc));
            if(!desc.AttachedToDesktop||desc.Monitor!=m.handle)continue;
            require(desc.Rotation==DXGI_MODE_ROTATION_IDENTITY || desc.Rotation==DXGI_MODE_ROTATION_UNSPECIFIED,
                    "Rotated display requires WGC");
            step="DDA / DuplicateOutput";
            check_hresult(out.as<IDXGIOutput1>()->DuplicateOutput(d,api.put()));
            DXGI_OUTDUPL_DESC fmt{};api->GetDesc(&fmt);
            width=m.width();height=m.height();
            require(fmt.ModeDesc.Width==UINT(width)&&fmt.ModeDesc.Height==UINT(height)&&
                fmt.ModeDesc.Format==DXGI_FORMAT_B8G8R8A8_UNORM,"Unsupported DXGI output format");
            stats.system=fmt.DesktopImageInSystemMemory?1:0;
            d->GetImmediateContext(context.put());
            return;
        }
    }
    void metadata(const DXGI_OUTDUPL_FRAME_INFO& info,Metrics& stats){
        // The surface is complete. Incomplete metadata can never justify
        // skipping a desktop update. No block diff or CPU image readback.
        UINT size=info.TotalMetadataBufferSize;
        if(!size||size>4*1024*1024){++stats.missing;return;}
        moves.resize((size+sizeof(moves[0])-1)/sizeof(moves[0]));
        UINT m=0,n=0;
        HRESULT hr=api->GetFrameMoveRects(size,moves.data(),&m);
        if(hr==DXGI_ERROR_ACCESS_LOST)check_hresult(hr);
        if(FAILED(hr)||m>size||m%sizeof(moves[0])){++stats.missing;return;}
        stats.moves+=m/sizeof(moves[0]);
        if(size>m){
            dirty.resize((size-m+sizeof(RECT)-1)/sizeof(RECT));
            hr=api->GetFrameDirtyRects(size-m,dirty.data(),&n);
            if(hr==DXGI_ERROR_ACCESS_LOST)check_hresult(hr);
            if(FAILED(hr)||n>size-m||n%sizeof(RECT)){++stats.missing;return;}
            stats.rects+=n/sizeof(RECT);
        }
        if(!m&&!n)++stats.missing;
    }
    int take(ID3D11Texture2D* target,Metrics& stats){
        // Keep ownership between samples per IDXGIOutputDuplication::ReleaseFrame.
        // There is no remaining texture reference past the release.
        if(held){
            step="DDA / ReleaseFrame";
            held=false;
            check_hresult(api->ReleaseFrame());
        }
        step="DDA / AcquireNextFrame";
        DXGI_OUTDUPL_FRAME_INFO info{};
        com_ptr<IDXGIResource> raw;
        HRESULT hr=api->AcquireNextFrame(seeded?0:32,&info,raw.put());
        stats.age=0;
        if(hr==DXGI_ERROR_WAIT_TIMEOUT){++stats.timeouts;return seeded?0:2;}
        check_hresult(hr);held=true;
        ++stats.frames;
        if(!info.LastPresentTime.QuadPart){++stats.pointer;return seeded?0:2;}
        stats.accumulated+=info.AccumulatedFrames;
        stats.coalesced+=!!info.RectsCoalesced;
        stats.masked+=!!info.ProtectedContentMaskedOut;
        step="DDA / update metadata";
        metadata(info,stats);
        require(raw && target,"Missing DDA texture");
        auto frame=raw.as<ID3D11Texture2D>();
        D3D11_TEXTURE2D_DESC desc{};
        frame->GetDesc(&desc);
        require(desc.Width==UINT(width)&&desc.Height==UINT(height)&&
            desc.Format==DXGI_FORMAT_B8G8R8A8_UNORM,"DDA mode changed");
        LARGE_INTEGER hz{};QueryPerformanceFrequency(&hz);
        stats.timestamp(info.LastPresentTime.QuadPart*1.0/hz.QuadPart);
        context->CopyResource(target,frame.get());++stats.copies;
        seeded=true;
        return 1;
    }
};
