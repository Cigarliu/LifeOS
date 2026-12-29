#pragma once
#include <windows.h>
#include <dwmapi.h>
#include <memory>
#include <chrono>
#include "ribbon.h"

// Owned top-level cover stays above the composition target. Animate only its
// small central band. Global opacity is composed by DWM over the live desktop.
namespace intro {
constexpr UINT tick=82;
inline HWND cover=nullptr,owner=nullptr;
inline std::unique_ptr<Art> art;
inline RECT strip{};
inline ULONGLONG started=0,reveal=0;
inline unsigned feedback=0,ready=0;
inline std::chrono::steady_clock::time_point triggered;
inline double feedbackMs=0,readyMs=0;
inline double elapsed(){
    return std::chrono::duration<double,std::milli>(std::chrono::steady_clock::now()-triggered).count();
}
inline bool motion=false,painted=false;
inline void opacity(int alpha){
    SetLayeredWindowAttributes(cover,0,BYTE(alpha),LWA_ALPHA);
}
inline LRESULT CALLBACK proc(HWND w,UINT msg,WPARAM a,LPARAM b) {
    if(msg==WM_CLOSE||(msg==WM_KEYDOWN&&a==VK_ESCAPE)){
        PostMessageW(owner,WM_CLOSE,0,0);return 0;
    }
    if(msg==WM_ERASEBKGND)return 1;
    if(msg!=WM_PAINT||!art)return DefWindowProcW(w,msg,a,b);
    PAINTSTRUCT ps{};
    auto dc=BeginPaint(w,&ps);
    RECT r{};GetClientRect(w,&r);
    auto draw=[&](RECT dst,int width,int height,const Pixel* p){
        BITMAPINFO bi{};
        bi.bmiHeader.biSize=sizeof(BITMAPINFOHEADER);
        bi.bmiHeader.biWidth=width;bi.bmiHeader.biHeight=-height;
        bi.bmiHeader.biBitCount=32;bi.bmiHeader.biPlanes=1;
        return StretchDIBits(dc,dst.left,dst.top,dst.right-dst.left,dst.bottom-dst.top,
                 0,0,width,height,p,&bi,DIB_RGB_COLORS,SRCCOPY)>0;
    };
    bool background=true;
    if(!EqualRect(&ps.rcPaint,&strip)){
        SetStretchBltMode(dc,HALFTONE);
        SetBrushOrgEx(dc,0,0,nullptr);
        background=draw(r,Art::W,Art::H,art->sky.data());
    }
    auto age=GetTickCount64()-started;
    art->render(motion?float(age):300.f);
    if(draw(strip,art->w,art->h,art->line.data())&&background&&!painted){
        painted=true;feedbackMs=elapsed();feedback=unsigned(feedbackMs+.5);
    }
    if(age>=1000&&!reveal){
        RECT hint=strip;
        hint.top=strip.top+(strip.bottom-strip.top)*3/4;
        SetBkMode(dc,TRANSPARENT);SetTextColor(dc,RGB(46,77,125));
        HFONT ft=CreateFontW(-MulDiv(14,GetDpiForWindow(w),96),0,0,0,FW_NORMAL,FALSE,FALSE,FALSE,
            DEFAULT_CHARSET,OUT_DEFAULT_PRECIS,CLIP_DEFAULT_PRECIS,CLEARTYPE_QUALITY,DEFAULT_PITCH,L"Segoe UI");
        auto old=ft?SelectObject(dc,ft):nullptr;
        DrawTextW(dc,L"正在打开回溯…   Esc 取消",-1,&hint,DT_SINGLELINE|DT_CENTER|DT_VCENTER);
        if(ft){SelectObject(dc,old);DeleteObject(ft);}
    }
    EndPaint(w,&ps);return 0;
}
inline void finish(){
    KillTimer(owner,tick);
    if(cover)DestroyWindow(cover);
    cover=nullptr;art.reset();
}
inline void begin(HWND host,RECT r,ULONGLONG at) {
    owner=host;started=at;reveal=0;painted=false;feedback=ready=0;feedbackMs=readyMs=0;
    BOOL animate=TRUE;
    motion=SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION,0,&animate,0)&&animate;
    WNDCLASSW cl{};cl.hInstance=GetModuleHandleW(nullptr);
    cl.lpfnWndProc=proc;cl.lpszClassName=L"LifeOS.Rewind.Entry";
    cl.hCursor=LoadCursorW(nullptr,MAKEINTRESOURCEW(32512));RegisterClassW(&cl);
    int width=r.right-r.left,height=r.bottom-r.top;
    if(width<360||height<200)return;
    art=std::make_unique<Art>(width,height);
    int x=(width-art->w)/2,y=(height-art->h)/2;
    strip={x,y,x+art->w,y+art->h};
    cover=CreateWindowExW(WS_EX_TOOLWINDOW|WS_EX_LAYERED|WS_EX_TOPMOST,
        cl.lpszClassName,L"LifeOS",WS_POPUP,r.left,r.top,width,height,
        host,nullptr,cl.hInstance,nullptr);
    if(!cover){art.reset();return;}
    BOOL disable=TRUE;
    DwmSetWindowAttribute(cover,DWMWA_TRANSITIONS_FORCEDISABLED,&disable,sizeof(disable));
    opacity(motion?58:255);
    ShowWindow(cover,SW_SHOW);SetForegroundWindow(cover);UpdateWindow(cover);
    if(!SetTimer(host,tick,motion?16:1050,nullptr))finish();
}
inline void behind(){
    // Keep the underlying surface eligible for painting while the cover is up.
    if(cover)opacity(254);
    SetWindowPos(owner,cover?cover:HWND_TOPMOST,0,0,0,0,SWP_NOMOVE|SWP_NOSIZE|SWP_NOACTIVATE|SWP_SHOWWINDOW);
}
inline void enter(){
    reveal=GetTickCount64();readyMs=elapsed();ready=unsigned(readyMs+.5);
    if(cover)SetWindowLongPtrW(cover,GWL_EXSTYLE,GetWindowLongPtrW(cover,GWL_EXSTYLE)|WS_EX_TRANSPARENT);
    SetForegroundWindow(owner);
    if(!motion||!SetTimer(owner,tick,16,nullptr))finish();
}
inline void update(){
    if(!cover)return;
    auto now=GetTickCount64(),age=now-started;
    if(reveal){
        float a=ramp(float(now-reveal)/145.f);
        if(a>=1){finish();return;}
        opacity(int(255*(1-a*a*(3-2*a))));
    }else{
        if(motion&&age<200&&!IsWindowVisible(owner))opacity(255-int(197*sq(1-ramp(float(age)/145))));
        InvalidateRect(cover,&strip,FALSE);
        if(age>=1200||!motion)KillTimer(owner,tick);
    }
}
}
