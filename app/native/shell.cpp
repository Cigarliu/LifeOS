// Native resident process. Only construct WebView2 while the rewind surface is visible.
#include <windows.h>
#include <shellapi.h>
#include <shlwapi.h>
#include <wtsapi32.h>
#include <roapi.h>
#include <wrl.h>
#include "WebView2.h"
#include "intro.h"
#include "shortcuts.h"
#include <string>
#include <memory>
#include <vector>
#include <cstdio>
#include "tray_menu.h"
using namespace Microsoft::WRL;
using Complete=void(*)(unsigned,int);
using Picked=void(*)(const wchar_t*,size_t);
bool choose_history(HWND,Picked);
extern "C" void border_dialog(unsigned request,Complete complete) noexcept;
namespace {
constexpr UINT TRAY=WM_APP+1, SEND=WM_APP+2, TOGGLE=WM_APP+3, STATUS=WM_APP+4, SHOW=WM_APP+5;
const wchar_t cls[]=L"LifeOS.Rewind.4";
HWND host{};
ComPtr<ICoreWebView2Controller> controller;
ComPtr<ICoreWebView2> view;
NOTIFYICONDATAW icon{sizeof(icon)};
std::wstring html,profile,testDir;
void (*receive)(const char*);
Complete consent{};
Picked selected{};
bool welcoming=false,wantSettings=false,dialogOpen=false,entered=false;
constexpr UINT PICK=WM_APP+9, FIRST=WM_APP+11, WATCHDOG=83;
bool open=false,paused=false,locked=false,failed=false,authorizing=false;
int generation=0,lab=0;
constexpr UINT WEBFAIL=WM_APP+12, CLOSEPAGE=WM_APP+13, KEYWAIT=84;
shortcuts::Bindings bindings;
shortcuts::Gate gate;
int listening=-1;
void endListen(){listening=-1;KillTimer(host,KEYWAIT);}
void keyState(int result=-1){
    if(!view||(!testDir.empty()&&testDir!=L"bridge"))return;
    wchar_t data[256]{};
    swprintf_s(data,L"{\"type\":\"keys\",\"values\":[%lu,%lu],\"active\":[%d,%d],\"result\":%d,\"ignored\":%u}",
        bindings.key[0],bindings.key[1],int(bindings.id[0]!=0),int(bindings.id[1]!=0),result,gate.ignored);
    view->PostWebMessageAsJson(data);
}
std::wstring labTip(){
    return bindings.id[0]?L"按 "+bindings.text(0)+L" 可中止。":L"打开托盘菜单可中止。";
}
UINT taskbar=0;
std::wstring wide(const char* s){
    int n=MultiByteToWideChar(CP_UTF8,0,s,-1,nullptr,0);
    std::wstring w(n,L'\0');
    if(n)MultiByteToWideChar(CP_UTF8,0,s,-1,w.data(),n);
    if(n)w.pop_back();
    return w;
}
void invoke(const wchar_t* s){
    int n=WideCharToMultiByte(CP_UTF8,0,s,-1,nullptr,0,nullptr,nullptr);
    if(n<=0||n>262144)return;
    std::string u(n,0);
    WideCharToMultiByte(CP_UTF8,0,s,-1,u.data(),n,nullptr,nullptr);
    receive(u.c_str());
}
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
    else tip=L"LifeOS · 自动记录中 · "+(bindings.id[0]?bindings.text(0):L"单击打开回溯");
    wcscpy_s(icon.szTip,tip.c_str());
    if(balloon){
        icon.uFlags|=NIF_INFO;
        wcscpy_s(icon.szInfoTitle,L"LifeOS · 时光回溯");
        wcscpy_s(icon.szInfo,balloon);icon.dwInfoFlags=NIIF_INFO;
    }
    Shell_NotifyIconW(add?NIM_ADD:NIM_MODIFY,&icon);
}
void changeKey(int slot,DWORD value){
    endListen();
    auto result=bindings.change(slot,value,testDir==L"bridge");
    const auto now=GetTickCount64();
    gate.hold(0,now);gate.hold(1,now);
    keyState(result);
    if(result==shortcuts::OK)tray();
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
void bounds(){
    RECT r{};GetClientRect(host,&r);if(controller)controller->put_Bounds(r);
}
void dismiss(int choice=0){
    if(!open)return;
    const bool initial=welcoming;
    welcoming=false;open=false;entered=false;++generation;
    endListen();gate.settle(GetTickCount64());
    KillTimer(host,WATCHDOG);
    intro::finish();wantSettings=false;
    ShowWindow(host,SW_HIDE);
    if(controller)controller->Close();
    view.Reset(); controller.Reset();
    gate.settle(GetTickCount64());
    if(initial){
        if(consent)consent(0,locked?0:choice);
        if(testDir==L"welcome")PostQuitMessage(0);
    }else if(testDir.empty())receive("{\"cmd\":\"hide\"}");
    tray();
}
void failed_at(int line,HRESULT hr=E_FAIL){
    if(!testDir.empty())fprintf(stderr,"WebView2 startup failure at %d, 0x%08lx\n",line,(unsigned long)hr);
    dismiss();
    if(!testDir.empty()){PostQuitMessage(2);return;}
    tray(false,L"界面无法启动，请检查 Microsoft Edge WebView2 Runtime。");
}
void snapshot(const std::wstring& name){
    if(testDir.empty()||!view)return;
    if(name==L"done"){
        if(!entered||intro::cover||intro::art||!intro::painted){fprintf(stderr,"Entry lifecycle failure\n");PostQuitMessage(10);}
        else PostQuitMessage(0);
        return;
    }
    if(name!=L"single"&&name!=L"dual"&&name!=L"search"&&name!=L"settings"&&name!=L"gap"&&name!=L"compare"&&name!=L"picker"&&name!=L"calendar"&&name!=L"welcome"&&name!=L"report"){fwprintf(stderr,L"UI test: %.140ls\n",name.c_str());PostQuitMessage(3);return;}
    BOOL vis=FALSE;controller->get_IsVisible(&vis);
    fwprintf(stderr,L"QA capture %.10ls, controller visible %d\n",name.c_str(),vis);
    ComPtr<IStream> out;
    auto path=testDir+L"\\"+name+L".png";
    if(FAILED(CreateStreamOnHGlobal(nullptr,TRUE,&out))){
        PostQuitMessage(4);return;
    }
    if(FAILED(view->CapturePreview(COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG,out.Get(),
        Callback<ICoreWebView2CapturePreviewCompletedHandler>([out,path](HRESULT hr)->HRESULT{
            STATSTG st{}; HGLOBAL handle=nullptr;
            if(FAILED(hr)||FAILED(out->Stat(&st,STATFLAG_NONAME))||st.cbSize.QuadPart<16384||
               FAILED(GetHGlobalFromStream(out.Get(),&handle))){
                fprintf(stderr,"Preview error 0x%08lx, bytes %lu\n",hr,st.cbSize.LowPart);
                PostQuitMessage(5);return S_OK;
            }
            auto png=GlobalLock(handle);
            HANDLE f=CreateFileW(path.c_str(),GENERIC_WRITE,0,nullptr,CREATE_ALWAYS,FILE_ATTRIBUTE_NORMAL,nullptr);
            DWORD n=0;
            bool saved=png&&f!=INVALID_HANDLE_VALUE&&WriteFile(f,png,st.cbSize.LowPart,&n,nullptr)&&n==st.cbSize.LowPart;
            if(f!=INVALID_HANDLE_VALUE)CloseHandle(f);
            GlobalUnlock(handle);
            if(!saved)PostQuitMessage(5);
            else if(view)view->PostWebMessageAsJson(L"{\"type\":\"saved\"}");
            return S_OK;
        }).Get())))PostQuitMessage(6);
}
void present(){
    if(entered||!open||!controller||!view)return;
    entered=true;KillTimer(host,WATCHDOG);
    gate.settle(GetTickCount64());
    keyState();
    intro::enter();
    controller->MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
    wchar_t info[192]{};
    swprintf_s(info,L"{\"type\":\"enter\",\"feedback\":%u,\"ready\":%u,\"settings\":%d}",intro::feedback,intro::ready,int(wantSettings));
    view->PostWebMessageAsJson(info);
    wantSettings=false;
    if(!testDir.empty())fprintf(stderr,"QA entry native paint=%ums, ready=%ums, painted=%d\n",intro::feedback,intro::ready,int(intro::painted));
}
void attach(ICoreWebView2Controller* c){
    controller=c;
    ComPtr<ICoreWebView2Controller2> c2;
    if(SUCCEEDED(controller.As(&c2)))c2->put_DefaultBackgroundColor({255,212,227,250});
    if(FAILED(c->get_CoreWebView2(&view))||!view){failed_at(__LINE__);return;}
    bounds();
    c->put_ZoomFactor(1.0);
    c->put_IsVisible(TRUE);
    ComPtr<ICoreWebView2Settings> settings;
    view->get_Settings(&settings);
    settings->put_AreDevToolsEnabled(FALSE);
    settings->put_AreDefaultContextMenusEnabled(FALSE);
    settings->put_IsStatusBarEnabled(FALSE);
    settings->put_IsZoomControlEnabled(FALSE);
    settings->put_AreDefaultScriptDialogsEnabled(FALSE);
    ComPtr<ICoreWebView2Settings3> s3;
    if(SUCCEEDED(settings.As(&s3)))s3->put_AreBrowserAcceleratorKeysEnabled(FALSE);
    ComPtr<ICoreWebView2Controller4> c4;
    if(SUCCEEDED(controller.As(&c4)))c4->put_AllowExternalDrop(FALSE);
    EventRegistrationToken token{};
    view->add_NavigationStarting(Callback<ICoreWebView2NavigationStartingEventHandler>(
        [initial=std::make_shared<bool>(true)](auto*,ICoreWebView2NavigationStartingEventArgs* a)->HRESULT{
            LPWSTR uri=nullptr;a->get_Uri(&uri);
            // NavigateToString may surface the in-memory document as a data URL.
            // The controller is private and navigation is enabled exactly once.
            const bool page=*initial&&uri&&(!wcscmp(uri,L"about:blank")||
                !wcsncmp(uri,L"data:text/html",14));
            *initial=false;
            if(!page)a->put_Cancel(TRUE);
            CoTaskMemFree(uri);return S_OK;}).Get(),&token);
    view->add_ProcessFailed(Callback<ICoreWebView2ProcessFailedEventHandler>(
        [gen=generation](ICoreWebView2* sender,ICoreWebView2ProcessFailedEventArgs* a)->HRESULT{
            COREWEBVIEW2_PROCESS_FAILED_KIND kind{};
            if(view.Get()==sender&&SUCCEEDED(a->get_ProcessFailedKind(&kind))&&
               (kind==COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED||
                kind==COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED||
                kind==COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE))
                PostMessageW(host,WEBFAIL,gen,0);
            return S_OK;
        }).Get(),&token);
    view->add_NewWindowRequested(Callback<ICoreWebView2NewWindowRequestedEventHandler>(
        [](auto*,ICoreWebView2NewWindowRequestedEventArgs* a)->HRESULT{a->put_Handled(TRUE);return S_OK;}).Get(),&token);
    view->add_WebMessageReceived(Callback<ICoreWebView2WebMessageReceivedEventHandler>(
        [](ICoreWebView2* sender,ICoreWebView2WebMessageReceivedEventArgs* a)->HRESULT{
            if(sender!=view.Get())return S_OK;
            LPWSTR p=nullptr;
            if(SUCCEEDED(a->TryGetWebMessageAsString(&p))&&p){
                if(!wcscmp(p,L"painted"))present();
                // Do not expose any of the history/settings commands to the welcome screen.
                // Dispose of WebView only after this callback has unwound.
                else if(welcoming){
                    if(!wcscmp(p,L"close"))PostMessageW(host,FIRST,generation,0);
                    else if(entered&&!locked&&!wcscmp(p,L"startDDA"))PostMessageW(host,FIRST,generation,3);
                    else if(entered&&!locked&&!wcscmp(p,L"startWGC"))PostMessageW(host,FIRST,generation,2);
                }
                else if(keyCommand(p)){}
                else if(!wcscmp(p,L"chooseFolder")){
                    if(selected&&testDir.empty()&&entered)PostMessageW(host,PICK,generation,0);
                }
                else if(!testDir.empty()&&!(testDir==L"bridge"&&p[0]==L'{')) {
                    std::wstring name(p);
                    if(name.starts_with(L"log ")){fwprintf(stderr,L"%.160ls\n",p);}
                    else {
                       auto item=std::make_unique<std::wstring>(name);
                       if(PostMessageW(host,WM_APP+6,0,(LPARAM)item.get()))item.release();
                    }
                }
                else if(!wcscmp(p,L"close"))PostMessageW(host,CLOSEPAGE,generation,0);
                else invoke(p);
            }
            CoTaskMemFree(p);return S_OK;}).Get(),&token);
    view->add_NavigationCompleted(Callback<ICoreWebView2NavigationCompletedEventHandler>(
        [](ICoreWebView2* sender,ICoreWebView2NavigationCompletedEventArgs* args)->HRESULT{
            BOOL success=FALSE;args->get_IsSuccess(&success);
            if(sender==view.Get()&&open){
                if(!success&&entered)return S_OK;
                if(!success){COREWEBVIEW2_WEB_ERROR_STATUS status{};args->get_WebErrorStatus(&status);failed_at(__LINE__,HRESULT(status));return S_OK;}

                controller->put_IsVisible(TRUE);
                bounds();
                if(!testDir.empty())fprintf(stderr,"QA navigation complete, visible=%d\n",IsWindowVisible(host));

            }
            return S_OK;}).Get(),&token);
    intro::behind();
    std::wstring start;
    if(welcoming){
        const auto pos=html.find(L"<html ");
        if(pos==std::wstring::npos){failed_at(__LINE__);return;}
        start=html;start.insert(pos+5,L" data-welcome");
    }
    if(FAILED(view->NavigateToString(welcoming?start.c_str():html.c_str())))failed_at(__LINE__);
}
void launch(){
    if(locked||open||dialogOpen)return;
    auto at=GetTickCount64();entered=false;
    open=true;gate.start();int gen=++generation;
    if(testDir.empty()&&!welcoming){
        char cmd[80]{};
        sprintf_s(cmd,"{\"cmd\":\"show\",\"page\":%d}",gen);
        receive(cmd);
    }
    POINT pt{};GetCursorPos(&pt);
    MONITORINFO mi{sizeof(mi)};
    GetMonitorInfoW(MonitorFromPoint(pt,MONITOR_DEFAULTTOPRIMARY),&mi);
    RECT r=mi.rcMonitor;
    if(!testDir.empty())r={0,0,1440,900};
    SetWindowPos(host,HWND_TOPMOST,r.left,r.top,r.right-r.left,r.bottom-r.top,SWP_NOACTIVATE);
    intro::begin(host,r,at);
    if(!testDir.empty()||!welcoming)tray();
    if(!SetTimer(host,WATCHDOG,8000,nullptr)){failed_at(__LINE__);return;}
    HRESULT launchHr=CreateCoreWebView2EnvironmentWithOptions(nullptr,profile.c_str(),nullptr,
        Callback<ICoreWebView2CreateCoreWebView2EnvironmentCompletedHandler>(
        [gen](HRESULT hr,ICoreWebView2Environment* env)->HRESULT{
            if(!open||generation!=gen)return S_OK;
            if(FAILED(hr)||!env){failed_at(__LINE__,hr);return S_OK;}
            auto cb=Callback<ICoreWebView2CreateCoreWebView2ControllerCompletedHandler>(
                [gen](HRESULT hr,ICoreWebView2Controller* c)->HRESULT{
                    if(!open||generation!=gen){if(c)c->Close();return S_OK;}
                    if(FAILED(hr)||!c)failed_at(__LINE__,hr);else attach(c);
                    return S_OK;
                });
            ComPtr<ICoreWebView2Environment10> e;
            ComPtr<ICoreWebView2ControllerOptions> opts;
            if(SUCCEEDED(env->QueryInterface(IID_PPV_ARGS(&e)))&&SUCCEEDED(e->CreateCoreWebView2ControllerOptions(&opts))){
                opts->put_IsInPrivateModeEnabled(TRUE);
                hr=e->CreateCoreWebView2ControllerWithOptions(host,opts.Get(),cb.Get());
            }else hr=env->CreateCoreWebView2Controller(host,cb.Get());
            if(FAILED(hr))failed_at(__LINE__,hr);
            return S_OK;
        }).Get());
    if(FAILED(launchHr))failed_at(__LINE__,launchHr);
}
void pause(){receive("{\"cmd\":\"pause\"}");}
void menu(){
    const auto status=lab?L"双屏对比中":authorizing?L"等待确认":failed?L"采集异常":
        paused?L"已暂停":locked||open?L"暂停采集":L"正在记录";
    const auto toggleKey=bindings.text(0),pauseKey=bindings.text(1);
    const int choice=flyout::show(host,paused,welcoming,status,toggleKey.c_str(),pauseKey.c_str());
    if(welcoming){if(choice==2)dismiss();if(choice==3)PostQuitMessage(0);return;}
    if(choice==4){
        if(open&&entered&&view)view->PostWebMessageAsJson(L"{\"type\":\"settings\"}");
        else {wantSettings=true;launch();}
    }
    if(choice==1)launch();if(choice==2)pause();if(choice==3)PostQuitMessage(0);
}
LRESULT CALLBACK proc(HWND w,UINT msg,WPARAM a,LPARAM b){
    if(taskbar&&msg==taskbar){tray(true);return 0;}
    switch(msg){
    case WM_SIZE: bounds();return 0;
    case WM_MEASUREITEM: if(flyout::measure(reinterpret_cast<MEASUREITEMSTRUCT*>(b)))return TRUE;break;
    case WM_DRAWITEM: if(flyout::draw(reinterpret_cast<DRAWITEMSTRUCT*>(b)))return TRUE;break;
    case FIRST:
        if(welcoming&&open&&int(a)==generation)dismiss(int(b));
        return 0;
    case PICK:
        if(!dialogOpen&&!welcoming&&selected&&open&&!locked&&int(a)==generation){
            dialogOpen=true;
            if(!choose_history(host,selected)&&view)
                view->PostWebMessageAsJson(L"{\"message\":\"无法打开系统目录选择器，请重试。\"}");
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
    case WM_APP+6:{
        std::unique_ptr<std::wstring> name(reinterpret_cast<std::wstring*>(b));
        snapshot(*name);return 0;
    }
    case WM_CLOSE: dismiss();return 0;
    case WM_KEYDOWN: if(a==VK_ESCAPE)dismiss();return 0;
    case CLOSEPAGE: if(open&&int(a)==generation)dismiss();return 0;
    case WEBFAIL:
        if(open&&int(a)==generation){
            dismiss();tray(false,L"回溯界面无响应，已关闭。请重新呼出。");
            if(!testDir.empty())PostQuitMessage(11);
        }
        return 0;
    case WM_HOTKEY: case TOGGLE:{
        const int action=msg==TOGGLE?0:bindings.lookup(a,b);
        if(action<0||locked||dialogOpen)return 0;
        if(listening>=0&&open&&entered){
            changeKey(listening,bindings.key[action]);return 0;
        }
        if(!gate.accept(action,GetTickCount64(),DWORD(GetMessageTime())))return 0;
        if(action==1){if(welcoming)dismiss();else pause();}
        else if(open)dismiss();else launch();
        return 0;
    }
    case SHOW: launch();return 0;
    case WM_DISPLAYCHANGE: if(open&&testDir.empty())dismiss();return 0;
    case WM_ENDSESSION: if(a)PostQuitMessage(0);return 0;
    case WM_WTSSESSION_CHANGE:
        if(a==WTS_SESSION_LOCK||a==WTS_CONSOLE_DISCONNECT||a==WTS_REMOTE_DISCONNECT){
            locked=true;receive("{\"cmd\":\"lock\"}");dismiss();tray();
        }else if(a==WTS_SESSION_UNLOCK||a==WTS_CONSOLE_CONNECT||a==WTS_REMOTE_CONNECT){
            locked=false;receive("{\"cmd\":\"unlock\"}");tray();
        }return 0;
    case TRAY: if(b==WM_LBUTTONUP)launch();else if(b==WM_RBUTTONUP)menu();return 0;
    case STATUS:{
        bool notify=!failed&&b;paused=a!=0;failed=b!=0;
        tray(false,notify?L"采集未就绪。请打开回溯，查看右上角的硬件诊断。":nullptr);return 0;}
    case SEND:{
        std::unique_ptr<std::wstring> p(reinterpret_cast<std::wstring*>(b));
        if(open&&!welcoming&&view&&(!a||a==WPARAM(generation)))view->PostWebMessageAsJson(p->c_str());return 0;}
    case WM_TIMER:
        if(a==intro::tick)intro::update();
        else if(a==KEYWAIT){if(listening>=0){endListen();keyState(5);}}
        else if(a==WATCHDOG){
            if(open&&!entered&&GetTickCount64()-intro::started>=7950){
                dismiss();tray(false,L"回溯加载超时，已取消本次打开。请重新呼出。");
                if(!testDir.empty())PostQuitMessage(12);
            }
        }
        else if(!testDir.empty())PostQuitMessage(9);
        return 0;
    }
    return DefWindowProcW(w,msg,a,b);
}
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
extern "C" void post_json(const char* json, unsigned page){
    auto p=std::make_unique<std::wstring>(wide(json));
    if(PostMessageW(host,SEND,page,(LPARAM)p.get()))p.release();
}
extern "C" void update_tray(int stopped,int error){PostMessageW(host,STATUS,stopped,error);}
extern "C" void copy_text(const char* text){
    auto w=wide(text);
    size_t n=(w.size()+1)*sizeof(wchar_t);
    HGLOBAL h=GlobalAlloc(GMEM_MOVEABLE,n); if(!h)return;
    void* p=GlobalLock(h);if(!p){GlobalFree(h);return;}
    memcpy(p,w.c_str(),n);GlobalUnlock(h);
    if(OpenClipboard(host)){EmptyClipboard();if(SetClipboardData(CF_UNICODETEXT,h))h=nullptr;CloseClipboard();}
    if(h)GlobalFree(h);
}
extern "C" int shell(const char* page,const wchar_t* folder,const wchar_t* qa,void(*cb)(const char*),Complete report,Picked pick){
    SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    if(FAILED(RoInitialize(RO_INIT_SINGLETHREADED)))return 1;
    html=wide(page);profile=folder;testDir=qa;receive=cb;consent=report;selected=pick;
    // Set before creating the first browser environment, including old runtimes.
    SetEnvironmentVariableW(L"WEBVIEW2_DEFAULT_BACKGROUND_COLOR",L"FFD4E3FA");
    WNDCLASSW wc{};wc.hInstance=GetModuleHandleW(nullptr);wc.lpfnWndProc=proc;
    wc.lpszClassName=cls;wc.hCursor=LoadCursorW(nullptr,MAKEINTRESOURCEW(32512));
    wc.hbrBackground=CreateSolidBrush(RGB(212,227,250));
    RegisterClassW(&wc);
    host=CreateWindowExW(WS_EX_TOOLWINDOW|WS_EX_TOPMOST,cls,L"LifeOS",WS_POPUP,
        0,0,10,10,nullptr,nullptr,wc.hInstance,nullptr);
    if(!host)return 1;
    BOOL disable=TRUE;
    DwmSetWindowAttribute(host,DWMWA_TRANSITIONS_FORCEDISABLED,&disable,sizeof(disable));
    if(testDir.empty()){
        taskbar=RegisterWindowMessageW(L"TaskbarCreated");
        WTSRegisterSessionNotification(host,NOTIFY_FOR_THIS_SESSION);
        HKEY reg{};
        RegCreateKeyExW(HKEY_CURRENT_USER,L"Software\\LifeOS\\Rewind",0,nullptr,0,
            KEY_QUERY_VALUE|KEY_SET_VALUE,nullptr,&reg,nullptr);
        bindings.init(host,reg);
        authorizing=true;
        tray(true,bindings.id[0]&&bindings.id[1]?nullptr:L"快捷键被占用。请从托盘打开设置，更换快捷键。");
        receive("{\"cmd\":\"start\"}");
    }else{
        if(testDir==L"bridge")bindings.init(host,nullptr);
        welcoming=testDir==L"welcome";SetTimer(host,1,42000,nullptr);launch();
    }
    MSG msg{};while(GetMessageW(&msg,nullptr,0,0)>0){TranslateMessage(&msg);DispatchMessageW(&msg);}
    dismiss();if(testDir.empty()){Shell_NotifyIconW(NIM_DELETE,&icon);WTSUnRegisterSessionNotification(host);}
    bindings.stop();
    if(bindings.root)RegCloseKey(bindings.root);
    DestroyWindow(host);RoUninitialize();return (int)msg.wParam;
}
extern "C" int unique_instance(){
    HANDLE m=CreateMutexW(nullptr,FALSE,L"Local\\LifeOS.Rewind.4");
    if(m&&GetLastError()!=ERROR_ALREADY_EXISTS)return 1;
    if(auto w=FindWindowW(cls,nullptr))PostMessageW(w,SHOW,0,0);
    return 0;
}
