#pragma once
#include <windows.h>
#include <cwchar>

// Keep native focus, accessibility, keyboard navigation and dismissal. No extra
// window, browser or resident resources. Popup data lives on the invoking stack.
namespace flyout {
constexpr COLORREF paper=RGB(248,250,255), ink=RGB(25,35,56),
    muted=RGB(89,105,135), hover=RGB(230,238,252),rule=RGB(221,227,240);
enum class Mark { Brand, History, Pause, Resume, Adjust, Exit };
struct Item {
    UINT id;
    const wchar_t *label,*shortcut;
    Mark mark;
    UINT dpi;
    bool disabled=false;
    int px(int n) const {return MulDiv(n,int(dpi),96);}
    int height() const {return px(id==5?48:id==3?47:39);}
};
inline HFONT face(int size,bool title=false,bool cjk=false){
    return CreateFontW(-size,0,0,0,title?FW_SEMIBOLD:FW_NORMAL,FALSE,FALSE,FALSE,DEFAULT_CHARSET,
        OUT_TT_ONLY_PRECIS,CLIP_DEFAULT_PRECIS,ANTIALIASED_QUALITY,DEFAULT_PITCH,cjk?L"Microsoft YaHei UI":L"Segoe UI");
}
inline bool chinese(LPCWSTR s){for(;*s;++s)if(*s>=0x3400&&*s<=0x9fff)return true;return false;}
inline int keyWidth(const Item& it,HDC dc){
    if(!*it.shortcut)return 0;
    HFONT f=face(it.px(12),false,chinese(it.shortcut));
    HGDIOBJ prev=f?SelectObject(dc,f):nullptr;
    SIZE sz{};
    GetTextExtentPoint32W(dc,it.shortcut,lstrlenW(it.shortcut),&sz);
    if(f){SelectObject(dc,prev);DeleteObject(f);}
    return sz.cx;
}
inline int width(const Item& it){
    int w=it.px(252);
    if(*it.shortcut){
        HDC dc=CreateCompatibleDC(nullptr);
        if(dc){
            int needed=it.px(138)+keyWidth(it,dc);
            if(w<needed)w=needed;
            DeleteDC(dc);
        }
    }
    return w;
}
inline HMENU active{};
inline bool measure(MEASUREITEMSTRUCT* m){
    if(!active||!m||m->CtlType!=ODT_MENU||!m->itemData)return false;
    const auto& item=*reinterpret_cast<const Item*>(m->itemData);
    m->itemWidth=width(item);m->itemHeight=item.height();
    return true;
}
// Small antialiased strokes avoid depending on an installed icon font.
inline void symbol(HDC dc,Mark mark,int x,int y,int n,COLORREF fg,COLORREF bg){
    auto coverage=[mark](float u,float v){
        auto line=[u,v](float a,float b,float c,float d){
            float dx=c-a,dy=d-b;
            float t=((u-a)*dx+(v-b)*dy)/(dx*dx+dy*dy);
            t=t<0?0:t>1?1:t;
            float sx=u-a-t*dx,sy=v-b-t*dy;
            return sx*sx+sy*sy<0.59f;
        };
        auto ring=[u,v](float a,float b){
            float t=(u-a)*(u-a)+(v-b)*(v-b);return t>=2&&t<=7;
        };
        switch(mark){
        case Mark::History:{
            float d=(u-9)*(u-9)+(v-9)*(v-9);
            return (d>30&&d<49&&(u>3.5f||v>10||v<6))||line(2,2.5f,2,7)||
                line(2,7,6,7)||line(9,5.5f,9,9)||line(9,9,12,11);
        }
        case Mark::Pause:return line(6,3.5f,6,14.5f)||line(12,3.5f,12,14.5f);
        case Mark::Resume:return line(5,3,5,15)||line(5,3,14,9)||line(5,15,14,9);
        case Mark::Adjust:return ring(6,5)||ring(12,13)||line(2,5,4,5)||line(8,5,16,5)||
                line(2,13,10,13)||line(14,13,16,13);
        case Mark::Exit:return line(9,2,9,9)||((v>9||u<6.5f||u>11.5f)&&
                (u-9)*(u-9)+(v-9.5f)*(v-9.5f)>30&&(u-9)*(u-9)+(v-9.5f)*(v-9.5f)<49);
        default:return false;
        }
    };
    for(int j=0;j<n;j++)for(int i=0;i<n;i++){
        int a=0,b=0,overlap=0;
        for(int sj=0;sj<3;sj++)for(int si=0;si<3;si++){
            float u=(i*3+si+.5f)*6/n,v=(j*3+sj+.5f)*6/n;
            if(mark==Mark::Brand){
                // Two rounded rewind marks in the overlay's 32 x 26 coordinates.
                auto tile=[](float x,float y){
                    if(x<.5f||x>17.8f)return false;
                    float d=x<3.4f?3.4f-x:x>15?x-15:0;
                    float h=y<0?-y:y;
                    if(d*d+h*h<=7.84f)return true;
                    if(x>=15){h=h>8.8f?h-8.8f:0;return d*d+h*h<=7.84f;}
                    if(x>13.3f&&h>8.8f)return (15-x)*(15-x)+(h-8.8f)*(h-8.8f)<=7.84f;
                    return x>=1.7f&&h<=.75f*x+1.04f;
                };
                float px=u*32/18,py=(v-9)*32/18;
                bool left=tile(px,py),right=tile(px-12.7f,py);
                if(left&&right)overlap++;
                else if(left)a++;
                else if(right)b++;
            }else a+=coverage(u,v);
        }
        if(!a&&!b&&!overlap)continue;
        auto mix=[=](int c,int p,int q,int r){return (a*c+b*q+overlap*r+(9-a-b-overlap)*p+4)/9;};
        SetPixelV(dc,x+i,y+j,RGB(mix(GetRValue(fg),GetRValue(bg),117,59),
            mix(GetGValue(fg),GetGValue(bg),82,51),mix(GetBValue(fg),GetBValue(bg),242,183)));
    }
}
inline void paint(const Item& it,HDC dc,RECT r,bool hot){
    const int saved=SaveDC(dc);
    if(!saved)return;
    const auto px=[&](int n){return it.px(n);};
    SelectObject(dc,GetStockObject(DC_BRUSH));SelectObject(dc,GetStockObject(NULL_PEN));
    SetDCBrushColor(dc,paper);
    FillRect(dc,&r,(HBRUSH)GetStockObject(DC_BRUSH));
    if(it.id==3||it.id==5){
        const int y=it.id==3?r.top+px(3):r.bottom-px(4);
        SetDCBrushColor(dc,rule);
        RECT divider{r.left+px(16),y,r.right-px(16),y+1};
        FillRect(dc,&divider,(HBRUSH)GetStockObject(DC_BRUSH));
        if(it.id==3)r.top+=px(7);else r.bottom-=px(7);
    }
    hot=hot&&!it.disabled;
    if(hot){
        SetDCBrushColor(dc,hover);
        RoundRect(dc,r.left+px(6),r.top+px(1),r.right-px(6),r.bottom-px(1),px(18),px(18));
    }
    SetBkMode(dc,TRANSPARENT);
    auto text=[&](LPCWSTR s,int left,int right,int size,COLORREF color,bool title=false){
        RECT area{left,r.top,right,r.bottom};
        HFONT f=face(px(size),title,chinese(s));
        HGDIOBJ old=f?SelectObject(dc,f):nullptr;
        SetTextColor(dc,color);
        DrawTextW(dc,s,-1,&area,DT_LEFT|DT_SINGLELINE|DT_VCENTER|DT_NOPREFIX|DT_END_ELLIPSIS);
        if(f){SelectObject(dc,old);DeleteObject(f);}
    };
    const bool brand=it.id==5;
    const auto disabled=RGB(124,135,155);
    const auto color=it.disabled&&!brand?disabled:ink;
    const int mid=(r.top+r.bottom)/2;
    symbol(dc,it.mark,r.left+px(17),mid-px(9),px(18),brand?RGB(22,113,245):color,hot?hover:paper);
    const int right=r.right-px(18),key=right-keyWidth(it,dc);
    text(it.label,r.left+px(46),key-px(12),brand?16:14,color,brand);
    if(brand){
        const auto dot=!wcscmp(it.shortcut,L"正在记录")?RGB(18,167,119):
            !wcscmp(it.shortcut,L"采集异常")?RGB(198,67,60):RGB(194,124,26);
        SetDCBrushColor(dc,dot);
        Ellipse(dc,key-px(14),mid-px(3),key-px(8),mid+px(3));
    }
    if(*it.shortcut)text(it.shortcut,key,right+px(1),12,it.disabled&&!brand?disabled:muted);
    RestoreDC(dc,saved);
}
struct Rows {
    Item list[5];
    Rows(UINT dpi,bool paused,bool welcome,const wchar_t* status,const wchar_t* toggleKey,const wchar_t* pauseKey):
        list{{5,L"LifeOS",status,Mark::Brand,dpi,true},
             {1,L"打开回溯",toggleKey,Mark::History,dpi,welcome},
             {2,welcome?L"暂不记录":paused?L"恢复记录":L"暂停记录",pauseKey,paused?Mark::Resume:Mark::Pause,dpi},
             {4,L"设置",L"",Mark::Adjust,dpi,welcome},
             {3,L"退出 LifeOS",L"",Mark::Exit,dpi}}{}
};
inline bool draw(DRAWITEMSTRUCT* d){
    if(!active||!d||d->CtlType!=ODT_MENU||(HMENU)d->hwndItem!=active||!d->itemData)return false;
    paint(*reinterpret_cast<const Item*>(d->itemData),d->hDC,d->rcItem,(d->itemState&ODS_SELECTED)!=0);
    return true;
}
inline int show(HWND host, bool paused,bool welcome,const wchar_t* status,const wchar_t* toggleKey,const wchar_t* pauseKey){
    if(active)return 0;
    POINT pt{};GetCursorPos(&pt);
    UINT dpi=GetDpiForWindow(WindowFromPoint(pt));
    if(!dpi)dpi=GetDpiForSystem();
    Rows menu(dpi,paused,welcome,status,toggleKey,pauseKey);
    active=CreatePopupMenu();
    if(!active)return 0;
    HIGHCONTRASTW hc{sizeof(hc)};
    const bool contrast=SystemParametersInfoW(SPI_GETHIGHCONTRAST,sizeof(hc),&hc,0)&&(hc.dwFlags&HCF_HIGHCONTRASTON);
    MENUINFO info{sizeof(info)};
    if(!contrast){
        info.fMask=MIM_STYLE|MIM_BACKGROUND;info.dwStyle=MNS_NOCHECK;
        info.hbrBack=CreateSolidBrush(paper);SetMenuInfo(active,&info);
    }
    for(auto& it:menu.list){
        MENUITEMINFOW row{sizeof(row)};
        row.fMask=MIIM_FTYPE|MIIM_ID|MIIM_DATA|MIIM_STATE|MIIM_STRING;
        row.fType=contrast?MFT_STRING:MFT_OWNERDRAW;
        row.wID=it.id;row.dwItemData=reinterpret_cast<ULONG_PTR>(&it);
        row.fState=it.disabled?MFS_DISABLED:MFS_ENABLED;
        wchar_t name[120]{};
        swprintf_s(name,L"%ls%ls%ls",it.label,*it.shortcut?L"\t":L"",it.shortcut);
        row.dwTypeData=name;
        if(!InsertMenuItemW(active,UINT(-1),TRUE,&row))
            AppendMenuW(active,MF_STRING|(it.disabled?MF_GRAYED:0),it.id,name);
    }
    SetForegroundWindow(host);
    int result=TrackPopupMenu(active,TPM_RETURNCMD|TPM_RIGHTBUTTON,pt.x,pt.y,0,host,nullptr);
    DestroyMenu(active);active=nullptr;
    if(info.hbrBack)DeleteObject(info.hbrBack);
    PostMessageW(host,WM_NULL,0,0);
    return result;
}
}
