#pragma once
#ifdef _WIN32
static wstring renderedAskCode(size_t index);
#endif
vector<wstring> Model::suggestions(){
    // Examples only populate the composer. No prompt, shortcut or retry
    // selects a tool or manufactures a follow-up on the user's behalf.
    if(turn()||!providerLoaded||needsModel()||!historyTools)return {};
    vector<wstring> items={L"帮我找一下刚才看到的报错",L"我在哪看到过会议安排？"};
    if(!apps.empty())items.push_back(L"我在 "+wide(apps.front())+L" 看过什么？");
    items.push_back(L"找一下今天的待办");
    return items;
}
void Model::cancelAsk(){
    if(!asking())return;
    chatTail=chatTrace=false;
    if(auto t=turn();t&&chatDraft.empty())setDraft(t->q);
    send(modelCommand("cancelAsk","\"id\":"+std::to_string(chatId)));
    ++chatId;chatState.clear();chatPayload.clear();chatScroll=0;
    if(turn())chats[chatIndex].pop_back();
}
void Model::forgetAsk(){
    cancelAsk();chats.clear();chatCursor=chatIndex=-1;chatOpen=false;chatImage=chatAttached=false;provider.eraseKey();
    setDraft({});chatPop.clear();chatState.clear();chatPayload.clear();
}
void Model::sendAsk(bool retry){
    if(asking())return;
    if(!composition.empty()){tell(L"请先完成输入法选字");return;}
    if(needsModel()){tell(L"请先在设置中启用模型");return;}
    AskTurn entry;
    entry.scope=chatScope;entry.at=pos;entry.lane=2;
    if(chatAttached&&historyTools){
        entry.lane=imageLane;entry.at=imageAt;entry.scope=1;entry.textOnly=chatNearbyText;
    }
    if(chatImage&&visionEnabled){
        entry.image=true;entry.lane=imageLane;entry.at=imageAt;entry.scope=1;
    }
    entry.startPosition=pos;entry.startLane=lane;
    entry.revision=configRevision;
    entry.issued=std::chrono::duration_cast<std::chrono::milliseconds>(
        std::chrono::system_clock::now().time_since_epoch()).count();
    auto sameGrant=[&](const AskTurn& prior){
        return providerLoaded&&prior.revision==entry.revision&&prior.scope==entry.scope&&
            prior.lane==entry.lane&&prior.textOnly==entry.textOnly&&(entry.scope!=1||prior.at==entry.at)&&
            ((entry.scope!=0&&entry.scope!=2)||dateLabel(prior.issued)==dateLabel(entry.issued));
    };
    if(retry){
        auto prior=turn();
        if(!prior)return;
        if(!chatDraft.empty()){tell(L"已保留正在编辑的问题，请先处理草稿。");return;}
        if(!sameGrant(*prior)||prior->image!=entry.image){
            // Keep the original answer intact and let the user review the
            // current destination, scope and attachments before a new send.
            setDraft(prior->q);
            tell(L"已放回原问题。请核对当前设置与附图后发送。");
            return;
        }
        entry.q=prior->q;
    }else{
        auto a=chatDraft.find_first_not_of(L" \r\n\t");
        if(a==wstring::npos)return;
        entry.q=chatDraft.substr(a,chatDraft.find_last_not_of(L" \r\n\t")-a+1);
    }
    // A follow-up to an earlier turn must never include replies after it.
    // Preserve the original conversation when continuing from that point.
    if(chatCursor>=0){
        auto& prior=chats[chatIndex];
        Conversation prefix(prior.begin(),prior.begin()+chatCursor+1);
        if(chats.size()==10)chats.erase(chats.begin());
        chatIndex=int(chats.size());chats.push_back(std::move(prefix));
        chatCursor=-1;
    }
    if(chatIndex<0){
        if(chats.size()==10)chats.erase(chats.begin());
        chatIndex=int(chats.size());chats.emplace_back();
    }
    auto& session=chats[chatIndex];
    if(retry&&!session.empty())session.pop_back();
    if(session.size()==12)session.erase(session.begin());
    string context;
    int remaining=3;
    for(auto i=session.rbegin();i!=session.rend()&&remaining;++i){
        // Stop at the first boundary. Changing back to a previous endpoint
        // or scope must not resurrect a different run of conversation.
        if(!sameGrant(*i))break;
        if(!i->done)continue;
        // References are pointers for a fresh scoped lookup, never pixels.
        string pointers;
        if(historyTools)for(auto& ref:i->refs){
            if(!pointers.empty())pointers+=",";
            pointers+="{\"at\":"+std::to_string(ref.t)+",\"lane\":"+std::to_string(ref.lane)+"}";
        }
        if(historyTools)for(const auto& image:i->views){
            auto pointer="{\"at\":"+std::to_string(image.at)+",\"lane\":"+std::to_string(image.lane)+"}";
            if(pointers.find(pointer)==string::npos){if(!pointers.empty())pointers+=",";pointers+=pointer;}
        }
        context="{\"refs\":["+pointers+"],\"q\":"+quote(utf(i->q))+",\"answer\":"+quote(utf(i->answer))+
            ",\"scope\":"+quote(scopes[i->scope])+",\"lane\":"+std::to_string(i->lane)+
            ",\"at\":"+std::to_string(i->at)+",\"issued\":"+std::to_string(i->issued)+
            ",\"base\":"+quote(configuredBase)+",\"model\":"+quote(utf(configuredModel))+
            ",\"tools\":"+(historyTools?"true":"false")+",\"vision\":"+(visionEnabled?"true":"false")+"}"+
            (context.empty()?string{}:","+context);
        --remaining;
    }
    chatPayload="\"id\":"+std::to_string(++chatId)+",\"q\":"+quote(utf(entry.q))+
        ",\"scope\":"+quote(scopes[entry.scope])+",\"at\":"+std::to_string(entry.at)+
        ",\"cursorLane\":"+std::to_string(chatAttached||entry.image?entry.lane:lane)+
        ",\"textOnly\":"+(entry.textOnly?"true":"false")+
        ",\"image\":"+(entry.image?"true":"false")+",\"lane\":"+std::to_string(entry.lane)+",\"context\":["+context+"]";
    session.push_back(std::move(entry));chatImage=false;setDraft({});chatTrace=false;chatPop.clear();
    chatState="working";chatScroll=0;chatTail=true;turn()->started=ms();playing=gliding=false;
    send(modelCommand("ask",chatPayload+",\"consent\":false"));
}
void Model::readAsk(const Json& j){
    auto t=turn();
    if(!t||j["id"].num(-1)!=chatId)return;
    auto state=j["state"].str();
    if(chatState!="working"&&!(chatState=="confirm"&&t->visualToken&&state=="error"))return;
    t->visualToken=state=="confirm"?std::max<int64_t>(0,j["visualToken"].num()):0;
    if(state=="setup"){
        if(chatDraft.empty())setDraft(t->q);
        chats[chatIndex].pop_back();
        ++configRevision;providerLoaded=true;configuredBase.clear();configuredModel.clear();visionEnabled=historyTools=false;
        chatState="setup";chatPayload.clear();chatPop.clear();chatScroll=0;
        repaint();return;
    }
    if(state!="working"&&state!="confirm"&&state!="error"&&state!="done")return;
    chatState=state;
    if(j["activity"].ptr){
        t->activity.clear();
        for(auto item:j["activity"].list()){
            if(t->activity.size()>=40)break;
            auto row=wide(item.str());
            if(!row.empty())t->activity.push_back(std::move(row));
        }
    }
    if(state=="working"){
        // Snapshots replace the current assistant draft, including an empty
        // one when the model changes direction and requests another tool.
        t->status=wide(j["text"].str());
        if(j["partial"].ptr)t->answer=wide(j["partial"].str());
        repaint();return;
    }
    t->answer=wide(j["text"].str());t->provider=wide(j["model"].str());t->status.clear();
    t->canRemember=state=="confirm"&&!t->visualToken&&!t->image&&j["canRemember"].boolean();
    if(state=="confirm"){
        chatTail=false;chatScroll=0;chatPop.clear();chatTrace=false;repaint();return;
    }
    // A final message may contain a long list of thumbnails. Keep the reader
    // where they were, even if the last streaming update was near the end.
    chatTail=false;
    chatPayload.clear();
    t->done=state=="done";
    t->image=t->image&&j["image"].boolean();
    t->searched=t->done&&j["searched"].boolean();
    if(!t->searched){repaint();return;}
    t->searches=int(std::clamp<int64_t>(j["searches"].num(),0,INT_MAX));
    t->keyword=wide(j["keyword"].str());
    for(auto image:j["views"].list()){
        int m=int(image["lane"].num(-1));auto at=image["at"].num(-1);
        if(m<0||m>1||at<first||at>last||t->views.size()>=6)continue;
        auto b=image["bounds"];if(b.size()!=4)continue;
        auto x=b[0].num(-1),y=b[1].num(-1),u=b[2].num(-1),v=b[3].num(-1);
        if(x<0||y<0||u>10000||v>10000||u<=x||v<=y)continue;
        resolveThumb(m,at,image["start"].num(-1));
        t->views.push_back({m,at,image["crop"].boolean(),{m,thumbAt(m,at),x/10000.f,y/10000.f,u/10000.f,v/10000.f}});
    }
    vector<int> slots;
    for(auto r:j["refs"].list()){
        slots.push_back(-1);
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
        slots.back()=int(t->refs.size());
        t->refs.push_back(std::move(ref));
    }
    for(auto link:j["anchors"].list()){
        auto pos=link["offset"].num(-1),ref=link["ref"].num(-1);
        if(pos<0||size_t(pos)>t->answer.size()||ref<0||size_t(ref)>=slots.size()||slots[size_t(ref)]<0)continue;
        if(size_t(pos)<t->answer.size()&&t->answer[size_t(pos)]>=0xdc00&&t->answer[size_t(pos)]<=0xdfff)continue;
        t->anchors.emplace_back(size_t(pos),slots[size_t(ref)]);
        if(t->anchors.size()>=48)break;
    }
    // The model can select one of the validated local results, never a
    // timestamp or arbitrary desktop action. Don't steal a manual seek.
    auto reveal=j["reveal"].num(-1);
    if(t->done&&historyTools&&reveal>=0&&size_t(reveal)<slots.size()&&slots[size_t(reveal)]>=0){
        t->reveal=slots[size_t(reveal)];
        if(chatOpen&&sheet=="-"&&chatPop.empty()&&!large&&!playing&&!gliding&&
           pos==t->startPosition&&lane==t->startLane&&t->revision==configRevision){
            const auto& target=t->refs[t->reveal];
            lane=target.lane;move(target.t);pinned=target.marks;t->pick=t->reveal;
        }
        chatScroll=0;
    }
    repaint();
}
static string approvedAsk(const string& payload,bool remember){
    return modelCommand("ask",payload+(remember?
        ",\"consent\":true,\"rememberText\":true":",\"consent\":true"));
}
void Model::askAction(string op){
    if(op=="toggle"){
        if(onSearch()){
            if(!chatOpen)setDraft(query);
            clearSearch();caret=chatDraft.size();sheet="-";chatPop.clear();
            if(chatOpen)return;
        }
        chatOpen=!chatOpen;chatPop.clear();large=playing=false;composition.clear();
        if(!chatOpen){cancelAsk();chatImage=false;}
        else {chatStart=ms();caret=chatDraft.size();if(!providerLoaded)loadProvider();}
        return;
    }
    if(!chatOpen||op=="inert")return;
    const auto previous=std::exchange(chatPop,string{});
    auto t=turn();
    if(op=="stop")cancelAsk();
    else if(op=="local")act("search");
    else if(op=="detach"){
        chatImage=chatAttached=false;
    }else if(op=="attach"){
        if(asking()||!providerLoaded||needsModel())return;
        playing=false;
        if(previous!="attach")chatPop="attach";
    }else if(op=="pin"){
        if(previous!="attach"||asking()||!historyTools)return;
        imageLane=lane;imageAt=pos;chatImage=false;chatAttached=true;chatNearbyText=true;playing=false;
    }else if(op=="image"||op=="image0"||op=="image1"){
        if(asking())return;
        if(!visionEnabled){tell(L"请在模型配置中开启图片输入");return;}
        if(op!="image"&&previous!="attach")return;
        if(op=="image"&&chatImage){chatImage=false;return;}
        const int m=op=="image"?lane:op.back()-'0';
        if(m==2){tell(L"请选择主屏或副屏再附图");return;}
        if(frameAt(m,pos)<0){tell(L"此刻没有可附加的画面");return;}
        imageLane=m;imageAt=pos;chatImage=true;chatAttached=false;playing=false;
    }else if(op.starts_with("here")||op.starts_with("ocr")){
        auto m=itemIndex(op,op.starts_with("here")?4:3);
        if(m<0||m>1)return;
        if(op.starts_with("ocr")){act("ocrtext",m);return;}
        if(asking()){tell(L"请等当前回答结束，或先停止生成");return;}
        if(!historyTools&&!visionEnabled){tell(L"请在模型配置中开启工具调用或图片输入");return;}
        lane=m;playing=false;
        if(!historyTools){chatPop="attach";return;}
        imageAt=pos;imageLane=m;chatImage=false;chatAttached=true;chatNearbyText=false;
        if(chatDraft.empty())setDraft(L"这个画面里有什么？");
    }else if((op=="prev"||op=="next")&&t&&!asking()){
        auto latest=int(chats[chatIndex].size())-1;
        auto cursor=chatCursor<0?latest:chatCursor;
        chatCursor=std::clamp(cursor+(op=="prev"?-1:1),0,latest);
        if(chatCursor==latest)chatCursor=-1;
        chatScroll=0;chatTrace=false;
    }else if((op=="see"||op=="skipVision")&&chatState=="confirm"&&t&&t->visualToken>0){
        auto token=std::exchange(t->visualToken,int64_t{0});
        t->answer.clear();chatScroll=0;chatTail=true;chatState="working";
        t->status=op=="see"?L"正在读取画面":L"继续使用文字";
        send(modelCommand("visualDecision","\"token\":"+std::to_string(token)+",\"allow\":"+(op=="see"?"true":"false")));
    }else if((op=="allow"||op=="remember")&&chatState=="confirm"&&t&&!t->visualToken){
        if(op=="remember"&&(!t->canRemember||t->image))return;
        chatState="working";chatTail=true;t->started=ms();t->canRemember=false;t->answer.clear();chatScroll=0;
        send(approvedAsk(chatPayload,op=="remember"));
    }else if(op=="new"){
        cancelAsk();chatCursor=chatIndex=-1;chatState.clear();setDraft({});chatScroll=chatScope=0;chatImage=chatAttached=false;
    }else if(op=="scope"&&(chatImage||chatAttached||asking()||!historyTools)){
        return;
    }else if(op=="history"||op=="scope"||op=="tasks"||op=="help"||op=="followSheet"){
        chatMenuScroll=chatMenuLimit=0;
        if(previous!=op)chatPop=op;
    }else if(op.starts_with("history/")||op.starts_with("task/")){
        int i=itemIndex(op,op.find('/')+1);
        if(i<0||i>=int(chats.size()))return;
        cancelAsk();chatImage=chatAttached=false;chatIndex=i;chatCursor=-1;
        if(op.starts_with("task/")){
            auto& thread=chats[i];
            for(int k=int(thread.size())-1;k>=0;--k)if(thread[k].follow){chatCursor=k;break;}
        }
        chatScroll=0;chatTrace=false;setDraft({});chatState=turn()?(turn()->done?"done":"error"):"";
    }else if(op.starts_with("setScope")){
        if(asking()||chatImage||chatAttached)return;
        chatScope=std::clamp(itemIndex(op,8),0,3);
    }else if(op=="send")sendAsk();
    else if(op=="retry"&&t)sendAsk(true);
    else if(op.starts_with("suggest")){
        int i=itemIndex(op,7);auto choices=suggestions();
        if(i>=0&&i<int(choices.size()))setDraft(choices[i]);
#ifdef _WIN32
    }else if(op.starts_with("code/")&&t){
        const auto i=itemIndex(op,5);
        if(i>=0){auto value=renderedAskCode(size_t(i));if(!value.empty())copy(value);}
#endif
    }else if(op=="copy"&&t){
        wstring value=t->answer;
        for(const auto& r:t->refs)value+=L"\r\n"+wide(dateLabel(r.t)+" "+clockLabel(r.t))+L"  "+title(r.app)+(r.lane?L" · 副屏":L" · 主屏");
        copy(value);
    }else if(op=="follow"&&t){
        t->follow=!t->follow;
        tell(t->follow?L"已加入本次回溯的跟进列表":L"已移除跟进");
    }else if(op=="trace"){chatTrace=!chatTrace;chatTail=false;}
    else if(op.starts_with("seen/")&&t&&t->done&&!asking()){
        int i=itemIndex(op,5);if(i<0||i>=int(t->views.size()))return;
        const auto& frame=t->views[i];lane=frame.lane;move(frame.at);
        if(frame.crop)pinned={frame.area};
        else pinned.clear();
        t->pick=-1;
    }else if(op.starts_with("ref")&&t){
        int i=itemIndex(op,3);if(i<0||i>=int(t->refs.size()))return;
        const auto& ref=t->refs[i];lane=ref.lane;move(ref.t);pinned=ref.marks;t->pick=i;
    }else if(op=="expand"&&t){
        act("search");query=t->keyword.empty()?t->q:t->keyword;caret=query.size();find(true);
    }
}
