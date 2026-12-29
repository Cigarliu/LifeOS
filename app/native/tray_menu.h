#pragma once
#include <windows.h>

// Keep native focus, dismissal and keyboard navigation. No hidden browser or
// resident GDI handles. All owner-draw data lives on the TrackPopupMenu stack.
namespace flyout {
struct Item {
    UINT id;
    const wchar_t *label,*shortcut,*glyph;
    UINT dpi;
    bool disabled=false;
    int px(int n) const {return MulDiv(n,int(dpi),96);}
};
constexpr COLORREF paper=RGB(247,249,255), blue=RGB(28,104,233), hover=RGB(228,238,255);
inline HMENU active{};
inline bool measure(MEASUREITEMSTRUCT* m){
    if(!active||!m||m->CtlType!=ODT_MENU||!m->itemData)return false;
    const auto& item=*reinterpret_cast<const Item*>(m->itemData);
    m->itemWidth=item.px(258);
    m->itemHeight=item.px(item.id==5?48:item.id==3?47:40);
    return true;
}
inline void paint(const Item& it,HDC dc,RECT r,bool hot){
    const int saved=SaveDC(dc);
    if(!saved)return;
    const auto px=[&](int n){return it.px(n);};
    SelectObject(dc,GetStockObject(DC_BRUSH));SelectObject(dc,GetStockObject(NULL_PEN));
    SetDCBrushColor(dc,paper);
    FillRect(dc,&r,(HBRUSH)GetStockObject(DC_BRUSH));
    if(it.id==3||it.id==5){
        int y=it.id==3?r.top+px(3):r.bottom-px(4);
        SetDCBrushColor(dc,RGB(224,231,245));
        Rectangle(dc,r.left+px(14),y,r.right-px(14),y+px(1));
        if(it.id==3)r.top+=px(7);else r.bottom-=px(7);
    }
    hot=hot&&!it.disabled;
    if(hot){
        SetDCBrushColor(dc,it.id==3?RGB(254,231,238):hover);
        RoundRect(dc,r.left+px(5),r.top+px(1),r.right-px(5),r.bottom-px(1),px(20),px(20));
    }
    SetBkMode(dc,TRANSPARENT);
    auto text=[&](LPCWSTR s,int left,int right,int size,int weight,COLORREF color,UINT flags,LPCWSTR face){
        RECT area{r.left+px(left),r.top,r.right-px(right),r.bottom};
        HFONT f=CreateFontW(-px(size),0,0,0,weight,FALSE,FALSE,FALSE,DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,CLIP_DEFAULT_PRECIS,CLEARTYPE_QUALITY,DEFAULT_PITCH,face);
        HGDIOBJ old=f?SelectObject(dc,f):nullptr;
        SetTextColor(dc,color);
        DrawTextW(dc,s,-1,&area,flags|DT_SINGLELINE|DT_VCENTER|DT_NOPREFIX|DT_END_ELLIPSIS);
        if(f){SelectObject(dc,old);DeleteObject(f);}
    };
    const auto ink=hot?(it.id==3?RGB(176,48,68):blue):RGB(30,48,79);
    const auto muted=RGB(90,109,141);
    if(it.id==5){
        const int x=r.left+px(18),y=(r.top+r.bottom)/2;
        for(int i=0;i<2;i++){
            SetDCBrushColor(dc,i?RGB(117,82,242):blue);
            const int left=x+px(7*i);
            POINT tri[]={{left,y},{left+px(9),y-px(7)},{left+px(9),y+px(7)}};
            Polygon(dc,tri,3);
        }
    }else text(it.glyph,18,0,16,400,it.disabled?muted:hot?ink:blue,DT_LEFT,L"Segoe MDL2 Assets");
    text(it.label,46,16,14,it.id==5?600:400,it.disabled&&it.id!=5?muted:ink,DT_LEFT,L"Segoe UI");
    text(it.shortcut,0,17,12,400,muted,DT_RIGHT,L"Segoe UI");
    RestoreDC(dc,saved);
}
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
    Item items[]={
        {5,L"LifeOS",status,L"",dpi,true},
        {1,L"打开回溯",toggleKey,L"\ue81c",dpi,welcome},
        {2,welcome?L"暂不记录":paused?L"恢复记录":L"暂停记录",pauseKey,paused?L"\ue768":L"\ue769",dpi},
        {4,L"设置",L"",L"\ue713",dpi,welcome},
        {3,L"退出 LifeOS",L"",L"\ue8bb",dpi}
    };
    active=CreatePopupMenu();
    if(!active)return 0;
    HIGHCONTRASTW hc{sizeof(hc)};
    const bool contrast=SystemParametersInfoW(SPI_GETHIGHCONTRAST,sizeof(hc),&hc,0)&&(hc.dwFlags&HCF_HIGHCONTRASTON);
    MENUINFO info{sizeof(info)};
    if(!contrast){
        info.fMask=MIM_STYLE|MIM_BACKGROUND;info.dwStyle=MNS_NOCHECK;
        info.hbrBack=CreateSolidBrush(paper);SetMenuInfo(active,&info);
    }
    for(auto& it:items){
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
