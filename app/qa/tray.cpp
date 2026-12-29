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
