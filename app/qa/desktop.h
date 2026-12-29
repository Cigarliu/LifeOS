#pragma once
// Called only in acceptance builds and only with the in-memory AVC archive.
// These readbacks are from the application's own composition surface.
static void snap(const string& name,bool reference=false){
    ensure(testDir==L"bridge","no capture of real history");
    surface.native();
    auto pixels=surface.read();
    const char* where=reference?"target/parity":"target/evidence";
    fs::create_directories(where);
    auto path=fs::path(where)/(name+".png");
    ComPtr<IWICImagingFactory> f;
    ComPtr<IWICStream> file;
    ComPtr<IWICBitmapEncoder> enc;
    ComPtr<IWICBitmapFrameEncode> frame;
    WICPixelFormatGUID fmt=GUID_WICPixelFormat32bppBGRA;
    OK(CoCreateInstance(CLSID_WICImagingFactory,nullptr,CLSCTX_INPROC_SERVER,IID_PPV_ARGS(&f)));
    OK(f->CreateStream(&file));OK(file->InitializeFromFilename(path.c_str(),GENERIC_WRITE));
    OK(f->CreateEncoder(GUID_ContainerFormatPng,nullptr,&enc));
    OK(enc->Initialize(file.Get(),WICBitmapEncoderNoCache));
    OK(enc->CreateNewFrame(&frame,nullptr));OK(frame->Initialize(nullptr));
    UINT w=surface.width,h=surface.height;
    OK(frame->SetSize(w,h));OK(frame->SetPixelFormat(&fmt));OK(frame->WritePixels(h,w*4,w*h*4,pixels.data()));
    OK(frame->Commit());OK(enc->Commit());
    fprintf(stderr,"Snapshot %s %ux%u\n",name.c_str(),w,h);
}
#include "parity.h"
// Use the three real cached AVC pictures. The second display is still while
// the first advances. No dependency on wall time or worker speed here.
static void exercisePrefetch(){
    const auto t=model.first;
    const auto right=displays[1].front.Get();
    auto saved=model;
    auto start=[&]{
        model.rate=60;model.move(t);model.act("space");queueAhead();
        ensure(ahead.active()&&ahead.ready()&&ahead.due==t+2000,"warm next pair");
    };
    start();model.pos=t+1999;scheduleFrames();
    ensure(displays[0].frontAt==t&&ahead.active(),"no future frame");
    model.act("space");scheduleFrames();
    ensure(!ahead.active()&&displays[0].frontAt==t,"pause discards prefetch");
    start();++model.playRun;
    ensure(!useAhead()&&!ahead.active(),"new play cancels previous run");
    start();model.lane=1;
    ensure(!useAhead()&&!ahead.active(),"screen switch cancels pair");
    model.lane=2;
    start();model.pos=t+2000;scheduleFrames();
    ensure(!ahead.active()&&displays[0].frontAt==t+2000&&displays[1].frontAt==t&&
           displays[1].front.Get()==right,"pair due with one still display");
    model=std::move(saved);scheduleFrames();
    ensure(complete()&&displays[0].frontAt==t&&displays[1].frontAt==t,"restore pair after prefetch");
    fprintf(stderr,"Fast presenter: due, pause, run change, screen switch, static peer OK\n");
}
static void qaStep(){
    static int index=0;
    static int last=-1;
    if(index!=last){last=index;fprintf(stderr,"UI exercise step %d\n",index);}
    if(!entered||intro::cover||!complete()||thumbId||dirty)return;
    if(testDir==L"welcome"){
        if(index++)return;
        send("{\"cmd\":\"ready\"}");send("{\"cmd\":\"backend\",\"path\":3}");
        char mode[64]{};GetEnvironmentVariableA("LIFEOS_TEST_WELCOME",mode,64);
        string s=mode;
        if(s=="dda"||s=="wgc"){
            model.act(s=="dda"?"mode3":"mode2");model.act("start");model.act("start");
        }else if(s=="escape")SendMessageW(host,WM_KEYDOWN,VK_ESCAPE,0);
        else if(s=="close")model.act("closeView");
        else{model.act("mode2");model.act("cancel");}
        return;
    }
    if(testDir!=L"bridge")return;
    auto act=[](string op,int64_t n=0){model.act(op,n);repaint();};
    auto resize=[](int w,int h){
        SetWindowPos(host,nullptr,0,0,w,h,SWP_NOACTIVATE|SWP_NOZORDER);
        ensure(surface.width==w&&surface.height==h,"resize failed");
        auto p=surface.point(w/2,h/2);
        ensure(std::abs(p.x-720)<1.1&&std::abs(p.y-450)<1.1,"pointer transform");
    };
    switch(index){
    case 0:
        ensure(intro::painted&&gate.ignored>=64,"entry burst");
        exerciseControls();
        parity();
        ensure(displays[0].front&&model.lane==0,"first AVC decode: "+utf(model.frameError[0]));
        snap("single");
        surface.hover="more";snap("hover");surface.hover.clear();
        act("tab");break;
    case 1:
        ensure(displays[1].front&&model.lane==1,"second AVC track");
        snap("secondary");act("tab");break;
    case 2:
        ensure(displays[0].front&&displays[1].front&&model.lane==2,"synchronized tracks");
        snap("dual");
        resize(1920,1080);snap("wide");resize(1080,1920);snap("portrait");resize(W,H);
        act("fav");break;
    case 3:
        if(!model.starred())return;
        snap("star");act("out");snap("zoom");
        // A burst of obsolete requests must settle on the first keyframe.
        for(int j=0;j<24;j++){act(j%2?"oldest":"latest");scheduleFrames();}
        break;
    case 4:
        ensure(displays[0].frontAt==model.first&&displays[1].frontAt==model.first,"stale pair");
        exercisePrefetch();
        snap("drag");act("view",0);act("dbl");snap("enlarged");act("esc");
        act("when");snap("calendar");act("t1");snap("jump");act("esc");
        act("more");snap("menu");act("keys");snap("keys");act("esc");
        act("screens");snap("screens");act("esc");
        act("diag");
        {
            auto base=model.diagnostics;auto backend=model.backend;
            model.backend=3;
            // Dedicated layout data, not measurements of this test host.
            model.diagnostics=L"本段平均 CPU    2.125%\n后台 CPU    近 10 / 60 秒 1.25% / 2.03% · 秒样本 P95 4.80% · 本段峰值 8.10% · OCR 延后 3 次\n"
                L"工作集 / 显存峰值    125.8 MiB / 64.0 MiB\n本地识别    屏 2 · 全屏 640 ms · 线程 CPU 540 ms · 全屏 142 / 增量 201 / 复用 21\n"
                L"采集    C · DXGI Desktop Duplication · 2 屏 · 2 秒\n屏幕 1    1920 × 1080 · HW MFT / HEVC Encoder / D3D11 NV12 / Q82 / GOP30\n"
                L"屏幕 2    1920 × 1080 · HW MFT / HEVC Encoder / D3D11 NV12 / Q82 / GOP30\n编码格式    HEVC · CQ 82\n提交 / 复用    36 / 34 帧\n"
                L"回溯呼出    首绘 35 ms · 就绪 302 ms\n历史库    1.2 GiB · 3481 帧\n数据    本地 DPAPI · 7 天 / 2 GiB\n系统    Windows 26100 · x64\n版本    界面测试数据\n";
            snap("diag");ensure(model.scrollMax>0,"scrollable diagnostics");
            model.scroll=model.scrollMax;snap("diag-bottom");model.diagnostics=base;model.backend=backend;
        }
        act("esc");act("privacy");snap("privacy");act("esc");
        act("prefs");snap("settings");act("backend");snap("picker");act("select",0);
        break;
    case 5:
        if(model.backend!=3)return;
        model.toast.clear();act("hot0");snap("hotkey");
        model.bindKey(0x378);ensure(model.keys[0]==0x378,"rebind");
        act("hot1");model.bindKey(0x378);ensure(model.toast=="duplicate","binding conflict");
        snap("conflict");act("resetKey0");ensure(model.keys[0]==0x320,"restore");
        model.toast.clear();act("gib");snap("gib");act("esc");
        act("days");snap("days");act("select",1);snap("warning");act("esc");
        act("search");break;
    case 6:
        if(model.searching||model.results.empty())return;
        snap("search");act("app/0");break;
    case 7:
        if(model.searching||model.results.empty())return;
        snap("filter");act("appSelect");snap("code");act("appSelect");act("all");
        model.query=L"needle";model.caret=6;model.find(true);repaint();break;
    case 8:
        if(model.searching)return;
        ensure(model.results.size()==1&&model.results[0].text.find(L"needle")!=wstring::npos,"real OCR index query");
        snap("typed");act("hit0");break;
    case 9:{
        ensure(model.lane==0&&displays[0].frontAt==model.first+2000,"result seek");
        snap("result");
        // The overlay reads only the isolated synthetic seek fixture here.
        // No provider is contacted, even if one is configured on the host.
        {
            Model restore=model;auto restoreDisplay=displays[0];
            bool previousIsolated=std::exchange(isolated,true);
            parityRendering=true;displays[0].next=displays[0].front;
            model.act("ask/toggle");model.chatStart=-999;
            auto hasHit=[](const string& id){
                return std::any_of(surface.hits.begin(),surface.hits.end(),[&](auto& h){return h.id==id;});
            };
            auto configuration=[](const string& value){
                OwnedMessage obj(view_parse(value.c_str()),view_drop);model.update(Json{obj.get()});
            };
            auto reply=[&](const string& data){
                configuration("{\"type\":\"ask\",\"id\":"+std::to_string(model.chatId)+","+data+"}");
            };
            surface.native();
            ensure(model.restoringChat()&&!hasHit("ask/send"),"restoration blocks submission into an empty session");
            configuration("{\"type\":\"chatStore\",\"op\":\"load\",\"request\":"+std::to_string(model.chatLoad)+
                R"(,"cid":0,"turns":[]})");
            configuration(R"({"type":"modelConfig","enabled":false})");snap("ask-setup");
            ensure(hasHit("prefs")&&hasHit("ask/local")&&!hasHit("cfg/open")&&!hasHit("ask/send"),"setup links only to general settings and local search");
            configuration(R"({"type":"modelConfig","enabled":true,"base":"https://example.invalid/v1","model":"验收样例","tools":true})");
            snap("ask-empty");ensure(!hasHit("cfg/open")&&hasHit("ask/send"),"configured conversation without editor shortcut");
            ensure(hasHit("ask/attach")&&hasHit("ask/scope")&&!hasHit("ask/image"),"single entry for attachments");
            model.act("ask/attach");surface.native();
            ensure(hasHit("ask/pin")&&!hasHit("ask/image0")&&!hasHit("ask/image1"),"text profile has no image actions");
            model.act("ask/dismiss");
            model.setDraft(L"你好");model.act("ask/send");
            reply(R"("state":"done","model":"验收样例","text":"你好！今天想聊点什么？","searched":false,"searches":0,"image":false)");
            snap("ask-greeting");
            ensure(hasHit("ask/copy")&&!hasHit("ask/trace")&&!hasHit("ask/ref0")&&!hasHit("ask/suggest0"),"plain answer without search traces or suggestions");
            model.act("ask/new");model.setDraft(L"刚才在哪看到 needle？");model.act("ask/send");
            reply(R"("state":"confirm","model":"验收样例","canRemember":true,"text":"将问题发往 https://example.invalid。可查范围内的应用及最多 12 条记录。不发送截图。")");
            ensure(model.chatState=="confirm","Ask explicit permission");snap("ask-permission");
            ensure(hasHit("ask/remember")&&hasHit("ask/allow")&&hasHit("ask/stop"),"distinct choices for text");
            {
                auto& turn=*model.turn();
                auto full=turn.height;
                auto name=std::exchange(turn.provider,wstring{});
                turn.remeasure=true;surface.native();
                ensure(name==L"验收样例"&&full>=turn.height+23,"confirmation reserves a line for the receiving model");
                turn.provider=std::move(name);turn.remeasure=true;
            }
            model.act("ask/remember");
            reply(R"("state":"working","text":"正在查找历史","partial":"","activity":["检索文字   needle"] )");
            snap("ask-wait");
            ensure(model.askPulsing()==intro::motion&&hasHit("ask/trace")&&hasHit("ask/stop"),"visible stream indicator follows motion preferences");
            model.act("ask/trace");
            reply(R"("state":"working","text":"正在回答","partial":"**找到了**一条记录。","activity":["检索文字   needle  ·  1 个结果  ·  36 ms","读取画面文字  ·  8 ms"])");
            snap("ask-stream");
            ensure(model.turn()->expanded&&model.turn()->answer==L"**找到了**一条记录。","stream preserves disclosure");
            model.act("ask/trace");
            reply("\"state\":\"done\",\"model\":\"验收样例\",\"text\":\"在记事本里找到了 needle。点击下方时刻可以回到原画面。\",\"searched\":true,\"searches\":2,\"keyword\":\"needle\",\"refs\":[{\"lane\":0,\"at\":"+std::to_string(model.pos)+",\"app\":\"notepad\",\"text\":\"验收记录 · needle\"}]");
            ensure(model.turn()&&model.turn()->refs.size()==1,"Ask source");snap("ask-answer");
            ensure(hasHit("ask/ref0")&&hasHit("ask/trace")&&!hasHit("cfg/open"),"clickable source after tool use");
            {
                auto prior=model;
                model.act("ask/new");
                auto respond=[&](const wchar_t* question,const string& answer){
                    model.setDraft(question);model.act("ask/send");
                    reply("\"state\":\"done\",\"text\":"+quote(answer)+",\"contextUsed\":3850,\"contextMax\":16384,\"contextReported\":true,\"contextTurns\":"+
                        std::to_string(model.chats[0].size()-1));
                };
                respond(L"把记录整理成一句话","已从今天的讨论中找到**两项决定**。");
                auto firstKey=std::to_string(model.turn()->mid);
                respond(L"第一项是什么？","第一项是保留原始资料，方便之后核对。");
                snap("ask-thread");
                ensure(hasHit("ask/at/"+firstKey+"/copy")&&hasHit("ask/copy")&&hasHit("ask/context")&&
                    !hasHit("ask/prev")&&!hasHit("ask/next"),"two complete turns share one scrollable view");
                model.act("ask/context");surface.native();
                ensure(model.chatPop=="context"&&hasHit("ask/dismiss")&&model.chatMeter()->contextTurns==1&&
                    model.chatMeter()->usageLabel()==L"23.5%","read the context receipt on a completed answer");
                model.act("ask/dismiss");
                {
                    auto thread=model;
                    model.setDraft(L"第二项呢？");model.act("ask/send");
                    reply(R"("state":"done","text":"还需要核对原始记录。","contextUsed":3120,"contextMax":262144,"contextTurns":1,"contextQuestions":1,"contextNotice":"范围或权限收窄，部分轮次仅含提问")");
                    model.act("ask/attach");model.act("ask/pin");
                    model.setDraft(L"请结合附近文字，\n按时间列出相关决定。\n标注各自的出处，\n找不到的请注明。");
                    model.act("ask/context");snap("ask-context");
                    auto bounds=[](const string& id){
                        auto it=std::find_if(surface.hits.begin(),surface.hits.end(),[&](const auto& h){return h.id==id;});
                        ensure(it!=surface.hits.end(),"missing context control "+id);
                        return it->r;
                    };
                    ensure(surface.askEdit().extra==63.f&&bounds("ask/inert").bottom<bounds("ask/detach").top&&
                        bounds("ask/context").right<bounds("ask/send").left,"context clears multiline input and attachment");
                    model.act("ask/dismiss");model.act("ask/send");
                    model.toast.clear();
                    reply(R"("state":"done","cid":999,"text":"其他对话","unsaved":true)");
                    ensure(model.asking()&&model.toast.empty(),"foreign save failure leaves the active conversation alone");
                    reply(R"("state":"done","text":"有一项待核对。","unsaved":true,"contextTurns":1,"contextNotice":"部分来源已过期，已省略对应答复")");
                    ensure(model.turn()->unsaved&&model.turn()->contextNotice==L"部分来源已过期，已省略对应答复",
                        "save failure preserves the scope notice");
                    model.act("ask/edit");model.act("ask/attach");model.act("ask/pin");
                    model.act("ask/context");surface.native();
                    ensure(bounds("ask/inert").bottom<bounds("ask/editCancel").top,"context clears the branch banner");
                    model=std::move(thread);
                }
                model.act("ask/at/"+firstKey+"/edit");snap("ask-branch");
                ensure(hasHit("ask/editCancel")&&model.chatDraft==L"把记录整理成一句话","inline branch composer");
                model.act("ask/editCancel");
                for(int n=0;n<12;++n)respond(L"然后呢？","后续内容仍可在同一对话中查看。");
                surface.native();
                ensure(model.chatScroll==model.chatLimit&&model.chatLimit>0&&surface.visibleMarkdown.size()<7,
                    "long conversation retains only visible DirectWrite answers");
                scrollAsk(-360);model.chatGlide=ms()-200;snap("ask-scrolled");
                ensure(!model.chatTail&&hasHit("ask/latest")&&model.chatScroll<model.chatLimit,
                    "wheel detaches and offers jump to latest");
                model.act("ask/latest");surface.native();
                ensure(model.chatTail&&model.chatScroll==model.chatLimit&&!hasHit("ask/latest"),"resume tail");
                model.directTextEnabled=true;model.setDraft(L"再整理一下这两项决定");model.act("ask/send");
                model.setDraft(L"按时间倒序排列");model.act("ask/steer");
                ensure(model.chatPending.size()==1,"input visible immediately");
                auto correction=std::to_string(model.chatPending.front().inputId);
                reply("\"state\":\"working\",\"contextUsed\":3120,\"contextMax\":262144,\"contextTurns\":14,\"text\":\"正在整理回答\",\"accepted\":["+correction+
                    "],\"supplements\":[{\"inputId\":"+correction+R"(,"mode":"steer","q":"按时间倒序排列"}],"partial":"稍晚的一项是保留原始资料。")");
                model.setDraft(L"哪些内容还要确认？");model.act("ask/queue");
                ensure(model.turn()->supplements.size()==1&&model.chatPending.size()==1&&
                    model.chatPending[0].mode=="follow","correction and queued follow-up remain distinct");
                model.setDraft(L"请列出对应的时间");snap("ask-steer");
                ensure(hasHit("ask/stop")&&hasHit("ask/steer")&&hasHit("ask/queue")&&hasHit("ask/context"),
                    "generation controls and current context coexist");
                model=std::move(prior);
            }
            model.act("ask/history");
            configuration("{\"type\":\"chatStore\",\"op\":\"list\",\"request\":"+std::to_string(model.chatList)+
                R"(,"threads":[{"cid":3,"mid":5,"issued":1720013034000,"title":"刚才在哪看到 needle？"},{"cid":1,"mid":2,"issued":1720012034000,"title":"你好"}]})");
            snap("ask-history");
            model.act("ask/dismiss");model.act("prefs");snap("ask-settings");
            ensure(hasHit("cfg/open"),"provider accessible in settings");
            model.act("cfg/open");
            configuration(R"({"type":"modelConfig","enabled":true,"base":"https://example.invalid/v1","model":"example-vision","hasKey":true,"tools":true,"vision":true,"thinking":true,"effort":"high","context":262144,"output":65536})");
            ensure(model.provider.input[1].empty(),"no saved key in screenshot");
            snap("model-editor");
            ensure(hasHit("cfg/memory"),"memory settings entry");
            model.act("cfg/memory");
            configuration(R"({"type":"chatStore","op":"memories","memories":[{"id":1,"text":"默认使用简体中文，先给结论。"},{"id":2,"text":"时间统一使用 24 小时制。"}]})");
            snap("model-memory");
            ensure(hasHit("cfg/field6")&&hasHit("cfg/memoItem0")&&hasHit("cfg/memoDrop1")&&!hasHit("cfg/test"),
                "preferences editor and independently removable notes");
            model.act("cfg/memoItem0");ensure(model.provider.field==6&&model.caret>0,"preference editor focus");
            model.act("cfg/memoBack");ensure(!model.provider.memoryPage&&model.provider.notes.empty(),"close releases personal notes");
            model.act("cfg/visual");snap("model-visual");model.act("cfg/choice2");
            model.act("cfg/quality");snap("model-quality");model.act("cfg/choice3");
            ensure(model.provider.visual==2&&model.provider.alwaysChosen&&model.provider.quality==3,"explicit visual grant");
            model.act("cfg/visual");model.act("cfg/choice1");model.act("cfg/quality");model.act("cfg/choice0");
            surface.native();
            ensure(hasHit("cfg/soul"),"personal style in model settings");
            model.act("cfg/soul");replaceQuery(L"用中文回答，先给结论和可信时间。\r\n\r\n我提出技术判断时，请直接指出问题。\n信息不足时，说明还缺哪些证据。");
            ensure(model.provider.soulPage&&model.provider.input[5].find(L'\r')==wstring::npos,"multiline prompt normalization");
            snap("model-soul");
            ensure(hasHit("cfg/soulReset")&&hasHit("cfg/field5")&&!hasHit("cfg/test"),"no covered controls");
            model.act("cfg/soulDone");model.act("cfg/soul");model.act("cfg/soulReset");
            ensure(model.provider.input[5].empty(),"reset to empty");
            model.act("esc");ensure(!model.provider.input[5].empty()&&!model.provider.soulPage,"cancel keeps prior style");
            surface.native();ensure(hasHit("cfg/enabled")&&hasHit("cfg/confirmText"),"independent model and confirmation switches");
            model.act("cfg/confirmText");snap("model-direct");
            ensure(model.provider.enabled&&!model.provider.confirmText&&model.provider.directTextChosen,"text direct mode keeps Ask enabled");
            model.act("cfg/list");
            configuration("{\"type\":\"modelResult\",\"id\":"+std::to_string(model.providerId)+",\"ok\":true,\"models\":[\"example-local\",\"example-vision\",\"example-tools\"]}");
            snap("model-list");model.act("cfg/choice1");
            model.act("cfg/effort");snap("model-effort");model.act("esc");model.act("esc");model.act("esc");
            model.act("ask/attach");snap("ask-attachments");
            ensure(hasHit("ask/image0")&&hasHit("ask/pin")&&!model.chatImage,"chooser requires explicit screen");
            model.act("ask/image0");ensure(model.chatImage,"explicit attachment");snap("ask-image");
            ensure(hasHit("ask/detach")&&!hasHit("ask/scope")&&!hasHit("ask/image"),"pinned scope with inline removal");
            model.setDraft(L"帮我核对截图中的报错。\n先确认出错的模块，再列出建议的排查顺序。\n保留日志原文。\n如果无法确认，请指出还需要什么信息。\n请用中文回答。");
            snap("ask-multiline");
            auto lines=surface.askEdit();
            ensure(lines.extra==63.f&&lines.offset>=20,"multiline input scrolls beyond four lines");
            model.setDraft(L"帮我看一下这张图");model.act("ask/send");
            reply(R"("state":"confirm","model":"example-vision","canRemember":false,"text":"将问题发往 https://example.invalid。可查范围内的应用及最多 12 条记录。将发送屏幕 1 在 12月28日 15:10:00 的一张完整画面。多轮工具调用可能重发这张图。")");
            snap("ask-image-permission");
            ensure(!hasHit("ask/remember")&&hasHit("ask/allow")&&hasHit("ask/stop"),"image has no persistent approval");
            model.act("ask/stop");
            ensure(model.chatEditing()&&model.chatDraft==L"帮我看一下这张图","decline returns to editable draft");
            model.setDraft(L"这里是什么？");model.act("ask/send");
            reply(R"("state":"confirm","model":"example-vision","visualToken":44,"text":"模型想查看主屏 12月28日 15:10:00 的画面。允许后，本轮可向 https://example.invalid 发送双屏范围内最多 6 张历史画面或局部。")");
            snap("ask-visual-permission");
            ensure(hasHit("ask/see")&&hasHit("ask/skipVision")&&!hasHit("ask/allow")&&!hasHit("ask/remember"),"only this turn or text only");
            model.act("ask/skipVision");ensure(model.chatState=="working"&&!model.turn()->visualToken,"continue without pixels");model.act("ask/stop");
            model=std::move(restore);displays[0]=restoreDisplay;
            parityRendering=false;isolated=previousIsolated;
        }
        auto original=model;model.sheet="text";model.ocrText=L"needle";snap("text");
        model.sheet="welcome";snap("welcome");model.act("mode2");snap("compatible");
        model.keys[0]=0x34a;model.failed[0]=false;model.failed[1]=true;
        ensure(surface.customWelcomeKeys()&&surface.registeredChord(0)==L"Ctrl + Alt + J"&&
               surface.registeredChord(1)==L"未注册","custom and unavailable chords on welcome");
        surface.native();
        model=original;model.pos=model.last+5000;snap("gap");model=std::move(original);
        act("search");model.query=L"验收报告";model.caret=4;model.find(true);repaint();break;}
    case 10:{
        if(model.searching)return;
        ensure(model.results.size()==1&&!model.results[0].marks.empty(),"model character coordinates");
        auto m=model.results[0].marks[0];
        ensure(m.lane==0&&m.x>.39f&&m.x<.49f&&m.right>.50f&&m.right<.62f,"keyword within recognized line");
        // Feed the exact same grayscale fixture used by the real OCR test to
        // D2D. The synthetic AVC seek is independently asserted in step 9.
        Bytes px(512*384*4,255),gray(512*384);
        std::ifstream file("qa/samples/desk.gray",std::ios::binary);
        ensure(bool(file.read(reinterpret_cast<char*>(gray.data()),gray.size())),"fixture pixels");
        for(size_t k=0;k<gray.size();++k)px[4*k]=px[4*k+1]=px[4*k+2]=gray[k];
        auto fixture=surface.texture(512,384);
        surface.ctx->UpdateSubresource(fixture.Get(),0,nullptr,px.data(),512*4,0);
        auto saved=model;auto original=displays[0];
        parityRendering=true;displays[0].next=fixture;
        surface.hover="query";snap("highlight");surface.hover.clear();
        auto item=model.results.front();
        model.results.assign(60,item);
        model.scrollBy(111,false);
        ensure(model.scrollY>0&&model.scrollY<model.rowPitch,"continuous scroll");
        snap("scroll");
        for(auto& h:surface.hits)if(h.id.starts_with("hit"))
            ensure(h.r.top>=model.clipTop&&h.r.bottom<=model.clipBottom,"clip scrolling hits");
        model=saved;
        model.act("hit0");displays[0].frontAt=model.first;displays[0].front=fixture;
        ensure(!model.pinned.empty(),"highlight pin");snap("highlight-open");
        model.act("next2");ensure(model.pinned.empty(),"no stale highlight");
        parityRendering=false;displays[0]=original;model=std::move(saved);
        model.act("esc");act("pause");break;}
    case 11:
        if(!model.paused)return;
        act("privacy");act("eraseAll");ensure(model.sheet=="confirm","erase confirmation");
        act("confirm");break;
    case 12:
        if(!model.timelineReady||model.haveFrames())return;
        ensure(!displays[0].front&&!displays[1].front&&playback::stats().bytes==0,"cache after erase");
        PostQuitMessage(0);break;
    }
    ++index;
}
