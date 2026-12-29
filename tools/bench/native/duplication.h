// Included by desktop.cpp inside its private namespace. One consumer and one
// duplication object per display. A borrowed desktop surface is never encoded.
struct Duplicate : lifeos::DdaState {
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
    int take(ID3D11Texture2D* target,Metrics& stats){
        return acquire(*api.get(),target,stats,step);
    }
};
