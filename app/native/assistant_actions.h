#pragma once
vector<wstring> Model::suggestions(){
    vector<wstring> items;
    if(auto t=turn();t&&!t->refs.empty()){
        auto& ref=t->refs.front();
        if(!ref.app.empty())items.push_back(L"查找「"+wide(ref.app)+L"」");
        items.push_back(t->keyword.empty()?L"查找「报错」":L"查找「"+t->keyword.substr(0,12)+L"」");
    }else{
        items={L"帮我找一下刚才看到的「报错」",L"我在哪看到过「会议」？"};
        if(!apps.empty())items.push_back(L"我在「"+wide(apps.front())+L"」看过什么？");
        items.push_back(L"找一下今天的「待办」");
    }
    return items;
}
void Model::cancelAsk(){
    if(!asking())return;
    if(auto t=turn())setDraft(t->q);
    send(modelCommand("cancelAsk","\"id\":"+std::to_string(chatId)));
    ++chatId;chatState.clear();chatPayload.clear();
    if(turn())chats[chatIndex].pop_back();
}
void Model::forgetAsk(){
    cancelAsk();chats.clear();chatCursor=chatIndex=-1;chatOpen=false;chatImage=chatAttached=false;provider.eraseKey();
    setDraft({});chatPop.clear();chatState.clear();chatPayload.clear();
}
void Model::sendAsk(bool retry){
    if(asking())return;
    AskTurn entry;
    if(retry&&turn()){
        entry.q=turn()->q;entry.scope=turn()->scope;entry.at=turn()->at;entry.lane=turn()->lane;
        // A retry is a new request. Never reuse an old attachment
        // (especially across an endpoint change) without a new selection.
        if(chatImage&&visionEnabled){
            entry.image=true;entry.lane=imageLane;entry.at=imageAt;entry.scope=1;
        }
        if(chatCursor<0)chats[chatIndex].pop_back();
    }else{
        auto a=chatDraft.find_first_not_of(L" \r\n\t");
        if(a==wstring::npos)return;
        entry.q=chatDraft.substr(a,chatDraft.find_last_not_of(L" \r\n\t")-a+1);
        entry.scope=chatScope;entry.at=pos;entry.lane=chatAttached?lane:2;
        if(chatImage&&visionEnabled){
            entry.image=true;entry.lane=imageLane;entry.at=imageAt;entry.scope=1;
        }
    }
    chatCursor=-1;
    if(chatIndex<0){
        if(chats.size()==10)chats.erase(chats.begin());
        chatIndex=int(chats.size());chats.emplace_back();
    }
    auto& session=chats[chatIndex];
    if(session.size()==12)session.erase(session.begin());
    string context;
    for(size_t i=session.size()>3?session.size()-3:0;i<session.size();++i){
        auto& t=session[i];if(!t.done)continue;
        if(!context.empty())context+=',';
        context+="{\"q\":"+quote(utf(t.q))+"}";
    }
    chatPayload="\"id\":"+std::to_string(++chatId)+",\"q\":"+quote(utf(entry.q))+
        ",\"scope\":"+quote(scopes[entry.scope])+",\"at\":"+std::to_string(entry.at)+
        ",\"image\":"+(entry.image?"true":"false")+",\"lane\":"+std::to_string(entry.lane)+",\"context\":["+context+"]";
    session.push_back(std::move(entry));chatImage=false;setDraft({});chatTrace=false;chatPop.clear();
    chatState="working";chatScroll=0;playing=gliding=false;
    send(modelCommand("ask",chatPayload+",\"consent\":false"));
}
void Model::readAsk(const Json& j){
    auto t=turn();
    if(!t||j["id"].num(-1)!=chatId||chatState!="working")return;
    auto state=j["state"].str();
    if(state!="working"&&state!="confirm"&&state!="error"&&state!="done")return;
    chatState=state;t->answer=wide(j["text"].str());t->provider=wide(j["model"].str());
    if(state=="working"||state=="confirm"){chatScroll=0;chatPop.clear();repaint();return;}
    chatPayload.clear();
    t->done=state=="done";
    t->keyword=wide(j["keyword"].str());
    for(auto r:j["refs"].list()){
        int m=int(r["lane"].num(-1));int64_t at=r["at"].num(-1);
        if(m<0||m>1||at<first||at>last||t->refs.size()>=8)continue;
        Result ref{m,at,wide(r["text"].str()),m};
        ref.app=r["app"].str();
        resolveThumb(m,at,r["start"].num(-1));
        for(auto u:r["marks"].list()){
            if(u.size()!=5||u[0].num(-1)!=m||ref.marks.size()>=32)continue;
            auto x=u[1].num(-1),y=u[2].num(-1),a=u[3].num(-1),b=u[4].num(-1);
            if(x<0||y<0||a>10000||b>10000||a<=x||b<=y)continue;
            ref.marks.push_back({m,thumbAt(m,at),x/10000.f,y/10000.f,a/10000.f,b/10000.f});
        }
        t->refs.push_back(std::move(ref));
    }
    for(size_t n=0;n<t->refs.size();++n)t->answer+=L" ["+std::to_wstring(n+1)+L"]";
    chatScroll=0;
    if(t->done&&!t->refs.empty()&&chatOpen&&sheet=="-"&&!large&&!dragging&&!playing)askAction("ref0");
    repaint();
}
void Model::askAction(string op){
    if(op=="toggle"){
        if(onSearch()){
            if(chatOpen)return;
            setDraft(query);clearSearch();caret=chatDraft.size();sheet="-";
        }
        chatOpen=!chatOpen;chatPop.clear();large=playing=false;composition.clear();
        if(!chatOpen){cancelAsk();chatImage=false;}
        else {chatStart=ms();caret=chatDraft.size();if(!providerLoaded)loadProvider();}
        return;
    }
    if(!chatOpen)return;
    const auto previous=std::exchange(chatPop,string{});
    auto t=turn();
    if(op=="stop")cancelAsk();
    else if(op=="image"){
        if(!visionEnabled||asking())return;
        if(chatImage){chatImage=false;return;}
        if(lane==2){tell(L"请选择主屏或副屏再附图");return;}
        if(frameAt(lane,pos)<0){tell(L"此刻没有可附加的画面");return;}
        imageLane=lane;imageAt=pos;chatImage=true;playing=false;
    }else if(op.starts_with("here")||op.starts_with("ocr")){
        auto m=itemIndex(op,op.starts_with("here")?4:3);
        if(m<0||m>1)return;
        if(op.starts_with("ocr")){act("ocrtext",m);return;}
        lane=m;chatImage=false;chatAttached=true;chatScope=1;setDraft(L"这个画面里有什么？");
    }else if((op=="prev"||op=="next")&&t&&!asking()){
        auto latest=int(chats[chatIndex].size())-1;
        auto cursor=chatCursor<0?latest:chatCursor;
        chatCursor=std::clamp(cursor+(op=="prev"?-1:1),0,latest);
        if(chatCursor==latest)chatCursor=-1;
        chatScroll=0;chatTrace=false;
        if(!turn()->refs.empty())askAction("ref0");
    }else if(op=="allow"&&chatState=="confirm"&&t){
        chatState="working";t->answer=L"正在检索…";chatScroll=0;
        send(modelCommand("ask",chatPayload+",\"consent\":true"));
    }else if(op=="new"){
        cancelAsk();chatCursor=chatIndex=-1;chatState.clear();setDraft({});chatScroll=chatScope=0;chatImage=chatAttached=false;
    }else if(op=="history"||op=="scope"||op=="tasks"||op=="help"||op=="followSheet"){
        if(previous!=op)chatPop=op;
    }else if(op.starts_with("history/")||op.starts_with("task/")){
        int i=itemIndex(op,op.find('/')+1);
        if(i<0||i>=int(chats.size()))return;
        cancelAsk();chatImage=false;chatIndex=i;chatCursor=-1;
        if(op.starts_with("task/")){
            auto& thread=chats[i];
            for(int k=int(thread.size())-1;k>=0;--k)if(thread[k].follow){chatCursor=k;break;}
        }
        chatScroll=0;setDraft({});chatState=turn()?(turn()->done?"done":"error"):"";
        if(turn()&&!turn()->refs.empty())askAction("ref0");
    }else if(op.starts_with("setScope")){
        chatScope=std::clamp(itemIndex(op,8),0,3);chatImage=chatAttached=false;
    }else if(op=="attach"){
        chatImage=false;chatAttached=!chatAttached;chatScope=chatAttached?1:0;

    }else if(op=="send")sendAsk();
    else if(op=="retry"&&t)sendAsk(true);
    else if(op.starts_with("suggest")){
        int i=itemIndex(op,7);auto choices=suggestions();
        if(i>=0&&i<int(choices.size())){setDraft(choices[i]);sendAsk();}
    }else if(op=="copy"&&t){
        wstring value=t->answer;
        for(const auto& r:t->refs)value+=L"\r\n"+wide(dateLabel(r.t)+" "+clockLabel(r.t))+L"  "+title(r.app)+(r.lane?L" · 副屏":L" · 主屏");
        copy(value);
    }else if(op=="follow"&&t){
        t->follow=!t->follow;
        tell(t->follow?L"已加入本次回溯的跟进列表":L"已移除跟进");
    }else if(op=="trace")chatTrace=!chatTrace;
    else if(op.starts_with("ref")&&t){
        int i=itemIndex(op,3);if(i<0||i>=int(t->refs.size()))return;
        const auto& ref=t->refs[i];lane=ref.lane;move(ref.t);pinned=ref.marks;t->pick=i;
    }else if(op=="expand"&&t){
        act("search");query=t->keyword.empty()?t->q:t->keyword;caret=query.size();find(true);
    }
}
