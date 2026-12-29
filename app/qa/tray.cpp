#include <windows.h>
#include <cstdio>
#include <wincodec.h>
#include <wrl/client.h>
#include "../native/tray_menu.h"

namespace {
using Microsoft::WRL::ComPtr;
bool saveFlyout(UINT w,UINT h,UINT stride,BYTE* pixels){
    ComPtr<IWICImagingFactory> f;
    ComPtr<IWICStream> file;
    ComPtr<IWICBitmapEncoder> enc;
    ComPtr<IWICBitmapFrameEncode> frame;
    WICPixelFormatGUID fmt=GUID_WICPixelFormat32bppBGRA;
    CreateDirectoryW(L"target",nullptr);
    for(UINT y=0;y<h;y++)for(UINT x=0;x<w;x++)pixels[y*stride+x*4+3]=255;
    return SUCCEEDED(CoCreateInstance(CLSID_WICImagingFactory,nullptr,CLSCTX_INPROC_SERVER,IID_PPV_ARGS(&f)))&&
        SUCCEEDED(f->CreateStream(&file))&&
        SUCCEEDED(file->InitializeFromFilename(L"target\\tray.png",GENERIC_WRITE))&&
        SUCCEEDED(f->CreateEncoder(GUID_ContainerFormatPng,nullptr,&enc))&&
        SUCCEEDED(enc->Initialize(file.Get(),WICBitmapEncoderNoCache))&&
        SUCCEEDED(enc->CreateNewFrame(&frame,nullptr))&&SUCCEEDED(frame->Initialize(nullptr))&&
        SUCCEEDED(frame->SetSize(w,h))&&SUCCEEDED(frame->SetPixelFormat(&fmt))&&fmt==GUID_WICPixelFormat32bppBGRA&&
        SUCCEEDED(frame->WritePixels(h,stride,h*stride,pixels))&&SUCCEEDED(frame->Commit())&&SUCCEEDED(enc->Commit());
}
}

// Draw the exact production items on a memory bitmap, never screen content.
extern "C" int test_tray_render(){
    HDC dc=CreateCompatibleDC(nullptr);
    if(!dc)return 1;
    BITMAPINFO bi{};
    bi.bmiHeader.biSize=sizeof(BITMAPINFOHEADER);bi.bmiHeader.biWidth=800;
    bi.bmiHeader.biHeight=-512;bi.bmiHeader.biPlanes=1;bi.bmiHeader.biBitCount=32;
    void* pixels{};
    HBITMAP image=CreateDIBSection(dc,&bi,DIB_RGB_COLORS,&pixels,nullptr,0);
    if(!image){DeleteDC(dc);return 2;}
    HGDIOBJ old=SelectObject(dc,image);
    HGDIOBJ font=GetCurrentObject(dc,OBJ_FONT);
    flyout::active=CreatePopupMenu();
    const HRESULT init=CoInitializeEx(nullptr,COINIT_MULTITHREADED);
    int code=0;
    for(UINT dpi=96;dpi<=192;dpi+=24){
        flyout::Rows rows(dpi,dpi==120,dpi==168,L"正在记录",
            dpi==144?L"Ctrl + Alt + Shift + Backspace":L"Ctrl + Alt + Space",L"Ctrl + Alt + P");
        int w=0,y=0;
        for(const auto& it:rows.list){
            MEASUREITEMSTRUCT m{};m.CtlType=ODT_MENU;m.itemData=reinterpret_cast<ULONG_PTR>(&it);
            if(!flyout::measure(&m)||m.itemHeight!=UINT(it.height())||
                int(m.itemWidth)<it.px(138)+flyout::keyWidth(it,dc)){code=3;break;}
            if(w<int(m.itemWidth))w=int(m.itemWidth);
        }
        if(code||w>800){code=3;break;}
        for(const auto& it:rows.list){
            DRAWITEMSTRUCT d{};d.CtlType=ODT_MENU;d.itemData=reinterpret_cast<ULONG_PTR>(&it);
            d.hwndItem=reinterpret_cast<HWND>(flyout::active);d.hDC=dc;
            d.rcItem={0,y,w,y+it.height()};
            if(!flyout::draw(&d)||GetPixel(dc,it.px(14),y+it.px(20))!=flyout::paper){code=4;break;}
            if(it.id==5||it.id==3){
                int line=it.id==5?d.rcItem.bottom-it.px(4):y+it.px(3);
                if(GetPixel(dc,w/2,line)!=flyout::rule||GetPixel(dc,w/2,line+1)!=flyout::paper){code=8;break;}
            }
            if(it.id==1){
                d.itemState=ODS_SELECTED;
                const auto color=it.disabled?flyout::paper:flyout::hover;
                if(!flyout::draw(&d)||GetPixel(dc,it.px(14),y+it.px(20))!=color){code=5;break;}
            }
            if(font!=GetCurrentObject(dc,OBJ_FONT)){code=6;break;}
            y+=it.height();
        }
        if(code)break;
        if(dpi==192){
            GdiFlush();
            if(!saveFlyout(w,y,800*4,static_cast<BYTE*>(pixels)))code=7;
        }
    }
    if(SUCCEEDED(init))CoUninitialize();
    DestroyMenu(flyout::active);flyout::active=nullptr;
    SelectObject(dc,old);DeleteObject(image);DeleteDC(dc);
    return code;
}

