#pragma once
// CI-only visual fixtures from the 0.4.5 RenderLab archive. The inputs are
// raw desktop video frames, never rendered windows or reference UI pixels.
// No controller actions, real archive messages, or playback cache mutations.
static void parity(){
    ensure(testDir==L"bridge"&&!parityRendering&&complete(),"isolated parity fixture");
    ensure(surface.width==1440&&surface.height==900,"parity canvas");
    struct Restore {
        Model original=std::move(model);
        Display old[2]={displays[0],displays[1]};
        vector<Hit> hits=std::move(surface.hits);
        decltype(surface.badges) badges=std::move(surface.badges);
        decltype(surface.layouts) layouts=std::move(surface.layouts);
        decltype(surface.formats) formats=std::move(surface.formats);
        string hover=std::move(surface.hover),tip=std::move(surface.tipId);
        double due=surface.tipDue;
        ~Restore(){
            parityRendering=false;
            model=std::move(original);
            for(int i=0;i<2;i++)displays[i]=std::move(old[i]);
            surface.hits=std::move(hits);
            surface.badges=std::move(badges);surface.layouts=std::move(layouts);
            surface.formats=std::move(formats);
            surface.hover=std::move(hover);surface.tipId=std::move(tip);surface.tipDue=due;
        }
    } restore;
    parityRendering=true;
    surface.hover.clear();surface.tipId.clear();
    auto sample=[](const char* file,int thumbLane=-1){
        constexpr UINT pitch=1920*4;
        Bytes pixels(pitch*1080);
        std::ifstream in(fs::path("qa/samples")/file,std::ios::binary);
        ensure(bool(in.read(reinterpret_cast<char*>(pixels.data()),pixels.size()))&&in.peek()==EOF,
               string("expected 1920x1080 BGRA: ")+file);
        auto texture=surface.texture(1920,1080);
        surface.ctx->UpdateSubresource(texture.Get(),0,nullptr,pixels.data(),pitch,0);
        if(thumbLane>=0){
            // Match app/src/native.rs::resample on the decoded BGRA input:
            // source coordinate = floor(destination * source / output).
            // Avoid changing the phase with an extra bilinear resize here.
            constexpr UINT tw=384,th=216;
            Bytes reduced(tw*th*4);
            for(UINT dy=0;dy<th;++dy)for(UINT dx=0;dx<tw;++dx){
                const UINT sy=dy*1080/th,sx=dx*1920/tw;
                std::copy_n(pixels.data()+sy*pitch+4*sx,4,reduced.data()+(dy*tw+dx)*4);
            }
            auto thumb=surface.texture(tw,th);
            surface.ctx->UpdateSubresource(thumb.Get(),0,nullptr,reduced.data(),tw*4,0);
            displays[thumbLane].next=std::move(thumb);
        }
        return texture;
    };
    auto left=sample("left.bgra",0),right=sample("right.bgra",1);
    displays[0].front=left;displays[1].front=right;
    model=Model{};
    auto& v=model;
    const int64_t origin=asLocal(2026,12,28,15,0,0);
    const int64_t center=origin+600000;
    v.first=origin;v.last=origin+1199999;v.pos=center;
    v.timelineReady=true;
    v.folder=L"D:/LifeOS/History";v.history=L"12.8 MiB · 314 帧";
    const string names[]={"msedge","Code","WeChat","explorer","Notepad","Photos"};
    v.apps={"Code","Photos","msedge","Notepad","explorer","WeChat"};
    for(int m=0;m<2;++m){
        for(int i=0;i<12;++i){
            auto t=origin+i*100000;
            v.runs[m].push_back({t,t+100000,names[(i+2*m)%6]});
        }
        for(int i=0;i<600;++i)v.times[m].push_back(origin+i*2000);
    }
    auto shot=[](const char* name){snap(name,true);};
    shot("single");
    // Exercise the native sidebar with the same synthetic desktop textures.
    // Use a separate file from the AVC bridge tests and the legacy parity set.
    {
        auto save=v;
        v.chatOpen=true;v.chatState="done";v.chatStart=-999;
        v.providerLoaded=true;v.historyTools=true;v.configuredModel=L"验收示例";
        v.chatIndex=0;
        Model::AskTurn turn;
        turn.done=true;turn.searched=true;turn.searches=2;turn.at=center;turn.keyword=L"航拍";turn.pick=0;
        turn.q=L"刚才我看了哪些航拍资料？";
        turn.answer=L"你在浏览器看过《山脊之上》，取景地是意大利多洛米蒂山脉。随后又在副屏查看了影像小组发来的素材预览。";
        turn.refs.push_back({0,center,L"山脊之上  ·  AERIA",0});
        turn.refs.back().app="msedge";
        turn.refs.push_back({1,center+2000,L"影像小组  ·  素材预览",1});
        turn.refs.back().app="WeChat";
        v.chats.push_back({turn});
        snap("ask-desktop");
        auto t=v.turn();
        t->answer=L"你看过两组**航拍资料**。\n\n- **《山脊之上》**拍摄于多洛米蒂山脉。"
                  L"\n- 林川在群里发了**川西素材预览**。\n\n> 仅凭预览，无法确定原片保存在哪里。";
        t->anchors={{t->answer.find(L"山脉。")+3,0},{t->answer.find(L"素材预览**。")+7,1}};
        snap("ask-rich");
        auto sourceRow=[](const string& id){
            for(const auto& h:surface.hits)if(h.id==id&&h.r.right-h.r.left<110)return h.r.top;
            return -1.f;
        };
        ensure(sourceRow("ask/ref0")>0&&sourceRow("ask/ref1")>sourceRow("ask/ref0"),"both inline sources resolved on distinct lines");
        t->activity={L"沿时间轴查找  ·  3 个时刻  ·  8 ms",L"查看历史画面  ·  2 张  ·  54 ms",L"放大画面细节  ·  1 张  ·  19 ms"};
        t->views={{0,center,false,{0,center,0,0,1,1}},{1,center+2000,false,{1,center+2000,0,0,1,1}},{0,center,true,{0,center,.24f,.58f,.52f,.79f}}};
        t->expanded=true;snap("ask-visual-trace");
        ensure(sourceRow("ask/ref0")>0&&std::any_of(surface.hits.begin(),surface.hits.end(),[](auto& h){return h.id=="ask/seen/2";}),"verified visual trace links");
        t->views.clear();t->activity.clear();t->expanded=false;
        displays[0].frontAt=center;
        t->q=L"把刚才浏览器的画面调出来";t->reveal=0;
        t->answer=L"已提交《**山脊之上**》的定位请求。";t->anchors.clear();
        snap("ask-reveal");t->reveal=-1;
        t->q=L"刚才看到的代码做了什么？";
        t->answer=L"这段 `capture.rs` 在**避免重复回读**。\n\n```"
            L"rust\nif !needs_readback {\n    return Ok(None);\n}\n```"
            L"\n\n| 条件 | 本帧处理 |\n| --- | --- |\n| 无变化 | 跳过 |\n| 有变化 | 继续处理 |";
        t->refs.clear();t->searched=false;
        snap("ask-code");
        ensure(std::any_of(surface.hits.begin(),surface.hits.end(),[](auto& h){return h.id.starts_with("ask/code/");}),"copyable code block");
        for(int i=0;i<15;++i)v.chatTitles.push_back({100+i,center,center-i*60000,t->q,false});
        v.chatPop="history";v.chatMenuScroll=0;
        surface.native();v.chatMenuScroll=v.chatMenuLimit;snap("ask-long-history");
        ensure(std::any_of(surface.hits.begin(),surface.hits.end(),[](auto& h){return h.id=="ask/history/14";}),"earliest conversation reachable");
        v=std::move(save);
    }
    v.lane=1;shot("secondary");
    v.lane=2;shot("dual");
    v.stars={{2,center}};shot("star");v.stars.clear();
    v.rate=60;v.zoom=0;shot("zoom");
    v.zoom=1;v.pos=center+20000;
    displays[0].front=sample("left10.bgra");displays[1].front=sample("right10.bgra");
    shot("drag");
    displays[0].front=left;displays[1].front=right;
    v.pos=center;v.lane=0;v.large=true;shot("enlarged");v.large=false;
    v.sheet="time";v.year=2026;v.month=12;v.day=28;
    v.entered[0]=15;v.entered[1]=10;shot("calendar");
    v.sheet="main";shot("menu");v.sheet="help";shot("keys");
    v.sheet="settings";shot("settings");
    v.picker="backend";v.option=0;shot("picker");v.picker="-";
    v.watch=true;shot("hotkey");v.watch=false;
    v.picker="days";v.option=2;shot("days");v.picker="-";
    v.days=3;shot("warning");

    // Same first six matching slots and per-result timestamp offsets as
    // the RenderLab harness. Filtering applies before the six-result cap.
    auto results=[&](const char* name,const string& application,const wstring& query){
        v.app=application;v.query=query;v.caret=query.size();
        v.sheet=application.empty()?"search":"filter";
        v.results.clear();
        for(int m=0;m<2;++m)for(const auto& run:v.runs[m]){
            if(v.results.size()>=6)break;
            if(!application.empty()&&run.app!=application)continue;
            if(!query.empty()&&folded(run.app).find(folded(utf(query)))==string::npos)continue;
            auto t=run.a+2000*(1+int64_t(v.results.size()));
            v.results.push_back({m,t,wide(run.app),m});
        }
        ensure(v.results.size()==(application.empty()&&query.empty()?6u:4u),"parity search");
        shot(name);
        v.sheet="-";v.app.clear();v.query.clear();v.caret=0;v.results.clear();
    };
    results("search","",L"");results("filter","msedge",L"");
    v.pos=origin+2000;displays[0].front=sample("left1.bgra");shot("result");
    v.pos=center;displays[0].front=left;
    v.days=7;v.lane=2;v.sheet="text";v.ocrText=L"山脊之上 · 航拍影像志";shot("text");
    v.sheet="screens";shot("screens");
    v.sheet="-";v.lane=0;v.pos=origin+504000;
    displays[0].front=sample("left12.bgra");shot("jump");
    v.pos=center;displays[0].front=left;
    results("code","Code",L"");
    v.sheet="settings";v.picker="gib";v.option=1;shot("gib");v.picker="-";
    v.gib=4;v.keys[0]=0x378;v.hot=1;v.notice("duplicate");shot("conflict");
    v.toast.clear();v.keys[0]=0x320;v.hot=0;
    results("typed","",L"code");
    v.sheet="welcome";v.lane=2;shot("welcome");v.wgc=true;shot("compatible");
}
