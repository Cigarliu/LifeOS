// Windows capture is strictly limited to this process's synthetic DIB window.
// Only per-interval damage decisions leave this module. The encoder comparison
// consumes the authored images and runs after all capture work has finished.
#ifndef NOMINMAX
#define NOMINMAX
#endif
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include "lab.h"
#include <windows.h>
#include <roapi.h>
#include <dwmapi.h>
#include <d3d11_4.h>
#include <d3dcompiler.h>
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
#include <chrono>
#include <cstdio>
#include <cstring>
#include <cwchar>
#include <memory>
#include <stdexcept>
#include <vector>

namespace {
using winrt::com_ptr;
using winrt::check_hresult;
namespace cap = winrt::Windows::Graphics::Capture;
namespace dx = winrt::Windows::Graphics::DirectX;
using Clock = std::chrono::steady_clock;
using namespace std::chrono_literals;

void require(bool ok, const char* why) {
    if (!ok) throw std::runtime_error(why);
}

void reason(char* out, int n) noexcept {
    if (!out || n <= 0) return;
    try { throw; }
    catch (const winrt::hresult_error& e) {
        std::snprintf(out, n, "Windows error 0x%08X", static_cast<unsigned>(e.code().value));
    } catch (const std::exception& e) {
        std::snprintf(out, n, "%s", e.what());
    } catch (...) {
        std::snprintf(out, n, "Unexpected native error");
    }
}

// Only used by the WGC calls on the synchronous worker thread. All names
// are literals; keep WinRT errors distinct from missing damage on a valid frame.
thread_local const char* stage = "WGC";
void wgc_error(char* out, int n) noexcept {
    if (!out || n<1) return;
    char detail[384]{};
    reason(detail,sizeof(detail));
    std::snprintf(out,n,"%s / %s",stage,detail);
}

void check_size(void* device, int w, int h) {
    require(device && w > 0 && h > 0 && w <= 8192 && h <= 8192,
            "Invalid device or capture size");
}

D3D11_TEXTURE2D_DESC bgra(int w, int h) {
    D3D11_TEXTURE2D_DESC d{};
    d.Width = w; d.Height = h; d.MipLevels = 1; d.ArraySize = 1;
    d.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
    d.SampleDesc.Count = 1;
    return d;
}

void validate(ID3D11Texture2D* frame, int w, int h) {
    D3D11_TEXTURE2D_DESC d{};
    frame->GetDesc(&d);
    require(d.Width == UINT(w) && d.Height == UINT(h) &&
            d.MipLevels == 1 && d.ArraySize == 1 &&
            d.Format == DXGI_FORMAT_B8G8R8A8_UNORM && d.SampleDesc.Count == 1,
            "Unexpected BGRA texture size or format");
}

// Keep a busy device from turning a single bad sample into an indefinite wait.
D3D11_MAPPED_SUBRESOURCE read_map(ID3D11DeviceContext* c, ID3D11Resource* resource) {
    D3D11_MAPPED_SUBRESOURCE m{};
    const auto deadline = Clock::now() + 2s;
    auto hr = c->Map(resource, 0, D3D11_MAP_READ, D3D11_MAP_FLAG_DO_NOT_WAIT, &m);
    if (hr == DXGI_ERROR_WAS_STILL_DRAWING) {
        c->Flush();
        unsigned attempt = 0;
        do {
            require(Clock::now() < deadline, "D3D11 readback timeout");
            if (++attempt > 512) Sleep(1);
            else SwitchToThread();
            hr = c->Map(resource, 0, D3D11_MAP_READ, D3D11_MAP_FLAG_DO_NOT_WAIT, &m);
        } while (hr == DXGI_ERROR_WAS_STILL_DRAWING);
    }
    check_hresult(hr);
    return m;
}

// No tile hashes: a one-level single-channel edit in any pixel must survive.
// One word, and no image data, is transferred back to the CPU for the decision.
const char cs[] = R"(
Texture2D<float4> currentFrame : register(t0);
Texture2D<float4> lastKept : register(t1);
RWStructuredBuffer<uint> changed : register(u0);
groupshared uint tile;
[numthreads(16,16,1)]
void main(uint3 p : SV_DispatchThreadID, uint lane : SV_GroupIndex) {
    if (lane == 0) tile = 0;
    GroupMemoryBarrierWithGroupSync();
    uint w, h;
    currentFrame.GetDimensions(w,h);
    if (p.x < w && p.y < h) {
        if (any(currentFrame.Load(int3(p.xy,0)).rgb != lastKept.Load(int3(p.xy,0)).rgb))
            InterlockedOr(tile, 1u);
    }
    GroupMemoryBarrierWithGroupSync();
    if (lane == 0 && tile != 0) InterlockedOr(changed[0], 1u);
})";

