// Private offscreen DIB. Never take a desktop DC or read a live window.
#include "../../bench/native/scene.cpp"
#include <wincodec.h>
#include <wrl/client.h>
#include <shlwapi.h>

extern "C" int fixture(unsigned char* bgra,int lane,int pos) {
    if(!bgra || lane<0 || lane>1 || pos<0 || pos>=30) return 0;
    Canvas g(1920,1080);
    if(!g.ok) return 0;
    const int phase[2][3]={{1,2,3},{0,4,5}};
    desktop(g,phase[lane][pos/10],pos%10);
    // Precise independent text targets. Each line stays within its own OCR row.
    bool dark=lane==1;
    auto fg=dark?0xf3f6ffu:ink;
    g.box(64,466,480,232,dark?0x192334:white);
    const int sz=pos%10<5?23:17;
    wchar_t ip[48]{};
    std::swprintf(ip,48,L"192.168.10.%d",100+pos+30*lane);
    g.text(82,478,sz,fg,ip,mono);
    g.text(82,514,sz,fg,L"DXGI_ERROR_ACCESS_LOST",mono);
    g.text(82,550,sz,fg,L"0x80070057",mono);
    g.text(82,586,sz,fg,L"Altitude = 128.65",mono);
    g.text(82,622,sz,fg,L"动态地理围栏路径规划",cn);
    g.text(82,658,sz,fg,L"硬件加速与双屏回溯测试",cn);
    // Both polarities of a physical frame ID detect duplicated, reordered or
    // cross-track output even when the packet and frame counts match.
    for(int i=0;i<6;++i){
        bool bit=((lane*30+pos+1)>>i)&1;
        g.box(64+i*20,720,20,16,bit?0xffffff:0);
        g.box(64+i*20,736,20,16,bit?0:0xffffff);
    }
    if (!GdiFlush()||!g.ok) return 0;
    std::memcpy(bgra,g.pixel,1920*1080*4);
    return 1;
}

extern "C" int crop_png(BYTE* src,int w,int h,BYTE* out,int cap){
    using Microsoft::WRL::ComPtr;
    ComPtr<IWICImagingFactory> factory;
    ComPtr<IStream> stream;
    stream.Attach(SHCreateMemStream(nullptr,0));
    ComPtr<IWICBitmapFrameEncode> frame;
    ComPtr<IWICBitmapEncoder> encoder;
    WICPixelFormatGUID format=GUID_WICPixelFormat24bppBGR;
    if(!stream || FAILED(CoCreateInstance(CLSID_WICImagingFactory,nullptr,CLSCTX_INPROC_SERVER,IID_PPV_ARGS(&factory)))
       || FAILED(factory->CreateEncoder(GUID_ContainerFormatPng,nullptr,&encoder))
       || FAILED(encoder->Initialize(stream.Get(),WICBitmapEncoderNoCache))
       || FAILED(encoder->CreateNewFrame(&frame,nullptr))
       || FAILED(frame->Initialize(nullptr)) || FAILED(frame->SetSize(w,h))
       || FAILED(frame->SetPixelFormat(&format)) || format!=GUID_WICPixelFormat24bppBGR
       || FAILED(frame->WritePixels(h,w*3,w*h*3,src))
       || FAILED(frame->Commit()) || FAILED(encoder->Commit()))return 0;
    STATSTG st{};
    if(FAILED(stream->Stat(&st,STATFLAG_NONAME)) || st.cbSize.QuadPart>UINT(cap) ||
       FAILED(stream->Seek({},STREAM_SEEK_SET,nullptr)))return 0;
    ULONG n=0;
    if(FAILED(stream->Read(out,st.cbSize.LowPart,&n)) || n!=st.cbSize.LowPart)return 0;
    return int(n);
}
#include <dpapi.h>
extern "C" int protect_blob(int encrypt, const BYTE* p, unsigned len, BYTE** q) {
    DATA_BLOB src{len,const_cast<BYTE*>(p)}, dst{};
    if (!(encrypt ? CryptProtectData(&src,nullptr,nullptr,nullptr,nullptr,CRYPTPROTECT_UI_FORBIDDEN,&dst)
        : CryptUnprotectData(&src,nullptr,nullptr,nullptr,nullptr,CRYPTPROTECT_UI_FORBIDDEN,&dst))) return -1;
    *q=dst.pbData;
    return int(dst.cbData);
}
extern "C" void release_blob(BYTE* p){ LocalFree(p); }
