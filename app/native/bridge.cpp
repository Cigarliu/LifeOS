#include <windows.h>
#include <psapi.h>
#include <d3d11.h>
#include <wrl/client.h>
#include <shellapi.h>
#include <roapi.h>
#include <wincrypt.h>
#include <dwmapi.h>
#include <cstring>
#include <string>
using Microsoft::WRL::ComPtr;
extern "C" int monitors() { return GetSystemMetrics(SM_CMONITORS); }
extern "C" int mta() { return SUCCEEDED(RoInitialize(RO_INIT_MULTITHREADED)); }
extern "C" void uninit(){ RoUninitialize(); }

extern "C" int protect_blob(int encrypt, const BYTE* p, unsigned len, BYTE** q) {
    DATA_BLOB src{len,const_cast<BYTE*>(p)}, dst{};
    if (!(encrypt ? CryptProtectData(&src,nullptr,nullptr,nullptr,nullptr,CRYPTPROTECT_UI_FORBIDDEN,&dst)
        : CryptUnprotectData(&src,nullptr,nullptr,nullptr,nullptr,CRYPTPROTECT_UI_FORBIDDEN,&dst))) return -1;
    *q=dst.pbData;
    return int(dst.cbData);
}
extern "C" void release_blob(BYTE* p){ LocalFree(p); }

// The worker owns just an RGB24 snapshot. The staging resource is unmapped
// immediately and never shared with the OCR thread. No resampling, YUV
// conversion or alpha blending: these are the original BGR channels.
static int read_pixels(ID3D11Texture2D* tex, BYTE* out,int w,int h,bool rgb) {
    if(!tex||!out||w<=0||h<=0)return 0;
    D3D11_TEXTURE2D_DESC desc{};
    tex->GetDesc(&desc);
    if(desc.Width!=UINT(w)||desc.Height!=UINT(h)||desc.Format!=DXGI_FORMAT_B8G8R8A8_UNORM)return 0;
    desc.Usage=D3D11_USAGE_STAGING;
    desc.BindFlags=desc.MiscFlags=0;desc.CPUAccessFlags=D3D11_CPU_ACCESS_READ;
    ComPtr<ID3D11Device> dev;
    ComPtr<ID3D11DeviceContext> ctx;
    ComPtr<ID3D11Texture2D> staging;
    tex->GetDevice(&dev);dev->GetImmediateContext(&ctx);
    if(FAILED(dev->CreateTexture2D(&desc,nullptr,&staging)))return 0;
    ctx->CopyResource(staging.Get(),tex);
    D3D11_MAPPED_SUBRESOURCE pixels{};
    if(FAILED(ctx->Map(staging.Get(),0,D3D11_MAP_READ,0,&pixels)))return 0;
    if(!pixels.pData||size_t(pixels.RowPitch)<size_t(w)*4){
        ctx->Unmap(staging.Get(),0);
        return 0;
    }
    for(int y=0;y<h;++y) {
        const auto* src=static_cast<const BYTE*>(pixels.pData)+size_t(y)*pixels.RowPitch;
        if(rgb){
            auto* dst=out+size_t(y)*w*3;
            for(int x=0;x<w;++x,src+=4,dst+=3){
                dst[0]=src[2];dst[1]=src[1];dst[2]=src[0];
            }
        }else memcpy(out+size_t(y)*w*4,src,size_t(w)*4);
    }
    ctx->Unmap(staging.Get(),0);
    return 1;
}
extern "C" int read_bgra(ID3D11Texture2D* tex, BYTE* out,int w,int h) {
    return read_pixels(tex,out,w,h,false);
}
extern "C" int read_rgb(ID3D11Texture2D* tex, BYTE* out,int w,int h) {
    return read_pixels(tex,out,w,h,true);
}
extern "C" int resident_memory(double* mib){
    PROCESS_MEMORY_COUNTERS_EX mem{};
    mem.cb=sizeof(mem);
    if(!mib||!GetProcessMemoryInfo(GetCurrentProcess(),reinterpret_cast<PROCESS_MEMORY_COUNTERS*>(&mem),sizeof(mem)))return 0;
    mib[0]=double(mem.WorkingSetSize)/1048576.;
    mib[1]=double(mem.PrivateUsage)/1048576.;
    return 1;
}