struct Diff {
    int w, h;
    bool initialized = false;
    com_ptr<ID3D11Device> d;
    com_ptr<ID3D11DeviceContext> c;
    com_ptr<ID3D11Texture2D> last, input;
    com_ptr<ID3D11ShaderResourceView> a, b;
    com_ptr<ID3D11ComputeShader> shader;
    com_ptr<ID3D11Buffer> counter, stage;
    com_ptr<ID3D11UnorderedAccessView> uav;

    Diff(void* device, int width, int height) : w(width), h(height) {
        check_size(device, w, h);
        d.copy_from(static_cast<ID3D11Device*>(device));
        d->GetImmediateContext(c.put());
        static const auto code = [] {
            com_ptr<ID3DBlob> bytes;
            check_hresult(D3DCompile(cs, sizeof(cs)-1, nullptr, nullptr, nullptr,
                         "main", "cs_5_0", D3DCOMPILE_OPTIMIZATION_LEVEL3, 0, bytes.put(), nullptr));
            return bytes;
        }();
        check_hresult(d->CreateComputeShader(code->GetBufferPointer(), code->GetBufferSize(),
                                             nullptr, shader.put()));
        auto t = bgra(w,h);
        t.BindFlags = D3D11_BIND_SHADER_RESOURCE;
        check_hresult(d->CreateTexture2D(&t, nullptr, last.put()));
        check_hresult(d->CreateShaderResourceView(last.get(), nullptr, b.put()));
        D3D11_BUFFER_DESC desc{};
        desc.ByteWidth = sizeof(UINT);
        desc.StructureByteStride = sizeof(UINT);
        desc.MiscFlags = D3D11_RESOURCE_MISC_BUFFER_STRUCTURED;
        desc.BindFlags = D3D11_BIND_UNORDERED_ACCESS;
        check_hresult(d->CreateBuffer(&desc, nullptr, counter.put()));
        D3D11_UNORDERED_ACCESS_VIEW_DESC view{};
        view.ViewDimension = D3D11_UAV_DIMENSION_BUFFER;
        view.Buffer.NumElements = 1;
        check_hresult(d->CreateUnorderedAccessView(counter.get(), &view, uav.put()));
        desc = {};
        desc.ByteWidth = sizeof(UINT);
        desc.Usage = D3D11_USAGE_STAGING;
        desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
        check_hresult(d->CreateBuffer(&desc, nullptr, stage.put()));
    }

    int test(ID3D11Texture2D* texture) {
        require(texture != nullptr, "Missing GPU comparison frame");
        if (texture != input.get()) {
            validate(texture,w,h);
            com_ptr<ID3D11ShaderResourceView> view;
            check_hresult(d->CreateShaderResourceView(texture, nullptr, view.put()));
            a = std::move(view);
            input.copy_from(texture);
        }
        if (initialized) {
            UINT zero[4]{};
            auto u = uav.get();
            ID3D11ShaderResourceView* views[]{a.get(), b.get()};
            c->ClearUnorderedAccessViewUint(u, zero);
            c->CSSetShaderResources(0, 2, views);
            c->CSSetUnorderedAccessViews(0, 1, &u, nullptr);
            c->CSSetShader(shader.get(), nullptr, 0);
            c->Dispatch((w+15)/16, (h+15)/16, 1);
            u = nullptr;
            views[0] = views[1] = nullptr;
            c->CSSetShaderResources(0, 2, views);
            c->CSSetUnorderedAccessViews(0, 1, &u, nullptr);
            c->CSSetShader(nullptr, nullptr, 0);
            c->CopyResource(stage.get(),counter.get());
            const auto m = read_map(c.get(),stage.get());
            const UINT value = *static_cast<const UINT*>(m.pData);
            c->Unmap(stage.get(),0);
            if (!value) return 0;
        }
        c->CopyResource(last.get(),texture);
        initialized = true;
        return 1;
    }
};

