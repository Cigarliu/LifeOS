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
static void changedText(){
    if(model.editingProvider())model.providerChanged();
    else if(model.chatFinding()){
        // Keep DPAPI/SQLite work off the keystroke path. Invalidate old
        // search tickets now so Enter cannot open a stale conversation.
        model.chatList=model.chatRemove=0;model.chatTitles.clear();model.chatListedMore=false;
        model.chatDebounce=true;
        if(!surface.windowOwner||!SetTimer(surface.windowOwner,142,190,nullptr))model.chatBrowse();
    }else if(!model.chatEditing())model.find();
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
        if((field==3||field==4)&&text.find_first_not_of(L"0123456789")!=wstring::npos)return;
        if(field<3)while(!text.empty()&&text.back()<L' ')text.pop_back();
    }
    if(model.selecting){s.clear();model.selecting=false;model.caret=0;}
    auto begin=model.caret=std::min(model.caret,s.size());
    const bool multiline=model.chatEditing()||(model.editingProvider()&&model.provider.field==5);
    if(multiline){
        // Accept CRLF and LF from the clipboard as one visual line break.
        size_t out=0;
        for(size_t i=0;i<text.size();++i){
            auto c=text[i];
            if(c==L'\r'){
                if(i+1<text.size()&&text[i+1]==L'\n')++i;
                c=L'\n';
            }
            text[out++]=c;
        }
        text.resize(out);
    }
    size_t cap=model.editingProvider()?(model.provider.field==5?2000:model.provider.field==6?512:model.provider.field>=3?7:4096):model.chatEditing()?400:256;
    size_t space=s.size()>=cap?0:cap-s.size();
    if(text.size()>space)text.resize(space);
    if(!text.empty()&&highUnit(text.back()))text.pop_back();
    for(auto& c:text)if(c<L' '&&!(multiline&&c==L'\n'))c=L' ';
    s.insert(begin,text);model.caret+=text.size();
    model.composition.clear();model.appsOpen=false;
    changedText();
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
    for(const auto& h:surface.hits)if(h.id==(model.editingProvider()?"cfg/field"+std::to_string(model.provider.field):model.appsOpen?"appFilter":model.chatFinding()?"ask/find":model.chatEditing()?"ask/input":"query")){
        const auto text=model.appsOpen?model.appTerm:model.editingProvider()&&model.provider.field==1?
            wstring(model.caret,L'•'):model.editBuffer().substr(0,model.caret);
        const auto k=model.editingProvider()?model.provider.field:-1;
        const float pad=k>=0?12.f:0.f;
        const float inset=k==1||k==2?46.f:15.f;
        float x=k==5?0:std::min(h.r.right-inset,h.r.left+pad+surface.measure(text,14)),y=h.r.bottom;
        if(k==5){
            auto editor=surface.soulEdit();
            x=editor.px+editor.x;y=editor.py+editor.y-model.provider.soulScroll+23;
        }
        if(model.chatEditing()){
            const auto edit=surface.askEdit();
            x=h.r.left+edit.x;y=model.chatBottom-99-edit.extra+31+edit.y-edit.offset;
        }
        POINT p{LONG((x-surface.left)*surface.scale),LONG((y-surface.top)*surface.scale)};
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
    const bool chat=model.chatOpen&&!model.large&&model.sheet=="-";
    bool overlay=chat&&!model.chatPop.empty();
    for(const auto& h:surface.hits){
        if(h.id.empty()||h.id=="ask/inert"||h.id.starts_with("video"))continue;
        if(chat){
            if(overlay){
                if(h.id=="ask/dismiss")overlay=false;
                continue;
            }
            if(!h.id.starts_with("ask/")&&h.id!="prefs")continue;
        }
        options.push_back(h.id);
    }
    if(options.empty())return;
    if(chat&&model.focus.empty()&&model.chatEditing())model.focus="ask/input";
    auto i=std::find(options.begin(),options.end(),model.focus);
    if(i==options.end())model.focus=reverse?options.back():options.front();
    else model.focus=options[(size_t(i-options.begin())+(reverse?options.size()-1:1))%options.size()];
    if(model.sheet=="time"){
        const auto& f=model.focus;
        model.field=(f=="t0"||f=="t1"||f=="t2")?f[1]-'0':-1;
        model.digits=0;
    }
}
static void scrollAsk(int delta){
    if(model.chatPop.empty()){
        model.chatOrigin=model.chatScroll;
        int base=model.chatGlide>=0?model.chatTarget:model.chatScroll;
        model.chatTarget=std::clamp(base+delta,0,model.chatLimit);
        model.chatTail=false;model.chatGlide=ms();model.chatSeek=0;
        if(!intro::motion||model.chatOrigin==model.chatTarget){
            model.chatScroll=model.chatTarget;model.chatGlide=-999;
            model.chatTail=model.chatScroll>=model.chatLimit&&!model.chatNewer;
        }
    }else if(model.chatPop!="scope"&&model.chatPop!="attach")
        model.chatMenuScroll=std::clamp(model.chatMenuScroll+delta,0,model.chatMenuLimit);
}
static void positionAskCaret(const Surface::AskEdit& edit,float x,float y){
    auto& text=model.chatDraft;
    model.selecting=false;
    if(!edit.lines||text.empty()){model.caret=0;return;}
    BOOL trailing=0,inside=0;DWRITE_HIT_TEST_METRICS hit{};
    if(SUCCEEDED(edit.lines->HitTestPoint(std::max(0.f,x),y,&trailing,&inside,&hit))){
        model.caret=std::min<size_t>(text.size(),hit.textPosition+(trailing?hit.length:0));
        if(model.caret<text.size()&&model.caret&&lowUnit(text[model.caret]))--model.caret;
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
    if(wp==VK_ESCAPE){
        if(!repeat)model.act(model.chatOpen&&model.sheet=="-"&&!model.large&&!model.chatPop.empty()?"ask/dismiss":"esc");
        return true;
    }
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
            const bool imageMenu=c.popup=="visual"||c.popup=="quality";
            if(wp==VK_HOME||wp==VK_END||wp==VK_UP||wp==VK_DOWN||wp==VK_PRIOR||wp==VK_NEXT){
                surface.hover.clear();
                c.browse(wp==VK_HOME?0:wp==VK_END?c.menuCount()-1:
                         c.index+(wp==VK_UP?-1:wp==VK_DOWN?1:wp==VK_NEXT?6:-6));
            }else if((wp==VK_RETURN||(imageMenu&&wp==VK_SPACE))&&!repeat){
                if(imageMenu&&ctrl)return true;
                auto previous=c.popup;
                model.act("cfg/choice"+std::to_string(c.index));
                if(imageMenu)model.focus="cfg/"+previous;
            }else if(wp==VK_TAB)model.act("cfg/esc");
            return true;
        }
        if(c.memoryPage&&wp==VK_RETURN&&(ctrl||c.field==6)){
            if(!repeat)model.act("cfg/memoSave");return true;
        }
        if(ctrl&&wp==VK_RETURN){if(!repeat)model.act(c.soulPage?"cfg/soulDone":"cfg/save");return true;}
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
        if(c.soulPage){
            c.soulFollow=true;
            if(wp==VK_RETURN){if(!repeat)replaceQuery(L"\n");return true;}
            if(wp==VK_UP||wp==VK_DOWN||wp==VK_PRIOR||wp==VK_NEXT){
                const auto e=surface.soulEdit();
                float dy=(wp==VK_PRIOR||wp==VK_NEXT)?336.f:24.f;
                surface.placeSoulCaret(e.x,e.y+12+((wp==VK_PRIOR||wp==VK_UP)?-dy:dy));return true;
            }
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
        if(model.saved.valid&&model.sheet=="-"&&!model.chatOpen){model.act("previewLine");return true;}
    }
    if(model.chatOpen&&!model.large&&model.sheet=="-"){
        if(ctrl&&wp=='K'){model.act("search");return true;}
        const bool chooser=model.chatPop=="scope"||model.chatPop=="attach";
        if(chooser&&(wp==VK_UP||wp==VK_DOWN)){keyFocus(wp==VK_UP);return true;}
        if(wp==VK_TAB){keyFocus(shift);return true;}
        if(wp==VK_RETURN&&!repeat&&!model.focus.empty()&&model.focus!="ask/input"&&model.focus!="ask/find"){
            // Ignore stale keyboard focus after an async answer replaces its controls.
            if(std::any_of(surface.hits.begin(),surface.hits.end(),[](auto& h){return h.id==model.focus;}))
                model.act(model.focus);
            else model.focus.clear();
            return true;
        }
        if(wp==VK_PRIOR||wp==VK_NEXT){
            scrollAsk(wp==VK_PRIOR?-220:220);
            return true;
        }
        if(!model.chatEditing()&&!model.chatFinding())return true;
        model.focus.clear();
        if(wp==VK_RETURN){
            if(!repeat){
                if(model.chatFinding()){
                    if(!model.chatTitles.empty())model.act(model.chatPop=="tasks"?"ask/task/0":"ask/history/0");
                    else model.chatBrowse();
                }else if(shift){replaceQuery(L"\n");imePosition(w);}
                else model.act(ctrl&&model.chatState=="working"?"ask/queue":"ask/send");
            }
            return true;
        }
        if(wp==VK_UP||wp==VK_DOWN){
            if(model.chatFinding()){scrollAsk(wp==VK_UP?-59:59);return true;}
            const auto edit=surface.askEdit();
            positionAskCaret(edit,edit.x,edit.y+(wp==VK_UP?-11.f:31.f));
            imePosition(w);return true;
        }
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
            else if(at>0&&wp==VK_BACK){auto i=beforeCaret(s,at);s.erase(i,at-i);at=i;changedText();}
            else if(at<s.size()&&wp==VK_DELETE){s.erase(at,afterCaret(s,at)-at);changedText();}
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
    if(msg==WM_TIMER&&wp==142){
        KillTimer(w,142);
        if(model.chatDebounce&&model.chatFinding()){model.chatBrowse();repaint();}
        return true;
    }
    if(msg==WM_SETCURSOR&&LOWORD(lp)==HTCLIENT){
        if(model.dragging){SetCursor(LoadCursor(nullptr,IDC_SIZEWE));return true;}
        if(surface.hover=="query"||surface.hover=="appFilter"||surface.hover=="ask/input"||surface.hover=="ask/find"||surface.hover.starts_with("cfg/field")){SetCursor(LoadCursor(nullptr,IDC_IBEAM));return true;}
        if(!surface.hover.empty()&&surface.hover!="cfg/dismiss"&&surface.hover!="ask/inert"&&!surface.hover.starts_with("video")){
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
            if(c.soulPage){c.soulScroll=std::clamp(c.soulScroll+direction*72,0,c.soulLimit);c.soulFollow=false;}
            else if(!c.popup.empty()){surface.hover.clear();c.browse(c.index+direction);}
            repaint();return true;
        }
        if(model.chatOpen&&model.sheet=="-"&&!model.large){
            POINT p{GET_X_LPARAM(lp),GET_Y_LPARAM(lp)};ScreenToClient(w,&p);
            auto pt=surface.point(p.x,p.y);
            if(pt.x>=model.chatLeft&&pt.x<model.chatLeft+458&&pt.y>=model.chatTop&&pt.y<model.chatBottom){
                scrollAsk(direction*std::max(1,58*std::abs(int(GET_WHEEL_DELTA_WPARAM(wp)))/WHEEL_DELTA));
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
                if(model.provider.field==5&&surface.dc){
                    surface.placeSoulCaret(x-Surface::SoulLayout::px,y-Surface::SoulLayout::py+model.provider.soulScroll);
                }else if(!data.empty()&&surface.dc&&model.provider.field!=1){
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
            if(model.chatEditing()&&id=="ask/input"&&surface.dc&&model.composition.empty()){
                const auto edit=surface.askEdit();
                for(const auto& h:surface.hits)if(h.id==id)
                    positionAskCaret(edit,x-h.r.left,y-h.r.top-10+edit.offset);
                imePosition(w);
            }
            if((model.editingSearch()&&id=="query")||(model.chatFinding()&&id=="ask/find")){
                auto& value=model.chatFinding()?model.chatFind:model.query;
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
