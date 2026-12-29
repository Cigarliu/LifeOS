// Shared by the E/F/G lab and the desktop client. One consumer drains both WGC pools and owns all D3D calls.
// Notifications wake that consumer, never exposing a frame to another thread.
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include "lab.h"
#include "border.h"
#include "duplication_policy.h"
#include <windows.h>
#include <dwmapi.h>
#include <d3d11_4.h>
#include <dxgi1_2.h>
#include <windows.graphics.capture.interop.h>
#include <windows.graphics.directx.direct3d11.interop.h>
#include <winrt/Windows.Foundation.h>
#include <winrt/Windows.Foundation.Collections.h>
#include <winrt/Windows.Foundation.Metadata.h>
#include <winrt/Windows.Graphics.h>
#include <winrt/Windows.Graphics.Capture.h>
#include <winrt/Windows.Graphics.DirectX.h>
#include <winrt/Windows.Graphics.DirectX.Direct3D11.h>
#include <algorithm>
#include <atomic>
#include <chrono>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <cwchar>
#include <memory>
#include <stdexcept>
#include <vector>

namespace {
namespace wgc = winrt::Windows::Graphics::Capture;
namespace dx = winrt::Windows::Graphics::DirectX;
using winrt::check_hresult;
using winrt::com_ptr;
using Clock = std::chrono::steady_clock;
constexpr int tile = 32, slots = 5;
constexpr auto mode = wgc::GraphicsCaptureDirtyRegionMode::ReportOnly;
thread_local const char* step = "Desktop";
thread_local int screen_id = 0;

void require(bool valid, const char* reason) {
    if (!valid) throw std::runtime_error(reason);
}

void error(char* out, int cap) noexcept {
    if (!out || cap < 1) return;
    char detail[320]{};
    try { throw; }
    catch (const winrt::hresult_error& e) {
        std::snprintf(detail,sizeof(detail),"Windows error 0x%08X",unsigned(e.code().value));
    }
    catch (const std::exception& e) { std::snprintf(detail,sizeof(detail),"%s",e.what()); }
    catch (...) { std::snprintf(detail,sizeof(detail),"Unexpected native error"); }
    std::snprintf(out,cap,"%s%s / %s",screen_id==1 ? "Primary / " :
                  screen_id==2 ? "Secondary / " : "",step,detail);
}

// A different input desktop (e.g. a lock screen) invalidates this run.
// Never switch desktops, retry elevated, or capture protected surfaces.
void active_desktop() {
    step = "OpenInputDesktop";
    auto input = OpenInputDesktop(0,FALSE,DESKTOP_READOBJECTS);
    require(input!=nullptr,"Desktop unavailable or locked");
    wchar_t name[256]{};
    DWORD size = 0;
    const BOOL ok = GetUserObjectInformationW(input,UOI_NAME,name,sizeof(name),&size);
    CloseDesktop(input);
    require(ok && _wcsicmp(name,L"Default")==0,"Desktop unavailable or locked");
}

struct Monitor {
    HMONITOR handle{};
    MONITORINFOEXW info{};
    int width() const { return info.rcMonitor.right-info.rcMonitor.left; }
    int height() const { return info.rcMonitor.bottom-info.rcMonitor.top; }
    bool primary() const { return (info.dwFlags & MONITORINFOF_PRIMARY)!=0; }
};

struct Topology {
    int count = 0;
    Monitor displays[2];
    static BOOL CALLBACK each(HMONITOR m,HDC,LPRECT,LPARAM raw) noexcept {
        auto& t = *reinterpret_cast<Topology*>(raw);
        MONITORINFOEXW info{};
        info.cbSize = sizeof(info);
        if (!GetMonitorInfoW(m,&info)) return FALSE;
        if (t.count < 2) t.displays[t.count] = {m,info};
        ++t.count;
        return TRUE;
    }
    void scan(int wanted) {
        step = "EnumDisplayMonitors";
        require(EnumDisplayMonitors(nullptr,nullptr,each,reinterpret_cast<LPARAM>(this)),
                "Monitor enumeration failed");
        require(count==wanted, wanted==1 ? "CI needs one active monitor" :
                "Exactly two active extended monitors required");
        if (!displays[0].primary() && count==2) std::swap(displays[0],displays[1]);
        require(displays[0].primary(),"Primary display unavailable");
        if (count==2) {
            RECT intersection{};
            const auto& a = displays[0];
            const auto& b = displays[1];
            require(!b.primary() && a.handle!=b.handle &&
                    _wcsicmp(a.info.szDevice,b.info.szDevice)!=0 &&
                    !IntersectRect(&intersection,&a.info.rcMonitor,&b.info.rcMonitor),
                    "Extended displays must have separate desktop areas");
        }
    }
    void verify() const {
        Topology current;
        current.scan(count);
        for (int i=0;i<count;++i) {
            const auto& a = displays[i];
            const auto& b = current.displays[i];
            require(a.handle==b.handle && EqualRect(&a.info.rcMonitor,&b.info.rcMonitor) &&
                    !_wcsicmp(a.info.szDevice,b.info.szDevice),"Display configuration changed");
        }
    }
};

struct Wake {
    HANDLE event = CreateEventW(nullptr,FALSE,FALSE,nullptr);
    std::atomic<bool> closed{false};
    ~Wake() { if (event) CloseHandle(event); }
};

// These guards outlive sessions, pools, and projected D3D objects. Platform
// owns the MTA and calls RoUninitialize only after desk_close.
struct Guards {
    DPI_AWARENESS_CONTEXT dpi = nullptr;
    com_ptr<ID3D11Multithread> threads;
    com_ptr<IDXGIDevice2> queue;
    ~Guards() {
        // Sessions and frame pools have already been released. Retain the
        // multithread-protected device and apartment until the compositor and
        // immediate queue have processed the release of the last frame.
        if (queue) {
            DwmFlush();
            HANDLE drained = CreateEventW(nullptr, FALSE, FALSE, nullptr);
            if (drained) {
                if (SUCCEEDED(queue->EnqueueSetEvent(drained))) WaitForSingleObject(drained,2000);
                CloseHandle(drained);
            }
            DwmFlush();
        }
        if (dpi) SetThreadDpiAwarenessContext(dpi);
        winrt::clear_factory_cache();
    }
};

using Metrics=lifeos::Metrics;
#include "duplication.h"

struct Stream {
    Metrics metrics;
    bool paced=false;
    int width=0,height=0,columns=0;
    int frames=0,rectangles=0,full=0,uncertain=0;
    int max_pause_ms=60;
    int64_t last_time=0;
    std::vector<unsigned char> mask;
    wgc::GraphicsCaptureItem item{nullptr};
    wgc::Direct3D11CaptureFramePool pool{nullptr};
    wgc::GraphicsCaptureSession session{nullptr};
    wgc::Direct3D11CaptureFrame latest{nullptr};
    winrt::event_token arrival{},closed{};
    bool subscribed=false,observing=false;