struct Apartment {
    HRESULT hr = RoInitialize(RO_INIT_MULTITHREADED);
    ~Apartment() {
        // The single capture worker owns all projected objects. Do not leave
        // cached factories alive after its COM apartment is torn down.
        if (SUCCEEDED(hr)) {
            winrt::clear_factory_cache();
            RoUninitialize();
        }
    }
};

struct ProbeWindow {
    HWND hwnd = nullptr;
    DPI_AWARENESS_CONTEXT dpi = nullptr;
    BITMAPINFO bitmap{};
    std::vector<unsigned char> pixels;
    bool painted = false;
    bool closed = false;
    int w = 0, h = 0;

    ~ProbeWindow() {
        if (hwnd) DestroyWindow(hwnd);
        if (dpi) SetThreadDpiAwarenessContext(dpi);
    }

    static LRESULT CALLBACK proc(HWND window, UINT msg, WPARAM wp, LPARAM lp) noexcept {
        auto* self = reinterpret_cast<ProbeWindow*>(GetWindowLongPtrW(window,GWLP_USERDATA));
        if (msg == WM_NCCREATE) {
            self = static_cast<ProbeWindow*>(reinterpret_cast<CREATESTRUCTW*>(lp)->lpCreateParams);
            SetWindowLongPtrW(window,GWLP_USERDATA,reinterpret_cast<LONG_PTR>(self));
        }
        if (self) {
            if (msg == WM_MOUSEACTIVATE) return MA_NOACTIVATE;
            if (msg == WM_CLOSE) { self->closed = true; return 0; }
            if (msg == WM_ERASEBKGND) return 1;
            if (msg == WM_PAINT) {
                PAINTSTRUCT ps{};
                HDC dc = BeginPaint(window, &ps);
                if (dc) {
                    int n = SetDIBitsToDevice(dc,0,0,self->w,self->h,0,0,0,self->h,
                                            self->pixels.data(),&self->bitmap,DIB_RGB_COLORS);
                    self->painted = n > 0;
                }
                EndPaint(window,&ps);
                return 0;
            }
        }
        return DefWindowProcW(window,msg,wp,lp);
    }

    void open(int width, int height, int variant) {
        w = width; h = height;
        dpi = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        int sw = GetSystemMetrics(SM_CXSCREEN), sh = GetSystemMetrics(SM_CYSCREEN);
        // The virtual console on some CI hosts is narrower than 1280.
        // The HWND still has the authored size. Verify the entire surface,
        // including the offscreen part, or explicitly fail this prepass.
        require(sw>0 && sh>0, "No primary display");
        WNDCLASSW wc{};
        wc.hInstance = GetModuleHandleW(nullptr);
        wc.lpfnWndProc = proc;
        wc.lpszClassName = L"LifeOS_Bench_WGC_OwnDIB";
        if (!RegisterClassW(&wc)) {
            WNDCLASSW found{};
            require(GetLastError() == ERROR_CLASS_ALREADY_EXISTS &&
                    GetClassInfoW(wc.hInstance,wc.lpszClassName,&found) && found.lpfnWndProc == proc,
                    "Test window class unavailable");
        }
        auto& bi = bitmap.bmiHeader;
        bi.biSize = sizeof(bi); bi.biWidth = w; bi.biHeight = -h; bi.biPlanes = 1;
        bi.biBitCount = 32; bi.biCompression = BI_RGB;
        pixels.resize(size_t(w) * h * 4);
        // 0 = 0.2.0. Change one property per trial, then prefer the ordinary
        // borderless top-level HWND for the 720p pass. Never select a monitor.
        const DWORD ex = variant<2 ? WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW :
                         variant==2 ? WS_EX_NOACTIVATE : 0;
        stage = "CreateWindowExW";
        hwnd = CreateWindowExW(ex, wc.lpszClassName,
               L"LifeOS - synthetic capture calibration", WS_POPUP, std::max(0,(sw-w)/2), std::max(0,(sh-h)/2),
               w,h,nullptr,nullptr,wc.hInstance,this);
        require(hwnd != nullptr, "Cannot open own test window");
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        UpdateWindow(hwnd);
        if (variant!=0) {
            stage = "ShowWindow / message pump";
            pump();
            stage = "DwmFlush";
            check_hresult(DwmFlush());
            pump();
        }
    }