struct Location { int screen; HWND hwnd; };
static BOOL CALLBACK visible(HWND h, LPARAM param) {
    if (!IsWindowVisible(h)||IsIconic(h)||GetWindow(h,GW_OWNER)||
        (GetWindowLongPtrW(h,GWL_EXSTYLE)&WS_EX_TOOLWINDOW))return TRUE;
    RECT r{}; DWORD cloaked=0;
    if(!GetWindowRect(h,&r)||r.right-r.left<100||r.bottom-r.top<72||
        (SUCCEEDED(DwmGetWindowAttribute(h,DWMWA_CLOAKED,&cloaked,sizeof(cloaked)))&&cloaked))return TRUE;
    MONITORINFO info{sizeof(info)};
    auto& m=*reinterpret_cast<Location*>(param);
    if(!GetMonitorInfoW(MonitorFromWindow(h,MONITOR_DEFAULTTONULL),&info)||
       ((info.dwFlags&MONITORINFOF_PRIMARY)?0:1)!=m.screen)return TRUE;
    m.hwnd=h;return FALSE;
}
// No document titles, URLs, input hooks or executable paths in the index.
extern "C" void app_label(int screen, char* label, wchar_t* file) {
    Location loc{screen,nullptr};
    EnumWindows(visible,reinterpret_cast<LPARAM>(&loc));
    DWORD id=0,n=1024;
    if(!loc.hwnd||!GetWindowThreadProcessId(loc.hwnd,&id))return;
    HANDLE process=OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION,FALSE,id);
    if(!process)return;
    bool ok=QueryFullProcessImageNameW(process,0,file,&n)!=0;CloseHandle(process);
    if(!ok){file[0]=0;return;}
    auto start=wcsrchr(file,L'\\'); if(!start)return;
    std::wstring name=start+1;
    if(auto dot=name.rfind(L'.');dot!=name.npos)name.resize(dot);
    WideCharToMultiByte(CP_UTF8,0,name.c_str(),-1,label,512,nullptr,nullptr);
}
extern "C" int app_icon(const wchar_t* file, BYTE* out){
    if(!file[0]||file[0]==L'\\'||GetDriveTypeW(std::wstring(file,3).c_str())!=DRIVE_FIXED)return 0;
    SHFILEINFOW info{};
    if(!SHGetFileInfoW(file,0,&info,sizeof(info),SHGFI_ICON|SHGFI_LARGEICON))return 0;
    HDC dc=CreateCompatibleDC(nullptr);BITMAPINFO bi{};
    auto& h=bi.bmiHeader;
    h.biSize=sizeof(h);h.biWidth=32;h.biHeight=-32;h.biPlanes=1;h.biBitCount=32;
    void* p=nullptr;
    HBITMAP bmp=CreateDIBSection(dc,&bi,DIB_RGB_COLORS,&p,nullptr,0);
    int ok=0;
    if(bmp&&p){
        auto prev=SelectObject(dc,bmp);memset(p,255,4096);
        ok=DrawIconEx(dc,0,0,info.hIcon,32,32,0,nullptr,DI_NORMAL);
        GdiFlush();memcpy(out,p,4096);SelectObject(dc,prev);
    }
    DeleteObject(bmp);DeleteDC(dc);DestroyIcon(info.hIcon);return ok;
}

// Optional whole-system battery discharge, never a process power estimate.
#include <powrprof.h>
extern "C" double battery_watts() {
    SYSTEM_BATTERY_STATE state{};
    if(CallNtPowerInformation(SystemBatteryState,nullptr,0,&state,sizeof(state))!=0 ||
        !state.BatteryPresent||!state.Discharging||state.AcOnLine)return -1.;
    LONG rate=static_cast<LONG>(state.Rate);
    return rate<0&&rate!=LONG_MIN?-double(rate)/1000.:-1.;
}
