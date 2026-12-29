#pragma once
#include <imm.h>
#include <windowsx.h>

static string controlAt(float x,float y){
    for(auto i=surface.hits.rbegin();i!=surface.hits.rend();++i){
        auto r=i->r;
        if(x>=r.left&&x<r.right&&y>=r.top&&y<r.bottom)return i->id;
    }
    return {};
}
static bool highUnit(wchar_t c){return c>=0xd800&&c<=0xdbff;}
static bool lowUnit(wchar_t c){return c>=0xdc00&&c<=0xdfff;}
static size_t beforeCaret(const wstring& s,size_t i){
    if(!i)return 0;
    --i;if(i&&lowUnit(s[i])&&highUnit(s[i-1]))--i;
    return i;
}
static size_t afterCaret(const wstring& s,size_t i){
    if(i>=s.size())return s.size();
    return i+((highUnit(s[i])&&i+1<s.size()&&lowUnit(s[i+1]))?2:1);
}
static void replaceQuery(wstring text){
    if(model.appsOpen){
        if(model.appSelected){model.appSelected=false;model.appTerm.clear();}
        for(auto& c:text)if(c<L' ')c=L' ';
        model.appTerm+=text;
        if(model.appTerm.size()>120)model.appTerm.resize(120);
        if(!model.appTerm.empty()&&highUnit(model.appTerm.back()))model.appTerm.pop_back();
        model.composition.clear();model.matchApps();return;
    }
    auto& s=model.editBuffer();
    if(model.editingProvider()){
        auto field=model.provider.field;
        if(field>=3&&text.find_first_not_of(L"0123456789")!=wstring::npos)return;
        if(field<3)while(!text.empty()&&text.back()<L' ')text.pop_back();
    }
    if(model.selecting){s.clear();model.selecting=false;model.caret=0;}
    auto begin=model.caret=std::min(model.caret,s.size());
    size_t cap=model.editingProvider()?(model.provider.field>=3?7:4096):model.chatEditing()?400:256;
    size_t space=s.size()>=cap?0:cap-s.size();
    if(text.size()>space)text.resize(space);
    if(!text.empty()&&highUnit(text.back()))text.pop_back();
    for(auto& c:text)if(c<L' ')c=L' ';
    s.insert(begin,text);model.caret+=text.size();
    model.composition.clear();model.appsOpen=false;
    if(model.editingProvider())model.providerChanged();else if(!model.chatEditing())model.find();
}
static void pasteQuery(HWND w){
    if(!OpenClipboard(w))return;
    wstring t;
    if(auto h=GetClipboardData(CF_UNICODETEXT)){
        if(auto data=static_cast<const wchar_t*>(GlobalLock(h))){
            const auto size=std::min<size_t>(GlobalSize(h)/sizeof(wchar_t),model.editingProvider()?4097:400);
            t.assign(data,wcsnlen(data,size));GlobalUnlock(h);
        }
    }
    CloseClipboard();
    if(model.editingProvider()&&t.size()>4096){model.provider.note(L"输入过长，请检查内容。",true);return;}
    if(!t.empty())replaceQuery(std::move(t));
}
static void imePosition(HWND w){
    if(!model.editingText()||!surface.dc)return;
    for(const auto& h:surface.hits)if(h.id==(model.editingProvider()?"cfg/field"+std::to_string(model.provider.field):model.appsOpen?"appFilter":model.chatEditing()?"ask/input":"query")){
        const auto text=model.appsOpen?model.appTerm:model.editingProvider()&&model.provider.field==1?
            wstring(model.caret,L'•'):model.editBuffer().substr(0,model.caret);
        const auto k=model.editingProvider()?model.provider.field:-1;
        const float pad=k>=0?12.f:0.f;
        const float inset=k==1||k==2?46.f:15.f;
        const float x=std::min(h.r.right-inset,h.r.left+pad+surface.measure(text,14));
        POINT p{LONG((x-surface.left)*surface.scale),LONG((h.r.bottom-surface.top)*surface.scale)};
        if(auto im=ImmGetContext(w)){
            COMPOSITIONFORM f{};f.dwStyle=CFS_POINT;f.ptCurrentPos=p;
            ImmSetCompositionWindow(im,&f);
            CANDIDATEFORM c{};c.dwStyle=CFS_CANDIDATEPOS;c.ptCurrentPos=p;
            ImmSetCandidateWindow(im,&c);ImmReleaseContext(w,im);
        }
        break;
    }
}
static bool queryIME(HWND w,UINT msg,LPARAM flags){
    if(msg==WM_IME_STARTCOMPOSITION){imePosition(w);return false;}
    if(msg==WM_IME_ENDCOMPOSITION){model.composition.clear();repaint();return false;}
    if(msg!=WM_IME_COMPOSITION)return false;
    if(!(flags&(GCS_RESULTSTR|GCS_COMPSTR)))return false;
    HIMC im=ImmGetContext(w);if(!im)return false;
    auto read=[&](DWORD tag){
        LONG bytes=ImmGetCompositionStringW(im,tag,nullptr,0);
        if(bytes<=0||bytes>16384||bytes%2!=0)return wstring{};
        wstring text(size_t(bytes)/2,L'\0');
        if(ImmGetCompositionStringW(im,tag,text.data(),DWORD(bytes))!=bytes)return wstring{};
        return text;
    };
    wstring result,composition;
    if(flags&GCS_RESULTSTR)result=read(GCS_RESULTSTR);
    if(flags&GCS_COMPSTR)composition=read(GCS_COMPSTR);
    ImmReleaseContext(w,im);
    if(!result.empty())replaceQuery(std::move(result));
    model.composition=std::move(composition);
    imePosition(w);repaint();return true;
}
static void keyFocus(bool reverse){
    vector<string> options;
    for(const auto& h:surface.hits)if(!h.id.empty()&&!h.id.starts_with("video"))options.push_back(h.id);
    if(options.empty())return;
    auto i=std::find(options.begin(),options.end(),model.focus);
    if(i==options.end())model.focus=reverse?options.back():options.front();
    else model.focus=options[(size_t(i-options.begin())+(reverse?options.size()-1:1))%options.size()];
    if(model.sheet=="time"){
        const auto& f=model.focus;
        model.field=(f=="t0"||f=="t1"||f=="t2")?f[1]-'0':-1;
        model.digits=0;
    }
}
// Keep drag updates and long jumps immediate. Mouse-wheel and segment
// navigation can animate short distances without blocking decode or input.
static void keyStep(bool shift,bool next){
    auto from=model.pos;
    if(model.gliding)model.pos=model.glideTarget;
    model.act(shift?(next?"next2":"prev2"):(next?"next":"previous"));
    const auto target=model.pos;model.pos=from;
    model.glide(target,intro::motion&&!shift);
}
static bool inputKeys(HWND w,UINT msg,WPARAM wp,LPARAM lp){
    const bool ctrl=(GetKeyState(VK_CONTROL)&0x8000)!=0;
    const bool alt=(GetKeyState(VK_MENU)&0x8000)!=0;
    const bool shift=(GetKeyState(VK_SHIFT)&0x8000)!=0;
    const bool win=(GetKeyState(VK_LWIN)&0x8000)||(GetKeyState(VK_RWIN)&0x8000);
    const bool repeat=(lp&(1LL<<30))!=0;
    if(model.watch){
        if(repeat)return true;
        if(wp==VK_ESCAPE||(wp==VK_TAB&&!ctrl&&!alt))model.act("esc");
        else if(wp==VK_CONTROL||wp==VK_MENU||wp==VK_SHIFT||wp==VK_LWIN||wp==VK_RWIN){}
        else if(win||(!ctrl&&!alt)||wp>255)model.tell(L"请按住 Ctrl 或 Alt，再按一个键。Esc 取消");
        else model.bindKey(int(wp)|((int(ctrl)*2+int(alt)+int(shift)*4)<<8));
        return true;
    }
    if(msg==WM_SYSKEYDOWN||win||alt)return false;
    if(!model.composition.empty()&&wp==VK_ESCAPE){
        if(auto im=ImmGetContext(w)){
            ImmNotifyIME(im,NI_COMPOSITIONSTR,CPS_CANCEL,0);ImmReleaseContext(w,im);
        }
        model.composition.clear();return true;
    }
    if(wp==VK_PROCESSKEY||!model.composition.empty())return false;
    if(wp==VK_ESCAPE){if(!repeat)model.act("esc");return true;}
    if(model.picker!="-"){
        int count=model.picker=="backend"?3:model.picker=="range"?6:model.picker=="days"?model.dayCount:model.capacityCount;
        if(wp==VK_UP||wp==VK_DOWN)model.option=(model.option+count+(wp==VK_UP?-1:1))%count;
        else if(wp==VK_HOME||wp==VK_END)model.option=wp==VK_HOME?0:count-1;
        else if(wp==VK_RETURN||wp==VK_SPACE)model.choose(model.option);
        else if(wp==VK_TAB)model.act("esc");
        return true;
    }
    if(ctrl&&wp=='J'&&(model.sheet=="-"||model.editingSearch())){
        if(!repeat)model.act("ask/toggle");return true;
    }
    if(model.sheet=="model"){
        auto& c=model.provider;
        if(c.saving)return true;
        if(!c.popup.empty()){
            if(wp==VK_HOME||wp==VK_END)c.browse(wp==VK_HOME?0:c.menuCount()-1);
            else if(wp==VK_UP||wp==VK_DOWN||wp==VK_PRIOR||wp==VK_NEXT)
                c.browse(c.index+(wp==VK_UP?-1:wp==VK_DOWN?1:wp==VK_NEXT?6:-6));
            else if(wp==VK_RETURN&&!repeat)model.act("cfg/choice"+std::to_string(c.index));
            else if(wp==VK_TAB)c.popup.clear();
            return true;
        }
        if(ctrl&&wp==VK_RETURN){if(!repeat)model.act("cfg/save");return true;}
        if(wp==VK_TAB){
            keyFocus(shift);
            if(model.focus.starts_with("cfg/field"))model.providerFocus(itemIndex(model.focus,9));
            else{c.field=-1;c.showKey=false;model.selecting=false;}
            return true;
        }
        if(!model.editingProvider()){
            if((wp==VK_RETURN||wp==VK_SPACE)&&!repeat&&!model.focus.empty())model.act(model.focus);
            return true;
        }
        if(wp==VK_RETURN){if(!repeat)model.providerFocus((c.field+1)%5);return true;}
        if(wp==VK_DOWN||wp==VK_UP||wp==VK_PRIOR||wp==VK_NEXT){
            if(c.field==2&&wp==VK_DOWN&&!c.models.empty())model.act("cfg/models");
            return true;
        }
        if(c.field==1&&ctrl&&(wp=='C'||wp=='X'))return true;
    }
    if(ctrl&&wp==VK_RETURN&&!repeat){
        if(model.previewing()){model.act("copyLine");return true;}
        if(model.editingSearch()){model.act("line/"+std::to_string(model.selected));return true;}
        if(model.saved.valid&&model.sheet=="-"){model.act("previewLine");return true;}
    }
    if(model.chatOpen&&!model.large&&model.sheet=="-"){
        if(ctrl&&wp=='K'){model.act("search");return true;}
        if(wp==VK_TAB){keyFocus(shift);return true;}
        if(wp==VK_RETURN&&!repeat&&!model.focus.empty()&&model.focus!="ask/input"){
            model.act(model.focus);return true;
        }
        if(wp==VK_PRIOR||wp==VK_NEXT){
            model.chatScroll=std::clamp(model.chatScroll+(wp==VK_PRIOR?-220:220),0,model.chatLimit);
            return true;
        }
        if(!model.chatEditing())return true;
        model.focus.clear();
        if(wp==VK_RETURN){if(!repeat)model.act("ask/send");return true;}
    }
    if(model.editingSearch()&&model.appsOpen){
        auto& t=model.appTerm;
        if(ctrl&&wp=='A')model.appSelected=true;
        else if(ctrl&&wp=='V')pasteQuery(w);
        else if(wp==VK_BACK||wp==VK_DELETE){
            if(model.appSelected||wp==VK_DELETE)t.clear();
            else t.resize(beforeCaret(t,t.size()));
            model.appSelected=false;model.matchApps();
        }else if(!model.appMatches.empty()){
            const auto& matches=model.appMatches;
            auto i=std::find(matches.begin(),matches.end(),itemIndex(model.focus,4));
            int current=i==matches.end()?model.appOffset:int(i-matches.begin());
            if(wp==VK_RETURN&&!repeat)model.act("app/"+std::to_string(matches[current]));
            else if(wp==VK_UP||wp==VK_DOWN||wp==VK_TAB||wp==VK_PRIOR||wp==VK_NEXT){
                int step=wp==VK_PRIOR?-model.visibleApps:wp==VK_NEXT?model.visibleApps:
                    (wp==VK_UP||(wp==VK_TAB&&shift))?-1:1;
                int index=std::clamp(current+step,0,int(matches.size())-1);
                model.focus="app/"+std::to_string(matches[index]);
                model.appOffset=std::clamp(model.appOffset,index-model.visibleApps+1,index);
            }
        }
        imePosition(w);return true;
    }
    if(model.editingText()){
        auto& s=model.editBuffer();auto& at=model.caret;at=std::min(at,s.size());
        if(ctrl&&(wp=='K'||wp=='F'||wp=='A')){model.selecting=true;at=s.size();}
        else if(ctrl&&wp=='V')pasteQuery(w);
        else if(ctrl&&(wp=='C'||wp=='X')&&model.selecting){
            model.copy(s);if(wp=='X')replaceQuery({});
        }else if(ctrl&&wp=='C'&&model.editingSearch()&&model.selected<int(model.results.size())){
            model.act("line/"+std::to_string(model.selected));
        }else if(wp==VK_DELETE||wp==VK_BACK){
            if(model.selecting)replaceQuery({});
            else if(at>0&&wp==VK_BACK){auto i=beforeCaret(s,at);s.erase(i,at-i);at=i;if(model.editingProvider())model.providerChanged();else if(!model.chatEditing())model.find();}
            else if(at<s.size()&&wp==VK_DELETE){s.erase(at,afterCaret(s,at)-at);if(model.editingProvider())model.providerChanged();else if(!model.chatEditing())model.find();}
        }else if(wp==VK_LEFT||wp==VK_RIGHT||wp==VK_HOME||wp==VK_END){
            bool left=wp==VK_LEFT||wp==VK_HOME;
            if(model.selecting||wp==VK_HOME||wp==VK_END)at=left?0:s.size();
            else at=left?beforeCaret(s,at):afterCaret(s,at);
            model.selecting=false;
        }else if(wp==VK_UP||wp==VK_DOWN||wp==VK_TAB){
            const int step=wp==VK_UP?-1:wp==VK_DOWN?1:shift?-1:1;
            model.selectResult(model.selected+step);
        }else if(wp==VK_PRIOR||wp==VK_NEXT)model.act(wp==VK_PRIOR?"prevPage":"nextPage");
        else if(wp==VK_RETURN&&!repeat){
            model.act("result",model.selected);
        }
        if(model.editingText())imePosition(w);
        return true;
    }
    if(model.sheet!="-"){
        if(wp==VK_TAB){keyFocus(shift);return true;}
        if(model.sheet=="time"){
            int digit=wp>=VK_NUMPAD0&&wp<=VK_NUMPAD9?int(wp-VK_NUMPAD0):wp>='0'&&wp<='9'?int(wp-'0'):-1;
            if(digit>=0){if(model.field<0)model.field=0;model.digit(digit);return true;}
            if(wp==VK_RETURN&&model.field>=0){model.jump();return true;}
            if((wp==VK_UP||wp==VK_DOWN)&&model.field>=0){model.adjustTime(wp==VK_UP?1:-1);return true;}
            if(wp==VK_LEFT||wp==VK_RIGHT){
                int i=model.field<0?(wp==VK_RIGHT?0:2):(model.field+(wp==VK_RIGHT?1:2))%3;
                model.act("t"+std::to_string(i));return true;
            }
            if(wp==VK_PRIOR||wp==VK_NEXT){model.changeMonth(wp==VK_PRIOR?-1:1);return true;}
        }
        if(model.sheet=="welcome"&&(wp==VK_LEFT||wp==VK_RIGHT||wp==VK_UP||wp==VK_DOWN)){
            model.act(wp==VK_LEFT||wp==VK_UP?"mode3":"mode2");
            model.focus=model.wgc?"mode2":"mode3";return true;
        }
        if(ctrl&&wp=='C'&&(model.sheet=="diag"||model.sheet=="text")){
            model.act(model.sheet=="diag"?"diagCopy":"textCopy");return true;
        }
        if((model.sheet=="diag"||model.sheet=="text"||model.previewing())&&(wp==VK_PRIOR||wp==VK_NEXT||wp==VK_UP||wp==VK_DOWN)){
            const int step=(wp==VK_UP?-1:wp==VK_DOWN?1:wp==VK_PRIOR?-10:10);
            model.scroll=std::clamp(model.scroll+step,0,model.scrollMax);return true;
        }
        if(wp==VK_UP||wp==VK_DOWN)keyFocus(wp==VK_UP);
        else if((wp==VK_RETURN||wp==VK_SPACE)&&!repeat){
            if(!model.focus.empty())model.act(model.focus);
            else if(model.sheet=="time")model.jump();
        }
        return true;
    }
    if(ctrl&&(wp=='K'||wp=='F')){model.act("search");return true;}
    if(ctrl)return false;
    if(repeat&&wp!=VK_LEFT&&wp!=VK_RIGHT&&wp!=VK_ADD&&wp!=VK_SUBTRACT)return true;
    switch(wp){
    case VK_TAB:model.act(shift?"backtab":"tab");break;
    case VK_LEFT:keyStep(shift,false);break;
    case VK_RIGHT:keyStep(shift,true);break;
    case VK_SPACE:model.act("space");break;
    case VK_HOME:model.act("oldest");break;
    case VK_END:model.act("latest");break;
    case VK_RETURN:model.act("fit");break;
    case 'F':model.act("star");break;
    case VK_ADD:case VK_OEM_PLUS:model.act("in");break;
    case VK_SUBTRACT:case VK_OEM_MINUS:model.act("out");break;
    case VK_F1:model.act("keys");break;
    case VK_OEM_2:if(shift)model.act("keys");else{model.act("search");model.pendingHigh=L'/';}break;
    default:return false;
    }
    return true;
}
static bool input(HWND w,UINT msg,WPARAM wp,LPARAM lp){
    if(msg==WM_TIMER&&wp==141){KillTimer(w,141);repaint();return true;}
    if(msg==WM_SETCURSOR&&LOWORD(lp)==HTCLIENT){
        if(model.dragging){SetCursor(LoadCursor(nullptr,IDC_SIZEWE));return true;}
        if(surface.hover=="query"||surface.hover=="appFilter"||surface.hover=="ask/input"||surface.hover.starts_with("cfg/field")){SetCursor(LoadCursor(nullptr,IDC_IBEAM));return true;}
        if(!surface.hover.empty()&&surface.hover!="cfg/dismiss"&&!surface.hover.starts_with("video")){
            SetCursor(LoadCursor(nullptr,IDC_HAND));return true;
        }
        return false;
    }
    if(model.editingText()&&(msg==WM_IME_COMPOSITION||msg==WM_IME_STARTCOMPOSITION||msg==WM_IME_ENDCOMPOSITION))
        return queryIME(w,msg,lp);
    if(msg==WM_KEYDOWN||msg==WM_SYSKEYDOWN){
        if(!inputKeys(w,msg,wp,lp))return false;
        repaint();return true;
    }
    if(msg==WM_CHAR||msg==WM_SYSCHAR){
        if(model.picker=="-"&&model.editingText()&&msg==WM_CHAR&&wp>=32&&wp!=127){
            auto c=wchar_t(wp);
            if(highUnit(c)){model.pendingHigh=c;return true;}
            const auto pending=std::exchange(model.pendingHigh,wchar_t{});
            if(c==L'/'&&pending==L'/')return true;
            if(lowUnit(c)&&highUnit(pending))replaceQuery(wstring{pending,c});
            else if(!lowUnit(c))replaceQuery(wstring(1,c));
            imePosition(w);repaint();
        }
        return true;
    }
    if(msg==WM_CAPTURECHANGED||msg==WM_CANCELMODE||msg==WM_KILLFOCUS){
        model.slidingBar=false;model.dragging=false;model.pressed.clear();
        if(msg==WM_KILLFOCUS){
            model.provider.showKey=false;
            model.hoverTime=-1;model.composition.clear();model.pendingHigh=0;
            if(model.watch||model.picker!="-"||model.appsOpen)model.act("esc");
            repaint();
        }
        return false;
    }
    if(msg==WM_MOUSELEAVE){
        model.tracking=false;model.hoverTime=-1;surface.hover.clear();repaint();return true;
    }
    if(msg==WM_MOUSEWHEEL||msg==WM_MOUSEHWHEEL){
        int direction=GET_WHEEL_DELTA_WPARAM(wp)>0?-1:1;
        if(msg==WM_MOUSEHWHEEL)direction=-direction;
        if(model.sheet=="model"){
            auto& c=model.provider;
            if(!c.popup.empty())c.browse(c.index+direction);
            repaint();return true;
        }
        if(model.chatOpen&&model.sheet=="-"&&!model.large){
            POINT p{GET_X_LPARAM(lp),GET_Y_LPARAM(lp)};ScreenToClient(w,&p);
            auto pt=surface.point(p.x,p.y);
            if(pt.x>=model.chatLeft&&pt.y>=model.chatTop&&pt.y<model.chatBottom){
                model.chatScroll=std::clamp(model.chatScroll+direction*58,0,model.chatLimit);
                repaint();return true;
            }
        }
        if(model.picker!="-"){
            int count=model.picker=="backend"?3:model.picker=="range"?6:model.picker=="days"?model.dayCount:model.capacityCount;
            model.option=std::clamp(model.option+direction,0,count-1);
        }else if(model.editingSearch()){
            if(model.appsOpen){
                model.appOffset=std::clamp(model.appOffset+direction,0,std::max(0,int(model.appMatches.size())-model.visibleApps));
                if(!model.appMatches.empty())model.focus="app/"+std::to_string(model.appMatches[model.appOffset]);
            }
            else{
                surface.hover.clear();
                float units=std::abs(int(GET_WHEEL_DELTA_WPARAM(wp)))/float(WHEEL_DELTA);
                model.scrollBy(direction*units*111.f,intro::motion&&units>=.5f);
            }
        }else if(model.sheet=="text"||model.sheet=="diag"||model.previewing())
            model.scroll=std::clamp(model.scroll+direction*3,0,model.scrollMax);
        else if(model.sheet=="-"&&!model.dragging){
            if(GET_KEYSTATE_WPARAM(wp)&MK_CONTROL)model.act("wheel",direction);
            else{
                auto delta=int64_t(GET_WHEEL_DELTA_WPARAM(wp));
                const auto units=std::min<int64_t>(std::abs(delta),300);
                auto target=model.gliding?model.glideTarget:model.pos;
                model.glide(target+direction*model.span()*units/2600,intro::motion);
            }
        }
        repaint();return true;
    }
    if(msg!=WM_MOUSEMOVE&&msg!=WM_LBUTTONDOWN&&msg!=WM_LBUTTONUP&&msg!=WM_RBUTTONUP&&msg!=WM_LBUTTONDBLCLK)return false;
    const auto p=surface.point(GET_X_LPARAM(lp),GET_Y_LPARAM(lp));
    const float x=p.x,y=p.y,rail=820-surface.top;
    if(model.slidingBar&&(msg==WM_MOUSEMOVE||msg==WM_LBUTTONUP)){
        if(model.editingSearch())model.scrollTo((y-model.grabY-model.clipTop)*model.maxScroll()/model.barRange(),false);
        if(msg==WM_LBUTTONUP){model.slidingBar=false;ReleaseCapture();}
        repaint();return true;
    }
    const bool inRail=model.sheet=="-"&&!model.large&&model.haveFrames()&&y>=rail;
    const auto id=controlAt(x,y);
    const double step=double(model.span())/(W-2*surface.left);
    if(msg==WM_MOUSEMOVE){
        if(!model.tracking){
            TRACKMOUSEEVENT e{sizeof(e),TME_LEAVE,w,0};model.tracking=TrackMouseEvent(&e)!=0;
        }
        if(model.dragging){
            if(std::abs(x-model.dragX)>3)model.dragMoved=true;
            if(model.dragMoved){model.move(model.dragOrigin+int64_t((model.dragX-x)*step));repaint();}
            return true;
        }
        bool hover=inRail&&!model.playing;
        const auto t=model.pos+int64_t((x-W*.5)*step);
        hover=hover&&t>=model.first&&t<=model.last;
        if(surface.hover!=id||hover||model.hoverTime>=0){
            model.hoverTime=hover?t:-1;model.hoverX=x;
            model.hoverLane=model.lane==2?int(y>rail+25):model.lane;
            surface.hover=id;repaint();
        }
        return true;
    }
    if(msg==WM_RBUTTONUP||msg==WM_LBUTTONDBLCLK){
        if(model.sheet=="-"&&(id=="video0"||id=="video1")){
            model.act(msg==WM_RBUTTONUP?"ocrtext":"dbl",id.back()-'0');repaint();
        }
        return true;
    }
    if(msg==WM_LBUTTONDOWN){
        model.focus.clear();model.pressed=id;
        if(model.editingSearch()){
            model.scrollTo(model.scrollY,false);
            if(id=="resultBar"){
                auto y0=model.barY();
                model.grabY=y>=y0&&y<=y0+model.barSize()?y-y0:model.barSize()/2;
                model.slidingBar=true;SetCapture(w);
                model.scrollTo((y-model.grabY-model.clipTop)*model.maxScroll()/model.barRange(),false);
                repaint();return true;
            }
        }
        if(model.watch){model.act("esc");if(id=="hot"+std::to_string(model.hot))model.pressed.clear();}
        if(inRail){
            model.gliding=false;model.dragging=true;model.dragMoved=false;
            model.dragX=x;model.dragOrigin=model.pos;model.playing=false;
            model.hoverTime=-1;SetCapture(w);
        }
        repaint();return true;
    }
    if(model.dragging){
        model.dragging=false;
        if(!model.dragMoved)model.glide(model.dragOrigin+int64_t((x-W*.5)*step),intro::motion);
        else model.move(model.dragOrigin+int64_t((model.dragX-x)*step));
        ReleaseCapture();
    }else if(model.pressed==id){
        if(id.empty()){
            if(model.picker!="-"||model.appsOpen||model.sheet=="main"||model.sheet=="time"||model.sheet=="screens")model.act("esc");
        }else{
            const auto oldCaret=model.editingProvider()&&id=="cfg/field"+std::to_string(model.provider.field)?model.caret:0;
            if(model.sheet=="-"&&(id=="previous"||id=="next"))keyStep(false,id=="next");
            else model.act(id);
            if(model.appsOpen)imePosition(w);
            if(model.editingProvider()&&id.starts_with("cfg/field")){
                auto& data=model.editBuffer();
                if(!data.empty()&&surface.dc&&model.provider.field!=1){
                    for(auto& h:surface.hits)if(h.id==id){
                        auto entry=surface.layout(data,14,400,131072,41);
                        FLOAT advance=0,dy=0;DWRITE_HIT_TEST_METRICS caret{};
                        entry->HitTestTextPosition(UINT32(std::min(oldCaret,data.size())),FALSE,&advance,&dy,&caret);
                        const float width=h.r.right-h.r.left-(model.provider.field==2?54.f:24.f);
                        float point=std::max(0.f,x-h.r.left-12+std::max(0.f,advance-width+4));
                        BOOL trail=0,inside=0;DWRITE_HIT_TEST_METRICS hit{};
                        if(SUCCEEDED(entry->HitTestPoint(point,20,&trail,&inside,&hit)))
                            model.caret=std::min<size_t>(data.size(),hit.textPosition+(trail?hit.length:0));
                    }
                }
                imePosition(w);
            }
            if((model.editingSearch()&&id=="query")||(model.chatEditing()&&id=="ask/input")){
                auto& value=model.chatEditing()?model.chatDraft:model.query;
                if(!value.empty()&&surface.dc){
                    size_t offset=0;
                    for(auto& h:surface.hits)if(h.id==id){
                        float after=surface.measure(value.substr(0,model.caret),14);
                        float px=std::max(0.f,x-h.r.left+std::max(0.f,after-(h.r.right-h.r.left)+6));
                        while(offset<value.size()){
                            auto end=afterCaret(value,offset);
                            if(surface.measure(value.substr(0,end),14)>px+3.5f)break;
                            offset=end;
                        }
                    }
                    model.caret=offset;model.selecting=false;
                }
                imePosition(w);
            }
        }
    }
    model.pressed.clear();repaint();return true;
}