    void pump() {
        MSG msg{};
        while (PeekMessageW(&msg, hwnd, 0, 0, PM_REMOVE)) {
            if (msg.message == WM_QUIT) { PostQuitMessage(int(msg.wParam)); closed = true; break; }
            DispatchMessageW(&msg);
        }
        require(!closed && IsWindowVisible(hwnd), "Synthetic window closed or hidden");
    }

    // Use the smallest bounding rectangle containing every changed pixel.
    // Forced redraws of identical contents deliberately invalidate the full DIB.
    bool draw(const unsigned char* data, int stride, bool present, bool first) {
        require(data && stride >= 4*w && stride <= 4*16384, "Invalid synthetic image stride");
        require(!first || present, "First WGC sample must be presented");
        RECT bounds{w,h,0,0};
        for (int y = 0; y < h; ++y) {
            auto* src = data + size_t(y)*stride;
            auto* dst = pixels.data() + size_t(y)*w*4;
            if (first) { std::memcpy(dst,src,size_t(w)*4); continue; }
            for (int x = 0; x < w; ++x) {
                if (std::memcmp(src+x*4,dst+x*4,3) == 0) continue;
                bounds.left = std::min<LONG>(bounds.left,x);
                bounds.top = std::min<LONG>(bounds.top,y);
                bounds.right = std::max<LONG>(bounds.right,x+1);
                bounds.bottom = y+1;
            }
            if (present) std::memcpy(dst,src,size_t(w)*4);
        }
        bool change = first || bounds.right > 0;
        if (present) {
            painted = false;
            if (first || !change) bounds = {0,0,w,h};
            require(RedrawWindow(hwnd,&bounds,nullptr,RDW_INVALIDATE|RDW_UPDATENOW|RDW_NOERASE) &&
                    painted && GdiFlush(), "Synthetic redraw failed");
        } else {
            require(!change, "Authored image changed without presentation");
        }
        return change;
    }
};

struct Counters {
    int frames = 0, regions = 0, dirty = 0, ms = 0, partial = 0, full = 0;
};

struct Protection {
    com_ptr<ID3D11Multithread> guard;
    BOOL prior = FALSE;
    ~Protection() { if (guard) guard->SetMultithreadProtected(prior); }
};

struct Capture {
    Apartment apartment;
    ProbeWindow window;
    Protection sync;
    com_ptr<ID3D11DeviceContext> c;
    com_ptr<ID3D11Texture2D> staging;
    dx::Direct3D11::IDirect3DDevice device{nullptr};
    cap::GraphicsCaptureItem item{nullptr};
    cap::Direct3D11CaptureFramePool pool{nullptr};
    cap::GraphicsCaptureSession session{nullptr};
    bool first = true;
    int mismatch_x = -1, mismatch_y = -1, mismatches = 0, max_error = 0;

    ~Capture() {
        try { if (session) session.Close(); } catch (...) {}
        try { if (pool) pool.Close(); } catch (...) {}
    }

