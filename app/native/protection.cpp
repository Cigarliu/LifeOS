#include <windows.h>
#include <tlhelp32.h>
#include <dwmapi.h>
#include <shobjidl.h>
#include <wrl/client.h>
#include <algorithm>
#include <string>
#include <vector>
#include <sstream>
#include <ctime>
using std::wstring;
extern "C" HWND privacy_owner();
static std::vector<wstring> names(const wchar_t* arg){
    std::wistringstream in(arg);
    std::vector<wstring> out;
    for(wstring s;std::getline(in,s,L';');)if(!s.empty())out.push_back(s);
    return out;
}
// A process-wide rule covers minimized windows, child windows, and both
// displays. Do not retain enumeration data, titles or executable paths.
extern "C" int protected_processes(const wchar_t* arg) noexcept{
    try{
        auto apps=names(arg);
        HANDLE h=CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS,0);
        if(h==INVALID_HANDLE_VALUE)return -1;
        PROCESSENTRY32W p{sizeof(p)};
        int safe=-1;
        if(Process32FirstW(h,&p))do{
            if(!p.szExeFile[0]||wcsnlen_s(p.szExeFile,MAX_PATH)>=MAX_PATH-1){safe=-1;break;}
            bool match=false;
            for(auto& a:apps)if(CompareStringOrdinal(a.c_str(),-1,p.szExeFile,-1,TRUE)==CSTR_EQUAL){match=true;break;}
            if(match){safe=0;break;}
            safe=1;
        }while(Process32NextW(h,&p));
        if(safe==1&&GetLastError()!=ERROR_NO_MORE_FILES)safe=-1;
        CloseHandle(h);
        return safe;
    }catch(...){return -1;}
}
extern "C" long long calendar_bound(long long ms,int days,int hour) noexcept {
    if(ms<0||ms>32503680000000LL||days < -3700||days>3700||hour<0||hour>23)return -1;
    __time64_t sec=ms/1000;
    tm d{};if(_localtime64_s(&d,&sec))return -1;
    d.tm_mday+=days;d.tm_hour=hour;d.tm_min=d.tm_sec=0;d.tm_isdst=-1;
    return _mktime64(&d)*1000;
}
extern "C" int calendar_label(long long ms,char* out,size_t n) noexcept{
    __time64_t sec=ms/1000;
    tm d{};if(_localtime64_s(&d,&sec))return 0;
    return (int)std::strftime(out,n,"%Y-%m-%d %H:%M:%S",&d);
}
namespace {
struct Rules {
    std::vector<wstring> apps;
    int result=0,offset=0;
    int dpi=96;
    int px(int v){return MulDiv(v,dpi,96);}
    void pick(HWND w){
        Microsoft::WRL::ComPtr<IFileOpenDialog> d;
        if(FAILED(CoCreateInstance(CLSID_FileOpenDialog,nullptr,CLSCTX_INPROC_SERVER,IID_PPV_ARGS(&d))))return;
        COMDLG_FILTERSPEC filter{L"应用程序",L"*.exe"};
        d->SetFileTypes(1,&filter);d->SetTitle(L"选择要排除的应用程序");
        d->SetOptions(FOS_FILEMUSTEXIST|FOS_FORCEFILESYSTEM|FOS_DONTADDTORECENT|FOS_PATHMUSTEXIST);
        if(FAILED(d->Show(w)))return;
        Microsoft::WRL::ComPtr<IShellItem> item;
        PWSTR raw=nullptr;
        if(FAILED(d->GetResult(&item))||FAILED(item->GetDisplayName(SIGDN_FILESYSPATH,&raw)))return;
        wstring file(raw); CoTaskMemFree(raw);file.erase(0,file.find_last_of(L"\\/")+1);
        if(file.size()<5||file.find(L';')!=wstring::npos||_wcsicmp(file.c_str()+file.size()-4,L".exe"))return;
        for(auto& x:apps)if(!_wcsicmp(file.c_str(),x.c_str()))return;
        if(apps.size()<64){apps.push_back(file);offset=std::max(0,int(apps.size())-5);}
    }
    void draw(HWND w){
        PAINTSTRUCT ps{};HDC dc=BeginPaint(w,&ps);
        auto box=[&](int x,int y,int a,int b,COLORREF c){
            auto brush=CreateSolidBrush(c);
            auto old=SelectObject(dc,brush);auto pen=SelectObject(dc,GetStockObject(NULL_PEN));
            RoundRect(dc,px(x),px(y),px(a),px(b),px(18),px(18));
            SelectObject(dc,pen);SelectObject(dc,old);DeleteObject(brush);
        };
        SetBkMode(dc,TRANSPARENT);
        const auto ink=RGB(24,38,65),blue=RGB(30,103,226),sub=RGB(81,100,127),white=RGB(255,255,255);
        auto line=[&](int x,int y,int width,int height,const wstring& t,int size,COLORREF c,bool center=false){
            auto font=CreateFontW(-px(size),0,0,0,size>15?600:400,0,0,0,DEFAULT_CHARSET,0,0,CLEARTYPE_QUALITY,0,L"Microsoft YaHei UI");
            auto old=SelectObject(dc,font);SetTextColor(dc,c);
            RECT r{px(x),px(y),px(x+width),px(y+height)};
            DrawTextW(dc,t.c_str(),-1,&r,DT_SINGLELINE|DT_VCENTER|DT_END_ELLIPSIS|DT_NOPREFIX|(center?DT_CENTER:0));
            SelectObject(dc,old);DeleteObject(font);
        };
        box(-8,-8,506,468,RGB(245,248,255));
        line(26,16,330,40,L"排除应用",21,ink);
        line(26,60,450,24,L"列表中的程序运行时，双屏都会暂停记录，包括后台运行。",14,ink);
        line(26,86,450,24,L"同名程序一起排除。已保存的历史请单独删除。",13,sub);
        box(24,123,474,337,white);
        if(apps.empty())line(28,177,440,88,L"尚未排除应用",15,sub,true);
        for(int i=0;i<5&&offset+i<int(apps.size());++i){
            int y=125+i*42;
            line(40,y,332,42,apps[i+offset],14,ink);
            line(388,y,80,42,L"移除",13,blue,true);
        }
        line(26,340,445,27,apps.size()>5?L"滚动查看更多  ·  "+std::to_wstring(offset+1)+L" / "+std::to_wstring(apps.size()):L"按程序文件名匹配，最多可添加 64 个应用。",12,sub);
        box(24,384,171,426,white);line(24,384,147,42,L"＋ 选择程序",14,blue,true);
        line(265,384,86,42,L"取消",14,sub,true);
        box(366,384,474,426,blue);line(366,384,108,42,L"保存",14,white,true);
        EndPaint(w,&ps);
    }
};
LRESULT CALLBACK policyWnd(HWND w,UINT m,WPARAM p,LPARAM l)noexcept{
    auto s=(Rules*)GetWindowLongPtrW(w,GWLP_USERDATA);
    if(!s)return DefWindowProcW(w,m,p,l);
    try{
        if(m==WM_TIMER){if(!IsWindowVisible(GetWindow(w,GW_OWNER)))DestroyWindow(w);return 0;}
        if(m==WM_PAINT){s->draw(w);return 0;}
        if(m==WM_MOUSEWHEEL){s->offset=std::clamp(s->offset+(GET_WHEEL_DELTA_WPARAM(p)>0?-1:1),0,std::max(0,int(s->apps.size())-5));InvalidateRect(w,nullptr,FALSE);return 0;}
        if(m==WM_KEYDOWN&&(p==VK_ESCAPE||p==VK_RETURN)){s->result=p==VK_RETURN;DestroyWindow(w);return 0;}
        if(m==WM_LBUTTONUP){
            int x=MulDiv(short(LOWORD(l)),96,s->dpi),y=MulDiv(short(HIWORD(l)),96,s->dpi);
            if(y>=384&&y<426){
                if(x>=24&&x<=171)s->pick(w);
                if(x>=265&&x<=474){s->result=x>=366;DestroyWindow(w);return 0;}
            }
            if(x>=388&&x<470&&y>=125&&y<335){
                int n=s->offset+(y-125)/42;
                if(n<int(s->apps.size()))s->apps.erase(s->apps.begin()+n);
                s->offset=std::min(s->offset,std::max(0,int(s->apps.size())-5));
            }
            InvalidateRect(w,nullptr,FALSE);return 0;
        }
    }catch(...){s->result=-1;DestroyWindow(w);return 0;}
    return DefWindowProcW(w,m,p,l);
}
}
extern "C" int edit_protection(wchar_t* buf,size_t len) noexcept {
    try{
        Rules s{names(buf)};
        HWND owner=privacy_owner();
        if(!IsWindow(owner))return -1;
        // This window has its own STA and only runs while recording is off.
        struct Com {HRESULT hr=CoInitializeEx(nullptr,COINIT_APARTMENTTHREADED);~Com(){if(SUCCEEDED(hr))CoUninitialize();}}com;
        if(FAILED(com.hr))return -1;
        auto inst=GetModuleHandleW(nullptr);
        WNDCLASSW c{};c.lpfnWndProc=policyWnd;c.hInstance=inst;c.hCursor=LoadCursorW(nullptr,MAKEINTRESOURCEW(32512));c.lpszClassName=L"LifeOS_Exclusions";
        if(!RegisterClassW(&c)&&GetLastError()!=ERROR_CLASS_ALREADY_EXISTS)return -1;
        RECT r{};GetWindowRect(owner,&r);s.dpi=GetDpiForWindow(owner);if(!s.dpi)s.dpi=96;
        int a=s.px(498),b=s.px(452);
        HWND w=CreateWindowExW(WS_EX_TOOLWINDOW|WS_EX_TOPMOST,c.lpszClassName,L"LifeOS · 排除应用",WS_POPUP|WS_BORDER,(r.left+r.right-a)/2,(r.top+r.bottom-b)/2,a,b,owner,nullptr,inst,nullptr);
        if(!w)return -1;
        SetWindowLongPtrW(w,GWLP_USERDATA,LONG_PTR(&s));int corners=2;
        DwmSetWindowAttribute(w,33,&corners,sizeof(corners));
        SetTimer(w,1,250,nullptr);EnableWindow(owner,FALSE);ShowWindow(w,SW_SHOW);SetForegroundWindow(w);
        MSG msg{};
        while(IsWindow(w)&&GetMessageW(&msg,nullptr,0,0)>0){TranslateMessage(&msg);DispatchMessageW(&msg);}
        if(IsWindow(w))DestroyWindow(w);
        if(IsWindow(owner)){EnableWindow(owner,TRUE);if(IsWindowVisible(owner))SetForegroundWindow(owner);}
        if(s.result!=1)return s.result;
        wstring joined;
        for(auto& x:s.apps){if(!joined.empty())joined+=L";";joined+=x;}
        if(joined.size()>=len)return -1;
        std::copy(joined.begin(),joined.end(),buf);buf[joined.size()]=0;
        return 1;
    }catch(...){return -1;}
}
