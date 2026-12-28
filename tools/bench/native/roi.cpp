// EFG lab. Each handle owns a single in-flight decision on the worker's
// immediate context. The caller owns the reference and candidate textures.
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include "lab.h"
#include <windows.h>
#include <d3d11.h>
#include <d3dcompiler.h>
#include <wrl/client.h>
#include <algorithm>
#include <chrono>
#include <cstdio>
#include <cstring>
#include <stdexcept>
#include <utility>
#include <vector>

namespace {
using Microsoft::WRL::ComPtr;
using Clock = std::chrono::steady_clock;
using namespace std::chrono_literals;

void require(bool condition, const char* message) {
    if (!condition) throw std::runtime_error(message);
}
void check(HRESULT hr, const char* operation) {
    if (SUCCEEDED(hr)) return;
    char message[160]{};
    std::snprintf(message,sizeof(message),"%s: 0x%08X",operation,unsigned(hr));
    throw std::runtime_error(message);
}
int fail(char* err,int cap) noexcept {
    if (err && cap>0) {
        try { throw; }
        catch (const std::exception& ex) { std::snprintf(err,cap,"ROI: %s",ex.what()); }
        catch (...) { std::snprintf(err,cap,"ROI: unexpected native exception"); }
    }
    return -1;
}

// Each dispatched group compares one 32x32 tile. A lane compares four
// pixels at the same local offset within the tile's 16x16 quadrants.
// The BGRA8 UNORM shader view represents all byte values distinctly.
// Bit 0 confirms that the shader ran, bit 1 reports any RGB difference.
constexpr char source[] = R"(
Texture2D<float4> previousFrame : register(t0);
Texture2D<float4> currentFrame : register(t1);
Buffer<uint> origins : register(t2);
RWStructuredBuffer<uint> result : register(u0);
groupshared uint different;
[numthreads(16,16,1)]
void main(uint3 groupId : SV_GroupID, uint3 localId : SV_GroupThreadID,
          uint lane : SV_GroupIndex) {
    if (lane == 0) different = 0;
    GroupMemoryBarrierWithGroupSync();
    uint index = groupId.x + groupId.y * 1024u;
    uint origin = origins[index];
    uint2 base = uint2(origin & 65535u, origin >> 16) + localId.xy;
    uint w,h;
    currentFrame.GetDimensions(w,h);
    bool changed = false;
    [unroll] for (uint i=0; i<4; ++i) {
        uint2 p = base + uint2((i & 1u) * 16u, (i >> 1) * 16u);
        if (p.x < w && p.y < h) {
            float3 a = previousFrame.Load(int3(p,0)).rgb;
            float3 b = currentFrame.Load(int3(p,0)).rgb;
            changed = changed || any(a != b);
        }
    }
    if (changed) InterlockedOr(different,2u);
    GroupMemoryBarrierWithGroupSync();
    if (lane == 0 && (index == 0 || different != 0))
        InterlockedOr(result[0],different | (index == 0 ? 1u : 0u));
})";

// D3D11 limits a dispatch to 65535 groups per dimension. For very large
// displays only, use a second dimension and pad with offscreen origins.
UINT padded(UINT count) { return count <= 65535 ? count : ((count+1023)/1024)*1024; }

struct Input {
    ID3D11Texture2D* texture = nullptr; // kept alive by the view
    ComPtr<ID3D11ShaderResourceView> view;
    void bind(ID3D11Device* d,ID3D11Texture2D* t,UINT width,UINT height) {
        require(t!=nullptr,"missing texture");
        if (t==texture) return;
        D3D11_TEXTURE2D_DESC desc{};
        t->GetDesc(&desc);
        require(desc.Width==width && desc.Height==height && desc.ArraySize==1 &&
                desc.MipLevels==1 && desc.SampleDesc.Count==1 &&
                desc.Format==DXGI_FORMAT_B8G8R8A8_UNORM &&
                (desc.BindFlags & D3D11_BIND_SHADER_RESOURCE),"invalid BGRA8 input");
        ComPtr<ID3D11Device> owner;
        t->GetDevice(&owner);
        require(owner.Get()==d,"texture device mismatch");
        ComPtr<ID3D11ShaderResourceView> next;
        check(d->CreateShaderResourceView(t,nullptr,&next),"texture SRV");
        view = std::move(next);
        texture = t;
    }
};