    void open(void* raw, int w, int h, int variant) {
        stage = "RoInitialize";
        require(variant>=0 && variant<=5,"Unknown probe variant");
        check_size(raw, w, h);
        if (apartment.hr != RPC_E_CHANGED_MODE) check_hresult(apartment.hr);
        using winrt::Windows::Foundation::Metadata::ApiInformation;
        stage = "ApiInformation.IsPropertyPresent(DirtyRegionMode)";
        require(ApiInformation::IsPropertyPresent(L"Windows.Graphics.Capture.GraphicsCaptureSession",
                                                   L"DirtyRegionMode"),
                "WGC Dirty Regions require Windows build 26100 or newer");
        stage = "GraphicsCaptureSession.IsSupported";
        require(cap::GraphicsCaptureSession::IsSupported(), "Windows Graphics Capture unavailable");
        com_ptr<ID3D11Device> d;
        d.copy_from(static_cast<ID3D11Device*>(raw));
        d->GetImmediateContext(c.put());
        stage = "ID3D11Multithread.QueryInterface";
        sync.guard = c.as<ID3D11Multithread>();
        sync.prior = sync.guard->SetMultithreadProtected(TRUE);
        auto t = bgra(w,h);
        t.Usage = D3D11_USAGE_STAGING;
        t.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
        stage = "D3D11.CreateTexture2D(staging)";
        check_hresult(d->CreateTexture2D(&t,nullptr,staging.put()));
        stage = "IDXGIDevice.QueryInterface";
        auto dxgi = d.as<IDXGIDevice>();
        com_ptr<::IInspectable> inspectable;
        stage = "CreateDirect3D11DeviceFromDXGIDevice";
        check_hresult(CreateDirect3D11DeviceFromDXGIDevice(dxgi.get(), inspectable.put()));
        stage = "IDirect3DDevice.QueryInterface";
        device = inspectable.as<dx::Direct3D11::IDirect3DDevice>();

        stage = "ProbeWindow.open";
        window.open(w,h,variant);
        stage = "GraphicsCaptureItem.GetActivationFactory";
        auto factory = winrt::get_activation_factory<cap::GraphicsCaptureItem, IGraphicsCaptureItemInterop>();
        stage = "IGraphicsCaptureItemInterop.CreateForWindow";
        check_hresult(factory->CreateForWindow(window.hwnd, winrt::guid_of<cap::GraphicsCaptureItem>(),
                                               winrt::put_abi(item)));
        stage = "GraphicsCaptureItem.Size";
        auto size = item.Size();
        require(size.Width == w && size.Height == h, "WGC window scaled or clipped");
        stage = "Direct3D11CaptureFramePool.CreateFreeThreaded";
        pool = cap::Direct3D11CaptureFramePool::CreateFreeThreaded(
            device,dx::DirectXPixelFormat::B8G8R8A8UIntNormalized,3,size);
        stage = "CreateCaptureSession";
        session = pool.CreateCaptureSession(item);
        if (variant!=5) {
            stage = "GraphicsCaptureSession.IsCursorCaptureEnabled(false)";
            session.IsCursorCaptureEnabled(false);
        }
        stage = "QueryInterface(IGraphicsCaptureSession4)";
        auto extended = session.as<cap::IGraphicsCaptureSession4>();
        constexpr auto report = cap::GraphicsCaptureDirtyRegionMode::ReportOnly;
        stage = "GraphicsCaptureSession.get_DirtyRegionMode";
        if (variant<4 || extended.DirtyRegionMode()!=report) {
            stage = "GraphicsCaptureSession.put_DirtyRegionMode(ReportOnly)";
            extended.DirtyRegionMode(report);
        }
        stage = "GraphicsCaptureSession.verify_DirtyRegionMode";
        require(extended.DirtyRegionMode() == report,
                "Cannot request WGC ReportOnly mode");
        stage = "GraphicsCaptureSession.StartCapture";
        session.StartCapture();
    }

    // The CPU verification readback is deliberately restricted to the WGC prepass.
    // The full BGR match avoids accepting a delayed previous frame as the next one.
    bool matches(const cap::Direct3D11CaptureFrame& frame) {
        stage = "Direct3D11CaptureFrame.Surface";
        auto access = frame.Surface().as<::Windows::Graphics::DirectX::Direct3D11::IDirect3DDxgiInterfaceAccess>();
        com_ptr<ID3D11Texture2D> image;
        stage = "Surface.GetInterface(ID3D11Texture2D)";
        check_hresult(access->GetInterface(__uuidof(ID3D11Texture2D), image.put_void()));
        validate(image.get(),window.w,window.h);
        c->CopyResource(staging.get(),image.get());
        stage = "D3D11.Map(staging)";
        const auto m = read_map(c.get(),staging.get());
        bool ok = m.pData && m.RowPitch >= 4u * window.w;
        mismatch_x = mismatch_y = -1;
        mismatches = max_error = 0;
        for (int y = 0; ok && y < window.h; ++y) {
            auto* got = static_cast<const unsigned char*>(m.pData) + size_t(y)*m.RowPitch;
            auto* expected = window.pixels.data() + size_t(y)*window.w*4;
            for (int x = 0; x < window.w; ++x) {
                if (std::memcmp(got+4*x,expected+4*x,3)) {
                    if (!mismatches++) { mismatch_x = x; mismatch_y = y; }
                    for (int k = 4*x; k < 4*x+3; ++k)
                        max_error = std::max(max_error,std::abs(int(got[k])-int(expected[k])));
                }
            }
        }
        c->Unmap(staging.get(),0);
        return ok && !mismatches;
    }