#include "../native/shortcuts.h"
extern "C" int test_shortcuts(){
    using namespace shortcuts;
    Gate g;
    if(!g.accept(0,10000,10000))return 1;
    g.start();
    for(int i=1;i<=500;++i)if(g.accept(0,10000+i*10,10000+i*10))return 2;
    if(!g.accept(1,11000,11000)||g.accept(1,11070,11070))return 3;
    g.settle(15000);
    if(g.accept(0,15500,14999)||g.accept(0,15500,15250)||g.accept(0,15500,13400))return 4;
    if(!g.accept(0,15500,15500))return 5;
    g.settle(15510);
    if(g.accept(0,15600,15600)||!g.accept(0,15900,15900))return 6;
    if(!g.accept(0,0x100000100ULL,0xFF))return 7;
    if(valid('A')||valid(0x37B)||valid(0x120)||valid(0x842))return 8;
    if(valid(0x24A)||!valid(0x34A)||label(0x34A)!=L"Ctrl + Alt + J")return 25;
    if(!valid(0x77A)||label(0x77A)!=L"Ctrl + Alt + Shift + F11")return 9;
    for(UINT k=VK_F1;k<=VK_F24;++k)if(valid(0x300|k)!=(k!=VK_F12))return 20;
    for(UINT k=VK_NUMPAD0;k<=VK_DIVIDE;++k)if(!valid(0x300|k))return 21;
    if(!valid(0x325)||label(0x325)!=L"Ctrl + Alt + ←"||!valid(0x309)||!valid(0x30D)||!valid(0x308))return 22;
    if(valid(0x31B)||valid(0x311)||valid(0x32E)||valid(0x35B)||valid(0x3FF))return 23;
    if(!valid(0x3BA)||label(0x3BA)!=L"Ctrl + Alt + ;"||label(0x36B)!=L"Ctrl + Alt + Num +")return 24;
    HWND w=CreateWindowExW(0,L"STATIC",L"",0,0,0,0,0,HWND_MESSAGE,nullptr,nullptr,nullptr);
    if(!w)return 10;
    HKEY reg{};
    const auto path=L"Software\\LifeOS-QA-"+std::to_wstring(GetCurrentProcessId());
    if(RegCreateKeyExW(HKEY_CURRENT_USER,path.c_str(),0,nullptr,REG_OPTION_VOLATILE,
            KEY_QUERY_VALUE|KEY_SET_VALUE,nullptr,&reg,nullptr)!=ERROR_SUCCESS){DestroyWindow(w);return 11;}
    Bindings b;
    b.init(w,reg);
    const int status=[&]()->int{
        if(b.change(0,0x778)!=OK||b.change(1,0x779)!=OK)return 12;
        int old=b.id[0];
        if(b.change(1,0x778)!=DUPLICATE||b.change(0,0x37B)!=INVALID)return 13;
        if(!RegisterHotKey(w,70,7|MOD_NOREPEAT,VK_F11))return 14;
        if(b.change(0,0x77A)!=OCCUPIED||b.id[0]!=old||b.key[0]!=0x778)return 15;
        UnregisterHotKey(w,70);
        b.root=nullptr;
        if(b.change(0,0x77A)!=STORE_FAILED||b.id[0]!=old)return 16;
        b.root=reg;
        if(b.change(0,0x77A)!=OK||b.lookup(old,MAKELPARAM(7,VK_F9))!=-1)return 17;
        if(b.lookup(b.id[0],MAKELPARAM(7,VK_F11))!=0)return 18;
        b.stop();b.init(w,reg);
        if(!b.id[0]||!b.id[1]||b.key[0]!=0x77A||b.key[1]!=0x779)return 19;
        return 0;
    }();
    b.stop();RegCloseKey(reg);RegDeleteKeyW(HKEY_CURRENT_USER,path.c_str());
    DestroyWindow(w);return status;
}

// Run only in the isolated native_ui_roundtrip process. No injected input or
// contact with a different desktop process, only the test window's message queue.
extern "C" int post_hotkey_burst(){
    HWND w=FindWindowW(L"LifeOS.Rewind.4",nullptr);
    DWORD pid{};
    if(!w||GetWindowThreadProcessId(w,&pid)!=GetCurrentThreadId()||pid!=GetCurrentProcessId())return 0;
    for(int i=0;i<64;++i)
        if(!PostMessageW(w,WM_HOTKEY,1,MAKELPARAM(MOD_CONTROL|MOD_ALT,VK_SPACE)))return 0;
    return 1;
}