struct Comparison {
    UINT width, height, count;
    Input previous, current;
    ComPtr<ID3D11Device> device;
    ComPtr<ID3D11DeviceContext> context;
    ComPtr<ID3D11ComputeShader> shader;
    ComPtr<ID3D11Buffer> sparse, result, staging;
    ComPtr<ID3D11ShaderResourceView> sparseView, fullView;
    ComPtr<ID3D11UnorderedAccessView> output;
    std::vector<UINT> origins, selected;
    enum class State { idle, empty, submitted } state = State::idle;
    Clock::time_point deadline;

    Comparison(void* raw,int w,int h) : width(w), height(h) {
        require(raw && w>0 && h>0 && w<=16384 && h<=16384,"invalid device or dimensions");
        device = static_cast<ID3D11Device*>(raw);
        device->GetImmediateContext(&context);
        static const auto code = [] {
            ComPtr<ID3DBlob> bytes, errors;
            HRESULT hr = D3DCompile(source,sizeof(source)-1,nullptr,nullptr,nullptr,"main","cs_5_0",
                                    D3DCOMPILE_OPTIMIZATION_LEVEL3,0,&bytes,&errors);
            if (FAILED(hr) && errors)
                throw std::runtime_error(static_cast<const char*>(errors->GetBufferPointer()));
            check(hr,"D3DCompile");
            return bytes;
        }();
        check(device->CreateComputeShader(code->GetBufferPointer(),code->GetBufferSize(),
                                          nullptr,&shader),"CreateComputeShader");

        count = ((width+31)/32)*((height+31)/32);
        origins.reserve(padded(count));
        selected.reserve(padded(count));
        for (UINT y=0; y<height; y+=32)
            for (UINT x=0; x<width; x+=32) origins.push_back((y<<16)|x);
        origins.resize(padded(count),0xffffffffu);
        D3D11_BUFFER_DESC b{};
        b.ByteWidth = padded(count)*sizeof(UINT);
        b.BindFlags = D3D11_BIND_SHADER_RESOURCE;
        b.Usage = D3D11_USAGE_IMMUTABLE;
        D3D11_SUBRESOURCE_DATA data{};
        data.pSysMem = origins.data();
        ComPtr<ID3D11Buffer> full;
        check(device->CreateBuffer(&b,&data,&full),"full tile list");
        b.Usage = D3D11_USAGE_DYNAMIC;
        b.CPUAccessFlags = D3D11_CPU_ACCESS_WRITE;
        check(device->CreateBuffer(&b,nullptr,&sparse),"sparse tile list");
        D3D11_SHADER_RESOURCE_VIEW_DESC srv{};
        srv.Format = DXGI_FORMAT_R32_UINT;
        srv.ViewDimension = D3D11_SRV_DIMENSION_BUFFER;
        srv.Buffer.NumElements = padded(count);
        check(device->CreateShaderResourceView(full.Get(),&srv,&fullView),"full tile SRV");
        check(device->CreateShaderResourceView(sparse.Get(),&srv,&sparseView),"sparse tile SRV");

        b = {};
        b.ByteWidth = b.StructureByteStride = sizeof(UINT);
        b.MiscFlags = D3D11_RESOURCE_MISC_BUFFER_STRUCTURED;
        b.BindFlags = D3D11_BIND_UNORDERED_ACCESS;
        check(device->CreateBuffer(&b,nullptr,&result),"decision buffer");
        D3D11_UNORDERED_ACCESS_VIEW_DESC uav{};
        uav.ViewDimension = D3D11_UAV_DIMENSION_BUFFER;
        uav.Buffer.NumElements = 1;
        check(device->CreateUnorderedAccessView(result.Get(),&uav,&output),"decision UAV");
        b = {};
        b.ByteWidth = sizeof(UINT);
        b.Usage = D3D11_USAGE_STAGING;
        b.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
        check(device->CreateBuffer(&b,nullptr,&staging),"decision readback");
    }

