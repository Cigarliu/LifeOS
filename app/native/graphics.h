#pragma once

// The UI thread owns everything except DeviceBuild::result while the creation
// thread runs. Never move a D2D factory or a DComp object between apartments.
constexpr UINT EXPIRE_DEVICE=86;
constexpr ULONGLONG KEEP_MS=15000;
struct RemovalSignal {
    ComPtr<ID3D11Device4> source;
    DWORD cookie=0;
    HANDLE event=nullptr;
    void stop(){
        if(event){
            source->UnregisterDeviceRemoved(cookie);
            CloseHandle(event);event=nullptr;
        }
        source.Reset();
    }
    bool start(const ComPtr<ID3D11Device>& device){
        stop();
        if(FAILED(device.As(&source)))return false;
        auto signal=CreateEventW(nullptr,TRUE,FALSE,nullptr);
        if(signal&&SUCCEEDED(source->RegisterDeviceRemovedEvent(signal,&cookie))){
            event=signal;return true;
        }
        if(signal)CloseHandle(signal);
        source.Reset();return false;
    }
    bool lost()const{return event&&WaitForSingleObject(event,0)==WAIT_OBJECT_0;}
};
static RemovalSignal removal;
struct Standby {
    ComPtr<ID3D11Device> device;
    Surface::Binding binding;
    ULONGLONG expiry=0;
};
static Standby standby;
static Surface::Binding resuming;
static void discardWarm(){
    if(standby.expiry){KillTimer(host,EXPIRE_DEVICE);removal.stop();}
    standby=Standby{};
}
static void expireWarm(ULONGLONG now){
    if(standby.expiry&&now>=standby.expiry)discardWarm();
}
static bool healthy(ID3D11Device* device,IDCompositionDevice* comp){
    BOOL valid=FALSE;
    return device&&comp&&SUCCEEDED(device->GetDeviceRemovedReason())&&
           SUCCEEDED(comp->CheckDeviceState(&valid))&&valid;
}
void releaseGraphics(bool keep){
    discardWarm();resuming={};
    telemetry::stop();
    forgetFrames();playback::detach();
    if(keep&&removal.event&&!removal.lost()&&healthy(gpu.Get(),surface.comp.Get())){
        // Release state owned by the immediate context as well as our COM
        // pointers. Do not preserve D2D glyph caches, the visual or buffers.
        auto ctx=surface.ctx;
        surface.close(&standby.binding);
        if(ctx){ctx->ClearState();ctx->Flush();}
        const ULONGLONG expiry=GetTickCount64()+KEEP_MS;
        if(standby.binding.target&&SetTimer(host,EXPIRE_DEVICE,UINT(KEEP_MS),nullptr)){
            standby.device=std::move(gpu);
            standby.expiry=expiry;
            return;
        }
        discardWarm();
    }else surface.close();
    removal.stop();gpu.Reset();
}