    ~Stream() {
        try { if (subscribed) pool.FrameArrived(arrival); } catch (...) {}
        try { if (observing) item.Closed(closed); } catch (...) {}
        try { if (latest) latest.Close(); } catch (...) {}
        try { if (session) session.Close(); } catch (...) {}
        try { if (pool) pool.Close(); } catch (...) {}
    }

    void open(const Monitor& display,const dx::Direct3D11::IDirect3DDevice& device,
              const std::shared_ptr<Wake>& wake) {
        step = "GraphicsCaptureItem.GetActivationFactory";
        auto factory = winrt::get_activation_factory<wgc::GraphicsCaptureItem,IGraphicsCaptureItemInterop>();
        step = "IGraphicsCaptureItemInterop.CreateForMonitor";
        check_hresult(factory->CreateForMonitor(display.handle,winrt::guid_of<wgc::GraphicsCaptureItem>(),
                                                winrt::put_abi(item)));
        step = "GraphicsCaptureItem.Size";
        auto size = item.Size();
        width = size.Width;
        height = size.Height;
        require(width>0 && height>0 && width<=8192 && height<=8192 &&
                width==display.width() && height==display.height(),"Unexpected desktop dimensions");
        columns = (width+tile-1)/tile;
        mask.resize(size_t(columns)*((height+tile-1)/tile));
        DEVMODEW settings{};
        settings.dmSize = sizeof(settings);
        if (EnumDisplaySettingsW(display.info.szDevice,ENUM_CURRENT_SETTINGS,&settings) &&
            settings.dmDisplayFrequency>=24 && settings.dmDisplayFrequency<=1000)
            max_pause_ms = (slots-1)*1000/int(settings.dmDisplayFrequency);
        step = "GraphicsCaptureItem.Closed";
        closed = item.Closed([wake](auto const&,auto const&) noexcept {
            wake->closed.store(true);
            SetEvent(wake->event);
        });
        observing = true;
        step = "Direct3D11CaptureFramePool.CreateFreeThreaded";
        pool = wgc::Direct3D11CaptureFramePool::CreateFreeThreaded(
            device,dx::DirectXPixelFormat::B8G8R8A8UIntNormalized,slots,size);
        step = "Direct3D11CaptureFramePool.FrameArrived";
        arrival = pool.FrameArrived([wake](auto const&,auto const&) noexcept { SetEvent(wake->event); });
        subscribed = true;
        step = "CreateCaptureSession";
        session = pool.CreateCaptureSession(item);
        step = "GraphicsCaptureSession.IsCursorCaptureEnabled";
        session.IsCursorCaptureEnabled(false);
        require(!session.IsCursorCaptureEnabled(),"Cursor capture could not be disabled");
        if(paced){
            step="WGC / MinUpdateInterval";
            // Keep the latest frame reasonably fresh despite a 2s archive cadence.
            session.MinUpdateInterval(std::chrono::milliseconds(500));
            metrics.interval=session.MinUpdateInterval().count()/10;
            require(metrics.interval>0,"WGC rejected the update interval");
        }
        // Configure the border for BOTH sessions immediately before StartCapture.
        step = "GraphicsCaptureSession.DirtyRegionMode";
        auto ext = session.as<wgc::IGraphicsCaptureSession4>();
        if (ext.DirtyRegionMode()!=mode) ext.DirtyRegionMode(mode);
        require(ext.DirtyRegionMode()==mode,"WGC ReportOnly unavailable");
    }