    void submit(void* a,void* b,const unsigned char* mask,int length) {
        require(state==State::idle,"previous decision still in flight");
        require(!mask || length==int(count),"invalid tile mask size");
        previous.bind(device.Get(),static_cast<ID3D11Texture2D*>(a),width,height);
        current.bind(device.Get(),static_cast<ID3D11Texture2D*>(b),width,height);
        UINT n = count;
        if (mask) {
            selected.clear();
            for (UINT i=0; i<count; ++i)
                if (mask[i]) selected.push_back(origins[i]);
            n = UINT(selected.size());
            if (!n) { state = State::empty; return; }
            selected.resize(padded(n),0xffffffffu);
            D3D11_MAPPED_SUBRESOURCE m{};
            check(context->Map(sparse.Get(),0,D3D11_MAP_WRITE_DISCARD,0,&m),"tile upload");
            std::memcpy(m.pData,selected.data(),selected.size()*sizeof(UINT));
            context->Unmap(sparse.Get(),0);
        }
        ID3D11ShaderResourceView* views[] = {
            previous.view.Get(),current.view.Get(),mask ? sparseView.Get() : fullView.Get()
        };
        ID3D11UnorderedAccessView* u = output.Get();
        const UINT zero[4]{};
        context->ClearUnorderedAccessViewUint(u,zero);
        context->CSSetShaderResources(0,3,views);
        context->CSSetUnorderedAccessViews(0,1,&u,nullptr);
        context->CSSetShader(shader.Get(),nullptr,0);
        if (n<=65535) context->Dispatch(n,1,1);
        else context->Dispatch(1024,padded(n)/1024,1);
        views[0] = views[1] = views[2] = nullptr;
        u = nullptr;
        context->CSSetShaderResources(0,3,views);
        context->CSSetUnorderedAccessViews(0,1,&u,nullptr);
        context->CSSetShader(nullptr,nullptr,0);
        context->CopyResource(staging.Get(),result.Get());
        // Queue real GPU work before returning even when neither monitor
        // presents anything else. No desktop pixels are read back.
        context->Flush();
        deadline = Clock::now()+2s;
        state = State::submitted;
    }

    int poll(bool wait) {
        require(state!=State::idle,"no submitted decision");
        if (state==State::empty) { state = State::idle; return 1; }
        D3D11_MAPPED_SUBRESOURCE m{};
        for (unsigned attempts=0;;++attempts) {
            const HRESULT hr = context->Map(staging.Get(),0,D3D11_MAP_READ,
                                             D3D11_MAP_FLAG_DO_NOT_WAIT,&m);
            if (hr!=DXGI_ERROR_WAS_STILL_DRAWING) { check(hr,"decision map"); break; }
            require(Clock::now()<deadline,"decision timeout");
            if (!wait) return 0;
            if (attempts<64) SwitchToThread();
            else Sleep(1);
        }
        UINT value = 0;
        if (m.pData) std::memcpy(&value,m.pData,sizeof(value));
        context->Unmap(staging.Get(),0);
        state = State::idle;
        require(value==1 || value==3,"invalid GPU decision marker");
        return value==1 ? 1 : 2;
    }
};

Comparison& comparison(void* r) {
    require(r!=nullptr,"null comparison");
    return *static_cast<Comparison*>(r);
}
} // namespace

