// Native overlay. All content is scoped to one foreground session.
#include <windows.h>
#include <windowsx.h>
#include <shellapi.h>
#include <shlwapi.h>
#include <wtsapi32.h>
#include <roapi.h>
#include <wrl.h>
#include <d3d11.h>
#include <d3d11_4.h>
#include <dxgi1_4.h>
#include <dcomp.h>
#include <initguid.h>
#include <d2d1_1.h>
#include <d2d1effects.h>
#include <dwrite.h>
#include <wincodec.h>
#include <wincrypt.h>
#include <imm.h>
#include <compressapi.h>
#include <chrono>
#include <cstdio>
#include <string>
#include <memory>
#include <deque>
#include <array>
#include <vector>
#include <map>
#include <set>
#include <tuple>
#include <algorithm>
#include <utility>
#include <functional>
#include <cmath>
#include <cwctype>
#include <ctime>
#include <stdexcept>
#include <sstream>
#include <fstream>
#include <iomanip>
#include <filesystem>
#include <psapi.h>
#include "intro.h"
#include "shortcuts.h"
#include "tray_menu.h"
#include "playback.h"
#include "telemetry.h"
#include <tlhelp32.h>
#undef small
#undef DrawText
using Microsoft::WRL::ComPtr;
using std::string;
using std::wstring;
using std::vector;
using Bytes=vector<BYTE>;
using Complete=void(*)(unsigned,int);
using Picked=void(*)(const wchar_t*,size_t);
extern "C" bool choose_history(HWND,Picked);
extern "C" void border_dialog(unsigned request,Complete complete) noexcept;
#include "view.h"
namespace {
namespace fs=std::filesystem;
using Clock=std::chrono::steady_clock;
const auto epoch=Clock::now();
double ms(){return std::chrono::duration<double,std::milli>(Clock::now()-epoch).count();}
void ensure(bool value,const string& why){if(!value)throw std::runtime_error(why);}
void checkHr(HRESULT value,const char* label,int n){
    if(FAILED(value)){char s[450];sprintf_s(s,"L%d %.340s 0x%08lx",n,label,(unsigned long)value);throw std::runtime_error(s);}
}
#define OK(x) checkHr((x),#x,__LINE__)
wstring wide(const string& s){
    int n=MultiByteToWideChar(CP_UTF8,0,s.data(),int(s.size()),nullptr,0);
    wstring w(n,0);if(n)MultiByteToWideChar(CP_UTF8,0,s.data(),int(s.size()),w.data(),n);
    return w;
}
string utf(const wstring& w){
    int n=WideCharToMultiByte(CP_UTF8,0,w.data(),int(w.size()),nullptr,0,nullptr,nullptr);
    string s(n,0);if(n)WideCharToMultiByte(CP_UTF8,0,w.data(),int(w.size()),s.data(),n,nullptr,nullptr);
    return s;
}
#include "layout.inc"
const string& nativeStyle(){
    static const auto commands=[]{
        if(styleLen==sizeof layoutBytes)return string(reinterpret_cast<const char*>(layoutBytes),styleLen);
        string text(styleLen,0);
        DECOMPRESSOR_HANDLE h{};SIZE_T n=0;
        ensure(CreateDecompressor(COMPRESS_ALGORITHM_XPRESS_HUFF,nullptr,&h),"layout codec");
        BOOL ok=Decompress(h,const_cast<BYTE*>(layoutBytes),sizeof layoutBytes,text.data(),text.size(),&n);
        CloseDecompressor(h);ensure(ok&&n==styleLen,"layout length");return text;
    }();
    return commands;
}
constexpr int W=1440,H=900;
constexpr UINT TRAY=WM_APP+1, SEND=WM_APP+2, TOGGLE=WM_APP+3, STATUS=WM_APP+4, SHOW=WM_APP+5;
const wchar_t cls[]=L"LifeOS.Rewind.4";
HWND host{};
SRWLOCK delivery=SRWLOCK_INIT;
bool accepting=false;
constexpr UINT RETRY_SESSION=85;
bool sessionReady=false;
NOTIFYICONDATAW icon{sizeof(icon)};
wstring testDir;
void (*receive)(const char*);
Complete consent{};
Picked selected{};
bool welcoming=false,wantSettings=false,dialogOpen=false,entered=false;
bool changingArchive=false;
constexpr UINT PICK=WM_APP+9, FIRST=WM_APP+11, WATCHDOG=83;
bool open=false,paused=false,locked=false,failed=false,authorizing=false;
int generation=0,lab=0;
constexpr UINT CLOSEPAGE=WM_APP+13, KEYWAIT=84;
shortcuts::Bindings bindings;
shortcuts::Gate gate;
wstring shortcut_text(unsigned i){
    wchar_t text[128]{};
    bindings_text(&bindings,i,text,128);
    return text;
}
int listening=-1;
ComPtr<ID3D11Device> gpu;
int rebuilds=0;
string panel;
double reveal=-1000;
bool isolated=false;
struct OpenTiming {
    bool reused=false;
    double graphics=-1,timeline=-1,requested=-1,decoded=-1,presented=-1;
    double canvas=-1;
};
OpenTiming opening;
uint64_t presentCount=0;
double lastPairReady=-1,coalesceUntil=-1;
#ifdef LIFEOS_ACCEPTANCE
static bool checkTransparency=false;
#endif
#include "model.h"
#include "presenter.h"
#include "paint.h"
#include "input.h"
void dispatch(const string& text){
    OwnedMessage p(view_parse(text.c_str()),view_drop);
    model.update(Json{p.get()});
}
void endListen(){listening=-1;KillTimer(host,KEYWAIT);}
void keyState(int result=-1){
    if(!open||(welcoming&&!testDir.empty()))return;
    char data[256]{};
    sprintf_s(data,"{\"type\":\"keys\",\"values\":[%lu,%lu],\"active\":[%d,%d],\"result\":%d,\"ignored\":%u}",
        bindings.key[0],bindings.key[1],int(bindings.id[0]!=0),int(bindings.id[1]!=0),result,gate.ignored);
    dispatch(data);
}
std::wstring labTip(){
    return bindings.id[0]?L"按 "+shortcut_text(0)+L" 可中止。":L"打开托盘菜单可中止。";
}
UINT taskbar=0;
HICON glyph(bool idle) {
    DWORD rgba[32*32]{};
    for(int y=4;y<28;y++) for(int x=1;x<31;x++)
        for(int i=0;i<2;++i) if(x>=i*12+1+abs(y-16)*13/12 && x<18+i*12)
            rgba[y*32+x]=idle?0xffffaf47:(i?0xff7552fa:0xff1875fe);
    BYTE mask[128]{};
    ICONINFO ii{TRUE,0,0,CreateBitmap(32,32,1,1,mask),CreateBitmap(32,32,1,32,rgba)};
    HICON result=CreateIconIndirect(&ii);
    DeleteObject(ii.hbmMask);DeleteObject(ii.hbmColor);return result;
}
void tray(bool add=false,const wchar_t* balloon=nullptr){
    if(!testDir.empty())return;
    if(icon.hIcon)DestroyIcon(icon.hIcon);
    icon.hWnd=host; icon.uID=1;icon.uCallbackMessage=TRAY;
    icon.uFlags=NIF_MESSAGE|NIF_ICON|NIF_TIP;
    icon.hIcon=glyph(paused||failed||open||locked||authorizing);
    std::wstring tip;
    if(lab)tip=L"LifeOS · 双屏对比中 · "+labTip();
    else if(authorizing)tip=L"LifeOS · 等待记录方式确认，采集暂停";
    else if(failed)tip=L"LifeOS · 采集异常，请打开硬件诊断";
    else if(paused)tip=L"LifeOS · 已暂停";
    else if(open||locked)tip=L"LifeOS · 暂停采集";
    else tip=L"LifeOS · 自动记录中 · "+(bindings.id[0]?shortcut_text(0):L"单击打开回溯");
    wcscpy_s(icon.szTip,tip.c_str());
    if(balloon){
        icon.uFlags|=NIF_INFO;
        wcscpy_s(icon.szInfoTitle,L"LifeOS · 时光回溯");
        wcscpy_s(icon.szInfo,balloon);icon.dwInfoFlags=NIIF_INFO;
    }
    Shell_NotifyIconW(add?NIM_ADD:NIM_MODIFY,&icon);
}
// The terminal service may not have initialized during Windows sign-in.
// Fail closed, keep the tray available and start the recorder only once.
void startSession(){
    if(sessionReady)return;
    if(WTSRegisterSessionNotification(host,NOTIFY_FOR_THIS_SESSION)){
        KillTimer(host,RETRY_SESSION);sessionReady=true;
        receive("{\"cmd\":\"start\"}");
        return;
    }
    if(!SetTimer(host,RETRY_SESSION,3000,nullptr))throw std::runtime_error("session retry");
}
void changeKey(int slot,DWORD value){
    endListen();
    auto result=bindings_change(&bindings,slot,value,testDir==L"bridge");
    const auto now=GetTickCount64();
    gate_hold(&gate,0,now);gate_hold(&gate,1,now);
    keyState(result);
    if(result==0)tray();
}
bool keyCommand(const wchar_t* p){
    if(!open||!entered||locked||dialogOpen||welcoming||(!testDir.empty()&&testDir!=L"bridge"))return false;
    if(!wcscmp(p,L"keyCancel")){endListen();return true;}
    if(!wcscmp(p,L"keyWatch0")||!wcscmp(p,L"keyWatch1")){
        listening=p[8]-L'0';
        if(!SetTimer(host,KEYWAIT,12000,nullptr)){endListen();keyState(5);}
        return true;
    }
    if(!wcsncmp(p,L"keySet0:",8)||!wcsncmp(p,L"keySet1:",8)){
        wchar_t* end=nullptr;
        DWORD n=wcstoul(p+8,&end,10);
        changeKey(p[6]-L'0',end&&!*end?n:0);
        return true;
    }
    return false;
}
void releaseGraphics(bool keep=false);
void beginDevice();
void resetMonitor();
void send(const string& cmd){
    if(isolated||!open||locked)return;
    if(welcoming){
        if(cmd==R"({"cmd":"privacy"})")receive(cmd.c_str());
        else if(cmd=="close")PostMessageW(host,FIRST,generation,0);
        else if(entered&&(cmd=="startDDA"||cmd=="startWGC"))PostMessageW(host,FIRST,generation,cmd=="startDDA"?3:2);
        return;
    }
    if(cmd=="close"){PostMessageW(host,CLOSEPAGE,generation,0);return;}
    if(cmd=="quit"){PostQuitMessage(0);return;}
    if(cmd=="chooseFolder"){
        if(selected&&testDir.empty()&&entered)PostMessageW(host,PICK,generation,0);
        return;
    }
    if(cmd.starts_with("key")){keyCommand(wide(cmd).c_str());return;}
    if(cmd.empty()||cmd[0]!='{')return;
    const bool moving=cmd.starts_with("{\"cmd\":\"moveApproved\"");
    if(moving||cmd.starts_with("{\"cmd\":\"erase\"")){
        model.forgetAsk();
        // Don't leave the outgoing archive in a swap chain while migrating or
        // deleting it. Cover the transition with artwork, never a screen grab.
        changingArchive=true;
        int page=generation;
        RECT bounds{};GetWindowRect(host,&bounds);
        intro::finish();intro::triggered=Clock::now();
        intro::begin(host,bounds,GetTickCount64(),moving?L"正在迁移本地历史…":L"正在更新本地历史…");
        if(!open||locked||generation!=page)return;
        releaseGraphics();resetMonitor();
        Model cleared;
        cleared.startup=model.startup;cleared.login=model.login;
        cleared.textId=model.textId+1;cleared.findId=model.findId+1;
        cleared.sheet=moving?"settings":"privacy";
        model=std::move(cleared);keyState();
        // The serial history worker adopts this revision when it reaches
        // the mutation. Queued replies for the outgoing library are stale.
        auto revised=cmd.substr(0,cmd.size()-1)+",\"page\":"+std::to_string(++generation)+"}";
        receive(revised.c_str());
        beginDevice();return;
    }
    if(cmd.starts_with("{\"cmd\":\"retention\"")){
        model.forgetAsk();model.saved={};
        forgetFrames();surface.layouts.clear();surface.clearAskMarkdown();surface.badges.clear();model.timelineReady=false;
    }
    receive(cmd.c_str());
}
#include "graphics.h"
void dismiss(int choice=0,bool reuse=true){
    if(!open){if(!reuse)releaseGraphics();return;}
    const bool initial=welcoming;
    if(locked)model.forgetAsk();else model.suspendAsk();
    const bool retain=reuse&&entered&&!initial&&!locked&&!rebuilds&&model.timelineReady&&!changingArchive;
    welcoming=false;open=false;entered=false;changingArchive=false;++generation;
    endListen();gate_settle(&gate,GetTickCount64());
    KillTimer(host,WATCHDOG);
    if(GetCapture()==host)ReleaseCapture();
    intro::finish();wantSettings=false;
    ShowWindow(host,SW_HIDE);
    releaseGraphics(retain);resetMonitor();model=Model{};dirty=false;panel.clear();
    if(initial){
        if(consent)consent(0,locked?0:choice);
        if(testDir==L"welcome")PostQuitMessage(0);
    }else if(testDir.empty()||testDir==L"measure")receive("{\"cmd\":\"hide\"}");
    tray();
}
void fault(const char* error){
    fprintf(stderr,"LifeOS native error: %s\n",error);
    dismiss(0,false);
    if(!testDir.empty())PostQuitMessage(2);
    else tray(false,L"回溯界面已安全收回。请再次呼出，或检查图形设备。");
}
void present(){
    entered=true;KillTimer(host,WATCHDOG);gate_settle(&gate,GetTickCount64());
    keyState();
    intro::enter();SetFocus(host);
    if(!welcoming)dispatch("{\"type\":\"enter\",\"feedback\":"+std::to_string(intro::feedback)+",\"ready\":"+std::to_string(intro::ready)+",\"settings\":"+std::to_string(int(wantSettings))+"}");
    wantSettings=false;
    if(!testDir.empty())fprintf(stderr,"Entry %u ms, ready %u ms\n",intro::feedback,intro::ready);
}
void launch(){
    if(locked||open||dialogOpen)return;
    intro::triggered=std::chrono::steady_clock::now();
    opening=OpenTiming{};
    auto at=GetTickCount64();entered=false;
    open=true;gate_start(&gate);int gen=++generation;rebuilds=0;reveal=-1000;
    model=Model{};
    if(!welcoming){
        send("{\"cmd\":\"show\",\"page\":"+std::to_string(gen)+"}");
        send("{\"cmd\":\"ready\"}");
    }else{model.sheet="welcome";keyState();}
    beginDevice();
    POINT pt{};GetCursorPos(&pt);
    MONITORINFO mi{sizeof(mi)};
    GetMonitorInfoW(MonitorFromPoint(pt,MONITOR_DEFAULTTOPRIMARY),&mi);
    RECT r=mi.rcMonitor;
    if(!testDir.empty()&&testDir!=L"measure")r={0,0,W,H};
    intro::begin(host,r,at);
    if(!open||gen!=generation)return; // cancelled by a nested activation
    SetWindowPos(host,HWND_TOPMOST,r.left,r.top,r.right-r.left,r.bottom-r.top,SWP_NOACTIVATE);
    if(testDir.empty())tray();
    ensure(SetTimer(host,WATCHDOG,8000,nullptr)!=0,"open watchdog");
    repaint();
}
static bool instrument=false;
static double lastStats=-10000;
static wstring baseDiagnostics;
void resetMonitor(){instrument=false;baseDiagnostics.clear();}
static void diagnostics(){
    if(model.sheet!="diag"){
        if(instrument){telemetry::stop();instrument=false;model.diagnostics=baseDiagnostics;}
        return;
    }
    if(!instrument){
        telemetry::start();instrument=true;lastStats=-10000;
        baseDiagnostics=model.diagnostics;
    }
    if(ms()-lastStats<1000)return;
    lastStats=ms();
    const auto v=telemetry::poll();
    auto val=[](double d){return d<0?L"缺测":std::to_wstring(int(d+.5));};
    auto stats=playback::stats();
    auto label=stats.warps?L"软件 WARP":L"硬件 D3D11";
    model.diagnostics=baseDiagnostics+L"\n原生回溯    "+label+L" · Direct2D / DirectWrite / DComp\n"+
        wide(decoder)+L"\n独立 / 共享显存 (MiB)    "+val(v.dedicated)+L" / "+val(v.shared)+
        L"\n解码 / 视频处理 / 3D / 拷贝 (%)    "+val(v.decode)+L" / "+val(v.processing)+L" / "+val(v.gpu3d)+L" / "+val(v.copy)+
        L"\nPDH 状态    "+std::to_wstring(v.status)+L" · 取消过期请求 "+std::to_wstring(stats.cancelled);
    repaint();
}
double lastDraw=-1000;
bool animate(){return open&&entered&&!dialogOpen&&model.timelineReady&&(model.playing||model.gliding||model.scrolling()||model.askAnimating()||ms()-reveal<145);}
static void recoverDevice(const char* reason){
    if(++rebuilds>1)throw std::runtime_error(reason);
    fprintf(stderr,"Recreate composition device: %s\n",reason);
    releaseGraphics();instrument=false;opening.reused=false;
    beginDevice();repaint();
}
void render(){
    if(!open||!gpu||dialogOpen)return;
    if(!welcoming&&!model.timelineReady)return;
    diagnostics();
    if(model.scrolling()||model.askAnimating()||(model.askPulsing()&&ms()-lastDraw>=50))repaint();
    if(model.moving()&&model.tick())repaint();
    model.checkWindow();
    if(coalesceUntil>=0&&ms()>=coalesceUntil)repaint();
    if(!dirty&&ms()-reveal>=145)return;
    dirty=false;
    if(model.onSearch()){
        model.clipBottom=std::clamp(surface.viewport().bottom-18.f,model.clipTop+320.f,model.clipTop+model.rowPitch*3);
        model.advanceScroll();
        model.moreResults();
    }
    scheduleFrames();
    try{
        // Start the first decode as soon as both its timeline and device
        // exist, overlapping MF startup with DComp, fonts and static paths.
        if(!surface.chain){
            surface.open(host,gpu.Get(),std::move(resuming));
            if(!entered)opening.canvas=intro::elapsed();
            if(!entered||changingArchive)intro::behind();
        }
        coalesceUntil=-1;
        if(!complete()){
            if(!entered||changingArchive)return;
            // A fast seek can finish in the same refresh. Don't queue a
            // redundant Present of the old picture ahead of the new pair.
            // New mouse moves replace the target, never extend the budget.
            if(model.sheet=="-"&&!model.playing&&!model.gliding&&pendingSince>=0&&ms()<pendingSince+7){
                coalesceUntil=pendingSince+7;
                return;
            }
        }
        if(panel!=model.panel()){
            panel=model.panel();surface.hover.clear();
            reveal=entered&&intro::motion&&panel!="-"?ms():-1000;
        }
        float t=std::clamp(float((ms()-reveal)/145.),0.f,1.f);
        surface.native(1-(1-t)*(1-t)*(1-t));
    }catch(const std::exception& e){
        recoverDevice(e.what());return;
    }
    lastDraw=ms();
    queueAhead();
    if(!entered){opening.presented=intro::elapsed();present();}
    else if(changingArchive){changingArchive=false;intro::enter();SetFocus(host);}
}
void pause(){receive("{\"cmd\":\"pause\"}");}
void menu(){
    const auto status=lab?L"双屏对比中":authorizing?L"等待确认":failed?L"采集异常":
        paused?L"已暂停":locked||open?L"暂停采集":L"正在记录";
    const auto toggleKey=shortcut_text(0),pauseKey=shortcut_text(1);
    const int choice=tray_show(host,paused,welcoming,status,toggleKey.c_str(),pauseKey.c_str());
    if(welcoming){if(choice==2)dismiss();if(choice==3)PostQuitMessage(0);return;}
    if(choice==4){
        if(open&&entered)dispatch("{\"type\":\"settings\"}");
        else {wantSettings=true;launch();}
    }
    if(choice==1)launch();if(choice==2)pause();if(choice==3)PostQuitMessage(0);
}
LRESULT handle(HWND w,UINT msg,WPARAM a,LPARAM b){
    if(testDir!=L"measure"&&open&&entered&&surface.chain&&!locked&&!dialogOpen&&!changingArchive&&input(w,msg,a,b))return 0;
    if(taskbar&&msg==taskbar){tray(true);return 0;}
    switch(msg){
    case WM_ERASEBKGND:return TRUE;
    case WM_SIZE: if(open&&gpu&&surface.chain&&a!=SIZE_MINIMIZED&&LOWORD(b)>0&&HIWORD(b)>0){
        if(surface.width!=LOWORD(b)||surface.height!=HIWORD(b)){surface.open(host,gpu.Get());repaint();}
    }return 0;
    case WM_DPICHANGED: if(open&&entered){
        MONITORINFO mi{sizeof(mi)};
        if(GetMonitorInfoW(MonitorFromWindow(w,MONITOR_DEFAULTTONEAREST),&mi)){
            auto r=mi.rcMonitor;SetWindowPos(w,nullptr,r.left,r.top,r.right-r.left,r.bottom-r.top,SWP_NOZORDER|SWP_NOACTIVATE);
        }
    }return 0;
    case WM_MEASUREITEM: if(tray_measure(reinterpret_cast<MEASUREITEMSTRUCT*>(b)))return TRUE;break;
    case WM_DRAWITEM: if(tray_draw(reinterpret_cast<DRAWITEMSTRUCT*>(b)))return TRUE;break;
    case FIRST:
        if(welcoming&&open&&int(a)==generation)dismiss(int(b));
        return 0;
    case PICK:
        if(!dialogOpen&&!welcoming&&selected&&open&&!locked&&int(a)==generation){
            dialogOpen=true;
            if(!choose_history(host,selected)&&open)dispatch("{\"message\":\"无法打开系统目录选择器，请重试。\"}");
            dialogOpen=false;
        }
        return 0;
    case WM_APP+7:{
        if(!consent||!testDir.empty())return 0;
        if(locked){consent(unsigned(a),E_ABORT);return 0;}
        if(dialogOpen||welcoming){consent(unsigned(a),E_ABORT);return 0;}
        if(open)dismiss();
        authorizing=true;tray();
        if(b==2){
            welcoming=true;
            launch();
        }else{
            // Windows owns the actual permission request. The app confirmation
            // already ran in settings, or this is revalidation of a saved grant.
            dialogOpen=true;
            border_dialog(unsigned(a),consent);
            dialogOpen=false;
        }
        return 0;
    }
    case WM_APP+10:{
        const int code=static_cast<int>(a);
        lab=code>0?code:0;
        const std::wstring msg=L"双屏对比即将开始，个人历史已暂停。"+labTip();
        tray(false,code==4?msg.c_str():
            code==1?L"A · WGC 基线，约 60 秒。请正常使用两块屏幕。":
            code==2?L"B · WGC 限频，约 60 秒。请重复相同操作。":
            code==3?L"C · DXGI 桌面复制，约 60 秒。请重复相同操作。":
            code==-1?L"已中止双屏采集对比。":code==-2?L"请在硬件诊断中查看对比结果或错误。":L"对比结束，已生成本地 HTML 报告。");
        return 0;
    }
    case WM_APP+8:{
        authorizing=false;
        tray(false,a==1?L"Windows 已允许。新建采集会话时将为每屏请求无黄边。":
                   a==2?L"已保留采集边框，可在硬件诊断中修改。":
                   a==3?L"未取得无黄边权限，将保留黄边。请查看硬件诊断。":nullptr);
        return 0;
    }
    case WM_CLOSE: dismiss();return 0;
    case WM_KEYDOWN: if(a==VK_ESCAPE)dismiss();return 0;
    case CLOSEPAGE: if(open&&int(a)==generation)dismiss();return 0;
    case WM_HOTKEY: case TOGGLE:{
        const int action=msg==TOGGLE?0:bindings_lookup(&bindings,a,b);
        if(action<0||locked||dialogOpen)return 0;
        if(listening>=0&&open&&entered){
            changeKey(listening,bindings.key[action]);return 0;
        }
        if(!gate_accept(&gate,action,GetTickCount64(),DWORD(GetMessageTime())))return 0;
        if(action==1){if(welcoming)dismiss();else pause();}
        else if(open)dismiss();else launch();
        return 0;
    }
    case SHOW: launch();return 0;
    case WM_DISPLAYCHANGE:
        discardWarm();
        if(open&&(testDir.empty()||testDir==L"measure"))dismiss(0,false);
        return 0;
    case WM_DEVICECHANGE: discardWarm();break;
    case WM_POWERBROADCAST:
        if(a==PBT_APMSUSPEND)dismiss(0,false);
        return TRUE;
    case WM_ENDSESSION: if(a){dismiss(0,false);PostQuitMessage(0);}return 0;
    case WM_WTSSESSION_CHANGE:{
        static bool disconnected=false,sessionLocked=false;
        if(a==WTS_SESSION_LOCK)sessionLocked=true;
        if(a==WTS_SESSION_UNLOCK)sessionLocked=false;
        if(a==WTS_CONSOLE_DISCONNECT||a==WTS_REMOTE_DISCONNECT)disconnected=true;
        if(a==WTS_CONSOLE_CONNECT||a==WTS_REMOTE_CONNECT)disconnected=false;
        if(locked==(sessionLocked||disconnected))return 0;
        if(sessionLocked||disconnected){
            locked=true;receive("{\"cmd\":\"lock\"}");dismiss(0,false);tray();
        }else if(a==WTS_SESSION_UNLOCK||a==WTS_CONSOLE_CONNECT||a==WTS_REMOTE_CONNECT){
            locked=false;receive("{\"cmd\":\"unlock\"}");tray();
        }return 0;}
    case TRAY: if(b==WM_LBUTTONUP)launch();else if(b==WM_RBUTTONUP)menu();return 0;
    case STATUS:{
        bool notify=!failed&&b;paused=a!=0;failed=b!=0;
        tray(false,notify?L"采集未就绪。请打开回溯，查看右上角的硬件诊断。":nullptr);return 0;}
    case SEND:{
        OwnedMessage p(reinterpret_cast<void*>(b),view_drop);
        if(!open||locked||(a&&a!=WPARAM(generation)))return 0;
        Json j{p.get()};
        if(welcoming&&j["type"].str()!="privacy")return 0;
        if(j["type"].str()=="frame"){if(!model.measured(j))acceptFrame(j);}
        else {
            if(j["type"].str()=="timeline"&&instrument){instrument=false;telemetry::stop();}
            model.update(j);
            if(!entered&&opening.timeline<0&&model.timelineReady)opening.timeline=intro::elapsed();
            if(entered&&!model.timelineReady&&!j["message"].str().empty())send("{\"cmd\":\"ready\"}");
        }
        return 0;}
    case WM_TIMER:
        if(a==RETRY_SESSION&&testDir.empty())startSession();
        else if(a==EXPIRE_DEVICE)expireWarm(GetTickCount64());
        else if(a==intro::tick)intro::update();
        else if(a==KEYWAIT){if(listening>=0){endListen();keyState(5);}}
        else if(a==WATCHDOG){
            if(open&&!entered&&GetTickCount64()-intro::started>=7950){
                dismiss();tray(false,L"回溯加载超时，已取消本次打开。请重新呼出。");
                if(!testDir.empty())PostQuitMessage(12);
            }
        }
        else if(a==1&&!testDir.empty())PostQuitMessage(9);
        return 0;
    }
    return DefWindowProcW(w,msg,a,b);
}
LRESULT CALLBACK proc(HWND w,UINT msg,WPARAM a,LPARAM b){
    try{return handle(w,msg,a,b);}
    catch(const std::exception& e){fault(e.what());return 0;}
}
#ifdef LIFEOS_ACCEPTANCE
#include "../qa/gestures.h"
#include "../qa/desktop.h"
#include "../qa/measure.h"
#endif

}
extern "C" int request_border(unsigned serial,int ask){
    return consent&&testDir.empty()&&PostMessageW(host,WM_APP+7,serial,ask);
}
extern "C" void lab_stage(int code){
    if(testDir.empty())PostMessageW(host,WM_APP+10,code,0);
}
extern "C" int view_report(const wchar_t* path){
    if(!testDir.empty()||!path||PathIsRelativeW(path)||_wcsicmp(PathFindExtensionW(path),L".html"))return 0;
    return INT_PTR(ShellExecuteW(nullptr,L"open",path,nullptr,nullptr,SW_SHOWNORMAL))>32;
}
extern "C" void border_notice(int code){
    if(testDir.empty())PostMessageW(host,WM_APP+8,code,0);
}
extern "C" void post_json(void* json, unsigned page){
    OwnedMessage p(json,view_drop);
    AcquireSRWLockShared(&delivery);
    if(accepting&&PostMessageW(host,SEND,page,(LPARAM)p.get()))p.release();
    ReleaseSRWLockShared(&delivery);
}
extern "C" void update_tray(int stopped,int error){PostMessageW(host,STATUS,stopped,error);}
extern "C" void privacy_set_owner(HWND);
extern "C" int copy_text(const char* text){
    auto w=wide(text);
    size_t n=(w.size()+1)*sizeof(wchar_t);
    HGLOBAL h=GlobalAlloc(GMEM_MOVEABLE,n); if(!h)return 0;
    void* p=GlobalLock(h);if(!p){GlobalFree(h);return 0;}
    memcpy(p,w.c_str(),n);GlobalUnlock(h);
    if(OpenClipboard(host)){if(EmptyClipboard()&&SetClipboardData(CF_UNICODETEXT,h))h=nullptr;CloseClipboard();}
    if(h)GlobalFree(h);
    return h==nullptr;
}
extern "C" int shell(const wchar_t* qa,void(*cb)(const char*),Complete report,Picked pick){
    SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    if(FAILED(RoInitialize(RO_INIT_SINGLETHREADED)))return 1;
    testDir=qa;receive=cb;consent=report;selected=pick;
    WNDCLASSW wc{};wc.hInstance=GetModuleHandleW(nullptr);wc.lpfnWndProc=proc;
    wc.lpszClassName=cls;wc.hCursor=LoadCursorW(nullptr,MAKEINTRESOURCEW(32512));
    wc.style=CS_DBLCLKS;
    RegisterClassW(&wc);
    host=CreateWindowExW(WS_EX_TOOLWINDOW|WS_EX_TOPMOST|WS_EX_NOREDIRECTIONBITMAP,cls,L"LifeOS",WS_POPUP,
        0,0,10,10,nullptr,nullptr,wc.hInstance,nullptr);
    if(!host)return 1;
    privacy_set_owner(host);
    AcquireSRWLockExclusive(&delivery);accepting=true;ReleaseSRWLockExclusive(&delivery);
    BOOL disable=TRUE;
    DwmSetWindowAttribute(host,DWMWA_TRANSITIONS_FORCEDISABLED,&disable,sizeof(disable));
    MSG msg{};
    try{
    if(testDir.empty()){
        taskbar=RegisterWindowMessageW(L"TaskbarCreated");

        HKEY reg{};
        RegCreateKeyExW(HKEY_CURRENT_USER,L"Software\\LifeOS\\Rewind",0,nullptr,0,
            KEY_QUERY_VALUE|KEY_SET_VALUE,nullptr,&reg,nullptr);
        bindings_init(&bindings,host,reg);
        authorizing=true;
        tray(true,bindings.id[0]&&bindings.id[1]?nullptr:L"快捷键被占用。请从托盘打开设置，更换快捷键。");
        startSession();
        if(!sessionReady)tray(false,L"正在等待 Windows 会话服务，未开始记录。");
    }else{
        if(testDir==L"bridge")bindings_init(&bindings,host,nullptr);
#ifdef LIFEOS_ACCEPTANCE
        if(testDir==L"bridge")exerciseStandby();
#endif
        if(testDir==L"measure"){
            if(!WTSRegisterSessionNotification(host,NOTIFY_FOR_THIS_SESSION))throw std::runtime_error("Session lock notification failed");
            if(auto active=FindWindowW(cls,nullptr);active&&active!=host)throw std::runtime_error("LifeOS is running");
        }
        welcoming=testDir==L"welcome";SetTimer(host,1,testDir==L"measure"?180000:60000,nullptr);launch();
    }
    for(bool quit=false;!quit;){
        for(int i=0;i<48&&PeekMessageW(&msg,nullptr,0,0,PM_REMOVE);i++){
            if(msg.message==WM_QUIT){quit=true;break;}
            TranslateMessage(&msg);DispatchMessageW(&msg);
        }
        if(quit)break;
        if(animate()&&surface.waitForPlay())continue;
        if(animate()&&surface.pace&&!surface.clocked){
            auto wait=MsgWaitForMultipleObjectsEx(1,&surface.pace,90,QS_ALLINPUT,MWMO_INPUTAVAILABLE);
            // Consume a just-arrived decoder completion before drawing. The
            // swap-chain event has priority if both handles are ready.
            if(wait==WAIT_OBJECT_0+1&&ms()-lastDraw<14)continue;
        }
        // Device recreation may fail during sleep, a driver reset, or hotplug.
        // Let the user reopen on a fresh device without killing the recorder.
        expireWarm(GetTickCount64());
        try{
            if(removal.lost()){
                if(open)recoverDevice("device removed");
                else discardWarm();
            }
            finishDevice();render();
        }catch(const std::exception& e){fault(e.what());continue;}
#ifdef LIFEOS_ACCEPTANCE
        if(testDir==L"measure")measureStep();
        else if(!testDir.empty()){exerciseTransparency();qaStep();}
#endif
        if(open&&gpu&&!dialogOpen&&dirty&&(welcoming||model.timelineReady)&&(entered||complete()))continue;
        if(animate()&&surface.pace)continue;
        DWORD delay=animate()?DWORD(std::max(1.,16.-(ms()-lastDraw))):
                    open&&model.moving()?45:open&&instrument?1000:INFINITE;
        // The small waiting indicator does not drive a full-rate swap chain.
        if(open&&entered&&!dialogOpen&&model.timelineReady&&model.askPulsing())
            delay=std::min(delay,DWORD(std::max(1.,std::ceil(50.-(ms()-lastDraw)))));
        if(open&&!dialogOpen&&coalesceUntil>=0)
            delay=std::min(delay,DWORD(std::max(0.,std::ceil(coalesceUntil-ms()))));
        if(standby.expiry){
            auto now=GetTickCount64();
            delay=std::min(delay,now<standby.expiry?DWORD(standby.expiry-now):0UL);
        }
#ifdef LIFEOS_ACCEPTANCE
        if(!testDir.empty())delay=std::min(delay,12UL);
#endif
        HANDLE wake=buildDevice.thread?buildDevice.thread:removal.event;
        MsgWaitForMultipleObjectsEx(wake?1:0,&wake,delay,QS_ALLINPUT,MWMO_INPUTAVAILABLE);
    }
    }catch(const std::exception& e){fault(e.what());msg.wParam=2;}
    dismiss(0,false);finishDevice(true);
    if(testDir.empty()){Shell_NotifyIconW(NIM_DELETE,&icon);WTSUnRegisterSessionNotification(host);}
    if(testDir==L"measure")WTSUnRegisterSessionNotification(host);
    bindings_stop(&bindings);
    if(bindings.root)RegCloseKey(bindings.root);
    int result=int(msg.wParam);
    // Stop new Rust-owned messages before draining and destroying the HWND.
    AcquireSRWLockExclusive(&delivery);accepting=false;ReleaseSRWLockExclusive(&delivery);
    MSG pending{};
    while(PeekMessageW(&pending,host,SEND,SEND,PM_REMOVE))if(pending.message==SEND)view_drop(reinterpret_cast<void*>(pending.lParam));
    privacy_set_owner(nullptr);DestroyWindow(host);RoUninitialize();return result;
}
extern "C" int unique_instance(){
    HANDLE m=CreateMutexW(nullptr,FALSE,L"Local\\LifeOS.Rewind.4");
    if(m&&GetLastError()!=ERROR_ALREADY_EXISTS)return 1;
    if(auto w=FindWindowW(cls,nullptr))PostMessageW(w,SHOW,0,0);
    return 0;
}
#ifdef LIFEOS_ACCEPTANCE
extern "C" int measurement_guard(){
    HANDLE guard=CreateMutexW(nullptr,FALSE,L"Local\\LifeOS.Rewind.4");
    return guard&&GetLastError()!=ERROR_ALREADY_EXISTS;
}
#endif
