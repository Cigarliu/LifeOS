// Manual, foreground-only dual-display test. Compiled solely into the QA kit.
#include <windows.h>
#include <dwmapi.h>
#include <array>
#include <atomic>
#include <algorithm>
#include <cstdio>
#include <cmath>
namespace {
constexpr int width=400,height=88;
struct Card {
    HDC dc=CreateCompatibleDC(nullptr);
    HBITMAP bitmap=nullptr;
    void* pixels=nullptr;
    HGDIOBJ saved=nullptr;
    explicit Card(int code) {
        BITMAPINFO info{};
        auto& b=info.bmiHeader;
        b.biSize=sizeof b;b.biWidth=width;b.biHeight=-height;
        b.biPlanes=1;b.biBitCount=32;b.biCompression=BI_RGB;
        if(!dc)return;
        bitmap=CreateDIBSection(dc,&info,DIB_RGB_COLORS,&pixels,nullptr,0);
        if(!bitmap)return;
        saved=SelectObject(dc,bitmap);
        if(!saved){pixels=nullptr;return;}
        RECT box{0,0,width,height};
        FillRect(dc,&box,(HBRUSH)GetStockObject(WHITE_BRUSH));
        auto font=CreateFontW(-48,0,0,0,FW_NORMAL,FALSE,FALSE,FALSE,DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,CLIP_DEFAULT_PRECIS,ANTIALIASED_QUALITY,FIXED_PITCH,L"Consolas");
        if(!font){pixels=nullptr;return;}
        auto old=SelectObject(dc,font);
        wchar_t text[16]{};
        swprintf_s(text,L"%08d",code);
        if(!DrawTextW(dc,text,-1,&box,DT_CENTER|DT_VCENTER|DT_SINGLELINE|DT_NOPREFIX))pixels=nullptr;
        SelectObject(dc,old);DeleteObject(font);
        GdiFlush();
    }
    ~Card(){
        if(saved)SelectObject(dc,saved);
        if(bitmap)DeleteObject(bitmap);
        if(dc)DeleteDC(dc);
    }
};
struct Board { RECT rect{};HWND hwnd{};int code=0,round=0; };
std::array<Board,2> screens{};
bool stopped=false;
std::atomic<HWND> live[2]{};
int count=0;
BOOL CALLBACK screen(HMONITOR m,HDC,LPRECT,LPARAM){
    MONITORINFO mi{};mi.cbSize=sizeof mi;
    if(!GetMonitorInfoW(m,&mi)||++count>2)return FALSE;
    screens[(mi.dwFlags&MONITORINFOF_PRIMARY)?0:1].rect=mi.rcMonitor;
    return TRUE;
}
LRESULT CALLBACK proc(HWND hwnd,UINT msg,WPARAM wp,LPARAM lp){
    if(msg==WM_NCCREATE)SetWindowLongPtrW(hwnd,GWLP_USERDATA,(LONG_PTR)((CREATESTRUCTW*)lp)->lpCreateParams);
    auto board=(Board*)GetWindowLongPtrW(hwnd,GWLP_USERDATA);
    if(msg==WM_DISPLAYCHANGE||msg==WM_CLOSE||(msg==WM_KEYDOWN&&wp==VK_ESCAPE)){
        stopped=true;return 0;
    }
    if(board&&msg==WM_PAINT){
        PAINTSTRUCT ps{};HDC dc=BeginPaint(hwnd,&ps);
        RECT r{};GetClientRect(hwnd,&r);
        FillRect(dc,&r,(HBRUSH)GetStockObject(WHITE_BRUSH));
        if(board->code){
            Card card(board->code);
            if(!card.pixels||!BitBlt(dc,(r.right-width)/2,(r.bottom-height)/2,width,height,card.dc,0,0,SRCCOPY))stopped=true;
        }
        wchar_t status[120]{};
        if(board->code)swprintf_s(status,L"LifeOS    %02d / 50    ·    Esc 结束双屏测试",board->round);
        else swprintf_s(status,L"LifeOS    %s    ·    Esc 结束双屏测试",board->round?L"正在核对索引":L"正在准备");
        SetTextColor(dc,RGB(93,107,133));r.top+=48;
        DrawTextW(dc,status,-1,&r,DT_CENTER|DT_TOP|DT_SINGLELINE);
        EndPaint(hwnd,&ps);return 0;
    }
    return DefWindowProcW(hwnd,msg,wp,lp);
}
}
extern "C" void qa_close(){
    for(auto& ref:live)ref.store(nullptr);
    for(auto& b:screens)if(b.hwnd){DestroyWindow(b.hwnd);b.hwnd=nullptr;}
}
extern "C" int qa_open(){
    SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    if(!EnumDisplayMonitors(nullptr,nullptr,screen,0)||count!=2)return 5;
    if(MessageBoxW(nullptr,L"将全屏显示 50 轮测试数字，临时采集两块真实桌面约 7 分钟。请关掉敏感窗口和通知，保持桌面解锁。\n\n只用内存测试库，报告只写测试数字和统计。按 Esc 中止。开始测试？",
        L"LifeOS · 双屏记录与检索验证",MB_OKCANCEL|MB_DEFBUTTON2|MB_ICONINFORMATION|MB_TOPMOST)!=IDOK)return 6;
    WNDCLASSW wc{};wc.hInstance=GetModuleHandleW(nullptr);wc.lpfnWndProc=proc;
    wc.lpszClassName=L"LifeOS.QA.Evidence";wc.hCursor=LoadCursorW(nullptr,MAKEINTRESOURCEW(32512));
    if(!RegisterClassW(&wc))return 7;
    for(auto& b:screens){
        auto r=b.rect;
        if(r.right-r.left<640||r.bottom-r.top<480)return 5;
        b.hwnd=CreateWindowExW(WS_EX_TOPMOST,wc.lpszClassName,L"LifeOS QA",WS_POPUP,r.left,r.top,
            r.right-r.left,r.bottom-r.top,nullptr,nullptr,wc.hInstance,&b);
        if(!b.hwnd)return 7;
        ShowWindow(b.hwnd,SW_SHOW);UpdateWindow(b.hwnd);
    }
    SetForegroundWindow(screens[0].hwnd);
    for(int i=0;i<2;i++)live[i].store(screens[i].hwnd);
    return FAILED(DwmFlush())||stopped?7:0;
}
extern "C" int qa_draw(int a,int b,int round){
    for(int i=0;i<2;i++){
        auto& s=screens[i];s.code=i?b:a;s.round=round;
        if(!RedrawWindow(s.hwnd,nullptr,nullptr,RDW_INVALIDATE|RDW_UPDATENOW))return 0;
    }
    return SUCCEEDED(DwmFlush())&&!stopped;
}
// Run on both the message pump and the capture owner. The handles are
// published only after consent and invalidated before either HWND is closed.
extern "C" int qa_foreground(){
    HWND front=GetForegroundWindow();
    bool ours=false;
    for(auto& ref:live){
        HWND w=ref.load();
        if(!w||!IsWindowVisible(w)||IsIconic(w))return 0;
        if(front==w)ours=true;
    }
    return ours&&!(GetAsyncKeyState(VK_ESCAPE)&0x8000);
}
extern "C" int qa_active(){
    MSG m{};
    while(PeekMessageW(&m,nullptr,0,0,PM_REMOVE)){TranslateMessage(&m);DispatchMessageW(&m);}
    return !stopped&&qa_foreground();
}
// Compare the actual decoded glyphs against a freshly rendered reference.
// Foreground overlap avoids accepting a blank page with a high average PSNR.
extern "C" double qa_match(const unsigned char* data,int w,int h,int code){
    if(!data||w<width||h<height)return 0;
    Card ref(code);
    if(!ref.pixels)return 0;
    auto p=(unsigned char*)ref.pixels;
    int ink=0,delta=0;
    double squared=0;
    for(int y=0;y<height;y++)for(int x=0;x<width;x++){
        int a=p[(y*width+x)*4];
        int b=data[((y+(h-height)/2)*w+x+(w-width)/2)*4+1];
        ink+=a<128;delta+=((a<128)!=(b<128));
        squared+=(a-b)*(a-b);
    }
    if(ink<500||delta>ink*.055)return 0;
    return 10*std::log10(255.*255*width*height/std::max(squared,1.));
}
extern "C" int qa_reference_test(){
    Card a(37462982);
    auto p=(unsigned char*)a.pixels;
    if(!p||qa_match(p,width,height,37462982)<60||qa_match(p,width,height,37462983)>0)return 0;
    std::fill_n(p,width*height*4,255);
    return qa_match(p,width,height,37462982)==0;
}
// CI exercises the same glyph source off-screen. No display enumeration,
// capture, interaction or profile access.
extern "C" int qa_fixture(unsigned char* frame, int code) {
    Card a(code);
    if(!a.pixels)return 0;
    for(int y=0;y<height;y++){
        auto offset=((480-height)/2+y)*640+(640-width)/2;
        std::copy_n((unsigned char*)a.pixels+y*width*4,width*4,frame+offset*4);
    }
    return 1;
}
