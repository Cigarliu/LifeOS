#pragma once
#ifdef LIFEOS_ACCEPTANCE
// Exercise the production view model and the Rust JSON bridge. No history,
// hotkey, startup or consent command from this fixture leaves the process.
static void exerciseControls(){
    struct Guard {
        bool original=isolated;
        Guard(){isolated=true;}
        ~Guard(){isolated=original;}
    } guard;
    Model x;
    int checks=0;
    auto test=[&](bool condition,const char* label){
        ++checks;
        ensure(condition,"UI state #"+std::to_string(checks)+" "+label);
    };
    auto receiveTest=[&](const string& text){
        OwnedMessage p(view_parse(text.c_str()),view_drop);
        x.update(Json{p.get()});
    };
    auto act=[&](string op,int64_t n=0){x.act(std::move(op),n);};
    using std::to_string;
    const int64_t a=asLocal(2024,2,29,15,0,0);
    const auto s=[&](int offset){return to_string(a+offset);};
    string timeline="{\"type\":\"timeline\",\"runs\":["
        "["+s(0)+","+s(100000)+",0,\"code\"],"
        "["+s(100000)+","+s(250000)+",0,\"msedge\"],"
        "["+s(300000)+","+s(1200000)+",0,\"notepad\"],"
        "["+s(0)+","+s(1200000)+",1,\"wechat\"]],"
        "\"times\":[["+s(0)+","+s(50000)+","+s(100000)+","+s(300000)+","+s(600000)+"],["+s(0)+","+s(600000)+"]],"
        "\"gaps\":[["+s(250000)+","+s(300000)+",3]],"
        "\"stars\":[[2,"+s(600000)+"]],\"prefs\":{\"days\":7,\"gib\":2,\"folder\":\"Local\"},"
        "\"diag\":{\"历史库\":\"1 MiB\"},\"backend\":3,\"icons\":{\"notepad\":\"test\"}}";
    receiveTest(timeline);
    test(x.timelineReady&&x.pos==a+1199999,"last visible millisecond");
    test(x.runs[0].size()==3&&x.runs[1].size()==1,"two timelines");
    test(!x.enabled("next")&&x.enabled("previous"),"latest disables next");
    {
        auto one=x;one.runs[1].clear();one.times[1].clear();
        one.act("play");one.act("screens");
        test(!one.playing&&one.enabled("@0")&&!one.enabled("@1")&&!one.enabled("@2"),"single screen options");
        one.act("esc");one.act("play");one.act("status");
        test(!one.playing&&one.statusLeft&&one.sheet=="main","status menu anchor and pause");
        one.act("esc");one.act("more");
        test(!one.statusLeft&&one.sheet=="main","right menu anchor");
    }
    test(x.frameAt(0,a-1)<0&&x.frameAt(0,a)==a,"lower bound");
    test(x.frameAt(0,a+99999)==a+50000&&x.frameAt(0,a+100000)==a+100000,"adjacent application boundary");
    test(x.frameAt(0,a+249999)==a+100000&&x.frameAt(0,a+250000)<0,"half-open gap");
    test(x.frameAt(1,a+265000)==a&&x.frameAt(0,a+265000)<0,"independent coverage");
    test(x.frameAt(0,a+1200000)<0&&x.frameAt(2,a)<0,"invalid lane or time");
    test(x.gap(0,a+260000).find(L"锁屏")!=wstring::npos,"gap explanation");
    test(x.folder==L"Local"&&x.history==L"1 MiB","history settings");
    test(x.apps.size()==4&&x.icons.at("notepad")=="test","application registry");
    test(x.title("WeChat")==L"微信"&&x.title("CODE")==L"VS Code","application aliases");
    act("oldest");test(x.pos==a,"oldest");
    test(!x.enabled("previous")&&x.enabled("next"),"oldest disables previous");
    act("next");test(x.pos==a+100000,"next application");
    act("next");test(x.pos==a+300000,"skip gap");
    act("previous");test(x.pos==a+100000,"previous application");
    act("seek",a+280000);act("gapPrev0");test(x.pos==a+249999,"previous gap boundary");
    act("seek",a+280000);act("gapNext0");test(x.pos==a+300000,"next gap boundary");
    x.glide(a+320000,true);test(x.gliding&&x.pos==a+300000,"deferred smooth step");
    x.glideAt-=200;test(x.tick()&&!x.gliding&&x.pos==a+320000,"bounded easing");
    act("seek",a+600000);test(!x.starred(),"dual bookmark scope");
    act("tab");test(x.lane==1,"secondary");
    act("tab");test(x.lane==2&&x.starred(),"dual and bookmark");
    act("next2");test(x.pos==a+602000&&!x.starred(),"plus two seconds");
    act("prev2");test(x.pos==a+600000&&x.starred(),"minus two seconds");
    act("star");test(x.starred(),"bookmark waits for storage confirmation");
    receiveTest(R"({"type":"stars","stars":[]})");
    test(!x.starred(),"bookmark cleared");
    receiveTest("{\"type\":\"stars\",\"stars\":[[2,"+s(600000)+"]]}");
    test(x.starred(),"bookmark confirmation");
    act("speed");test(x.rate==60,"speed 60");
    act("speed");test(x.rate==120,"speed 120");
    act("speed");test(x.rate==1,"real time");
    act("speed");test(x.rate==10,"speed 10");
    act("speed");test(x.rate==30,"speed wrap");
    act("in");test(x.zoom==0&&x.span()==600000,"zoom in");
    act("in");test(x.zoom==0,"zoom limit");
    test(!x.enabled("in")&&x.enabled("out"),"zoom button limit");
    act("out");test(x.zoom==1&&x.span()==1800000,"zoom out");
    act("wheel",1);test(x.zoom==2&&x.span()==3600000,"wheel");
    act("scale");test(x.zoom==3&&x.span()>=x.last-x.first,"fit history");
    act("scale");test(x.zoom==0,"zoom cycle");
    act("slide",20000);test(x.pos==a+620000,"drag");
    act("slide",9999999);test(x.pos==x.last,"drag bound");
    act("play");test(x.playing&&x.pos==a,"restart at start");
    x.lastTick-=100;
    test(x.tick()&&x.pos>a&&x.pos<=a+4200,"bounded playback delta");
    act("space");test(!x.playing,"pause");
    act("play");act("seek",a+600000);test(!x.playing,"seek interrupts playback");
    act("dbl",1);test(x.lane==1&&!x.large,"dual detail");
    act("dbl");test(x.large,"enlarge");
    act("esc");test(!x.large,"leave zoom");
    act("backtab");test(x.lane==0,"reverse lane");
    act("screens");test(x.sheet=="screens","display selector");
    act("@2");test(x.lane==2&&x.sheet=="-","select dual");
    act("when");test(x.sheet=="time"&&x.year==2024&&x.month==2&&x.day==29,"leap day");
    test(!x.enabled("monthPrev")&&!x.enabled("monthNext"),"one month archive");
    act("monthNext");test(x.month==2&&x.day==29,"reject out of range month");
    {
        auto next=x;next.last=asLocal(2024,3,31,1,0,0);
        next.act("monthNext");test(next.month==3&&next.day==29,"calendar next");
        next.act("monthPrev");test(next.month==2&&next.day==29,"calendar previous");
        next.act("t0");next.entered[0]=23;next.adjustTime(1);
        test(next.entered[0]==0,"hour wrap");
        next.act("t2");next.entered[2]=0;next.adjustTime(-1);
        test(next.entered[2]==59,"second wrap");
        next.entered[0]=1;next.jump();test(next.sheet=="time","keep out-of-range request editable");
    }
    act("t1");x.digit(0);x.digit(8);test(x.field==2&&x.entered[1]==8,"calendar auto advance");
    x.digit(2);x.digit(4);act("jumpGo");test(x.sheet=="-"&&x.pos==a+504000,"calendar jump");
    act("more");test(x.sheet=="main","menu");
    act("keys");test(x.sheet=="help"&&x.modal(),"shortcut sheet");
    act("esc");test(x.sheet=="-","close shortcut sheet");
    act("status");test(x.sheet=="main","status menu");
    act("prefs");test(x.sheet=="settings"&&x.days==7&&x.gib==2,"settings");
    act("backend");test(x.picker=="backend"&&x.option==0,"backend options");
    act("esc");test(x.picker=="-"&&x.sheet=="settings","escape current layer");
    act("days");test(x.option==2&&x.picker=="days","day options");
    act("opt1");test(x.days==3&&x.originalDays==7,"pending reduction");
    act("apply");test(x.sheet=="confirm"&&x.focus=="cancel","confirm reduction");
    act("cancel");test(x.sheet=="settings"&&x.originalDays==7,"cancel reduction");
    act("esc");test(x.days==7,"discard unsaved changes");
    act("prefs");act("gib");test(x.option==1&&x.picker=="gib","size options");
    act("select",2);test(x.gib==4&&x.originalGib==2,"pending increase");
    receiveTest(R"({"type":"startup","code":1})");test(x.login,"startup enabled");
    receiveTest(R"({"type":"startup","code":0})");test(!x.login,"startup disabled");
    act("hot0");test(x.watch&&x.hot==0,"listen rewind");
    act("esc");test(!x.watch&&x.sheet=="settings","cancel capture");
    act("hot0");act("chord",0x7b);test(x.watch&&x.keys[0]==0x320,"reject reserved F12");
    act("chord",0xba);test(!x.watch&&x.keys[0]==0x320,"OEM awaits confirmation");
    receiveTest(R"({"type":"keys","values":[954,848],"active":[1,1],"result":0})");
    test(x.keys[0]==0x3ba&&x.toast=="saved","OEM confirmation");
    act("hot1");test(x.watch&&x.hot==1,"listen pause");
    receiveTest(R"({"type":"keys","values":[954,848],"active":[1,1],"result":2})");
    test(!x.watch&&x.toast=="duplicate"&&x.keys[1]==0x350,"duplicate binding");
    receiveTest(R"({"type":"keys","values":[954,848],"active":[0,1],"result":3})");
    test(x.failed[0]&&!x.failed[1]&&x.keys[1]==0x350,"registration failure");
    act("hot1");act("chord",0x6b);test(!x.watch,"numeric keypad");
    act("hot1");act("chord",0x25);test(!x.watch,"arrow shortcut");
    act("hot1");act("chord",8);test(!x.watch,"backspace shortcut");
    act("resetKey0");receiveTest(R"({"type":"keys","values":[800,848],"active":[1,1],"result":0})");
    test(x.keys[0]==0x320&&!x.failed[0],"reset binding");
    act("dismissNotice");test(x.toast.empty(),"dismiss feedback");
    act("esc");act("search");test(x.onSearch()&&x.searching&&x.results.empty(),"start search");
    auto sendHit=[&](int64_t id){
        receiveTest("{\"type\":\"hits\",\"id\":"+to_string(id)+",\"rows\":[[0,"+s(100000)+",\"文档\",0]]}");
    };
    sendHit(x.findId-1);test(x.results.empty(),"ignore stale response");
    sendHit(x.findId);test(x.results.size()==1&&x.results[0].text==L"文档","Chinese result");
    act("status");test(x.sheet=="main"&&x.onSearch()&&!x.editingSearch(),"status above search");
    act("esc");test(x.editingSearch()&&x.results.size()==1,"restore results");
    act("appSelect");test(x.appsOpen&&x.appMatches.size()==x.apps.size(),"expand apps");
    x.appTerm=L"微信";x.matchApps();test(x.appMatches.size()==1&&x.apps[x.appMatches[0]]=="wechat","filter localized app aliases");
    x.appTerm=L"CoDe";x.matchApps();test(x.appMatches.size()==1&&x.apps[x.appMatches[0]]=="code","case-insensitive app match");
    x.appTerm=L"not installed";x.matchApps();test(x.appMatches.empty()&&x.focus.empty(),"empty app matches");
    x.appTerm.clear();x.matchApps();test(x.appMatches.size()==4&&x.focus=="app/0","reset app filter");
    act("app/0");test(!x.appsOpen&&x.app==x.apps[0]&&x.sheet=="filter","choose app");
    act("all");test(x.app.empty()&&x.sheet=="search","clear app");
    act("filter1");test(x.filter=="0","filter primary");
    act("filter2");test(x.filter=="1","filter secondary");
    act("filter3");test(x.filter=="star","filter bookmarks");
    x.query=L"2024-02-29 15:10";x.find(true);
    test(x.results.size()==1&&x.results.front().lane==2,"time and bookmark query");
    act("filter0");test(x.results.size()==2&&x.filter.empty(),"unfiltered timestamp");
    act("result",0);test(!x.onSearch()&&x.query.empty()&&x.pos==a+600000,"open result");
    sendHit(x.findId);test(x.results.empty(),"ignore result after dismissal");
    act("search");x.query=L"记事本";x.find();test(x.findDue>0,"query debounce");
    act("searchEnd");test(!x.onSearch()&&!x.findDue,"cancel pending query");
    act("search");sendHit(x.findId);act("hit0");test(x.lane==0&&x.pos==a+100000,"navigate hit");
    test(x.pinned.empty(),"legacy hit never guesses an area");
    act("search");
    receiveTest("{\"type\":\"hits\",\"id\":"+to_string(x.findId)+",\"rows\":[[0,"+s(100000)+",\"文档\",0,[[0,100,200,300,400],[1,10,20,30,40],[0,-5,0,90,800]]]]}");
    test(x.results.size()==1&&x.results[0].marks.size()==1,"reject wrong screen and invalid bounds");
    x.results.resize(60,x.results[0]);
    x.scrollTo(99999,false);test(x.resultOffset>=48&&x.visibleResults<=12,"last virtual row");
    x.scrollBy(-111,false);test(x.scrollY<x.maxScroll()&&x.scrollY>0,"reverse partial wheel");
    x.scrollTo(0,false);
    act("hit0");test(x.pinned.size()==1&&x.pinned[0].at==a+100000,"pin by frame");
    act("ocrtext");test(x.sheet=="text"&&x.textId>0,"request OCR");
    receiveTest("{\"type\":\"text\",\"id\":"+to_string(x.textId)+",\"text\":\"回溯\"}");
    test(x.ocrText==L"回溯","local recognition");
    act("esc");act("diag");test(x.sheet=="diag"&&!x.diagnostics.empty(),"diagnostics");
    act("lab");test(x.sheet=="confirm","capture benchmark consent");
    act("esc");test(x.sheet=="diag","cancel capture benchmark");
    act("privacy");act("eraseRecent");test(x.sheet=="confirm"&&x.confirmAction.find("false")!=string::npos,"recent erase confirmation");
    act("cancel");act("eraseAll");test(x.sheet=="confirm"&&x.confirmAction.find("true")!=string::npos,"all erase confirmation");
    act("cancel");test(x.sheet=="privacy","cancel erase");
    act("prefs");receiveTest(R"({"type":"target","path":"D:/Archive/history.db"})");
    test(x.sheet=="confirm"&&x.confirmation.find(L"history.db")!=wstring::npos,"folder approval");
    act("esc");test(x.sheet=="settings","cancel migration");
    act("esc");
    // Bounded metadata and off-window hit routing. This test must never
    // dispatch a frame, a network request, or a consent dialog.
    act("search");x.query=L"昨天下午 验收报告";x.caret=5;x.find(true);
    test(x.rangeLabel==L"昨天下午"&&clockParts(x.from).tm_hour==12&&clockParts(x.until).tm_hour==18,"local interval + keyword");
    act("literal");test(x.literal&&x.rangeLabel.empty(),"undo inferred time");
    act("textOnly");act("filter1");act("favoriteFilter");test(x.textOnly&&x.filter=="star0","intersect favorite screen and text");
    act("timeSearch");act("opt3");test(x.period==3&&x.from==x.pos-900000,"manual range");
    auto page=[&](int offset,bool more){
        receiveTest("{\"type\":\"hits\",\"id\":"+to_string(x.findId)+",\"rows\":[[0,"+s(offset)+",\"摘要\",0,[],\"完整命中行\",1,"+s(offset)+",\"notepad\"]],\"next\":"+(more?"[99,98]":"null")+"}");
    };
    page(600000,true);x.moreResults();test(x.appending,"request another page");
    page(300000,false);test(x.results.size()==2&&x.nextPage.empty(),"append verified rows");
    act("hit1");act("previewLine");test(x.previewing()&&x.fullLine==L"完整命中行","preview full line");
    act("esc");act("esc");
    test(x.selected==1&&x.caret==5&&x.filter=="star0"&&x.results.size()==2&&x.period==3,"restore cursor, filters and hit");
    act("esc");act("prefs");act("days");act("opt7");test(x.days==1095,"long history");act("gib");act("opt9");test(x.gib==512,"large capacity");act("esc");
    x.earlier=true;x.windowStart=a+300000;x.windowEnd=x.last+1;
    x.move(a);x.checkWindow();auto revision=x.windowId;
    test(x.waitingWindow&&x.thumbAt(0,a)==a,"off-window thumbnail key");
    receiveTest("{\"type\":\"timeline\",\"windowId\":"+to_string(revision+1)+"}");
    test(x.waitingWindow&&x.pos==a,"stale window ignored");
    receiveTest(timeline.substr(0,timeline.size()-1)+",\"windowId\":"+to_string(revision)+"}");
    test(!x.waitingWindow&&x.pos==a&&x.frameAt(0,a)==a,"recenter without jumping to end");
    {
        auto trial=x;
        constexpr int64_t dayMs=86400000;
        trial.first=a-60*dayMs;trial.last=a+60*dayMs;
        trial.earlier=trial.later=true;trial.windowStart=a-dayMs;trial.windowEnd=a+2*dayMs;
        using Day=Model::DayState;
        test(trial.calendarDay(a,a+dayMs)==Day::Recorded,"loaded day marked recorded");
        test(trial.calendarDay(a+dayMs,a+2*dayMs)==Day::Empty,"known empty interval disabled");
        test(trial.calendarDay(trial.first,trial.first+dayMs)==Day::Unknown&&
             trial.calendarDay(trial.last-dayMs,trial.last+1)==Day::Unknown,"both unloaded sides navigable");
        test(trial.calendarDay(trial.first-dayMs,trial.first)==Day::Empty&&
             trial.calendarDay(trial.last+1,trial.last+dayMs)==Day::Empty,"archive bounds respected");
        trial.act("when");trial.act("monthPrev");trial.act("date15");trial.act("jumpGo");
        trial.checkWindow();
        test(trial.waitingWindow&&trial.requestedAt==asLocal(2024,1,15,15,0,0),"cross-month jump requests just the target window");
    }
    auto askReply=[&](int64_t id,const string& body){
        receiveTest("{\"type\":\"ask\",\"id\":"+to_string(id)+","+body+"}");
    };
    auto payload=[&](){
        auto json="{"+x.chatPayload+"}";
        return OwnedMessage(view_parse(json.c_str()),view_drop);
    };
    auto loadEmpty=[&](){
        receiveTest("{\"type\":\"chatStore\",\"op\":\"load\",\"request\":"+to_string(x.chatLoad)+
            R"(,"cid":0,"turns":[]})");
    };
    act("ask/toggle");
    loadEmpty();
    {
        auto failed=x;
        OwnedMessage p(view_parse(R"({"type":"modelError","error":"配置暂不可用"})"),view_drop);
        failed.update(Json{p.get()});
        test(failed.needsModel()&&failed.providerReadFailed&&!failed.asking(),"profile read failure offers settings");
    }
    x.setDraft(L"你好");act("ask/send");
    askReply(x.chatId,R"("state":"setup")");
    test(!x.turn()&&x.needsModel()&&x.chatDraft==L"你好"&&!x.asking(),"setup keeps draft, never fakes a reply");
    act("cfg/open");test(x.sheet=="-","model editor only accessible from settings");
    act("ask/local");test(x.onSearch()&&x.query.empty(),"independent local search");
    x.query=L"local only";act("ask/toggle");
    test(x.chatEditing()&&x.chatDraft==L"你好"&&x.caret==2,"Ctrl+J restores private draft after Ctrl+K");
    act("ask/local");act("esc");
    test(x.chatEditing()&&x.chatDraft==L"你好"&&x.caret==2,"Escape restores draft and caret");
    act("prefs");act("cfg/open");
    test(x.sheet=="model","general settings opens provider");
    receiveTest(R"({"type":"modelConfig","enabled":false})");
    test(x.provider.confirmText&&!x.provider.directTextChosen,"old profile defaults to confirmation");
    act("cfg/enabled");x.provider.input[0]=L"https://example.invalid/v1";x.provider.input[2]=L"test";
    test(x.provider.enabled&&x.provider.confirmText,"enabling Ask does not consent");
    act("cfg/confirmText");
    test(x.provider.enabled&&!x.provider.confirmText&&x.provider.directTextChosen,"direct text leaves Ask enabled");
    test(x.provider.confirmationFields(true)==R"(,"confirmText":false,"directTextChosen":true)"&&
        x.provider.confirmationFields(false)==R"(,"confirmText":false)","only save forwards explicit choice");
    act("cfg/enabled");test(!x.provider.enabled&&!x.provider.confirmText,"Ask switch independent from confirmation");
    act("cfg/enabled");
    act("cfg/save");
    receiveTest(R"({"type":"modelSaved","base":"https://example.invalid/v1","model":"test","enabled":true,"tools":true,"confirmText":false})");
    act("esc");
    test(x.chatOpen&&!x.needsModel()&&x.chatDraft==L"你好"&&!x.turn(),"saving does not auto-send");
    {
        auto trial=x;trial.act("ask/attach");
        test(trial.chatPop=="attach"&&!trial.chatImage&&!trial.chatAttached&&!trial.asking(),"plus only opens chooser");
        trial.act("ask/image0");
        test(!trial.chatImage&&!trial.asking()&&trial.chatDraft==L"你好","text-only profiles cannot attach a frame");
        trial.act("view",1);trial.act("seek",a);trial.act("ask/attach");trial.act("ask/pin");
        trial.act("view",0);trial.act("seek",a+100000);trial.act("ask/send");
        test(trial.turn()&&!trial.turn()->image&&trial.turn()->scope==1&&trial.turn()->lane==1&&trial.turn()->at==a,
             "nearby text stays anchored to selected time and display");
        trial=x;trial.composition=L"ni";trial.act("ask/send");
        test(!trial.asking()&&trial.chatDraft==L"你好","IME composition cannot send partial text");
        trial=x;trial.act("ask/attach");trial.act("ask/dismiss");
        test(trial.chatEditing()&&!trial.chatAttached&&!trial.chatImage&&trial.chatDraft==L"你好","dismiss preserves draft");
    }
    {
        auto before=x;
        act("view",1);act("seek",a);act("ask/attach");act("ask/pin");
        act("ask/pinVision");
        test(x.chatNearbyText&&!x.canChangePinMode(),"text pin cannot enable a disabled capability");
        x.setDraft(L"能看清这个图案吗？");act("ask/send");
        auto cid=x.chatCid;
        test(x.turn()&&x.turn()->textOnly,"the original request is limited to nearby text");
        askReply(x.chatId,R"("state":"done","text":"还需要查看图案。")");
        act("prefs");act("cfg/open");
        receiveTest(R"({"type":"modelConfig","enabled":true,"model":"test","base":"https://example.invalid/v1","vision":false,"tools":true,"visual":"ask"})");
        act("cfg/vision");act("cfg/save");
        receiveTest(R"({"type":"modelSaved","enabled":true,"model":"test","base":"https://example.invalid/v1","vision":true,"tools":true,"visual":"ask"})");
        act("esc");act("view",0);act("seek",a+600000);
        x.setDraft(L"授权了，请再看看");
        test(x.canChangePinMode()&&x.chatNearbyText&&!x.asking(),"a saved profile never widens an existing text pin");
        {
            auto enabled=x;
            act("ask/send");
            test(x.turn()->textOnly&&!x.turn()->image,"the user's words cannot lift a text restriction");
            act("ask/pinVision");
            test(x.chatNearbyText,"a running question keeps its original restriction");
            x=enabled;
            receiveTest(R"({"type":"modelConfig","enabled":true,"model":"test","base":"https://example.invalid/v1","vision":true,"tools":true,"visual":"off"})");
            act("ask/pinVision");
            test(!x.canChangePinMode()&&x.chatNearbyText,"manual screenshot support alone does not enable viewing");
            x=enabled;
        }
        act("ask/pinVision");
        test(!x.chatNearbyText&&!x.chatImage&&x.chatAttached&&!x.asking()&&x.chatDraft==L"授权了，请再看看",
            "explicit mode switch neither attaches pixels nor sends the draft");
        act("ask/pinText");test(x.chatNearbyText&&x.imageLane==1&&x.imageAt==a,"restore the original text restriction in place");
        act("ask/pinVision");act("ask/send");
        auto data=payload();auto wire=Json{data.get()};
        test(wire["cid"].num()==cid&&wire["scope"].str()=="here"&&wire["lane"].num()==1&&
            wire["at"].num()==a&&!wire["textOnly"].boolean(true)&&!wire["image"].boolean(true)&&
            x.turn()->awaitingConsent&&x.chats[0].front().textOnly,
            "same screen, time and conversation despite a moved cursor, without bypassing consent");
        x=before;x.suspendAsk();act("ask/toggle");
        receiveTest(R"({"type":"modelConfig","enabled":true,"model":"test","base":"https://example.invalid/v1","vision":true,"tools":true,"visual":"always"})");
        receiveTest("{\"type\":\"chatStore\",\"op\":\"load\",\"request\":"+to_string(x.chatLoad)+
            ",\"cid\":"+to_string(cid)+",\"turns\":[{\"mid\":51,\"at\":"+s(0)+
            R"(,"scope":"here","lane":1,"textOnly":true,"q":"问题","text":"答复"}]})");
        test(x.canChangePinMode()&&x.chatNearbyText&&x.chatVisualPolicy=="always",
             "restoring a text pin preserves its restriction even with automatic vision");
        act("ask/pinVision");
        test(!x.chatNearbyText&&x.chatAttached&&x.imageAt==a&&x.imageLane==1&&x.chatCid==cid&&!x.asking(),
             "the restored pin can explicitly change modes without switching threads or moving the target");
        x=before;
    }
    {
        auto before=x;
        x.visionEnabled=true;act("view",1);act("seek",a+600000);
        act("ask/send");
        auto msg=payload();
        test(Json{msg.get()}["cursorLane"].num()==1&&Json{msg.get()}["at"].num()==a+600000,"bind playback cursor at submit");
        askReply(x.chatId,R"("state":"confirm","visualToken":12,"text":"test","canRemember":true)");
        test(x.turn()->visualToken==12&&!x.turn()->canRemember,"image and text permissions distinct");
        act("ask/allow");act("ask/remember");
        test(x.chatState=="confirm"&&x.turn()->visualToken==12,"text cannot approve historical images");
        auto pending=x;
        act("ask/skipVision");
        test(x.chatState=="working"&&!x.turn()->visualToken,"continue text-only");
        x=pending;act("ask/see");test(x.chatState=="working"&&!x.turn()->visualToken,"resume in place");
        askReply(x.chatId,"\"state\":\"done\",\"text\":\"ok\",\"searched\":true,\"views\":[{\"lane\":1,\"at\":"+s(100000)+",\"bounds\":[100,200,7000,8000],\"crop\":true},{\"lane\":1,\"at\":"+s(100000)+",\"bounds\":[100,0,20000,500]}]");
        test(x.turn()->views.size()==1&&x.pos==a+600000,"keep validated receipt without implicit navigation");
        act("ask/seen/0");test(x.lane==1&&x.pos==a+100000&&x.pinned.size()==1,"view exact source with crop");
        x=pending;askReply(x.chatId,R"("state":"error","text":"expired")");
        test(!x.asking()&&!x.turn()->visualToken,"approval timeout cannot strand UI");
        x=before;
    }
    auto originalPos=x.pos;
    act("ask/send");
    askReply(x.chatId,"\"state\":\"done\",\"text\":\"嗨 [1]\",\"searched\":false,\"refs\":[{\"lane\":0,\"at\":"+s(100000)+"}]");
    test(x.turn()->done&&!x.turn()->searched&&x.turn()->refs.empty()&&x.turn()->answer==L"嗨 [1]"&&
        x.suggestions().empty()&&x.pos==originalPos,"plain conversation, no synthetic sources or follow-ups");
    {
        auto trial=x;trial.act("ask/retry");
        test(trial.asking()&&trial.turn()->q==L"你好"&&trial.chatId>x.chatId,"retry in unchanged visible scope");
        trial.setDraft(L"下一条");trial.act("ask/stop");
        test(trial.chatEditing()&&trial.chatDraft==L"下一条","stop keeps a newer draft");
        trial=x;trial.setDraft(L"正在编辑");trial.act("ask/retry");
        test(!trial.asking()&&trial.chatDraft==L"正在编辑"&&trial.chatId==x.chatId,"retry does not replace draft");
        for(int boundary=0;boundary<5;++boundary){
            trial=x;
            if(boundary==0)++trial.configRevision;
            if(boundary==1)trial.act("ask/setScope2");
            if(boundary==2)trial.turn()->lane=1;
            if(boundary==3){trial.turn()->scope=trial.chatScope=1;--trial.turn()->at;}
            if(boundary==4)trial.turn()->issued-=86400000;
            trial.act("ask/retry");
            test(!trial.asking()&&trial.chatId==x.chatId&&trial.chatDraft==L"你好"&&trial.turn()->done,
                "changed grant requires manual resend and preserves reply");
        }
    }
    x.setDraft(L"再说一次");act("ask/send");
    {
        auto data=payload();auto wire=Json{data.get()};
        test(wire["cid"].num()>0&&wire["mid"].num()==x.chatId&&wire["issued"].num()==x.chatId&&
             wire["cid"].num()==x.chatCid&&!wire["context"].ptr&&wire["q"].str()=="再说一次",
             "stable conversation key, no client reconstruction of prior messages");
    }
    askReply(x.chatId,R"("state":"done","text":"二","searched":false)");
    for(int i=3;i<=5;++i){
        x.setDraft(std::to_wstring(i));act("ask/send");
        if(i==5){
            auto data=payload();
            test(x.chats[x.chatIndex].size()==5&&!Json{data.get()}["context"].ptr,
                 "transcript spans more than three turns and stays local");
        }
        askReply(x.chatId,R"("state":"done","text":"回答","searched":false)");
    }
    {
        auto original=x;
        const auto& prior=original.chats[0];
        auto prefix="ask/at/"+to_string(prior[2].mid)+"/";
        act(prefix+"trace");
        test(x.chats[0][2].expanded&&!x.turn()->expanded,"an earlier disclosure is independent");
        act(prefix+"follow");
        test(x.chats[0][2].follow&&!x.turn()->follow,"follow operates on the clicked message");
        act(prefix+"edit");test(x.chatEdit==prior[2].mid&&x.chatDraft==L"3","edit selects the original question");
        act("ask/editCancel");test(!x.chatEdit&&x.chatDraft.empty()&&x.chats[0].size()==5,"cancel edit preserves transcript");
        act(prefix+"edit");x.setDraft(L"修改后的问题");act("ask/send");
        auto branch=payload();auto wire=Json{branch.get()};
        test(x.chatCid!=original.chatCid&&wire["parentCid"].num()==original.chatCid&&
             wire["parentMid"].num()==prior[1].mid&&wire["q"].str()=="修改后的问题"&&
             x.chats[0].size()==3&&!wire["context"].ptr,"edit creates a branch before the selected question");
        test(!wire["image"].boolean()&&x.turn()->views.empty(),"edited question does not inherit image grants");
        x=original;act(prefix+"retry");auto retry=payload();
        test(x.asking()&&Json{retry.get()}["parentMid"].num()==prior[1].mid&&x.turn()->q==L"3",
            "retry earlier answer branches without replaying future content");
        x=original;x.setDraft(L"下一问");act("ask/send");auto running=x.chatId;
        x.directTextEnabled=false;x.setDraft(L"补充一下");act("ask/steer");act("ask/queue");
        test(x.chatDraft==L"补充一下"&&x.chatId==running&&x.asking(),"additional input respects text consent and retains draft");
        x.directTextEnabled=true;act("ask/steer");
        test(x.chatPending.size()==1&&x.chatPending[0].mode=="steer"&&x.chatPending[0].q==L"补充一下",
             "submission is visible immediately");
        auto correction=to_string(x.chatPending.front().inputId);
        auto additions="\"supplements\":[{\"inputId\":"+correction+R"(,"q":"补充一下","mode":"steer"}])";
        askReply(running,"\"state\":\"working\",\"q\":\"下一问\",\"partial\":\"一段\",\"accepted\":["+correction+"],"+additions);
        test(x.chatPending.empty()&&x.chatDraft.empty()&&x.turn()->q==L"下一问"&&x.chatId==running&&
             x.turn()->supplements.size()==1&&x.turn()->supplements[0].q==L"补充一下",
             "accepted correction remains distinct before the first answer");
        x.setDraft(L"还有一点");act("ask/queue");
        test(x.asking()&&x.chatId==running&&x.chatDraft.empty()&&x.chatPending.size()==1&&x.chatPending[0].mode=="follow",
             "follow-up does not spawn a second foreground generation");
        auto followId=x.chatPending[0].inputId;
        {
            auto saved=x;
            x.setDraft(L"新草稿");x.composition=L"pi";x.caret=1;
            auto refused="{\"type\":\"askRejected\",\"id\":"+to_string(running)+",\"inputId\":"+to_string(followId)+"}";
            receiveTest(refused);receiveTest(refused);
            test(x.chatDraft==L"新草稿\n还有一点"&&x.chatPending.empty()&&x.caret==1&&x.composition==L"pi",
                "a rejection restores once without disrupting the active input method");
            x=saved;act("ask/stop");
            test(x.chatPending.empty()&&x.chatDraft==L"下一问\n补充一下\n还有一点","cancel recovers all unfinished questions");
            x=saved;
            x.setDraft(L"另一条");act("ask/queue");
            x.setDraft(L"另一条");act("ask/queue");
            auto repeated=x.chatPending.back().inputId;
            auto rejected="{\"type\":\"askRejected\",\"id\":"+to_string(running)+",\"inputId\":"+to_string(repeated)+",\"q\":\"另一条\"}";
            receiveTest(rejected);
            test(x.chatDraft==L"另一条"&&x.chatPending.size()==2&&x.chatPending.back().inputId!=repeated,"repeated identical text distinguished by input id");
            askReply(running,R"("state":"error","text":"失败")");
            test(x.chatPending.empty()&&x.chatDraft==L"另一条\n还有一点\n另一条","late rejection after error cannot consume the draft");
            x=saved;
        }
        auto next="\"mid\":"+to_string(followId)+",\"q\":\"还有一点\",\"mode\":\"follow\",\"priorTurns\":[{\"mid\":"+
            to_string(running)+",\"q\":\"下一问\",\"text\":\"第一份答复\","+additions+"}],\"accepted\":["+correction+","+to_string(followId)+"]";
        x.chatTail=false;x.chatScroll=10;
        askReply(running,next+R"(,"state":"working","partial":"新内容")");
        test(x.turn()->mid==followId&&x.turn()->answer==L"新内容"&&x.chatPending.empty()&&x.chatTurn(running)&&
            x.chatTurn(running)->answer==L"第一份答复"&&x.chatTurn(running)->supplements.size()==1,
            "follow-up has its own question and leaves finished reply intact");
        askReply(running,"\"mid\":"+to_string(running)+R"(,"state":"working","partial":"迟到")");
        test(x.turn()->answer==L"新内容"&&!x.chatTail&&x.chatScroll==10,"late subturn delta does not clobber answer or scroll");
        act("ask/toggle");test(!x.chatOpen&&x.asking(),"hiding the panel leaves the response running");
        askReply(running,next+R"(,"state":"done","text":"答复","contextUsed":1024,"contextMax":8192,"compacted":true,"proposal":"优先简短回答")");
        act("ask/toggle");
        test(x.chats[0].size()==7&&x.turn()->answer==L"答复"&&x.turn()->budget==8192&&x.turn()->used==1024&&x.turn()->compacted,
             "closed panel receives completion and context accounting");
        {
            auto saved=x;
            auto priorId=x.turn()->mid;
            test(x.chatMeter()==x.turn()&&x.turn()->contextTurns<0&&x.turn()->usageLabel()==L"≈12.5%",
                "legacy usage has no fabricated history count or provider attribution");
            x.setDraft(L"再看一下");act("ask/send");
            test(x.chatMeter()==x.chatTurn(priorId)&&x.chatMeter()!=x.turn(),"pending request distinguishes previous usage");
            askReply(x.chatId,R"("state":"working","contextUsed":3120,"contextMax":262144,"contextTurns":7,"contextReported":false)");
            test(x.chatMeter()==x.turn()&&x.turn()->contextTurns==7&&x.turn()->usageLabel()==L"≈1.2%",
                "large context estimate has decimal precision and confirmed transcript count");
            askReply(x.chatId,R"("state":"working","contextUsed":0,"contextMax":262144,"activity":["检查历史"])");
            askReply(x.chatId,R"("state":"working","cid":131,"contextUsed":400,"contextMax":262144,"contextTurns":0)");
            test(x.turn()->used==3120&&x.turn()->contextTurns==7,"empty activity and foreign thread updates cannot clear usage");
            askReply(x.chatId,R"("state":"confirm","visualToken":27,"contextUsed":65536,"contextMax":262144,"contextTurns":7,"contextReported":true)");
            test(x.chatMeter()==x.turn()&&x.turn()->usageLabel()==L"25%","vision confirmation retains last measured usage");
            act("ask/see");
            askReply(x.chatId,R"("state":"error","text":"暂不可用")");
            test(x.turn()->used==65536&&x.turn()->contextTurns==7&&x.turn()->contextReported,
                "failed request keeps its own receipt instead of switching to an earlier turn");
            x=saved;x.setDraft(L"按新范围继续");act("ask/send");
            askReply(x.chatId,R"("state":"done","contextTurns":1,"contextQuestions":6,"contextUsed":10,"contextMax":262144,"contextNotice":"仅保留提问","text":"答复")");
            test(x.turn()->contextNotice==L"仅保留提问"&&x.turn()->contextQuestions==6&&x.turn()->usageLabel()==L"<0.1%",
                "restricted history distinguishes questions from answers and never rounds positive usage to zero");
            act("ask/edit");
            test(x.chatMeter()==x.chatTurn(priorId),"branch meter excludes replaced and future messages");
            act("ask/editCancel");act("ask/new");
            test(!x.chatMeter()&&!x.turn(),"new conversation does not reuse the last receipt");
            x=saved;
        }
        act("ask/at/"+to_string(running)+"/edit");
        test(x.chatDraft==L"下一问\n补充一下","editing the earlier turn includes all corrections, not the follow-up");
        act("ask/editCancel");
        act("ask/saveProposal");test(!x.turn()->proposal.empty(),"no preference write before explicit review");
        act("ask/proposal");act("ask/dismiss");test(!x.turn()->proposal.empty(),"dismiss does not accept proposal");
        act("ask/proposal");act("ask/saveProposal");test(x.turn()->proposal.empty(),"reviewed preference consumed once");
        x=original;
    }
    act("ask/setScope2");x.setDraft(L"这周呢？");act("ask/send");
    test(Json{payload().get()}["scope"].str()=="week"&&!Json{payload().get()}["context"].ptr,"time scope sent to host");
    askReply(x.chatId,R"("state":"done","text":"没有结果","searched":true,"searches":2)");
    test(x.turn()->searched&&x.turn()->searches==2&&x.turn()->refs.empty()&&x.pos==originalPos,"real search without matching rows");
    act("prefs");act("cfg/open");
    receiveTest(R"({"type":"modelConfig","base":"https://example.invalid/v1","model":"test","enabled":true,"tools":true,"confirmText":false})");
    test(!x.provider.confirmText&&!x.provider.directTextChosen&&
        x.provider.confirmationFields(true)==R"(,"confirmText":false)","readback does not re-grant trust");
    act("cfg/confirmText");test(x.provider.enabled&&x.provider.confirmText&&!x.provider.directTextChosen,"restore confirmation without disabling Ask");
    act("cfg/save");
    receiveTest(R"({"type":"modelSaved","base":"https://example.invalid/v1","model":"test","enabled":true,"tools":true})");
    act("esc");x.setDraft(L"继续");act("ask/send");
    test(!Json{payload().get()}["context"].ptr,"no UI-side replay after revision");
    act("ask/stop");x.forgetAsk();act("ask/toggle");loadEmpty();
    act("ask/suggest0");test(!x.turn()&&!x.chatDraft.empty(),"examples never auto-submit");
    x.setDraft(L"帮我找到「文档」");act("ask/send");
    auto first=x.chatId;
    test(x.turn()&&x.turn()->awaitingConsent,"early hide can recover an as-yet-unapproved question");
    askReply(first,R"("state":"confirm","text":"仅在确认后发送","canRemember":true)");
    test(x.chatState=="confirm"&&!x.chatEditing()&&x.turn()->canRemember,"per-turn consent with optional remember");
    {
        auto command=[&](bool remember){
            auto data=approvedAsk(x.chatPayload,remember);
            return OwnedMessage(view_parse(data.c_str()),view_drop);
        };
        auto once=command(false),persistent=command(true);
        test(Json{once.get()}["consent"].boolean()&&!Json{once.get()}["rememberText"].ptr,"one-shot never persists");
        test(Json{persistent.get()}["consent"].boolean()&&Json{persistent.get()}["rememberText"].boolean()&&
            Json{persistent.get()}["id"].num()==first,"remember choice applies to matching question");
        auto trial=x;trial.act("ask/remember");
        test(trial.chatState=="working"&&!trial.turn()->canRemember&&!trial.turn()->awaitingConsent,"approve direct text only once");
        trial=x;trial.act("esc");
        test(trial.chatOpen&&trial.chatEditing()&&trial.chatDraft==L"帮我找到「文档」","escape keeps draft and conversation");
    }
    act("ask/stop");test(x.chatOpen&&x.chatEditing()&&!x.turn()&&x.chatDraft==L"帮我找到「文档」","cancel restores draft");
    act("ask/send");askReply(first,R"("state":"done","text":"过期结果")");
    test(x.asking()&&x.turn()->answer.empty(),"stale answer ignored");
    askReply(x.chatId,"\"state\":\"done\",\"text\":\"找到两个时刻\",\"searched\":true,\"searches\":1,\"refs\":[{\"lane\":0,\"at\":"+s(100000)+"},{\"lane\":2,\"at\":"+s(0)+"},{\"lane\":1,\"at\":"+s(600000)+"}]");
    test(x.turn()->refs.size()==2&&x.pos==originalPos&&x.turn()->answer==L"找到两个时刻","valid sources without implicit seek or injected citations");
    {
        auto original=x;
        auto submit=[&](){
            x.setDraft(L"把刚才的画面调出来");act("ask/send");
            auto data=payload();
            test(Json{data.get()}["cid"].num()==original.chatCid&&x.chats[x.chatIndex].front().refs.size()==2&&
                !Json{data.get()}["context"].ptr,"follow-up references local session without resending client OCR");
        };
        submit();x.chatScroll=74;x.turn()->expanded=true;x.chatTail=false;
        askReply(x.chatId,R"("state":"working","text":"正在回答","partial":"一段","activity":["查找历史"])");
        askReply(x.chatId,R"("state":"working","text":"正在回答","partial":"一段文字","activity":["查找历史"])");
        test(x.chatScroll==74&&x.turn()->expanded&&x.turn()->answer==L"一段文字"&&x.turn()->activity.size()==1,
             "stream does not duplicate or steal scroll");
        const auto done="\"state\":\"done\",\"text\":\"定位请求\",\"searched\":true,\"reveal\":1,"
            "\"refs\":[{\"lane\":2,\"at\":"+s(0)+"},{\"lane\":1,\"at\":"+s(600000)+"}],"
            "\"anchors\":[{\"offset\":1,\"ref\":0},{\"offset\":4,\"ref\":1},{\"offset\":500,\"ref\":1}]";
        askReply(x.chatId,done);
        test(x.turn()->anchors.size()==1&&x.turn()->anchors.front().second==0&&x.turn()->answer==L"定位请求",
             "invalid citations cannot shift a valid source or duplicate text");
        test(x.pos==a+600000&&x.lane==1&&x.turn()->reveal==0,"verified reveal seeks on the requested monitor");
        x=original;submit();x.move(a+51000);
        askReply(x.chatId,done);
        test(x.pos==a+51000&&x.turn()->reveal==0,"manual seek outranks pending reveal");
        x=original;submit();act("ask/stop");askReply(x.chatId-1,done);
        test(x.pos==originalPos,"cancelled request cannot navigate");
        x=original;
    }
    act("ask/ref0");test(x.pos==a+100000,"explicit citation selection seeks");
    act("ask/ref1");test(x.lane==1&&x.pos==a+600000,"cross-display citation");
    act("ask/follow");test(x.turn()->follow,"follow the selected answer");
    act("ask/new");act("ask/tasks");
    receiveTest("{\"type\":\"chatStore\",\"op\":\"list\",\"request\":"+to_string(x.chatList)+
        R"(,"threads":[{"cid":80,"mid":81,"title":"文档","follow":true}]})");
    act("ask/task/0");
    receiveTest("{\"type\":\"chatStore\",\"op\":\"load\",\"request\":"+to_string(x.chatLoad)+
        R"(,"cid":80,"turns":[{"mid":81,"q":"文档","text":"一条","follow":true}]})");
    test(x.turn()&&x.turn()->follow&&x.chatCid==80,"reopen followed answer");
    {
        const auto store=[&](const string& op,int64_t key,const string& fields){
            receiveTest("{\"type\":\"chatStore\",\"op\":"+quote(op)+",\"request\":"+to_string(key)+","+fields+"}");
        };
        x.setDraft(L"还没发");x.suspendAsk();test(!x.chatOpen&&!x.turn()&&x.chatDraft.empty(),"suspend releases transcript and draft");
        act("ask/toggle");auto ticket=x.chatLoad;
        store("load",ticket-1,R"("cid":600,"draft":"过时")");
        test(x.chatDraft.empty()&&x.chatLoad==ticket,"ignore late restoration from a previous page");
        {
            auto saved=x;
            x.setDraft(L"接着问");act("ask/toggle");
            test(!x.chatOpen&&x.restoringChat()&&!x.chatCid&&x.chatLoadedDraft.empty()&&x.chatDraft==L"接着问",
                "collapsing a pane during restore cannot create a new thread");
            store("load",ticket,R"("cid":80,"draft":"旧草稿","turns":[{"mid":89,"q":"前文","text":"答复"}])");
            test(x.chatCid==80&&x.chatDraft==L"旧草稿\n接着问"&&x.chatLoadedDraft==x.chatDraft,
                "a collapsed pane saves both draft parts to the restored thread");
            act("ask/toggle");act("ask/send");
            test(x.asking()&&Json{payload().get()}["cid"].num()==80&&x.chats[0].size()==2,
                "reopening a collapsed pane continues the loaded dialogue");
            x=saved;
            x.setDraft(L"再问");act("ask/history");auto search=x.chatList;
            x.chatFind=L"查找历史";x.composition=L"wen";x.caret=3;
            store("load",ticket,R"("cid":80,"draft":"旧草稿","turns":[{"mid":89,"q":"前文","text":"答复"}])");
            test(x.chatFinding()&&x.chatList==search&&x.editBuffer()==L"查找历史"&&x.composition==L"wen"&&
                x.caret==3&&x.chatDraft==L"旧草稿\n再问","restore leaves the history editor and IME in their own buffer");
            act("ask/dismiss");
            test(x.chatEditing()&&x.composition.empty()&&x.caret==x.chatDraft.size()&&!x.asking(),
                "history composition cannot become a question");
            x=saved;
            x.setDraft(L"问题");act("ask/history");x.composition=L"zi";x.caret=1;
            store("load",ticket,R"("cid":80,"active":{"cid":80,"state":"confirm","id":81,"visualToken":44,"q":"上一问"})");
            test(x.chatState=="confirm"&&!x.chatFinding()&&!x.chatList&&x.composition.empty()&&x.chatDraft==L"问题",
                "a restored vision prompt closes history without carrying its unfinished IME text");
            x=saved;
            x.setDraft(L"保留在原对话");act("ask/history");
            store("list",x.chatList,R"("threads":[{"cid":90,"title":"另一段对话"}])");
            act("ask/history/0");auto selected=x.chatLoad;
            store("load",ticket,R"("cid":80,"draft":"上一段草稿")");
            test(x.restoringChat()&&x.chatLoad==selected&&x.chatDraft.empty()&&x.chatRestoreRequest==selected,
                "choosing another thread detaches the unresolved draft from the new load");
            store("load",selected,R"("cid":90,"draft":"当前草稿")");
            test(x.chatCid==90&&x.chatDraft==L"当前草稿","late drafts do not follow the user into another dialogue");
            x=saved;
            x.setDraft(L"等一下");act("ask/send");
            test(x.restoringChat()&&x.chatLoad==ticket&&!x.chatCid&&!x.asking()&&x.chatDraft==L"等一下",
                "Enter during restore never opens an empty conversation");
            store("load",ticket,R"("cid":80,"error":"失败")");
            act("ask/send");
            test(x.restoringChat()&&!x.asking()&&x.chatDraft==L"等一下","failed restore never sends without history");
            act("ask/reload");x.composition=L"ne";x.caret=1;
            test(x.chatLoadCid==80&&x.chatRestoreRequest==x.chatLoad&&ticket!=x.chatLoad,
                "retry uses a fresh ticket for the same resolved conversation");
            store("load",x.chatLoad,R"("cid":80,"turns":[{"mid":89,"q":"原问题","text":"原答复",
                "contextTurns":4,"contextQuestions":1,"contextNotice":"授权已收窄","contextReported":true,"contextUsed":128,"contextMax":8192}])");
            test(x.chatMeter()&&x.chatMeter()->contextTurns==4&&x.chatMeter()->contextQuestions==1&&
                x.chatMeter()->contextNotice==L"授权已收窄"&&x.chatMeter()->contextReported&&x.chatDraft==L"等一下"&&
                x.composition==L"ne"&&x.caret==1,"restoration keeps the receipt and in-progress IME");
            x.composition.clear();act("ask/send");
            test(x.asking()&&Json{payload().get()}["cid"].num()==80&&x.chats[0].size()==2,
                "retried load continues the selected conversation");
            x=saved;
        }
        store("load",ticket,R"("cid":80,"draft":"还没发","turns":[{"mid":89,"q":"第一步","text":"你好","activity":["接收输入"]}],"more":true)");
        test(x.turn()&&x.turn()->mid==89&&x.chatDraft==L"还没发"&&x.turn()->activity.size()==1,
             "reopen restores draft and transcript without sending");
        x.chatScroll=17;x.chatTail=false;x.chatFetch(80,0,-1);
        store("load",x.chatLoad,R"("cid":80,"before":89,"turns":[{"mid":87,"q":"一","text":"二"},{"mid":88,"q":"三","text":"四"},{"mid":89,"q":"重复"}])");
        test(x.chats[0].size()==3&&x.turn()->mid==89&&x.chatScroll==417&&x.chatDraft==L"还没发",
             "older page prepends without duplicates, preserving the reading anchor and draft");
        act("ask/history");test(x.chatFinding()&&x.editBuffer().empty(),"history has an independent IME buffer");
        auto firstTicket=x.chatList;
        x.editBuffer()=L"工作";x.chatBrowse();
        store("list",firstTicket,R"("threads":[{"cid":2,"title":"过时"}])");
        test(x.chatTitles.empty(),"older search cannot replace current results");
        store("list",x.chatList,R"("threads":[],"more":true,"before":33,"resume":23)");
        act("ask/more");test(x.chatList>0,"continue a sparse local search across an empty page");
        store("list",x.chatList,R"("threads":[{"cid":9,"mid":23,"title":"工作日志"}])");
        act("ask/remove/0");test(x.chatRemove==9&&x.chatTitles.size()==1,"deletion requires confirmation");
        act("ask/dismiss");test(x.chatDraft==L"还没发"&&x.caret==x.chatDraft.size(),"dismiss search restores composer");
        act("ask/history");store("list",x.chatList,R"("threads":[{"cid":80,"title":"第一步"}])");
        act("ask/clear");test(x.chatRemove==-1&&x.turn(),"clear all also requires confirmation");
        act("ask/clear");store("clear",0,R"("cid":0)");
        test(!x.turn()&&x.chatDraft.empty()&&x.chatTitles.empty(),"confirmed clear invalidates in-memory content");
        x.suspendAsk();act("ask/toggle");
        store("load",x.chatLoad,"\"cid\":99,\"turns\":[{\"mid\":98,\"scope\":\"here\",\"at\":"+to_string(x.first)+
            ",\"lane\":0,\"q\":\"旧\",\"text\":\"已完成\"}],\"active\":{\"scope\":\"here\",\"lane\":1,\"textOnly\":true,\"at\":"+to_string(x.last)+
            R"(,"state":"working","id":100,"q":"待续","partial":"正在处理"})");
        test(x.chatAttached&&x.imageLane==1&&x.imageAt==x.last&&x.chatNearbyText&&!x.chatImage,"active screen and text grant override prior session pin");
        test(x.asking()&&x.turn()&&x.turn()->answer==L"正在处理","reattach an in-flight turn after reopening");
        askReply(100,R"("state":"done","text":"已完成")");
        test(x.turn()->done&&x.turn()->answer==L"已完成","resume accepts completion without duplicates");
        {
            auto saved=x;
            x.suspendAsk();act("ask/toggle");
            store("load",x.chatLoad,R"("cid":99,"turns":[
                {"mid":100,"q":"最初","text":"第一次答复","supplements":[{"inputId":101,"mode":"steer","q":"补充"}]},
                {"mid":104,"q":"临时纠正","text":"第二次答复","mode":"steer"}],
                "active":{"state":"working","id":100,"mid":102,"q":"排在后面的追问","mode":"follow",
                "priorTurns":[{"mid":100,"q":"最初","text":"第一次答复"},{"mid":104,"q":"临时纠正","text":"第二次答复"}],
                "accepted":[101,102,104],"pending":[{"inputId":103,"q":"待答","mode":"follow"}],"partial":"第三次"})");
            test(x.asking()&&x.chatId==100&&x.turn()->mid==102&&x.turn()->mode=="follow"&&x.chats[0].size()==3&&
                 x.chatTurn(100)->supplements.size()==1&&x.chatTurn(104)->answer==L"第二次答复"&&
                 x.chatPending.size()==1&&x.chatPending.front().inputId==103,
                 "reopen during a follow-up deduplicates committed earlier turns, preserves queue and execution order");
            askReply(100,R"("mid":103,"mode":"follow","q":"待答","text":"第四次答复","state":"done","accepted":[101,104,102,103],
                  "priorTurns":[{"mid":102,"q":"排在后面的追问","text":"第三次答复","mode":"follow"}])");
            test(!x.asking()&&x.chatPending.empty()&&x.chatDraft.empty()&&x.chats[0].size()==4&&
                 x.turn()->answer==L"第四次答复"&&x.chatTurn(102)->answer==L"第三次答复",
                 "completion can advance and close the final subturn in a single event");
            x.suspendAsk();act("ask/toggle");
            store("load",x.chatLoad,R"("cid":99,"turns":[{"mid":104,"q":"先处理","text":"先答","mode":"steer"},
                {"mid":102,"q":"后处理","text":"后答","mode":"follow"},{"mid":103,"q":"待答","text":"第四次答复","mode":"follow"}])");
            test(x.chats[0].size()==3&&x.chats[0][1].mid==102&&x.chats[0][1].mode=="follow"&&x.turn()->mid==103,
                 "history order follows persisted sequence even when IDs are not monotonic");
            x.chatFetch(99,0,-1);
            store("load",x.chatLoad,R"("cid":99,"before":104,"turns":[{"mid":105,"q":"早些时候","text":"答复"},{"mid":104,"q":"重叠","text":"重叠"}])");
            test(x.chats[0].size()==4&&x.chats[0].front().mid==105&&x.chatTurn(104)->q==L"先处理",
                 "older pagination keeps nonmonotonic IDs and skips overlapping replies");
            x=saved;
        }
        for(int i=0;i<66;++i){
            x.setDraft(L"连续问答");act("ask/send");askReply(x.chatId,R"("state":"done","text":"已答复")");
        }
        test(x.chats[0].size()==64&&x.chatMore,"live transcript remains bounded and older messages are pageable");
        auto before=x.chats[0].front().mid;
        x.chatFetch(x.chatCid,0,-1);
        store("load",x.chatLoad,"\"cid\":99,\"before\":"+to_string(before)+R"(,"turns":[{"mid":100,"q":"最早","text":"第一条"}])");
        test(x.chats[0].front().mid==100&&x.chatNewer&&x.chats[0].size()==64,"reverse paging evicts only the opposite edge");
        auto after=x.turn()->mid;x.chatFetch(x.chatCid,0,1);
        store("load",x.chatLoad,"\"cid\":99,\"after\":"+to_string(after)+",\"turns\":[{\"mid\":"+to_string(after+1)+",\"q\":\"末尾\",\"text\":\"最后\"}]");
        test(x.chatMore&&!x.chatNewer&&x.turn()->answer==L"最后"&&x.chats[0].size()==64,"forward paging rejoins newest answer");
    }
    x.forgetAsk();test(x.chats.empty()&&x.chatDraft.empty(),"clear private session");
    act("prefs");act("cfg/open");
    test(x.sheet=="model"&&!x.provider.loaded,"settings to provider");
    receiveTest(R"({"type":"modelConfig","base":"https://example.invalid/v1","model":"offline-sample","key":"must-not-hydrate","hasKey":true,"enabled":true,"vision":true,"context":262144,"output":65536,"effort":"high"})");
    {
        auto edit=x;edit.act("cfg/soul");
        test(edit.provider.soulPage&&edit.editingProvider()&&edit.provider.field==5,"soul editor focus");
        edit.editBuffer()=L"请先给结论\n再给依据";edit.providerChanged();edit.act("cfg/soulDone");
        test(edit.provider.soulEdited&&!edit.provider.soulPage&&edit.provider.input[5].size()>0,"apply style locally");
        edit.act("cfg/soul");edit.act("cfg/soulReset");edit.act("esc");
        test(!edit.provider.input[5].empty()&&edit.sheet=="model","discard style reset");
        edit.providerFocus(2);edit.providerChanged();
        test(edit.provider.input[5].empty()&&!edit.provider.soulEdited,"never retarget previous style");
    }
    test(x.provider.input[1].empty()&&x.provider.hasKey&&x.provider.effort==4,"never hydrate stored key");
    for(auto key:{"cfg/tools","cfg/vision","cfg/remove"}){
        auto trial=x;trial.act("cfg/confirmText");trial.act(key);
        test(trial.provider.confirmText&&!trial.provider.directTextChosen,"capability or key removal resets trust");
    }
    act("cfg/confirmText");
    act("cfg/field1");x.provider.input[1]=L"temporary";x.providerChanged();act("cfg/eye");
    test(x.provider.showKey,"reveal new key");
    test(x.provider.confirmText&&!x.provider.directTextChosen,"key rotation resets trust");
    act("cfg/confirmText");
    act("cfg/field0");x.provider.input[0]=L"https://other.invalid/v1";x.providerChanged();
    test(x.provider.input[1].empty()&&x.provider.clearKey&&!x.provider.hasKey&&!x.provider.showKey,"credential isolated by destination");
    test(x.provider.confirmText&&!x.provider.directTextChosen,"address change resets trust");
    act("cfg/confirmText");
    act("cfg/list");auto staleId=x.providerId;act("cfg/field2");x.provider.input[2]=L"new";x.providerChanged();
    test(x.provider.confirmText&&!x.provider.directTextChosen,"typed model resets trust");
    receiveTest("{\"type\":\"modelResult\",\"id\":"+to_string(staleId)+",\"ok\":true,\"models\":[\"obsolete\"]}");
    test(x.provider.models.empty(),"ignore stale provider response");
    act("cfg/confirmText");act("cfg/list");
    receiveTest("{\"type\":\"modelResult\",\"id\":"+to_string(x.providerId)+",\"ok\":true,\"models\":[\"model-a\",\"model-b\"]}");
    act("cfg/choice1");test(x.provider.input[2]==L"model-b","choose fetched model");
    test(x.provider.confirmText&&!x.provider.directTextChosen,"fetched model resets trust");
    act("cfg/size0");act("cfg/size7");act("cfg/save");
    test(x.provider.error&&!x.provider.saving,"reject oversized output");
    act("cfg/size3");act("cfg/thinking");act("cfg/effort");act("cfg/choice5");
    test(x.provider.thinking&&x.provider.effort==5&&x.provider.limit(3)==262144,"advanced options");
    act("cfg/test");
    receiveTest("{\"type\":\"modelResult\",\"id\":"+to_string(x.providerId)+",\"ok\":true,\"message\":\"OK\"}");
    test(x.provider.status==L"OK"&&!x.provider.error,"test model");
    act("cfg/save");test(x.provider.saving,"save in flight");
    receiveTest(R"({"type":"modelSaved","model":"model-b","enabled":true,"vision":true})");
    test(x.sheet=="settings"&&x.visionEnabled&&x.configuredModel==L"model-b","save without returning a key");
    act("esc");act("ask/toggle");loadEmpty();act("view",2);act("ask/image");
    test(!x.chatImage,"reject ambiguous image lane");
    {
        auto trial=x;trial.act("seek",a+260000);trial.act("ask/attach");trial.act("ask/image0");
        test(!trial.chatImage&&!trial.asking(),"missing frame cannot attach");
        trial.act("ask/attach");trial.act("ask/image1");
        test(trial.chatImage&&trial.imageLane==1&&trial.imageAt==a+260000&&!trial.asking(),"secondary attachment does not submit");
        trial.act("ask/scope");trial.act("ask/setScope3");
        test(trial.chatPop.empty()&&trial.chatImage&&trial.chatScope!=3,"scope cannot silently discard explicit attachment");
        trial.act("ask/detach");trial.setDraft(L"保留原文\n下一行");trial.act("ask/send");
        test(trial.turn()&&!trial.turn()->image&&trial.turn()->q==L"保留原文\n下一行","removed image excluded from multiline question");
        trial=x;trial.act("ask/image0");
        test(!trial.chatImage,"stale image choice ignored outside chooser");
    }
    act("view",0);act("seek",a);act("ask/image");act("seek",a+100000);
    x.setDraft(L"图片内容");act("ask/send");
    test(x.turn()->image&&x.turn()->lane==0&&x.turn()->at==a&&!x.chatImage,"one-shot pinned frame");
    askReply(x.chatId,R"("state":"confirm","text":"附图","canRemember":true)");
    act("ask/remember");test(x.chatState=="confirm"&&!x.turn()->canRemember,"even a malformed response cannot grant persistent image consent");
    act("ask/allow");test(x.chatState=="working","image can only be sent once");
    askReply(x.chatId,R"("state":"done","text":"图片内容","image":true,"searched":false)");
    test(x.turn()->image&&!x.turn()->searched,"image-only conversation");
    act("ask/retry");
    test(!x.asking()&&!x.chatImage&&x.chatDraft==L"图片内容","image retry returns only the question to the composer");
    act("ask/send");
    test(x.turn()&&!x.turn()->image,"retry must not reattach private evidence");
    x.forgetAsk();
    receiveTest(R"({"type":"timeline","times":[[],[]],"runs":[],"stars":[],"paused":true})");
    test(!x.haveFrames()&&x.gap(0,x.pos)==L"已暂停记录","empty paused history");
    act("play");test(!x.playing&&x.shortHistory(),"disable empty playback");
    x.sheet="welcome";act("mode2");test(x.wgc,"choose compatibility");
    act("prefs");test(x.sheet=="welcome","welcome isolation");
    act("mode3");test(!x.wgc,"choose DDA");
    test(checks>=81,"interaction coverage");
    std::fprintf(stderr,"Native controls: %d state checks passed\n",checks);
}
#endif