    void drain(Clock::duration pause) {
        // The consumer owns one pool slot until a newer image replaces it.
        // Idle waits are not treated as frame loss. A backed-up queue or a
        // long pause outside the wait makes the damage union untrustworthy.
        for (int n=0;n<2*slots;++n) {
            step = "Direct3D11CaptureFramePool.TryGetNextFrame";
            auto frame = pool.TryGetNextFrame();
            if (!frame) break;
            step = "Direct3D11CaptureFrame.ContentSize";
            auto size = frame.ContentSize();
            require(size.Width==width && size.Height==height,"Display size changed");
            step = "Direct3D11CaptureFrame.DirtyRegionMode";
            auto ext = frame.as<wgc::IDirect3D11CaptureFrame2>();
            require(ext.DirtyRegionMode()==mode,"WGC stopped delivering ReportOnly surfaces");
            step = "Direct3D11CaptureFrame.SystemRelativeTime";
            const auto time = frame.SystemRelativeTime().count();
            bool unsafe_area = latest && ((n==0 && pause>std::chrono::milliseconds(max_pause_ms)) ||
                                          n>=slots-2 || time<=last_time);
            last_time = time;
            step = "Direct3D11CaptureFrame.DirtyRegions";
            auto regions = ext.DirtyRegions();
            if (!regions || regions.Size()==0 || regions.Size()>4096) {
                unsafe_area = true;
            } else {
                for (const auto& r : regions) {
                    if (r.Width<=0 || r.Height<=0 || r.X<0 || r.Y<0 ||
                        int64_t(r.X)+r.Width>width || int64_t(r.Y)+r.Height>height) {
                        unsafe_area = true;
                        continue;
                    }
                    ++rectangles;++metrics.rects;
                    if (r.Width==width && r.Height==height) ++full;
                    int left=r.X/tile, right=(r.X+r.Width-1)/tile;
                    for (int y=r.Y/tile;y<=(r.Y+r.Height-1)/tile;++y)
                        std::fill_n(mask.data()+y*columns+left,right-left+1,1);
                }
            }
            if (unsafe_area) ++uncertain;
            if (unsafe_area || !latest) std::fill(mask.begin(),mask.end(),1);
            ++frames;++metrics.frames;
            step = "Direct3D11CaptureFrame.Close";
            if (latest) latest.Close();
            latest = std::move(frame);
        }
    }

