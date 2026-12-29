#include <windows.h>
#include <cstdio>
#include "../native/tray_menu.h"

// Exercise the real renderer on a memory bitmap, without showing a menu or
// reading the desktop. Check dimensions, selection color and DC restoration.
extern "C" int test_tray_render(){
    HDC dc=CreateCompatibleDC(nullptr);
    if(!dc)return 1;
    BITMAPINFO bi{};
    bi.bmiHeader.biSize=sizeof(BITMAPINFOHEADER);bi.bmiHeader.biWidth=640;
    bi.bmiHeader.biHeight=-128;bi.bmiHeader.biPlanes=1;bi.bmiHeader.biBitCount=32;
    void* pixels{};
    HBITMAP image=CreateDIBSection(dc,&bi,DIB_RGB_COLORS,&pixels,nullptr,0);
    if(!image){DeleteDC(dc);return 2;}
    HGDIOBJ old=SelectObject(dc,image);
    HGDIOBJ font=GetCurrentObject(dc,OBJ_FONT);
    flyout::active=CreatePopupMenu();
    int code=0;
    for(UINT dpi=96;dpi<=192;dpi+=48){
        flyout::Item it{1,L"打开回溯",L"Ctrl + Alt + Space",L"\ue81c",dpi};
        MEASUREITEMSTRUCT m{};m.CtlType=ODT_MENU;m.itemData=reinterpret_cast<ULONG_PTR>(&it);
        if(!flyout::measure(&m)||m.itemHeight!=it.px(40)||m.itemWidth!=it.px(258)){code=3;break;}
        DRAWITEMSTRUCT d{};d.CtlType=ODT_MENU;d.itemData=m.itemData;
        d.hwndItem=reinterpret_cast<HWND>(flyout::active);d.hDC=dc;
        d.rcItem={0,0,LONG(m.itemWidth),LONG(m.itemHeight)};
        if(!flyout::draw(&d)||GetPixel(dc,it.px(14),it.px(20))!=flyout::paper){code=4;break;}
        d.itemState=ODS_SELECTED;
        if(!flyout::draw(&d)||GetPixel(dc,it.px(14),it.px(20))!=flyout::hover){code=5;break;}
        if(font!=GetCurrentObject(dc,OBJ_FONT)){code=6;break;}
    }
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
    if(!valid(0x77A)||label(0x77A)!=L"Ctrl + Alt + Shift + F11")return 9;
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
