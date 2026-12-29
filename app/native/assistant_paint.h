// This is part of Surface. Use the same D2D device, DirectWrite cache and
// bounded texture window as rewind. No additional window or browser surface.
static constexpr UINT ink=0x19294aff,muted=0x637698ff,indigo=0x4268deff;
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
    }else if(glyph=="new"){
        stroke(-6,-5,0,-5);stroke(-6,-5,-6,7);stroke(-6,7,6,7);stroke(6,7,6,0);
        stroke(-2,2,6,-6);stroke(0,3,8,-5);stroke(6,-6,8,-5);stroke(-2,2,0,3);
    }else if(glyph=="copy"){
        round(rect(x-3,y-3,9,10),1,c,1.2f);stroke(-6,4,-6,-6);stroke(-6,-6,2,-6);
    }else if(glyph=="check"){
        round(rect(x-5.5f,y-5.5f,11,11),5.5f,c,1.15f);stroke(-2,0,0,2);stroke(0,2,6,-5);
    }else if(glyph=="attach"){
        stroke(-6,0,6,0);stroke(0,-6,0,6);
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
    if(!model.askAnimating())return 1;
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
void askComposer(float x,float bottom,bool active){
    const auto box=rect(x+16,bottom-102,426,86);
    round(box,17,0xffffffff);
    round(box,17,active?0xadc2ffff:0xdce3f3ff,1);
    auto field=rect(x+31,bottom-99,398,41);
    hit(field,"ask/input",false);
    auto value=model.chatDraft;
    auto i=std::min(value.size(),model.caret);
    if(active)value.insert(i,model.composition);
    auto at=measure(value.substr(0,i),14),end=at+measure(active?model.composition:L"",14);
    float px=field.left-std::max(0.f,end-392);
    dc->PushAxisAlignedClip(field,D2D1_ANTIALIAS_MODE_ALIASED);
    if(value.empty())text(field,model.needsModel()?L"写下问题，配置模型后再发送…":model.turn()?L"继续追问…":L"向 LifeOS 提问…",14,400,0x8294bbff);
    else{
        if(model.selecting&&active)round(rect(px,field.top+9,measure(value,14),23),2,0x2176f729);
        text(rect(px,field.top,16384,41),value,14);
        if(end>at)round(rect(px+at,field.top+32,end-at,1),0,indigo);
    }
    if(active)round(rect(px+end,field.top+11,1.3f,19),.5f,indigo);
    dc->PopAxisAlignedClip();
    float y=bottom-42;
    if(model.chatState=="confirm"&&model.turn()){
        const auto& pending=*model.turn();
        auto scope=wstring(model.scopeLabels[pending.scope])+
            (pending.lane==2?L"  ·  全部屏幕":pending.lane?L"  ·  副屏":L"  ·  主屏");
        text(rect(x+31,y-15,336,30),model.historyTools?scope:L"已关闭历史检索",12.5f,450,muted);
    }else if(model.historyTools){
        askButton(x+43,y,"attach");askIcon(x+76,y,"clock");
        auto label=model.chatImage?L"前后 15 分钟":model.chatAttached?L"当前画面附近":model.scopeLabels[model.chatScope];
        text(rect(x+90,y-15,153,30),wstring(label)+L"  ⌄",12.5f,450,0x415d94ff);
        hit(rect(x+65,y-15,145,30),"ask/scope",false);
    }else if(model.providerLoaded){
        text(rect(x+31,y-15,180,30),model.needsModel()?L"尚未启用模型":L"已关闭历史检索",12.5f,450,muted);
    }
    if(model.visionEnabled&&!model.asking()){
        auto label=model.chatImage?(wstring(model.imageLane?L"副屏 ":L"主屏 ")+wide(clockLabel(model.imageAt))+L"  ×"):L"＋ 本次附图";
        askTag(rect(x+221,y-14,159,28),"image",label,model.chatImage);
    }
    auto send=rect(x+398,y-16,32,32);
    round(send,16,model.asking()||(!model.needsModel()&&!value.empty())?0x5b74faff:0x9baaffff);
    if(model.asking())round(rect(x+409,y-5,10,10),2,0xffffffff);
    else askIcon(x+414,y,"send",0xffffffff);
    if(model.asking()||!model.needsModel())hit(send,model.asking()?"ask/stop":"ask/send",false);
}
void askMenu(float x,float y,float bottom){
    auto& pop=model.chatPop;
    if(pop.empty())return;
    auto curtain=rect(x+1,y,456,bottom-y-1);
    hit(curtain,"ask/dismiss",false);
    if(pop=="scope"){
        Rect menu=rect(x+59,bottom-213,174,155);
        shadow(menu,14);round(menu,14,0xffffffff);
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
    if(pop=="help"){
        text(rect(x+24,y+26,390,34),L"检索与隐私",18,600,ink);
        wstring body=L"按 Ctrl + K 在本机搜索文字、应用与日期。按 Ctrl + J 打开或收起对话。\n\n"
            L"在「设置 → 模型配置」中启用工具调用后，模型可以按需查找你选择范围内的历史。点击引用即可回到原画面。\n\n"
            L"模型可能收到当前问题、最近三轮问答、匹配的文字和应用名称。信任此模型后可直接发送文字，在「设置 → 模型配置」里可随时恢复确认。\n\n"
            L"选择「本次附图」才会发送一张单屏画面。后续追问不会重复附图。回到桌面时清除本次对话。";
        auto l=layout(body,14,400,401,430,true);
        l->SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM,23,17);
        dc->DrawTextLayout({x+25,y+80},l.Get(),brush(0x435878ff),D2D1_DRAW_TEXT_OPTIONS_CLIP);
    }else{
        bool tasks=pop=="tasks";
        askTag(rect(x+20,y+17,104,33),"history",L"最近对话",!tasks);
        askTag(rect(x+132,y+17,102,33),"tasks",L"跟进事项",tasks);
        text(rect(x+20,y+59,380,23),L"仅在本次回溯中保留，返回桌面后清除",12,400,muted);
        float row=y+95;
        for(int i=int(model.chats.size())-1;i>=0;--i){
            auto& thread=model.chats[i];
            if(thread.empty())continue;
            auto it=std::find_if(thread.rbegin(),thread.rend(),[&](auto& t){return !tasks||t.follow;});
            if(it==thread.rend())continue;
            auto r=rect(x+19,row,420,41);
            auto id=string(tasks?"ask/task/":"ask/history/")+std::to_string(i);
            round(r,11,hover==id?0xe5edffff:0xffffffcb);
            text(rect(r.left+12,row,323,41),it->q,13.5f,500,ink);
            text(rect(r.right-74,row,60,41),tasks?L"查看  ›":std::to_wstring(thread.size())+L" 轮  ›",12,450,muted,2);
            hit(r,id,false);row+=45;
        }
        if(row==y+95)text(rect(x+30,y+174,398,30),tasks?L"还没有跟进事项":L"还没有对话",14,400,muted,1);
    }
    askTag(rect(x+159,bottom-61,140,35),"dismiss",L"返回对话");
}
void askBody(float x,float y,float end){
    const auto t=model.turn();
    if(!t)model.chatLimit=model.chatScroll=0;
    if(model.needsModel()&&(!t||model.chatState=="setup")){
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
    const bool pending=model.asking(),confirm=model.chatState=="confirm";
    float a=y+17-model.chatScroll;
    const float l=x+20,r=x+438;
    const auto start=hits.size();
    dc->PushAxisAlignedClip({x+1,y,x+457,end},D2D1_ANTIALIAS_MODE_ALIASED);
    if(model.chatIndex>=0&&model.chats[model.chatIndex].size()>1&&!pending){
        const auto cursor=model.chatCursor<0?int(model.chats[model.chatIndex].size())-1:model.chatCursor;
        if(cursor>0)askTag(rect(l,a,76,26),"prev",L"‹  上一轮");
        if(cursor+1<int(model.chats[model.chatIndex].size()))askTag(rect(r-76,a,76,26),"next",L"下一轮  ›");
        a+=35;
    }
    DWRITE_TEXT_METRICS metrics{};
    float w=std::min(360.f,measure(t->q,14,450)+30);
    auto question=layout(t->q,14,450,std::max(20.f,w-24),1600,true);
    question->SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM,23,17);
    question->GetMetrics(&metrics);
    auto bubble=rect(r-w,a,w,metrics.height+18);
    round(bubble,16,0xe5ebffff);
    round(rect(r-16,bubble.bottom-15,16,15),4,0xe5ebffff);
    dc->DrawTextLayout({bubble.left+13,a+9},question.Get(),brush(0x213767ff));
    a=bubble.bottom+14;
    if(t->image){
        auto label=(t->lane?wstring(L"附图 · 副屏   "):wstring(L"附图 · 主屏   "))+dayLabel(t->at)+L"  "+wide(clockLabel(t->at));
        text(rect(l,a-6,418,24),label,12,450,indigo,2);a+=24;
    }
    if(t->searched){
        askIcon(l+7,a+12,"check",indigo);
        wstring trace=L"已检索历史";
        if(t->searches>0)trace+=L"  ·  "+std::to_wstring(t->searches)+L" 次";
        text(rect(l+21,a,200,24),trace+(model.chatTrace?L"  ⌃":L"  ⌄"),12.5f,400,muted);
        hit(rect(l,a,178,24),"ask/trace",false);a+=31;
        if(model.chatTrace){
            auto range=wstring(model.scopeLabels[t->scope])+(t->lane==2?L"  ·  全部屏幕":t->lane?L"  ·  副屏":L"  ·  主屏");
            if(!t->keyword.empty())range+=L"  ·  "+t->keyword;
            text(rect(l+21,a,372,23),range,12.5f,450,indigo);
            a+=32;
        }
    }else if(!t->done){
        sparkle(l+10,a+12,18);
        text(rect(l+27,a,358,24),confirm?L"发送前确认":pending?L"正在处理…":L"未能完成回答",14,550,indigo);
        a+=34;
    }
    // Only the suffix below contains verified references. Preserve arbitrary
    // brackets in the model's text, e.g. code containing an array index.
    auto display=t->answer;
    for(size_t n=0;n<t->refs.size();++n)display+=L" ["+std::to_wstring(n+1)+L"]";
    auto answer=layout(display,15,400,416,26.f*(1+display.size()),true);
    answer->SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM,26,19);
    answer->GetMetrics(&metrics);
    dc->DrawTextLayout({l,a},answer.Get(),brush(ink));
    for(int n=0;n<int(t->refs.size());++n){
        auto i=t->answer.size()+1+4*n;
        DWRITE_HIT_TEST_METRICS h[4]{};UINT32 count=0;
        if(FAILED(answer->HitTestTextRange(UINT32(i),3,l,a,h,4,&count))||count!=1)continue;
        auto tag=rect(h[0].left-.5f,h[0].top+3,h[0].width+1,20);
        auto id="ask/ref"+std::to_string(n);bool hot=hover==id||n==t->pick;
        round(tag,6,hot?0x506effff:0xe4ecffff);
        text(tag,std::to_wstring(n+1),11.5f,600,hot?0xffffffff:indigo,1);
        hit(tag,id,false);
    }
    a+=metrics.height+12;
    if(confirm){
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
                video(rect(l+8,a+7.5f,80,45),item.lane,item.t,6,true,&item);
                auto s=item.text.empty()?model.title(item.app):item.text;
                auto when=wide(clockLabel(item.t));
                bool today=dateLabel(item.t)==dateLabel(int64_t(std::time(nullptr))*1000);
                text(rect(l+99,a+7,222,24),s,13.5f,600,ink);
                if(!item.app.empty())icon(rect(l+99,a+36,14,14),item.app);
                text(rect(l+119,a+32,212,21),model.title(item.app)+(item.lane?L"  ·  副屏":L"  ·  主屏"),12,450,muted);
                if(!today)text(rect(r-90,a+8,79,20),dayLabel(item.t),11.5f,400,muted,2);
                text(rect(r-91,a+(today?0:27),79,today?60:23),when,12.5f,450,indigo,2);
                hit(card,id,false);
            }
            a+=66;
        }
    }
    if(!pending){
        askButton(l+10,a+17,"copy");askButton(l+42,a+17,"retry");
        if(!t->refs.empty()){
            askIcon(r-64,a+17,"bell");text(rect(r-52,a+2,54,30),t->follow?L"已跟进":L"添加跟进",12.5f,450,t->follow?indigo:muted);
            hit(rect(r-80,a+2,80,31),"ask/follow",false);
        }
        a+=40;
    }
    dc->PopAxisAlignedClip();
    for(size_t i=start;i<hits.size();++i){
        hits[i].r.top=std::max(hits[i].r.top,y);
        hits[i].r.bottom=std::min(hits[i].r.bottom,end);
    }
    hits.erase(std::remove_if(hits.begin()+start,hits.end(),[](auto& h){return h.r.top>=h.r.bottom;}),hits.end());
    model.chatLimit=std::max(0,int(a+model.chatScroll-end+6));
    if(model.chatScroll>model.chatLimit){model.chatScroll=model.chatLimit;repaint();}
    if(model.chatLimit>0){
        float h=(end-y)*(end-y)/(end-y+model.chatLimit);
        round(rect(x+450,y+(end-y-h)*model.chatScroll/model.chatLimit,3,h),1.5f,0x697eb34c);
    }
}
void askPane(){
    auto x=W-left-506+(1-askReveal())*60,y=top+84,bottom=H-top-142;
    model.chatLeft=x;model.chatTop=y;model.chatBottom=bottom;
    askBackdrop({x,y,x+458,bottom});
    sparkle(x+33,y+28,22);
    text(rect(x+53,y+9,106,38),L"Ask LifeOS",17.5f,600,ink);
    auto help=rect(x+293,y+13,28,30);
    text(help,L"ⓘ",15,450,muted,1);hit(help,"ask/help",false);
    askButton(x+348,y+28,"new");askButton(x+381,y+28,"history");
    round(rect(x+404,y+20,1,16),0,0x4567a221);askButton(x+428,y+28,"toggle");
    round(rect(x+1,y+56,456,1),0,0x5472aa20);
    askBody(x,y+57,bottom-109);
    askComposer(x,bottom,model.chatEditing());askMenu(x,y+57,bottom);
}