    int next(const unsigned char* pixels, int stride, bool present, Counters& counts) {
        window.pump();
        stage = "ProbeWindow.draw";
        const bool changed = window.draw(pixels,stride,present,first);
        const auto start = Clock::now();
        const auto deadline = start + (first ? 2500ms : 900ms);
        auto settle = changed ? deadline : start + 96ms;
        bool matched = !changed;
        int seen = 0;
        int frames = 0;
        int regions = 0;
        bool dirty = false;
        for (;;) {
            window.pump();
            stage = "Direct3D11CaptureFramePool.TryGetNextFrame";
            auto frame = pool.TryGetNextFrame();
            if (frame) {
                ++seen;
                stage = "Direct3D11CaptureFrame.ContentSize";
                auto size = frame.ContentSize();
                require(size.Width == window.w && size.Height == window.h,
                        "WGC size changed during capture");
                stage = "QueryInterface(IDirect3D11CaptureFrame2)";
                auto extended = frame.as<cap::IDirect3D11CaptureFrame2>();
                stage = "Direct3D11CaptureFrame.DirtyRegionMode";
                require(extended.DirtyRegionMode() == cap::GraphicsCaptureDirtyRegionMode::ReportOnly,
                        "Frame was not delivered in ReportOnly mode");
                const bool equal = matches(frame);
                if (equal) {
                    // Discard pending startup frames. Later intervals accumulate
                    // all matching damage, including duplicate re-presentations.
                    if (!matched) settle = Clock::now() + 38ms;
                    matched = true;
                    ++frames;
                    stage = "Direct3D11CaptureFrame.DirtyRegions";
                    auto rects = extended.DirtyRegions();
                    for (const auto& r : rects) {
                        if (r.Width <= 0 || r.Height <= 0) continue;
                        // Record only the dimensions class. The warm-up frame
                        // has its own Counters and cannot prove partial updates.
                        if (r.X<=0 && r.Y<=0 && int64_t(r.X)+r.Width>=window.w &&
                            int64_t(r.Y)+r.Height>=window.h) ++counts.full;
                        else ++counts.partial;
                        ++regions;
                        dirty = true;
                    }
                } else if (matched) {
                    throw std::runtime_error("WGC delivered a frame out of order");
                }
                stage = "Direct3D11CaptureFrame.Close";
                frame.Close();
            }
            const auto now = Clock::now();
            if (matched && now >= settle) break;
            if (now >= deadline) {
                stage = "Pixel verification";
                if (!matched) {
                    char detail[256]{};
                    std::snprintf(detail,sizeof(detail),
                        "WGC BGR match timeout; primary=%dx%d window=%dx%d frames=%d last_mismatch=%d first=(%d,%d) max_error=%d",
                        GetSystemMetrics(SM_CXSCREEN),GetSystemMetrics(SM_CYSCREEN),
                        window.w,window.h,seen,mismatches,mismatch_x,mismatch_y,max_error);
                    throw std::runtime_error(detail);
                }
                break;
            }
            if (!frame) Sleep(2);
        }
        // The first picture must be stored even if the compositor emits no
        // initial rectangles. Later missing damage invalidates this prepass.
        stage = "Damage verification";
        require(first || !changed || dirty, "WGC missed damage on a verified change");
        counts.frames += frames;
        counts.regions += regions;
        counts.dirty += int(dirty);
        const int keep = int(first || dirty);
        first = false;
        return keep;
    }
};

constexpr int probe_w = 480, probe_h = 240;
constexpr int samples = 6;
struct Chart {
    HDC dc = nullptr;
    HBITMAP bitmap = nullptr;
    HGDIOBJ previous = nullptr;
    void* bits = nullptr;

    ~Chart() {
        if (previous) SelectObject(dc,previous);
        if (bitmap) DeleteObject(bitmap);
        if (dc) DeleteDC(dc);
    }

    void open() {
        dc = CreateCompatibleDC(nullptr);
        require(dc != nullptr, "Cannot create text test DC");
        BITMAPINFO bi{};
        bi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
        bi.bmiHeader.biWidth = probe_w;
        bi.bmiHeader.biHeight = -probe_h;
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        bitmap = CreateDIBSection(dc,&bi,DIB_RGB_COLORS,&bits,nullptr,0);
        require(bitmap && bits, "Cannot create test chart");
        previous = SelectObject(dc,bitmap);
        require(previous && previous != HGDI_ERROR, "Cannot select test chart");
        SetBkColor(dc, RGB(22,28,44));
        SetTextColor(dc, RGB(110,230,198));
    }