extern "C" void* roi_open(void* dev,int w,int h,char* err,int cap) {
    try { return new Comparison(dev,w,h); }
    catch (...) { fail(err,cap); return nullptr; }
}
extern "C" int roi_submit(void* r,void* previous,void* current,const unsigned char* mask,
                          int maskLen,char* err,int cap) {
    try { comparison(r).submit(previous,current,mask,maskLen); return 1; }
    catch (...) { return fail(err,cap); }
}
extern "C" int roi_poll(void* r,int wait,char* err,int cap) {
    try { return comparison(r).poll(wait!=0); }
    catch (...) { return fail(err,cap); }
}
extern "C" void roi_close(void* r) { delete static_cast<Comparison*>(r); }

extern "C" int roi_test(void* dev,char* err,int cap) {
    try {
        // Odd dimensions exercise both partial boundary tiles. The bit at
        // the very last pixel must be detected even at one UNORM level.
        constexpr int w=67, h=35;
        Comparison r(dev,w,h);
        D3D11_TEXTURE2D_DESC t{};
        t.Width=w; t.Height=h;
        t.MipLevels=t.ArraySize=t.SampleDesc.Count=1;
        t.Format=DXGI_FORMAT_B8G8R8A8_UNORM;
        t.BindFlags=D3D11_BIND_SHADER_RESOURCE;
        ComPtr<ID3D11Texture2D> a,b;
        check(r.device->CreateTexture2D(&t,nullptr,&a),"test frame A");
        check(r.device->CreateTexture2D(&t,nullptr,&b),"test frame B");
        std::vector<unsigned char> pixels(w*h*4,0);
        r.context->UpdateSubresource(a.Get(),0,nullptr,pixels.data(),w*4,0);
        unsigned char mask[6]{};
        auto verify = [&](const unsigned char* tiles,int expected,const char* what) {
            r.context->UpdateSubresource(b.Get(),0,nullptr,pixels.data(),w*4,0);
            r.submit(a.Get(),b.Get(),tiles,tiles?6:0);
            const int status = r.poll(false);
            require((status ? status : r.poll(true))==expected,what);
        };
        verify(nullptr,1,"identical frames");
        pixels.back()=255;
        verify(nullptr,1,"alpha ignored");
        pixels[pixels.size()-3]=1;
        verify(nullptr,2,"single green at image edge");
        verify(mask,1,"empty mask");
        mask[0]=1;
        verify(mask,1,"unselected tile must be ignored");
        mask[5]=1;
        verify(mask,2,"sparse bottom right");
        mask[5]=0;
        verify(mask,1,"previous mask leaked");
        pixels[pixels.size()-3]=0;
        pixels[4*(31*w+63)+2]=1;
        verify(mask,1,"unselected second tile");
        mask[1]=1;
        verify(mask,2,"lower right quadrant of second tile");
        std::memset(mask,1,sizeof(mask));
        verify(mask,2,"all tiles");
        pixels[4*(31*w+63)+2]=0;
        verify(mask,1,"alpha only in all tiles");
        pixels[0]=1;
        verify(nullptr,2,"single blue at origin");

        // Match G's two-screen submission order. Both compute and copy
        // commands must be queued before either result is consumed.
        Comparison other(dev,w,h);
        std::memset(mask,0,sizeof(mask));
        mask[5]=1;
        char scratch[128]{};
        require(roi_submit(&r,a.Get(),b.Get(),mask,5,scratch,sizeof(scratch))==-1,
                "short mask accepted");
        r.submit(a.Get(),b.Get(),mask,6);
        mask[0]=255;
        other.submit(a.Get(),b.Get(),mask,6);
        require(roi_submit(&r,a.Get(),b.Get(),nullptr,0,scratch,sizeof(scratch))==-1,
                "in-flight decision overwritten");
        require(other.poll(true)==2 && r.poll(true)==1,"cross-monitor decision leak");
        require(roi_poll(&r,0,scratch,sizeof(scratch))==-1,"stale decision reused");
        return 1;
    } catch (...) { return fail(err,cap); }
}