// Start D3D at the same time as the entry artwork and archive query. Only
// the system thread handle is a wakeup; a stale launch cannot post to a
// destroyed window, attach its device to a newer page, or present anything.
struct DeviceBuild {
    HANDLE thread=nullptr;
    int page=0;
    ComPtr<ID3D11Device> result;
    HRESULT status=E_PENDING;
};
static DeviceBuild buildDevice;
static DWORD WINAPI createDevice(void* user){
    auto& job=*static_cast<DeviceBuild*>(user);
    auto make=[&](D3D_DRIVER_TYPE type,UINT flags){
        return D3D11CreateDevice(nullptr,type,nullptr,D3D11_CREATE_DEVICE_BGRA_SUPPORT|flags,
            nullptr,0,D3D11_SDK_VERSION,job.result.ReleaseAndGetAddressOf(),nullptr,nullptr);
    };
    const auto init=RoInitialize(RO_INIT_MULTITHREADED);
    job.status=make(D3D_DRIVER_TYPE_HARDWARE,D3D11_CREATE_DEVICE_VIDEO_SUPPORT);
    if(FAILED(job.status))job.status=make(D3D_DRIVER_TYPE_HARDWARE,0);
    if(FAILED(job.status))job.status=make(D3D_DRIVER_TYPE_WARP,0);
    if(SUCCEEDED(init))RoUninitialize();
    return 0;
}
static void attachDevice(ComPtr<ID3D11Device> device){
    ensure(device&&playback::attach(device.Get()),"multithreaded graphics device");
    gpu=std::move(device);
    removal.start(gpu);
    if(!entered)opening.graphics=intro::elapsed();
    repaint();
}
void beginDevice(){
    expireWarm(GetTickCount64());
    if(standby.device){
        auto prior=std::move(standby);
        discardWarm();
        if(healthy(prior.device.Get(),prior.binding.comp.Get())){
            try{
                attachDevice(std::move(prior.device));
                resuming=std::move(prior.binding);
                opening.reused=true;
                return;
            }catch(const std::exception&){
                playback::detach();
            }
        }
    }
    // A rapid close/open can overtake an unfinished cold launch. Let its
    // thread exit first; finishDevice then starts a fresh job for this page.
    if(buildDevice.thread)return;
    buildDevice.page=generation;
    buildDevice.thread=CreateThread(nullptr,0,createDevice,&buildDevice,0,nullptr);
    if(!buildDevice.thread){
        createDevice(&buildDevice);
        auto device=std::move(buildDevice.result);
        OK(buildDevice.status);
        attachDevice(std::move(device));
    }
}
static void finishDevice(bool exiting=false){
    if(!buildDevice.thread)return;
    auto wait=WaitForSingleObject(buildDevice.thread,exiting?INFINITE:0);
    if(wait==WAIT_TIMEOUT)return;
    ensure(wait==WAIT_OBJECT_0,"graphics creation wait");
    CloseHandle(buildDevice.thread);buildDevice.thread=nullptr;
    auto device=std::move(buildDevice.result);
    if(exiting||!open||locked)return;
    if(generation!=buildDevice.page){device.Reset();beginDevice();return;}
    OK(buildDevice.status);
    attachDevice(std::move(device));
}
#ifdef LIFEOS_ACCEPTANCE
static void exerciseTransparency(){
    static bool checked=false;
    if(checked||testDir!=L"bridge"||!entered||intro::cover||!complete()||dirty||!displays[0].front)return;
    checked=true;
    ensure(surface.alpha&&(GetWindowLongPtrW(host,GWL_EXSTYLE)&WS_EX_NOREDIRECTIONBITMAP),
           "missing per-pixel composition");
    // This reads only the synthetic render target, before desktop composition.
    // Check the premultiplied contribution and an interior video pixel.
    int saved=model.transparency;
    string sheet=model.sheet;
    checkTransparency=true;
    std::array<int,3> original{};
    auto check=[&](int amount,int expected){
        model.transparency=amount;
        surface.native();
        const auto pixels=surface.read(false);
        auto edge=&pixels[4*(4*surface.width+4)];
        auto center=&pixels[4*((surface.height/2)*surface.width+surface.width/2)];
        ensure(std::abs(int(edge[3])-expected)<=2&&center[3]==255,"desktop alpha leaked to video or sheet");
        for(int i=0;i<3;++i){
            if(!amount)original[i]=center[i];
            ensure(edge[i]<=edge[3]+1&&std::abs(int(center[i])-original[i])<=1,"video color changed");
        }
    };
    check(0,255);check(14,219);check(35,166);
    model.sheet="main";
    check(35,255);
    model.sheet=sheet;model.transparency=saved;checkTransparency=false;
    surface.native();
    fprintf(stderr,"Backdrop: opaque, 14%%, 35%%, menu, video alpha and RGB verified\n");
}
static void exerciseStandby(){
    // Only the synthetic bridge run enters here. Use the hidden HWND and
    // exercise the real D3D/DComp binding, not a cache lifetime mock.
    DeviceBuild job;
    createDevice(&job);
    OK(job.status);attachDevice(std::move(job.result));
    surface.open(host,gpu.Get());
    auto* original=gpu.Get();
    surface.layout(L"test",13,400,200,20);
    surface.badges["test"]=surface.wash;
    displays[0].front=surface.frame;displays[1].next=surface.frame;
    releaseGraphics(true);
    ensure(!gpu&&!surface.chain&&!surface.frame&&!surface.dc&&!surface.buffer&&!surface.pace&&
           surface.layouts.empty()&&surface.badges.empty()&&!displays[0].front&&!displays[1].next&&
           playback::stats().bytes==0,"standby leaked foreground content");
    ensure(standby.device.Get()==original&&standby.binding.target&&standby.expiry,"standby not retained");
    beginDevice();
    ensure(opening.reused&&gpu.Get()==original&&resuming.target&&!standby.expiry,"standby reuse");
    surface.open(host,gpu.Get(),std::move(resuming));
    releaseGraphics(true);
    ensure(standby.expiry>0,"standby deadline");
    expireWarm(standby.expiry-1);
    ensure(standby.device!=nullptr,"premature standby release");
    expireWarm(standby.expiry);
    ensure(!standby.device&&!standby.binding.target&&!standby.expiry,"expired standby");
    dirty=false;
    fprintf(stderr,"Standby: content released, device reused, expiry released\n");
}
#endif