    int snapshot(ID3D11DeviceContext* ctx,ID3D11Texture2D* target,unsigned char* tiles,
                 int len,int* counts) {
        step = "Snapshot arguments";
        require(target && tiles && counts && len>=int(mask.size()),"Missing texture or short tile array");
        if (!latest) return 0;
        metrics.age=0;
        if(paced&&!frames){
            std::memset(tiles,0,mask.size());std::fill_n(counts,5,0);
            return 1;
        }
        if(frames)metrics.timestamp(last_time/10000000.);
        step = "Direct3D11CaptureFrame.Surface";
        auto access = latest.Surface().as<::Windows::Graphics::DirectX::Direct3D11::IDirect3DDxgiInterfaceAccess>();
        com_ptr<ID3D11Texture2D> image;
        step = "Surface.GetInterface(ID3D11Texture2D)";
        check_hresult(access->GetInterface(__uuidof(ID3D11Texture2D),image.put_void()));
        step = "Snapshot texture validation";
        for (auto* texture : {image.get(),target}) {
            D3D11_TEXTURE2D_DESC desc{};
            texture->GetDesc(&desc);
            require(desc.Width==UINT(width) && desc.Height==UINT(height) &&
                    desc.Format==DXGI_FORMAT_B8G8R8A8_UNORM && desc.MipLevels==1 &&
                    desc.ArraySize==1 && desc.SampleDesc.Count==1,"Incompatible BGRA texture");
        }
        step = "D3D11.CopyResource";
        ctx->CopyResource(target,image.get());++metrics.copies;
        std::memcpy(tiles,mask.data(),mask.size());
        counts[0] = frames;
        counts[1] = rectangles;
        counts[2] = full;
        counts[3] = uncertain;
        counts[4] = int(std::count(mask.begin(),mask.end(),1));
        std::fill(mask.begin(),mask.end(),0);
        frames = rectangles = full = uncertain = 0;
        return 1;
    }
};

struct Desktop {
    Guards guards;
    Topology topology;
    std::shared_ptr<Wake> wake = std::make_shared<Wake>();
    com_ptr<ID3D11Device> d;
    com_ptr<ID3D11DeviceContext> ctx;
    dx::Direct3D11::IDirect3DDevice device{nullptr};
    Stream streams[2];
    lifeos::DdaSession duplicate[2];
    int backend=1;
    uint64_t signals=0,timers=0;
    Clock::time_point last_check{},last_pump{};

    void open(void* raw,int ci,int* dims,bool borderless=false,int* states=nullptr,int path=1,void* second=nullptr) {
        step = "Desktop initialization";
        require(raw && dims && (ci==0 || ci==1) && wake->event,"Invalid device, output or wake event");
        guards.dpi = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        require(guards.dpi!=nullptr,"Cannot enable per-monitor DPI awareness");
        active_desktop();
        topology.scan(ci ? 1 : 2);
        backend=path;
        d.copy_from(static_cast<ID3D11Device*>(raw));
        if(backend==3){
            for(int i=0;i<topology.count;i++){
                screen_id=i+1;
                auto* owner=i&&second?static_cast<ID3D11Device*>(second):d.get();
                const auto& monitor=topology.displays[i];
                duplicate[i].bind(duplicate_output(owner,monitor),owner,monitor.width(),monitor.height(),
                                  dims+2*i,streams[i].metrics,step);
            }
            return;
        }
        step = "ApiInformation.IsPropertyPresent(DirtyRegionMode)";
        using winrt::Windows::Foundation::Metadata::ApiInformation;
        require(ApiInformation::IsPropertyPresent(L"Windows.Graphics.Capture.GraphicsCaptureSession",
                                                   L"DirtyRegionMode"),
                "WGC Dirty Regions require Windows build 26100 or newer");
        step = "GraphicsCaptureSession.IsSupported";
        require(wgc::GraphicsCaptureSession::IsSupported(),"WGC unavailable");
        d->GetImmediateContext(ctx.put());
        step = "ID3D11Multithread.QueryInterface";
        guards.threads = ctx.as<ID3D11Multithread>();
        guards.threads->SetMultithreadProtected(TRUE);
        guards.queue = d.as<IDXGIDevice2>();
        step = "IDXGIDevice.QueryInterface";
        auto dxgi = d.as<IDXGIDevice>();
        com_ptr<::IInspectable> wrapped;
        step = "CreateDirect3D11DeviceFromDXGIDevice";
        check_hresult(CreateDirect3D11DeviceFromDXGIDevice(dxgi.get(),wrapped.put()));
        step = "IDirect3DDevice.QueryInterface";
        device = wrapped.as<dx::Direct3D11::IDirect3DDevice>();
        for (int i=0;i<topology.count;++i) {
            screen_id = i+1;
            streams[i].paced=backend==2;
            streams[i].open(topology.displays[i],device,wake);
            dims[2*i] = streams[i].width;
            dims[2*i+1] = streams[i].height;
        }
        lifeos::start_sessions(streams,topology.count,borderless,states,[&](int i) {
            screen_id = i+1;
            step = "GraphicsCaptureSession.StartCapture";
            streams[i].session.StartCapture();
        });
        last_check = last_pump = Clock::now();
    }

