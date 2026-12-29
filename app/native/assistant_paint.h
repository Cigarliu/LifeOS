// This is part of Surface. Use the same D2D device, DirectWrite cache and
// bounded texture window as rewind. No additional window or browser surface.
static constexpr UINT ink=0x19294aff,muted=0x637698ff,indigo=0x4268deff;
#include "assistant_markdown.h"
void sparkle(float x,float y,float size){
    auto star=[&](float cx,float cy,float radius,UINT fill){
        ComPtr<ID2D1PathGeometry> path;OK(factory->CreatePathGeometry(&path));
        ComPtr<ID2D1GeometrySink> sink;OK(path->Open(&sink));
        sink->BeginFigure({cx,cy-radius},D2D1_FIGURE_BEGIN_FILLED);
        const float k=radius*.21f;
        sink->AddBezier({{cx+k,cy-k},{cx+k,cy-k},{cx+radius,cy}});
        sink->AddBezier({{cx+k,cy+k},{cx+k,cy+k},{cx,cy+radius}});
        sink->AddBezier({{cx-k,cy+k},{cx-k,cy+k},{cx-radius,cy}});
        sink->AddBezier({{cx-k,cy-k},{cx-k,cy-k},{cx,cy-radius}});
        sink->EndFigure(D2D1_FIGURE_END_CLOSED);OK(sink->Close());
        dc->FillGeometry(path.Get(),brush(fill));
    };
    star(x-size*.13f,y+size*.09f,size*.46f,0x4c62ffff);
    star(x+size*.24f,y-size*.27f,size*.24f,0x8357ffff);
}
void askIcon(float x,float y,string glyph,UINT c=0x50678fff){
    auto stroke=[&](float a,float b,float d,float e){
        dc->DrawLine({x+a,y+b},{x+d,y+e},brush(c),1.3f);
    };
    if(glyph=="history"||glyph=="clock"||glyph=="retry"){
        round(rect(x-6.5f,y-6.5f,13,13),6.5f,c,1.15f);
        if(glyph!="retry"){stroke(0,-4,0,0);stroke(0,0,3,2);}
        if(glyph!="clock"){stroke(-7,-7,-7,-3);stroke(-7,-3,-3,-3);}
    }else if(glyph=="toggle"){
        round(rect(x-7,y-6,14,12),1.6f,c,1.2f);
        stroke(1,-6,1,6);stroke(-4,-3,-1,0);stroke(-1,0,-4,3);
    }else if(glyph=="latest"){
        stroke(0,-6,0,6);stroke(0,6,-5,1);stroke(0,6,5,1);
    }else if(glyph=="trash"){
        stroke(-6,-4,6,-4);stroke(-2,-6,2,-6);
        stroke(-4,-2,-3.5f,6);stroke(4,-2,3.5f,6);stroke(-3.5f,6,3.5f,6);
    }else if(glyph=="new"||glyph=="edit"){
        stroke(-6,-5,0,-5);stroke(-6,-5,-6,7);stroke(-6,7,6,7);stroke(6,7,6,0);
        stroke(-2,2,6,-6);stroke(0,3,8,-5);stroke(6,-6,8,-5);stroke(-2,2,0,3);
    }else if(glyph=="copy"){
        round(rect(x-3,y-3,9,10),1,c,1.2f);stroke(-6,4,-6,-6);stroke(-6,-6,2,-6);
    }else if(glyph=="check"){
        round(rect(x-5.5f,y-5.5f,11,11),5.5f,c,1.15f);stroke(-2,0,0,2);stroke(0,2,6,-5);
    }else if(glyph=="attach"){
        stroke(-6,0,6,0);stroke(0,-6,0,6);
    }else if(glyph=="photo"){
        round(rect(x-7,y-6,14,12),2,c,1.2f);
        round(rect(x+1,y-4,3,3),1.5f,c);
        stroke(-6,3,-2,-1);stroke(-2,-1,2,3);stroke(2,3,4,1);stroke(4,1,7,4);
    }else if(glyph=="remove"){
        stroke(-3.5f,-3.5f,3.5f,3.5f);stroke(-3.5f,3.5f,3.5f,-3.5f);
    }else if(glyph=="chevron"){
        stroke(-3,-1.5f,0,1.5f);stroke(0,1.5f,3,-1.5f);
    }else if(glyph=="scan"){
        for(float i:{-1.f,1.f})for(float j:{-1.f,1.f}){
            stroke(i*6,j*5,i*3,j*5);stroke(i*6,j*5,i*6,j*2);
        }
        stroke(-3,-1,3,-1);stroke(-3,1,1,1);
    }else if(glyph=="bell"){
        round(rect(x-4,y-6,8,9),4,c,1.15f);stroke(-4,0,-6,4);stroke(4,0,6,4);
        stroke(-6,4,6,4);stroke(-1,6,1,6);
    }else if(glyph=="send"){
        stroke(0,-7,0,7);stroke(0,-7,6,-1);stroke(0,-7,-6,-1);
    }
}
void askTag(Rect r,const string& id,const wstring& label,bool selected=false){
    bool hot=hover=="ask/"+id;
    round(r,(r.bottom-r.top)/2,hot?0xffffffff:selected?0xe8eeffff:0xffffffb0);
    round(r,(r.bottom-r.top)/2,selected?0x97adffff:0xdce5faff,1);
    text(r,label,12.5f,500,selected?indigo:0x3d5890ff,1);hit(r,"ask/"+id,false);
}
void askButton(float x,float y,const string& action){
    auto r=rect(x-15,y-15,30,30);auto id="ask/"+action;
    if(hover==id||model.chatPop==action)round(r,9,0x4268de12);
    askIcon(x,y,action,hover==id?indigo:0x566e96ff);hit(r,id,false);
}
void askLaunch(){
    float w=model.chatOpen?38.f:120.f;
    auto r=rect(1185-w,23, w,38);
    round(r,19,hover=="ask/toggle"||model.chatOpen?0xfffffff8:0xffffffb0);
    round(r,19,model.chatOpen?0xafa6ff8f:0xffffffe0,1);
    sparkle(r.left+20,42,20);
    if(!model.chatOpen)text(rect(r.left+36,23,w-38,38),L"Ask LifeOS",14,600,0x354f87ff);
    hit(r,"ask/toggle",false);
}
float askReveal() const{
    if(!model.askRevealing())return 1;
    float r=std::clamp(float(ms()-model.chatStart)/185.f,0.f,1.f);
    return 1-(1-r)*(1-r)*(1-r);
}
void askMonitors(){
    float x=left+48,limit=W-left-48-486*askReveal(),y0=top+93,y1=H-top-191;
    // At 1600 x 900 this leaves a 1018 x 573 stage beside a 458 px pane.
    for(int m=0;m<2;++m)if(model.lane==2||model.lane==m){
        float a=y0,b=y1;
        if(model.lane==2){if(m==0)b=(a+b)/2-24;else a=(a+b)/2+24;}
        auto r=video({x,a,limit,b},m,model.pos,15);
        const float y=r.bottom+11;
        const auto seg=model.segment(m,model.pos);
        if(seg){
            icon(rect(r.left+2,y+7,18,18),seg->app);
            text(rect(r.left+31,y,std::max(80.f,r.right-r.left-260),32),
                 model.title(seg->app)+(m?L"    ·    副屏":L"    ·    主屏"),13,450,0x304861ff);
        }
        if(seg&&r.right-r.left>420){
            const auto a=rect(r.right-205,y,98,32),b=rect(r.right-98,y,98,32);
            const string frame="ask/here"+std::to_string(m),ocr="ask/ocr"+std::to_string(m);
            for(auto button:{a,b}){round(button,16,0xffffff99);round(button,16,0xffffffd0,1);}
            hit(a,ocr);hit(b,frame);
            askIcon(a.left+20,y+16,"scan");sparkle(b.left+20,y+16,15);
            text(rect(a.left+34,y,60,32),L"画面文字",12.5f,500,ink);
            text(rect(b.left+34,y,60,32),L"问此画面",12.5f,500,ink);
        }
    }
}
void askBackdrop(Rect bounds){
    for(int i=0;i<8;++i){
        float d=i*2.f;
        round({bounds.left-d,bounds.top-d+5,bounds.right+d,bounds.bottom+d+6},22+d,
              0x29386700u+UINT(16-i*2),4.f);
    }
    D2D1_GRADIENT_STOP stops[]={{0,color(0xfffffff9)},{.5f,color(0xfafafffa)},{1,color(0xeff2fffa)}};
    ComPtr<ID2D1GradientStopCollection> collection;
    OK(dc->CreateGradientStopCollection(stops,3,D2D1_GAMMA_2_2,D2D1_EXTEND_MODE_CLAMP,&collection));
    ComPtr<ID2D1LinearGradientBrush> gradientBrush;
    auto spec=D2D1::LinearGradientBrushProperties({bounds.left,bounds.top},{bounds.right,bounds.bottom});
    OK(dc->CreateLinearGradientBrush(spec,collection.Get(),&gradientBrush));
    dc->FillRoundedRectangle({bounds,22,22},gradientBrush.Get());
    round(bounds,22,0xffffffdb,1);
}
// A shared DirectWrite layout keeps the displayed caret, click target and IME
// candidate window aligned across wrapping, zoom, CJK and surrogate pairs.
struct AskEdit {
    ComPtr<IDWriteTextLayout> lines;
    float x=0,y=0,offset=0,extra=0;
};
AskEdit askEdit(){
    AskEdit edit;
    auto value=model.chatDraft;
    auto at=std::min(model.caret,value.size());
    if(model.chatEditing()){value.insert(at,model.composition);at+=model.composition.size();}
    if(value.empty())return edit;
    edit.lines=layout(value,14,400,396,18000,true);
    DWRITE_LINE_SPACING_METHOD method{};float spacing=0,baseline=0;
    edit.lines->GetLineSpacing(&method,&spacing,&baseline);
    if(method!=DWRITE_LINE_SPACING_METHOD_UNIFORM||spacing!=21||baseline!=16)
        edit.lines->SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM,21,16);
    DWRITE_TEXT_METRICS bounds{};edit.lines->GetMetrics(&bounds);
    DWRITE_HIT_TEST_METRICS cursor{};
    edit.lines->HitTestTextPosition(UINT32(at),FALSE,&edit.x,&edit.y,&cursor);
    edit.extra=std::clamp(bounds.height-21.f,0.f,63.f);
    edit.offset=std::max(0.f,edit.y-edit.extra);
    return edit;
}
bool askHasPin()const{return model.chatImage||(model.chatAttached&&model.historyTools);}
wstring askCarry(const Model::AskTurn& row){
    if(row.contextTurns<0)return {};
    wstring value=L"前文  ·  "+std::to_wstring(row.contextTurns)+L" 轮问答";
    if(row.contextQuestions>0)value+=L"  ·  "+std::to_wstring(row.contextQuestions)+L" 轮仅提问";
    if(row.compacted)value+=L"  ·  已压缩";
    return value;
}
void askUsage(float x,float y){
    auto t=model.chatMeter();
    if(!t)return;
    // The ring is request occupancy, not a progress bar or a running bill.
    // Pair it with the host's receipt rather than counting visible bubbles.
    const bool previous=t!=model.turn();
    const bool limited=!t->contextNotice.empty()||t->contextQuestions>0;
    wstring caption;
    if(previous)caption=model.chatEdit?L"分支前":L"上次";
    else if(limited)caption=L"前文受限";
    else if(t->contextTurns>0)caption=L"前文 "+std::to_wstring(t->contextTurns)+L" 轮";
    else if(t->compacted)caption=L"已压缩";
    const float width=std::min(76.f,measure(caption,11.5f,450));
    auto ring=rect(x+319-width,y-14,73+width,28);
    if(hover=="ask/context"||model.chatPop=="context"||model.focus=="ask/context")round(ring,10,0x4268de12);
    if(!caption.empty())text(rect(ring.left+4,y-14,width+2,28),caption,11.5f,450,
        limited&&!previous?0xab612aff:muted,2);
    round(rect(x+333,y-6,12,12),6,0xdce4faff,2);
    auto point=[&](float percent){
        float theta=percent*.06283185f;
        return D2D1::Point2F(x+339+6*std::sin(theta),y-6*std::cos(theta));
    };
    const auto used=float(t->percent());
    for(float i=0;i<used;i+=4)
        dc->DrawLine(point(i),point(std::min(i+4,used)),brush(used>=90?0xc2753aff:indigo),2);
    text(rect(x+349,y-14,43,28),t->usageLabel(),11.5f,450,muted);
    hit(ring,"ask/context",false);
}
void askComposer(float x,float bottom,float composerTop,const AskEdit& edit){
    bool confirm=model.chatState=="confirm"&&model.turn();
    bool pinned=askHasPin()&&!confirm;
    const bool active=model.chatEditing();
    const Rect box{x+16,composerTop,x+442,bottom-16};
    round(box,17,0xffffffff);
    round(box,17,active?0xadc2ffff:0xdce3f3ff,1);
    if(model.chatEdit){
        text(rect(x+33,box.top+7,305,26),L"编辑问题  ·  发送后将创建新对话",12.5f,450,indigo);
        askTag(rect(x+369,box.top+8,56,24),"editCancel",L"取消");
    }
    if(pinned){
        auto label=wstring(model.imageLane==2?L"双屏":model.imageLane?L"副屏":L"主屏")+
            (model.chatImage?L"截图  ":model.chatNearbyText?L" · 仅文字  ":L"画面  ")+dayLabel(model.imageAt)+L"  "+wide(clockLabel(model.imageAt));
        const auto chip=rect(x+28,box.top+10+(model.chatEdit?31.f:0.f),measure(label,12,450)+55,27);
        const bool hot=hover=="ask/detach"||model.focus=="ask/detach";
        round(chip,10,hot?0xe4ecffff:0xeff3ffff);
        askIcon(chip.left+15,chip.top+13.5f,model.chatImage?"photo":"scan",indigo);
        text(rect(chip.left+29,chip.top,chip.right-chip.left-52,27),label,12,450,0x355798ff);
        askIcon(chip.right-13,chip.top+13.5f,"remove",hot?indigo:muted);
        hit(chip,"ask/detach",false);
        if(model.canChangePinMode()){
            const bool limited=model.chatNearbyText;
            const auto action=!limited?L"改为仅文字":model.chatVisualPolicy=="always"?
                L"同范围看图 · 可直接发送":L"同范围看图 · 每轮询问";
            const auto width=measure(action,12.5f,500)+21;
            askTag(rect(x+430-width,chip.top,width,27),limited?"pinVision":"pinText",action,limited);
        }else if(!model.chatImage&&model.chatNearbyText&&!model.asking()&&model.visionEnabled&&model.chatVisualPolicy=="off"){
            text({chip.right+8,chip.top,x+428,chip.bottom},L"已禁止自主查看画面",12,400,muted,2);
        }
    }
    auto field=rect(x+31,bottom-99-edit.extra,398,41+edit.extra);
    if(!confirm)hit(field,"ask/input",false);
    dc->PushAxisAlignedClip({field.left,field.top+9,field.right,field.bottom-9},D2D1_ANTIALIAS_MODE_ALIASED);
    const float origin=field.top+10-edit.offset;
    if(!edit.lines)text(field,model.needsModel()?L"写下问题，配置模型后再发送…":model.turn()?L"继续追问…":L"向 LifeOS 提问…",14,400,0x8294bbff);
    else{
        if(active&&(model.selecting||!model.composition.empty())){
            const bool select=model.selecting;
            DWRITE_HIT_TEST_METRICS ranges[16]{};UINT32 count=0;
            edit.lines->HitTestTextRange(select?0:UINT32(model.caret),
                UINT32(select?model.chatDraft.size():model.composition.size()),field.left,origin,ranges,16,&count);
            for(UINT32 n=0;n<std::min<UINT32>(count,16);++n){
                const auto& part=ranges[n];
                round(rect(part.left,part.top+(select?0:20),part.width,select?21:1),1,select?0x2176f729:indigo);
            }
        }
        dc->DrawTextLayout({field.left,origin},edit.lines.Get(),brush(ink));
    }
    if(active&&(model.focus.empty()||model.focus=="ask/input"))
        round(rect(field.left+edit.x,origin+edit.y+1,1.3f,19),.5f,indigo);
    dc->PopAxisAlignedClip();
    const float y=bottom-42;
    if(model.restoringChat()){
        text(rect(x+31,y-15,260,30),model.chatLoad?L"正在恢复对话…":L"请先重新读取对话",12,450,muted);
    }else if(confirm){
        const auto& pending=*model.turn();
        auto scope=wstring(model.scopeLabels[pending.scope])+
            (pending.lane==2?L"  ·  全部屏幕":pending.lane?L"  ·  副屏":L"  ·  主屏");
        text(rect(x+31,y-15,336,30),model.historyTools?scope:pending.image?L"仅附加本次截图":L"已关闭历史检索",12.5f,450,muted);
    }else if(model.chatState=="working"&&!model.chatDraft.empty()){
        if(model.directTextEnabled&&model.turn()&&!model.turn()->image){
            askTag(rect(x+29,y-14,94,28),"steer",L"立即补充",true);
            askTag(rect(x+131,y-14,100,28),"queue",L"答完再问");
        }else text(rect(x+31,y-15,292,30),L"本轮需要确认  ·  回答后可发送草稿",12,400,muted);
    }else if(model.historyTools||model.visionEnabled){
        if(!model.asking())askButton(x+43,y,"attach");
        const float leftEdge=x+(model.asking()?30.f:65.f);
        if(model.historyTools){
            const bool adjustable=!model.asking()&&!pinned;
            const auto label=wstring(model.scopeLabels[pinned?1:model.chatScope]);
            const float width=measure(label,12.5f,450)+56;
            Rect scope=rect(leftEdge-4,y-15,width,30);
            bool hot=adjustable&&(hover=="ask/scope"||model.chatPop=="scope");
            if(hot)round(scope,10,0x4268de12);
            auto color=hot?indigo:0x52698fff;
            askIcon(leftEdge+10,y,"clock",color);
            text(rect(leftEdge+23,y-15,width-43,30),label,12.5f,450,color);
            if(adjustable){
                askIcon(scope.right-12,y,"chevron",color);
                hit(scope,"ask/scope",false);
            }
        }else text(rect(leftEdge,y-15,256,30),pinned?L"仅附加本次截图":L"已关闭历史检索",12,400,muted);
    }else if(model.providerLoaded){
        text(rect(x+31,y-15,260,30),model.needsModel()?L"尚未启用模型":L"仅对话 · 历史检索与图片输入已关闭",12,400,muted);
    }
    askUsage(x,y);
    const bool stop=model.asking();
    const bool ready=stop||(!model.needsModel()&&!model.restoringChat()&&model.composition.empty()&&
        model.chatDraft.find_first_not_of(L" \n\r\t")!=wstring::npos);
    const string action=stop?"ask/stop":"ask/send";
    auto send=rect(x+398,y-16,32,32);
    round(send,16,ready?(hover==action?0x405de7ff:0x5b74faff):0xa5b4ffff);
    if(stop)round(rect(x+409,y-5,10,10),2,0xffffffff);
    else askIcon(x+414,y,"send",0xffffffff);
    if(stop||(!model.needsModel()&&!model.restoringChat()))hit(send,action,false);
}
void askMenu(float x,float y,float bottom,float composerTop){
    auto& pop=model.chatPop;
    if(pop.empty())return;
    auto curtain=rect(x+1,y,456,bottom-y-1);
    hit(curtain,"ask/dismiss",false);
    if(pop=="context"||pop=="proposal"){
        bool proposal=pop=="proposal";
        auto t=proposal?model.chatTurn(model.chatProposal):model.chatMeter();
        if(!t){pop.clear();return;}
        wstring title=L"保存为模型偏好？",summary=t->proposal;
        if(!proposal){
            title=t!=model.turn()?(model.chatEdit?L"分支前的上下文":L"上次请求的上下文"):
                model.asking()?L"本次请求的上下文":t->done?L"最近一次请求的上下文":L"未完成请求的上下文";
            summary=t->contextReported?L"最近一次模型上报    ":t->contextTurns<0?L"历史记录    ":L"本机估算    ";
            summary+=std::to_wstring(t->used)+L" / "+std::to_wstring(t->budget)+L" tokens";
            if(t->contextTurns>=0)summary+=L"\n"+askCarry(*t);
            else if(t->compacted)summary+=L"\n已压缩上下文";
            if(!t->contextNotice.empty())summary+=L"\n"+t->contextNotice;
            summary+=L"\n\n占比按单次请求计算，会随图片、工具结果和前文的长度变化。";
        }
        auto note=layout(summary,13.5f,400,332,16384,true);
        note->SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM,21,16);
        DWRITE_TEXT_METRICS metrics{};note->GetMetrics(&metrics);
        // Leave the complete draft, branch banner and pinned scope visible.
        const float edge=composerTop-14,chrome=proposal?124.f:79.f;
        const float view=std::min({252.f,metrics.height,edge-y-12-chrome});
        const float size=view+chrome;
        auto menu=rect(x+44,edge-size,370,size);
        shadow(menu,15);round(menu,15,0xffffffff);round(menu,15,0xdce5faff,1);
        hit(menu,"ask/inert",false);
        text(rect(menu.left+19,menu.top+13,326,28),title,15,600,ink);
        model.chatMenuLimit=std::max(0,int(std::ceil(metrics.height-view)));
        model.chatMenuScroll=std::min(model.chatMenuScroll,model.chatMenuLimit);
        dc->PushAxisAlignedClip(rect(menu.left+18,menu.top+48,335,view),D2D1_ANTIALIAS_MODE_ALIASED);
        dc->DrawTextLayout({menu.left+19,menu.top+48-model.chatMenuScroll},note.Get(),brush(ink));
        dc->PopAxisAlignedClip();
        if(model.chatMenuLimit){
            const auto ratio=view/metrics.height;
            round(rect(menu.right-10,menu.top+48+ratio*model.chatMenuScroll,3,ratio*view),1.5f,0x637ba565);
        }
        if(proposal){
            askTag(rect(menu.left+19,menu.bottom-49,76,32),"dismiss",L"取消");
            askTag(rect(menu.right-159,menu.bottom-49,140,32),"saveProposal",L"保存到模型偏好",true);
        }
        return;
    }
    if(pop=="attach"){
        const int screens=model.lane==2||!model.runs[1].empty()?2:1;
        const int count=(model.historyTools?1:0)+(model.visionEnabled?screens:0);
        const float height=12+count*37+31;
        auto menu=rect(x+23,bottom-63-height,259,height);
        shadow(menu,14);round(menu,14,0xffffffff);round(menu,14,0xdce5faff,1);
        hit(menu,"ask/inert",false);
        float row=menu.top+6;
        auto item=[&](string id,string glyph,const wstring& label,const wstring& hint,bool enabled){
            Rect r=rect(menu.left+6,row,247,36);
            const bool hot=enabled&&(hover==id||model.focus==id);
            if(hot)round(r,9,0x4268de12);
            const auto color=!enabled?0x8997afff:hot?indigo:ink;
            askIcon(r.left+18,row+18,glyph,hot?indigo:muted);
            text(rect(r.left+36,row,119,36),label,13,450,color);
            text(rect(r.right-96,row,85,36),hint,12,400,muted,2);
            if(enabled)hit(r,id,false);
            row+=37;
        };
        if(model.historyTools)
            item("ask/pin","scan",L"附近的文字",L"前后 15 分钟",true);
        if(model.visionEnabled)for(int m=0;m<screens;++m){
            const bool valid=model.frameAt(m,model.pos)>=0;
            item("ask/image"+std::to_string(m),"photo",m?L"附加副屏截图":L"附加主屏截图",
                valid?wide(clockLabel(model.pos)):L"此刻无画面",valid);
        }
        round(rect(menu.left+14,row+2,231,1),0,0x4567a21a);
        text(rect(menu.left+16,row+6,231,25),model.visionEnabled?
            L"截图仅限本轮，发送前需确认":L"如需附图，请在模型配置中开启图片输入",11.5f,400,muted);
        return;
    }
    if(pop=="scope"){
        Rect menu=rect(x+59,bottom-213,174,155);
        shadow(menu,14);round(menu,14,0xffffffff);
        hit(menu,"ask/inert",false);
        for(int i=0;i<4;i++){
            auto r=rect(menu.left+6,menu.top+6+36*i,162,34);string id="ask/setScope"+std::to_string(i);
            if(hover==id||model.chatScope==i)round(r,9,0x537dfb16);
            text(rect(r.left+12,r.top,144,34),model.scopeLabels[i],13,450,model.chatScope==i?indigo:ink);
            if(model.chatScope==i)askIcon(r.right-17,r.top+17,"check",indigo);
            hit(r,id,false);
        }
        return;
    }
    round(curtain,20,0xf7f9ffff);
    const bool help=pop=="help",tasks=pop=="tasks";
    const float clipTop=y+(help?68:111),clipBottom=bottom-69;
    float row=clipTop-model.chatMenuScroll;
    if(help)text(rect(x+24,y+18,394,34),L"检索与隐私",17,600,ink);
    else{
        askTag(rect(x+20,y+17,104,33),"history",L"最近对话",!tasks);
        askTag(rect(x+132,y+17,102,33),"tasks",L"跟进事项",tasks);
        if(!tasks&&!model.chatTitles.empty()&&model.chatFind.empty()&&!model.asking()){
            auto clear=rect(x+292,y+17,139,33);
            auto warn=model.chatRemove==-1;
            text(clear,warn?L"确认清空所有对话":L"清空对话",12.5f,450,
                warn||hover=="ask/clear"?0xbc404bff:muted,2);
            hit(clear,"ask/clear",false);
        }
        const auto field=rect(x+20,y+62,418,36);
        round(field,12,0xffffffff);round(field,12,0xcddcffff,1);
        auto value=model.chatFind;auto pos=std::min(model.caret,value.size());
        value.insert(pos,model.composition);pos+=model.composition.size();
        auto prefix=measure(value.substr(0,pos),14,400);
        float origin=x+33-std::max(0.f,prefix-357.f);
        dc->PushAxisAlignedClip(rect(x+32,y+63,360,34),D2D1_ANTIALIAS_MODE_ALIASED);
        if(model.selecting)round(rect(origin,y+69,measure(value,14,400),22),3,0x2176f729);
        if(value.empty())text(rect(origin+2,y+62,358,36),L"搜索本机对话…",14,400,0x8294bbff);
        else text(rect(origin,y+62,4000,36),value,14,400,ink);
        round(rect(origin+prefix,y+71,1.2f,18),.5f,indigo);
        dc->PopAxisAlignedClip();
        hit(rect(x+33,y+62,372,36),"ask/find",false);
        if(!value.empty()){
            askIcon(x+418,y+80,"remove");hit(rect(x+402,y+64,32,32),"ask/findClear",false);
        }
    }
    dc->PushAxisAlignedClip({x+3,clipTop,x+454,clipBottom},D2D1_ANTIALIAS_MODE_ALIASED);
    if(help){
        auto section=[&](const wchar_t* title,const wchar_t* note){
            text(rect(x+25,row,395,23),title,13.5f,600,ink);
            auto body=layout(note,13.5f,400,400,800,true);
            body->SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM,22,16);
            DWRITE_TEXT_METRICS m{};body->GetMetrics(&m);
            dc->DrawTextLayout({x+25,row+29},body.Get(),brush(0x465979ff));row+=m.height+47;
        };
        section(L"本机搜索与对话",L"Ctrl + K 在本机搜索。Ctrl + J 呼出或收起对话。历史与草稿保存在本机，可搜索、跟进或删除。");
        section(L"查找历史",L"启用工具调用后，模型能在所选范围内检索。展开回答上方的活动可查看检索记录，点击引用时间可回到画面。");
        section(L"文字发送",L"模型可能收到问题、授权范围内的相关上下文、匹配的文字与应用名。可在设置里的模型配置中恢复逐次确认。");
        section(L"画面权限",L"模型可按设置请求查看历史画面和局部。展开活动可核对来源。加号里的手动截图仍逐次确认，附近文字只查文字。");
    }else{
        for(int i=0;i<int(model.chatTitles.size());++i){
            const auto& item=model.chatTitles[i];
            auto r=rect(x+19,row,420,53);
            auto id=string(tasks?"ask/task/":"ask/history/")+std::to_string(i);
            const auto remove="ask/remove/"+std::to_string(i);
            auto link=[&](Rect box,const string& key){
                box.top=std::max(clipTop,box.top);box.bottom=std::min(clipBottom,box.bottom);
                if(box.top<box.bottom)hit(box,key,false);
            };
            if(row<clipBottom&&r.bottom>clipTop){
                bool confirm=model.chatRemove==item.cid;
                round(r,12,hover==id||item.cid==model.chatCid?0xe5edffff:0xffffffcb);
                text(rect(r.left+13,row+4,305,25),fitLabel(item.title,304,13.5f,500),13.5f,500,ink);
                text(rect(r.left+13,row+28,300,21),dayLabel(item.issued)+L"   "+wide(clockLabel(item.issued,false))+
                     (item.follow?L"   ·   已跟进":L""),11.5f,400,muted);
                link(rect(r.left,row,confirm?323:373,53),id);
                if(!model.asking()){
                    auto action=rect(r.right-(confirm?87:41),row+10,confirm?78:33,33);
                    if(hover==remove||confirm)round(action,10,0xffe9ebff);
                    if(confirm)text(action,L"确认删除",12,450,0xbb484aff,1);
                    else askIcon(r.right-24,row+26,"trash",hover==remove?0xbb484aff:muted);
                    link(action,remove);
                }
            }
            row+=59;
        }
        if(model.chatList||model.chatListedMore){
            auto box=rect(x+146,row,166,35);
            text(box,model.chatList?L"正在读取本机对话…":L"继续查找",13,450,indigo,1);
            if(!model.chatList&&box.top>=clipTop&&box.bottom<=clipBottom)hit(box,"ask/more",false);
            row+=40;
        }else if(model.chatTitles.empty()&&!model.chatDebounce)
            text(rect(x+30,(clipTop+clipBottom)*.5f-15,398,30),!model.chatFind.empty()?L"没有匹配的对话":
                tasks?L"还没有跟进事项":L"还没有对话",14,400,muted,1);
    }
    dc->PopAxisAlignedClip();
    auto visible=clipBottom-clipTop;
    model.chatMenuLimit=std::max(0,int(std::ceil(row+model.chatMenuScroll-clipBottom)));
    if(model.chatMenuScroll>model.chatMenuLimit){model.chatMenuScroll=model.chatMenuLimit;repaint();}
    if(model.chatMenuLimit){
        float ratio=visible/(visible+model.chatMenuLimit);
        round(rect(x+449,clipTop+model.chatMenuScroll*ratio,3,visible*ratio),1.5f,0x637ba553);
    }
    askTag(rect(x+159,bottom-56,140,35),"dismiss",L"返回对话");
}
void askBody(float x,float y,float end){
    const auto t=model.turn();
    model.chatThumbs.clear();
    if(!t){model.chatLimit=model.chatScroll=0;clearAskMarkdown();model.chatGlide=-999;}
    if(model.restoringChat()){
        auto a=(y+end)/2;
        sparkle(x+229,a-40,33);
        text(rect(x+10,a-10,438,30),model.chatLoad?L"正在恢复对话…":L"暂时无法读取对话",16,550,ink,1);
        if(!model.chatLoad)button(rect(x+169,a+36,120,36),"ask/reload",L"重新读取",true);
        return;
    }
    if(model.needsModel()&&!t){
        auto a=y+(end-y-208)/2;
        sparkle(x+229,a+24,40);
        text(rect(x+10,a+58,438,32),model.providerReadFailed?L"无法读取模型配置":L"模型尚未启用",20,600,ink,1);
        text(rect(x+10,a+96,438,24),model.providerReadFailed?L"请前往「设置 → 模型配置」检查后重试。":
            L"在「设置 → 模型配置」中启用模型，即可开始对话。",13,400,muted,1);
        button(rect(x+157,a+138,144,38),"prefs",L"打开设置",true);
        auto local=rect(x+142,a+183,174,31);
        text(local,L"本机搜索    Ctrl + K",13,450,hover=="ask/local"?indigo:muted,1);
        hit(local,"ask/local",false);
        return;
    }
    if(!t){
        auto choices=model.suggestions();
        auto a=y+std::max(10.f,(end-y-(choices.empty()?120:337))/2);
        sparkle(x+229,a+21,37);
        text(rect(x+10,a+52,438,31),L"想聊点什么？",20,600,ink,1);
        text(rect(x+10,a+89,438,23),!model.providerLoaded?L"正在读取模型配置…":model.historyTools?
            L"可以直接提问，也可以请我帮你找回屏幕上的线索。":L"当前可以对话。启用工具调用后，模型也能查找历史。",13,400,muted,1);
        for(int i=0;i<int(choices.size());i++){
            auto r=rect(x+42,a+134+49*i,374,43);
            auto id="ask/suggest"+std::to_string(i);
            round(r,13,hover==id?0xffffffff:0xffffffaf);
            round(r,13,hover==id?0xbacdffff:0xdce5fabe,1);
            if(i==2&&!model.apps.empty())icon(rect(r.left+14,r.top+12,18,18),model.apps.front());
            else askIcon(r.left+23,r.top+22,i==1?"scan":i==3?"clock":"history");
            text(rect(r.left+44,r.top,287,43),choices[i],13.5f,450,ink);
            text(rect(r.right-34,r.top,21,43),L"↗",16,400,muted,1);hit(r,id,false);
        }
        return;
    }
    auto& current=model.chats[model.chatIndex];
    if(model.chatGlide>=0){
        float u=std::clamp(float(ms()-model.chatGlide)/125.f,0.f,1.f);
        if(!intro::motion)u=1;
        model.chatScroll=model.chatTarget-int((model.chatTarget-model.chatOrigin)*(1-u)*(1-u)*(1-u));
        if(u>=1){model.chatGlide=-999;model.chatTail=model.chatTarget>=model.chatLimit&&!model.chatNewer;}
    }
    const int visible=std::max(1,int(end-y-23));
    auto height=[](const Model::AskTurn& row){return row.height?int(row.height):200;};
    auto measureRow=[&](Model::AskTurn& row){
        if(!row.remeasure&&row.height>0)return;
        // Measure at most the viewport plus one adjacent turn. The empty
        // clip avoids drawing and the negative range excludes thumbnails.
        dc->PushAxisAlignedClip(rect(x,y,0,0),D2D1_ANTIALIAS_MODE_ALIASED);
        askRow(x,-2,-1,0,row,true);
        dc->PopAxisAlignedClip();
    };
    if(model.chatTail){
        int remaining=visible+80;
        for(auto i=current.rbegin();i!=current.rend()&&remaining>0;++i){
            measureRow(*i);remaining-=height(*i);
        }
    }
    int total=0;
    for(auto& row:current){
        if(model.chatSeek&&row.mid==model.chatSeek){
            model.chatSeek=0;model.chatTail=false;model.chatScroll=total;
        }
        if(!model.chatTail&&row.remeasure&&total<=model.chatScroll+visible+80&&total+height(row)+80>=model.chatScroll){
            const auto prior=height(row);
            measureRow(row);
            if(total+prior<=model.chatScroll){
                int shift=height(row)-prior;
                model.chatScroll+=shift;model.chatOrigin+=shift;model.chatTarget+=shift;
            }
        }
        total+=height(row);
    }
    model.chatLimit=std::max(0,total-visible);
    model.chatScroll=model.chatTail?model.chatLimit:std::clamp(model.chatScroll,0,model.chatLimit);
    const auto start=hits.size();
    dc->PushAxisAlignedClip({x+1,y,x+457,end},D2D1_ANTIALIAS_MODE_ALIASED);
    float a=y+17-model.chatScroll;
    std::set<int64_t> visibleRows;
    for(auto& row:current){
        if(a>=end)break;
        if(a+height(row)>y){
            visibleRows.insert(row.mid);
            askRow(x,y,end,a,row,false);
        }
        a+=height(row);
    }
    std::erase_if(visibleMarkdown,[&](const auto& item){return !visibleRows.count(item.first);});
    dc->PopAxisAlignedClip();
    for(size_t i=start;i<hits.size();++i){
        hits[i].r.top=std::max(hits[i].r.top,y);
        hits[i].r.bottom=std::min(hits[i].r.bottom,end);
    }
    hits.erase(std::remove_if(hits.begin()+start,hits.end(),[](auto& h){return h.r.top>=h.r.bottom;}),hits.end());
    if(model.chatLimit>0){
        float h=std::max(22.f,(end-y)*(end-y)/(end-y+model.chatLimit));
        round(rect(x+450,y+(end-y-h)*model.chatScroll/model.chatLimit,3,h),1.5f,0x697eb34c);
    }
    if(!model.chatEdit&&(model.chatNewer||model.chatScroll+65<model.chatLimit)&&model.chatGlide<0){
        auto jump=rect(x+212,end-40,34,34);
        shadow(jump,17);round(jump,17,hover=="ask/latest"?0xe5edffff:0xffffffff);
        round(jump,17,0xdce5faff,1);askIcon(x+229,end-23,"latest",indigo);
        hit(jump,"ask/latest",false);
    }
    if(!model.chatLoad&&model.chatPop.empty()&&!model.asking()&&!model.chatEdit){
        if(model.chatMore&&model.chatScroll<150)model.chatFetch(model.chatCid,0,-1);
        else if(model.chatNewer&&model.chatLimit-model.chatScroll<150)model.chatFetch(model.chatCid,0,1);
    }
}
void askRow(float x,float y,float end,float a,Model::AskTurn& row,bool measureOnly){
    auto t=&row;
    const bool latest=t==model.turn();
    const bool pending=latest&&model.asking(),confirm=latest&&model.chatState=="confirm";
    const float l=x+20,r=x+438;
    const auto start=hits.size();
    const auto origin=a;
    const auto saved=hover;
    auto prefix="ask/at/"+std::to_string(t->mid)+"/";
    if(!latest)hover=saved.starts_with(prefix)?"ask/"+saved.substr(prefix.size()):"";
    drawingTurn=t;
    std::swap(md,visibleMarkdown[t->mid]);
    DWRITE_TEXT_METRICS metrics{};
    auto userBubble=[&](const wstring& value,const string& mode,bool waiting){
        wstring prompt;
        for(auto c:value){
            if(c==L'\r'||(c==L'\n'&&prompt.ends_with(L"\n\n")))continue;
            prompt+=waiting&&c==L'\n'?L' ':c;
        }
        // A queue of long messages must not cover the streaming answer.
        // The full text replaces this preview once the input is consumed.
        if(waiting)prompt=fitLabel(prompt,328,14,450);
        float w=std::min(360.f,measure(prompt,14,450)+30);
        auto question=layout(prompt,14,450,std::max(20.f,w-24),36000,true);
        question->SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM,23,17);
        question->GetMetrics(&metrics);
        auto bubble=rect(r-w,a,w,metrics.height+18);
        const UINT fill=waiting?0xeef2ffff:0xe5ebffff;
        round(bubble,16,fill);
        round(rect(r-16,bubble.bottom-15,16,15),4,fill);
        dc->DrawTextLayout({bubble.left+13,a+9},question.Get(),brush(waiting?0x425e9eff:0x213767ff));
        a=bubble.bottom+14;
        if(mode=="steer"||mode=="follow"){
            const wstring label=mode=="follow"?(waiting?L"等待上一条回答":L"追问"):(waiting?L"等待补充":L"补充");
            if(waiting)askIcon(r-13-measure(label,11.5f,450),a-1,"clock",muted);
            text(rect(r-166,a-11,164,20),label,11.5f,450,muted,2);a+=18;
        }
    };
    userBubble(t->q,t->mode,false);
    for(const auto& input:t->supplements)userBubble(input.q,input.mode,false);
    if(t->image){
        auto label=(t->lane?wstring(L"附图 · 副屏   "):wstring(L"附图 · 主屏   "))+dayLabel(t->at)+L"  "+wide(clockLabel(t->at));
        text(rect(l,a-6,418,24),label,12,450,indigo,2);a+=24;
    }
    const bool live=latest&&model.chatState=="working";
    if(!confirm&&(live||t->searched||!t->activity.empty())){
        const bool inspect=t->searched||!t->activity.empty();
        if(inspect&&hover=="ask/trace")round(rect(l-5,a-1,425,26),9,0x416ce60c);
        wstring label;
        if(live){
            const double elapsed=std::max(0.,ms()-t->started);
            float wave=model.askPulsing()?float(.5+.5*std::sin(elapsed*.0048)):0.5f;
            round(rect(l-3,a+1,23,23),11.5f,0x665cff00u+UINT(wave*21));
            sparkle(l+8,a+12,14+wave*5);
            label=t->status.empty()?(t->answer.empty()?L"正在连接模型":L"正在回答"):t->status;
            if(elapsed>=3000)text(rect(r-63,a,63,24),std::to_wstring(int(elapsed/1000))+L" 秒",12,400,muted,2);
        }else{
            askIcon(l+8,a+12,t->done?"check":"history",indigo);
            if(t->searched){
                label=L"已检索历史";
                if(t->searches>0)label+=L"  ·  "+std::to_wstring(t->searches)+L" 次";
                if(!t->views.empty())label+=L"   ·   "+std::to_wstring(t->views.size())+L" 张图";
                if(!t->refs.empty())label+=L"   ·   "+std::to_wstring(t->refs.size())+L" 个引用";
            }else label=t->done?L"查看活动":L"查看已执行的操作";
        }
        label=fitLabel(label,310,12.5f,450);
        text(rect(l+24,a,313,24),label,12.5f,450,live?indigo:muted);
        if(inspect){
            chevron(l+36+measure(label,12.5f,450),a+13,t->expanded,muted);
            hit(rect(l-4,a,420,24),"ask/trace",false);
        }
        a+=32;
        if(t->expanded&&inspect){
            auto item=[&](const wstring& line){
                auto row=layout(line,12.5f,400,383,1024,true);
                row->SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM,20,15);
                DWRITE_TEXT_METRICS info{};row->GetMetrics(&info);
                if(a<=end&&a+info.height+8>=y){
                    round(rect(l+7,a,1,info.height+8),.5f,0x7893ce45);
                    round(rect(l+4.5f,a+7,6,6),3,0x98afe9ff);
                    dc->DrawTextLayout({l+24,a},row.Get(),brush(0x526a8eff));
                }
                a+=info.height+8;
            };
            if(t->contextTurns>0||t->contextQuestions>0)item(askCarry(*t));
            if(!t->contextNotice.empty())item(t->contextNotice);
            if(t->searched||model.historyTools){
                auto range=wstring(model.scopeLabels[t->scope])+(t->lane==2?L"  ·  全部屏幕":t->lane?L"  ·  副屏":L"  ·  主屏");
                if(t->activity.empty()&&!t->keyword.empty())range+=L"  ·  "+t->keyword;
                item(range);
            }
            for(const auto& step:t->activity)item(step);
            if(!t->views.empty()){
                for(int i=0;i<int(t->views.size());i++){
                    const auto& f=t->views[i];
                    float left=l+22+(i%3)*133.f;
                    const auto id="ask/seen/"+std::to_string(i);
                    if(a<end&&a+98>y){
                        auto target=rect(left,a,125,96);
                        round(target,11,hover==id?0xe7edffff:0xffffffba);
                        round(target,11,hover==id?0xadc3ffff:0xe6ecf8ee,1);
                        model.chatThumbs.emplace_back(f.lane,f.at);
                        auto box=video(rect(left+6,a+5,113,63),f.lane,f.at,6,true);
                        if(f.crop){
                            const auto& b=f.area;
                            float w=box.right-box.left,h=box.bottom-box.top;
                            Rect part{box.left+w*b.x,box.top+h*b.y,box.left+w*b.right,box.top+h*b.bottom};
                            round(part,1,0xffffffff,2.8f);round(part,1,indigo,1.4f);
                        }
                        auto tag=wstring(f.crop?L"局部":f.lane?L"副屏":L"主屏")+L"  "+wide(clockLabel(f.at));
                        text(rect(left+3,a+68,119,26),tag,11.5f,450,f.crop?indigo:muted,1);
                        hit(target,id,false);
                    }
                    if(i%3==2||i+1==int(t->views.size()))a+=104;
                }
            }
            a+=7;
        }
    }
    if(t->reveal>=0&&t->reveal<int(t->refs.size())){
        const auto& target=t->refs[t->reveal];
        int screen=target.lane;
        const auto& display=displays[screen];
        const auto actual=model.frameAt(screen,target.t);
        const bool here=model.lane==screen&&model.pos==target.t;
        const bool ready=here&&actual>=0&&display.front&&display.frontAt==actual&&!display.pending;
        const bool failed=here&&(model.failedWindowAt==target.t||
            (!model.outside(target.t)&&(actual<0||(!display.pending&&!display.failure.empty()))));
        const string id="ask/ref"+std::to_string(t->reveal);
        const auto link=rect(l,a,418,36);
        round(link,10,hover==id?0xdde9ffff:0xeaf1ffed);
        askIcon(l+17,a+18,ready?"check":"clock",indigo);
        auto state=ready?L"已显示":failed?L"未能显示":here?L"正在定位":L"查看画面";
        text(rect(l+35,a,303,36),wstring(state)+(screen?L"  ·  副屏    ":L"  ·  主屏    ")+dayLabel(target.t)+L"  "+wide(clockLabel(target.t)),13,500,ink);
        text(rect(r-73,a,60,36),ready?L"重新定位":L"定位  ›",12,450,indigo,2);
        hit(link,id,false);a+=47;
    }
    if(confirm||(!t->done&&!live)){
        sparkle(l+10,a+12,18);
        text(rect(l+27,a,358,24),confirm?(t->visualToken?L"允许查看历史画面？":L"发送前确认"):L"未能完成回答",14,550,indigo);
        a+=33;
        // Never interpret authentication targets and errors as Markdown.
        const auto noteText=confirm&&!t->provider.empty()?L"模型  ·  "+t->provider+L"\n"+t->answer:t->answer;
        auto note=layout(noteText,14,400,412,4096,true);
        note->SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM,23,17);
        note->GetMetrics(&metrics);
        dc->DrawTextLayout({l,a},note.Get(),brush(ink));a+=metrics.height+16;
    }else if(!t->answer.empty()){
        a+=(measureOnly?askMarkdownHeight(t->answer,416.f):askMarkdown(t->answer,l,a,416.f,y,end))+12;
    }
    if(confirm&&t->visualToken){
        button(rect(l,a,125,36),"ask/skipVision",L"只用文字");
        button(rect(r-142,a,142,36),"ask/see",L"仅允许本轮",true);
        a+=52;
    }else if(confirm){
        askTag(rect(l,a,78,34),"stop",L"取消");
        if(t->canRemember){
            button(rect(r-266,a,112,34),"ask/allow",L"仅本次发送");
            button(rect(r-144,a,144,34),"ask/remember",L"以后直接发送",true);
            text(rect(l,a+42,418,23),L"仅对当前模型的文字生效。可在设置中恢复确认。",12,400,muted);
            a+=76;
        }else{
            button(rect(r-144,a,144,34),"ask/allow",L"仅本次发送",true);
            a+=48;
        }
    }
    if(!t->refs.empty()){
        text(rect(l,a,154,26),L"相关时刻   ·  "+std::to_wstring(t->refs.size()),12.5f,450,muted);
        if(!t->keyword.empty()){
            text(rect(r-110,a,106,26),L"展开搜索  ›",12.5f,450,hover=="ask/expand"?indigo:0x506997ff,2);
            hit(rect(r-110,a,110,26),"ask/expand",false);
        }
        a+=30;
        for(int i=0;i<int(t->refs.size());++i){
            const auto& item=t->refs[i];auto id="ask/ref"+std::to_string(i);
            Rect card=rect(l,a,418,60);
            if(card.top<end&&card.bottom>y){
                bool selected=t->pick==i&&item.t==model.pos&&model.lane==item.lane;
                bool hot=hover==id;
                round(card,13,selected?0xebf1ffff:hot?0xffffffff:0xffffffad);
                round(card,13,selected||hot?0x9bb5ffff:0xe8edf6ff,1);
                model.chatThumbs.emplace_back(item.lane,item.t);
                video(rect(l+8,a+7.5f,80,45),item.lane,item.t,6,true,&item);
                auto s=item.text.empty()?model.title(item.app):item.text;
                auto when=wide(clockLabel(item.t));
                bool today=dateLabel(item.t)==dateLabel(int64_t(std::time(nullptr))*1000);
                text(rect(l+99,a+7,222,24),fitLabel(s,218,13.5f,600),13.5f,600,ink);
                if(!item.app.empty())icon(rect(l+99,a+36,14,14),item.app);
                text(rect(l+119,a+32,212,21),model.title(item.app)+(item.lane?L"  ·  副屏":L"  ·  主屏"),12,450,muted);
                if(!today)text(rect(r-90,a+8,79,20),dayLabel(item.t),11.5f,400,muted,2);
                text(rect(r-91,a+(today?0:27),79,today?60:23),when,12.5f,450,indigo,2);
                hit(card,id,false);
            }
            a+=66;
        }
    }
    if(live)for(const auto& input:model.chatPending)userBubble(input.q,input.mode,true);
    if(!pending){
        if(t->unsaved){
            text(rect(l,a,418,24),L"未完整保存，下次可能缺少本轮内容。请先复制。",12.5f,500,0xb14134ff);
            a+=28;
        }
        askButton(l+10,a+17,"copy");
        if(!model.asking()){askButton(l+42,a+17,"retry");askButton(l+74,a+17,"edit");}
        if(t->issued>0)text(rect(l+96,a+2,130,30),dayLabel(t->issued)+L"  "+wide(clockLabel(t->issued,false)),11.5f,400,muted);
        if(!t->proposal.empty())askTag(rect(r-176,a+3,84,28),"proposal",L"记住偏好");
        if(t->done){
            askIcon(r-64,a+17,"bell",t->follow?indigo:muted);
            text(rect(r-52,a+2,54,30),t->follow?L"已跟进":L"添加跟进",12.5f,450,t->follow?indigo:muted);
            hit(rect(r-80,a+2,80,31),"ask/follow",false);
        }
        a+=40;
    }
    if(!latest)round(rect(l,a+5,418,1),0,0x637ba51a);
    t->height=std::ceil(a-origin)+20;t->remeasure=false;
    if(measureOnly)hits.resize(start);
    else if(!latest)for(size_t i=start;i<hits.size();++i)
        if(hits[i].id.starts_with("ask/"))hits[i].id=prefix+hits[i].id.substr(4);
    std::swap(md,visibleMarkdown[t->mid]);
    drawingTurn=nullptr;hover=saved;
}
void askPane(){
    auto x=W-left-506+(1-askReveal())*60,y=top+84,bottom=H-top-142;
    model.chatLeft=x;model.chatTop=y;model.chatBottom=bottom;
    askBackdrop({x,y,x+458,bottom});
    sparkle(x+33,y+28,22);
    text(rect(x+53,y+9,106,38),L"Ask LifeOS",17.5f,600,ink);
    auto help=rect(x+293,y+13,28,30);
    if(hover=="ask/help"||model.chatPop=="help")round(help,9,0x4268de12);
    round(rect(x+300,y+21,14,14),7,muted,1.15f);
    text(rect(x+300,y+20,14,16),L"i",11,600,muted,1);hit(help,"ask/help",false);
    askButton(x+348,y+28,"new");askButton(x+381,y+28,"history");
    round(rect(x+404,y+20,1,16),0,0x4567a221);askButton(x+428,y+28,"toggle");
    round(rect(x+1,y+56,456,1),0,0x5472aa20);
    const auto edit=askEdit();
    const auto composerTop=bottom-102-edit.extra-(model.chatEdit?31.f:0.f)-(askHasPin()&&model.chatState!="confirm"?35.f:0.f);
    askBody(x,y+57,composerTop-7);
    askComposer(x,bottom,composerTop,edit);askMenu(x,y+57,bottom,composerTop);
}