    const unsigned char* render(int step) {
        RECT r{0,0,probe_w,probe_h};
        wchar_t title[72]{};
        int n = swprintf_s(title,L"LifeOS     /     WGC calibration     /     Sample %02d",step);
        require(n > 0 && ExtTextOutW(dc,56,106,ETO_OPAQUE,&r,title,UINT(n),nullptr)
                && GdiFlush(), "Cannot draw text chart");
        return static_cast<const unsigned char*>(bits);
    }
};

bool print_json(char* out, int n, const char* why, const Counters* s) {
    if (!out || n < 3) return false;
    int written;
    if (why) {
        char safe[256]{};
        size_t i = 0;
        for (; i < sizeof(safe)-1 && why[i]; ++i) {
            char ch = why[i];
            safe[i] = ch >= ' ' && ch < 127 && ch != '"' && ch != '\\' ? ch : '?';
        }
        written = std::snprintf(out,n,
            R"({"status":"unavailable","reason":"%s","mode":null,"width":%d,"height":%d,"stages":[]})",
            safe,probe_w,probe_h);
    } else {
        written = std::snprintf(out,n,
            R"({"status":"ok","reason":"","mode":"ReportOnly","width":%d,"height":%d,"stages":[)"
            R"({"name":"unchanged","samples":%d,"frames":%d,"dirty":%d,"regions":%d,"ms":%d,"partial":%d,"full":%d},)"
            R"({"name":"repaint","samples":%d,"frames":%d,"dirty":%d,"regions":%d,"ms":%d,"partial":%d,"full":%d},)"
            R"({"name":"text","samples":%d,"frames":%d,"dirty":%d,"regions":%d,"ms":%d,"partial":%d,"full":%d}]})",
            probe_w,probe_h,
            samples,s[0].frames,s[0].dirty,s[0].regions,s[0].ms,s[0].partial,s[0].full,
            samples,s[1].frames,s[1].dirty,s[1].regions,s[1].ms,s[1].partial,s[1].full,
            samples,s[2].frames,s[2].dirty,s[2].regions,s[2].ms,s[2].partial,s[2].full);
    }
    if (written < 0 || written >= n) { std::memcpy(out,"{}",3); return false; }
    return true;
}
} // namespace

extern "C" void* diff_new(void* device,int w,int h,char* err,int n) {
    try { return new Diff(device,w,h); }
    catch (...) { reason(err,n); return nullptr; }
}

extern "C" int diff_test(void* ctx,void* frame,char* err,int n) {
    try {
        require(ctx != nullptr,"Missing GPU comparison context");
        return static_cast<Diff*>(ctx)->test(static_cast<ID3D11Texture2D*>(frame));
    } catch (...) { reason(err,n); return -1; }
}

extern "C" void diff_free(void* ctx) { delete static_cast<Diff*>(ctx); }

extern "C" void* wgc_new(void* device,int w,int h,int variant,char* err,int n) {
    try {
        stage = "Capture allocation";
        auto p = std::make_unique<Capture>();
        p->open(device,w,h,variant);
        return p.release();
    } catch (...) { wgc_error(err,n); return nullptr; }
}

extern "C" int wgc_next(void* ctx,const unsigned char* bgra_data,int stride,int present,char* err,int n) {
    try {
        require(ctx != nullptr,"Missing WGC context");
        Counters unused{};
        return static_cast<Capture*>(ctx)->next(bgra_data,stride,present != 0,unused);
    } catch (...) { wgc_error(err,n); return -1; }
}

extern "C" void wgc_free(void* ctx) { delete static_cast<Capture*>(ctx); }

extern "C" int wgc_probe(void* device,int variant,char* json,int n) {
    try {
        stage = "Chart.open";
        Chart chart;
        chart.open();
        Capture capture;
        capture.open(device,probe_w,probe_h,variant);
        Counters initial{}, stages[3]{};
        auto* pixels = chart.render(0);
        capture.next(pixels,4*probe_w,true,initial);
        for (int i = 0; i < 3; ++i) {
            auto start = Clock::now();
            for (int j = 0; j < samples; ++j) {
                if (i == 2) pixels = chart.render(j+1);
                capture.next(pixels,4*probe_w,i != 0,stages[i]);
            }
            stages[i].ms = int(std::chrono::duration_cast<std::chrono::milliseconds>(Clock::now()-start).count());
        }
        return print_json(json,n,nullptr,stages) ? 1 : 0;
    } catch (...) {
        char why[256]{};
        wgc_error(why,sizeof(why));
        print_json(json,n,why,nullptr);
        return 0;
    }
}