    void check(bool force=false) {
        screen_id = 0;
        step = "Monitor session";
        require(!wake->closed.load(),"Captured display closed");
        if (force || Clock::now()-last_check>std::chrono::milliseconds(250)) {
            active_desktop();
            topology.verify();
            step = "D3D11.GetDeviceRemovedReason";
            check_hresult(d->GetDeviceRemovedReason());
            last_check = Clock::now();
        }
    }

    void pump(int wait_ms) {
        screen_id = 0;
        step = "FrameArrived wait";
        const auto pause = Clock::now()-last_pump;
        DWORD status = WaitForSingleObject(wake->event,DWORD(std::clamp(wait_ms,0,250)));
        require(status==WAIT_OBJECT_0 || status==WAIT_TIMEOUT,"Frame wait failed");
        if(wait_ms>0){if(status==WAIT_OBJECT_0)++signals;else ++timers;}
        check();
        for (int i=0;i<topology.count;++i) {
            screen_id = i+1;
            streams[i].drain(pause);
        }
        last_pump = Clock::now();
    }
};
} // namespace

extern "C" void* desk_open_with_access(void* dev,int ciSingle,int* dims,int granted,int* states,char* err,int cap) {
    screen_id = 0;
    step = "Desktop allocation";
    try {
        auto p = std::make_unique<Desktop>();
        p->open(dev,ciSingle,dims,granted==1,states);
        return p.release();
    } catch (...) { error(err,cap); return nullptr; }
}

extern "C" void* capture_open(void* dev,void* second,int single,int path,int* dims,int granted,int* states,char* err,int cap){
    screen_id=0;step="Capture initialization";
    try {
        auto p=std::make_unique<Desktop>();
        p->open(dev,single,dims,granted==1,states,path,second);
        return p.release();
    } catch (...) {error(err,cap);return nullptr;}
}
extern "C" void capture_waits(void* h,uint64_t* out){
    auto& p=*static_cast<Desktop*>(h);
    out[0]=p.signals;out[1]=p.timers;
}
extern "C" void capture_metrics(void* h,int i,uint64_t* out){
    auto& p=*static_cast<Desktop*>(h);
    if(i>=0&&i<p.topology.count)std::memcpy(out,&p.streams[i].metrics,sizeof(Metrics));
}
extern "C" unsigned duplicate_damage(void* h,int i){
    auto* p=static_cast<Desktop*>(h);
    if(!p||p->backend!=3||i<0||i>=p->topology.count)return 0;
    return p->duplicate[i].damage();
}
extern "C" int duplicate_take(void* h,int i,void* tex,char* err,int cap){
    screen_id=i+1;
    try {
        auto& p=*static_cast<Desktop*>(h);
        require(p.backend==3&&i>=0&&i<p.topology.count,"Invalid DDA lane");
        p.check(true);screen_id=i+1;
        return p.duplicate[i].take(static_cast<ID3D11Texture2D*>(tex),p.streams[i].metrics,step);
    }catch(...){error(err,cap);return -1;}
}

// Preserve the original lab ABI. The lab never requests borderless capture.
extern "C" void* desk_open(void* dev,int ciSingle,int* dims,char* err,int cap) {
    return desk_open_with_access(dev,ciSingle,dims,0,nullptr,err,cap);
}

extern "C" int desk_pump(void* h,int waitMs,char* err,int cap) {
    step = "Desktop pump";
    try {
        require(h!=nullptr,"Missing capture context");
        static_cast<Desktop*>(h)->pump(waitMs);
        return 1;
    } catch (...) { error(err,cap); return -1; }
}

extern "C" int desk_ready(void* h) {
    if (!h) return 0;
    const auto& p = *static_cast<Desktop*>(h);
    if (p.wake->closed.load()) return 0;
    for (int i=0;i<p.topology.count;++i) if (!p.streams[i].latest) return 0;
    return 1;
}

extern "C" int desk_take(void* h,int screen,void* destTex,unsigned char* mask,int maskLen,
                          int* counts,char* err,int cap) {
    screen_id = 0;
    step = "Desktop snapshot";
    try {
        require(h!=nullptr,"Missing capture context");
        auto& p = *static_cast<Desktop*>(h);
        require(screen>=0 && screen<p.topology.count,"Invalid monitor index");
        p.check(true);
        screen_id = screen+1;
        return p.streams[screen].snapshot(p.ctx.get(),static_cast<ID3D11Texture2D*>(destTex),
                                          mask,maskLen,counts);
    } catch (...) { error(err,cap); return -1; }
}

extern "C" void desk_close(void* h) { delete static_cast<Desktop*>(h); }
