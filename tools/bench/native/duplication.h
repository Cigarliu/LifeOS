// Included by desktop.cpp inside its private namespace. Resolve only the
// output here. The session owns all per-display frame and D3D11 state.
com_ptr<IDXGIOutputDuplication> duplicate_output(ID3D11Device* d,const Monitor& m){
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
        com_ptr<IDXGIOutputDuplication> api;
        check_hresult(out.as<IDXGIOutput1>()->DuplicateOutput(d,api.put()));
        return api;
    }
}
