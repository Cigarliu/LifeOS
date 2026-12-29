#include <windows.h>
#include <d3d11.h>
#include <d3d10.h>
#include <dxgi1_6.h>
#include <wrl/client.h>
#include <psapi.h>
#include <pdh.h>
#include <pdhmsg.h>
#include <mfapi.h>
#include <mftransform.h>
#include <mfidl.h>
#include <roapi.h>
#include <algorithm>
#include <cstdio>
#include <cstring>
#include <string>
#include <vector>
#include <memory>
#include "lab.h"
using Microsoft::WRL::ComPtr;
static bool has_display(IDXGIAdapter* a,int lane){
    for(UINT i=0;;++i){
        ComPtr<IDXGIOutput> out;
        if(FAILED(a->EnumOutputs(i,&out)))return false;
        DXGI_OUTPUT_DESC desc{};MONITORINFO mi{sizeof(mi)};
        if(SUCCEEDED(out->GetDesc(&desc))&&desc.AttachedToDesktop&&
           GetMonitorInfoW(desc.Monitor,&mi)&&int(!(mi.dwFlags&MONITORINFOF_PRIMARY))==lane)return true;
    }
}
struct Platform{
    double copy=-1.;
    ComPtr<ID3D11Device> d;
    ComPtr<ID3D11DeviceContext> context;
    ComPtr<IDXGIAdapter3> adapter;
    PDH_HQUERY query=nullptr;
    PDH_HCOUNTER counter=nullptr;
    ULONGLONG last=0;
    std::wstring process;
    std::string gpu="DXGI unavailable";
    bool com=false,mf=false;
    ~Platform(){
        if(query)PdhCloseQuery(query);
        if(context){context->ClearState();context->Flush();}
        if(mf)MFShutdown();
        adapter.Reset();context.Reset();d.Reset();
        if(com)RoUninitialize();
    }
    bool setup(int mode){
        com=SUCCEEDED(RoInitialize(RO_INIT_MULTITHREADED));
        mf=com&&SUCCEEDED(MFStartup(MF_VERSION,MFSTARTUP_FULL));
        if(mode==1){
            gpu="WARP (software test device)";
            return SUCCEEDED(D3D11CreateDevice(nullptr,D3D_DRIVER_TYPE_WARP,nullptr,
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,nullptr,0,D3D11_SDK_VERSION,&d,nullptr,&context));
        }
        ComPtr<IDXGIFactory1> factory;ComPtr<IDXGIFactory6> pref;
        if(FAILED(CreateDXGIFactory1(IID_PPV_ARGS(&factory))))return false;
        factory.As(&pref);
        for(unsigned i=0;;i++){
            ComPtr<IDXGIAdapter1> a;
            HRESULT hr=pref?pref->EnumAdapterByGpuPreference(i,DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
                IID_PPV_ARGS(&a)):factory->EnumAdapters1(i,&a);
            if(FAILED(hr))break;
            DXGI_ADAPTER_DESC1 desc{};
            if(FAILED(a->GetDesc1(&desc))||(desc.Flags&DXGI_ADAPTER_FLAG_SOFTWARE))continue;
            if(mode>=2&&!has_display(a.Get(),mode-2))continue;
            if(FAILED(D3D11CreateDevice(a.Get(),D3D_DRIVER_TYPE_UNKNOWN,nullptr,
                D3D11_CREATE_DEVICE_BGRA_SUPPORT|D3D11_CREATE_DEVICE_VIDEO_SUPPORT,nullptr,0,
                D3D11_SDK_VERSION,&d,nullptr,&context)))continue;
            a.As(&adapter);
            ComPtr<ID3D10Multithread> safe;
            if(SUCCEEDED(d.As(&safe)))safe->SetMultithreadProtected(TRUE);
            char name[512]={};
            WideCharToMultiByte(CP_UTF8,0,desc.Description,-1,name,sizeof(name),nullptr,nullptr);
            gpu=name;
            LARGE_INTEGER ver{};
            if(SUCCEEDED(a->CheckInterfaceSupport(__uuidof(IDXGIDevice),&ver))){
                char b[80]={};snprintf(b,sizeof(b),"  /  %u.%u.%u.%u",HIWORD(ver.HighPart),LOWORD(ver.HighPart),HIWORD(ver.LowPart),LOWORD(ver.LowPart));
                gpu+=b;
            }
            return true;
        }
        return false;
    }
    // PDH can be expensive and isn't available on every machine. Take a
    // baseline after the sessions exist, and rate-limit subsequent calls.
    void collect(double* v){
        if(!query){
            process=L"pid_"+std::to_wstring(GetCurrentProcessId())+L"_";
            if(PdhOpenQueryW(nullptr,0,&query)!=ERROR_SUCCESS)return;
            if(PdhAddEnglishCounterW(query,L"\\GPU Engine(*)\\Utilization Percentage",0,&counter)!=ERROR_SUCCESS)return;
            PdhCollectQueryData(query);last=GetTickCount64();return;
        }
        if(!counter||GetTickCount64()-last<150)return;
        last=GetTickCount64();
        if(PdhCollectQueryData(query)!=ERROR_SUCCESS)return;
        DWORD bytes=0,count=0;
        if(PdhGetFormattedCounterArrayW(counter,PDH_FMT_DOUBLE,&bytes,&count,nullptr)
           !=static_cast<PDH_STATUS>(PDH_MORE_DATA)||!bytes||bytes>16000000)return;
        std::vector<unsigned char> mem(bytes);
        auto* a=(PDH_FMT_COUNTERVALUE_ITEM_W*)mem.data();
        if(PdhGetFormattedCounterArrayW(counter,PDH_FMT_DOUBLE,&bytes,&count,a)!=ERROR_SUCCESS)return;
        for(DWORD i=0;i<count;i++){
            if(!a[i].szName||a[i].FmtValue.CStatus>PDH_CSTATUS_NEW_DATA)continue;
            std::wstring s=a[i].szName;
            if(s.find(process)!=0)continue;
            auto val=a[i].FmtValue.doubleValue;
            v[3]=std::max(v[3],val);
            if(s.find(L"engtype_Copy")!=s.npos)copy=std::max(copy,val);
            if(s.find(L"engtype_VideoEncode")!=s.npos)v[4]=std::max(v[4],val);
            if(s.find(L"engtype_VideoDecode")!=s.npos)v[5]=std::max(v[5],val);
        }
    }
};
extern "C" void* platform_open(int warp,void** d,int* mf,char* name,int cap){
    if(!d||!mf||!name||cap<=0)return nullptr;
    *d=nullptr;*mf=0;
    try {
        auto p=std::make_unique<Platform>();
        bool ok=p->setup(warp);
        snprintf(name,cap,"%s",p->gpu.c_str());
        if(!ok)return nullptr;
        *mf=p->mf;*d=p->d.Get();
        return p.release();
    } catch (...) {
        snprintf(name,cap,"D3D11 platform initialization failed");
        return nullptr;
    }
}
extern "C" void platform_close(Platform* p){delete p;}
extern "C" void* texture_new(Platform* p,int w,int h){
    D3D11_TEXTURE2D_DESC desc{};
    desc.Width=w;desc.Height=h;desc.ArraySize=desc.MipLevels=desc.SampleDesc.Count=1;
    desc.Format=DXGI_FORMAT_B8G8R8A8_UNORM;
    desc.BindFlags=D3D11_BIND_SHADER_RESOURCE|D3D11_BIND_RENDER_TARGET;
    ID3D11Texture2D* texture=nullptr;
    if(!p||FAILED(p->d->CreateTexture2D(&desc,nullptr,&texture)))return nullptr;
    return texture;
}
extern "C" void texture_upload(Platform* p,ID3D11Texture2D* t,const unsigned char* pixels,int w){
    p->context->UpdateSubresource(t,0,nullptr,pixels,w*4,0);
}
extern "C" void texture_free(ID3D11Texture2D* t){if(t)t->Release();}
extern "C" double process_ms(){
    FILETIME a,b,k,u;ULARGE_INTEGER kernel,user;
    if(!GetProcessTimes(GetCurrentProcess(),&a,&b,&k,&u))return -1;
    kernel.LowPart=k.dwLowDateTime;kernel.HighPart=k.dwHighDateTime;
    user.LowPart=u.dwLowDateTime;user.HighPart=u.dwHighDateTime;
    return (kernel.QuadPart+user.QuadPart)/10000.;
}
extern "C" void sample(Platform* p,double* values){
    std::fill(values,values+6,-1.);
    PROCESS_MEMORY_COUNTERS mem{};
    if(GetProcessMemoryInfo(GetCurrentProcess(),&mem,sizeof(mem)))values[0]=mem.PeakWorkingSetSize/1048576.;
    if(!p)return;
    DXGI_QUERY_VIDEO_MEMORY_INFO v{};
    if(p->adapter&&SUCCEEDED(p->adapter->QueryVideoMemoryInfo(0,DXGI_MEMORY_SEGMENT_GROUP_LOCAL,&v)))
        values[1]=v.CurrentUsage/1048576.;
    // Optional PDH allocation failures must not escape the C ABI.
    try {p->collect(values);} catch (...) {}
}
extern "C" int win_build(){
    using Ver=LONG(WINAPI *)(OSVERSIONINFOW*);
    FARPROC raw=GetProcAddress(GetModuleHandleW(L"ntdll.dll"),"RtlGetVersion");
    Ver fn=nullptr;
    static_assert(sizeof(fn)==sizeof(raw));
    std::memcpy(&fn,&raw,sizeof(fn));
    OSVERSIONINFOW v{};v.dwOSVersionInfoSize=sizeof(v);
    return fn&&fn(&v)==0?(int)v.dwBuildNumber:0;
}

// E/F/G phases share one process. The lifetime high-water mark from
// GetProcessMemoryInfo cannot be used as an individual phase measurement.
extern "C" void live_sample(Platform* p,double* v) {
    sample(p,v);
    PROCESS_MEMORY_COUNTERS mem{};
    v[0]=GetProcessMemoryInfo(GetCurrentProcess(),&mem,sizeof(mem))
        ? mem.WorkingSetSize/1048576. : -1.;
}
extern "C" double gpu_headroom(Platform* p) {
    DXGI_QUERY_VIDEO_MEMORY_INFO v{};
    if (!p || !p->adapter || FAILED(p->adapter->QueryVideoMemoryInfo(
        0,DXGI_MEMORY_SEGMENT_GROUP_LOCAL,&v))) return -1.;
    return std::max(0., (double(v.Budget)-double(v.CurrentUsage))/1048576.);
}
extern "C" void live_reset(Platform* p) {
    if(!p)return;
    if(p->query) PdhCloseQuery(p->query);
    p->query=nullptr; p->counter=nullptr; p->last=0;
}

extern "C" int shares_display(Platform* p,int lane){return p->adapter&&has_display(p->adapter.Get(),lane);}
extern "C" double gpu_copy(Platform* p){return p->copy;}
