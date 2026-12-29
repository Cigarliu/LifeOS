#pragma once
#ifdef _WIN32
static wstring renderedAskCode(const Model::AskTurn& turn,size_t index);
#endif
#include "assistant_history.h"
vector<wstring> Model::suggestions(){
    // Examples only populate the composer. No prompt, shortcut or retry
    // selects a tool or manufactures a follow-up on the user's behalf.
    if(turn()||restoringChat()||!providerLoaded||needsModel()||!historyTools)return {};
    vector<wstring> items={L"帮我找一下刚才看到的报错",L"我在哪看到过会议安排？"};
    if(!apps.empty())items.push_back(L"我在 "+wide(apps.front())+L" 看过什么？");
    items.push_back(L"找一下今天的待办");
    return items;
}
void Model::restoreAskInput(const wstring& value){
    if(value.empty())return;
    // An asynchronous rejection may arrive while the user is composing
    // another message (or searching history). Leave the active IME intact.
    bool empty=chatDraft.empty();
    if(!empty)chatDraft+=L"\n";
    chatDraft+=value;
    if(chatEditing()&&composition.empty()&&empty)caret=chatDraft.size();
}
void Model::rejectAskInput(const Json& j){
    if(chatId!=j["id"].num()||j["cid"].num(chatCid)!=chatCid)return;
    const auto key=j["inputId"].num();
    const auto q=wide(j["q"].str());
    auto it=std::find_if(chatPending.begin(),chatPending.end(),[&](const AskInput& input){
        return key>0?key==input.inputId:q==input.q;
    });
    if(it==chatPending.end())return;
    restoreAskInput(it->q);
    chatPending.erase(it);
    if(auto t=turn())t->remeasure=true;
    tell(L"消息未送达，已放回输入框");repaint();
}
void Model::cancelAsk(){
    if(!asking())return;
    chatTail=true;chatGlide=-999;
    if(auto t=turn();t&&chatDraft.empty())setDraft(t->questionText());
    for(const auto& input:chatPending)restoreAskInput(input.q);
    chatPending.clear();
    send(modelCommand("cancelAsk","\"id\":"+std::to_string(chatId)));
    chatId=nextChatKey();chatState.clear();chatPayload.clear();chatScroll=0;
    if(chatPop=="context")chatPop.clear();
    if(turn())chats[chatIndex].pop_back();
}
void Model::forgetAsk(){
    cancelAsk();setDraft({});chatLoadedDraft.clear();suspendAsk();
}
void Model::sendAsk(bool retry){
    if(asking())return;
    // A new key here would cancel the in-flight load and silently fork
    // the user's follow-up into an empty conversation.
    if(restoringChat()){
        tell(chatLoad?L"正在恢复对话，输入已保留":L"请先重试读取对话或新建对话");return;
    }
    if(chatNewer&&!chatEdit){tell(L"请先返回最新消息，再继续对话");return;}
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
    entry.issued=nextChatKey();
    auto sameGrant=[&](const AskTurn& prior){
        return providerLoaded&&prior.revision==entry.revision&&prior.scope==entry.scope&&
            prior.lane==entry.lane&&prior.textOnly==entry.textOnly&&(entry.scope!=1||prior.at==entry.at)&&
            ((entry.scope!=0&&entry.scope!=2)||dateLabel(prior.issued)==dateLabel(entry.issued));
    };
    if(retry){
        auto prior=chatEdit?chatTurn(chatEdit):turn();
        if(!prior)return;
        if(!chatDraft.empty()){tell(L"已保留正在编辑的问题，请先处理草稿。");return;}
        if(!sameGrant(*prior)||prior->image!=entry.image){
            // Keep the original answer intact and let the user review the
            // current destination, scope and attachments before a new send.
            chatEdit=prior->mid;setDraft(prior->questionText());
            tell(L"已放回原问题。请核对当前设置与附图后发送。");
            return;
        }
        entry.q=prior->questionText();chatEdit=prior->mid;
    }else{
        auto a=chatDraft.find_first_not_of(L" \r\n\t");
        if(a==wstring::npos)return;
        entry.q=chatDraft.substr(a,chatDraft.find_last_not_of(L" \r\n\t")-a+1);
    }
    // Continuations are host-owned. Send only stable references, never a
    // UI reconstruction of old questions, OCR, tool results or pixels.
    if(chatEdit){
        auto selected=chatTurn(chatEdit);
        if(!selected||!chatCid){tell(L"请重新选择要编辑的问题");return;}
        auto& current=chats[chatIndex];
        const auto index=size_t(selected-current.data());
        int64_t parent=0;
        for(size_t n=index;n>0;--n)if(current[n-1].done){parent=current[n-1].mid;break;}
        if(!parent&&chatMore){
            if(!chatLoad)chatFetch(chatCid,0,-1);
            tell(L"正在读取前文，请稍后重试");return;
        }
        chatParent=",\"parentCid\":"+std::to_string(chatCid)+",\"parentMid\":"+std::to_string(parent);
        current.resize(index);chatEdit=0;chatCid=std::exchange(chatEditCid,int64_t(0));chatNewer=false;
        for(auto& row:current)row.follow=false;
    }
    if(!chatCid)chatCid=nextChatKey();
    if(chatIndex<0){chatIndex=0;chats.emplace_back();}
    auto& session=chats[chatIndex];
    chatPending.clear();
    chatLoad=chatSeek=0;chatLoaded=true;
    entry.awaitingConsent=!directTextEnabled||entry.image;
    entry.mid=entry.issued=chatId=nextChatKey();
    chatPayload="\"id\":"+std::to_string(chatId)+",\"q\":"+quote(utf(entry.q))+
        ",\"cid\":"+std::to_string(chatCid)+",\"mid\":"+std::to_string(entry.mid)+
        ",\"issued\":"+std::to_string(entry.issued)+chatParent+
        ",\"scope\":"+quote(scopes[entry.scope])+",\"at\":"+std::to_string(entry.at)+
        ",\"cursorLane\":"+std::to_string(chatAttached||entry.image?entry.lane:lane)+
        ",\"textOnly\":"+(entry.textOnly?"true":"false")+
        ",\"image\":"+(entry.image?"true":"false")+",\"lane\":"+std::to_string(entry.lane);
    session.push_back(std::move(entry));trimChat();chatImage=false;setDraft({});chatLoadedDraft.clear();chatPop.clear();
    chatState="working";chatScroll=0;chatTail=true;chatGlide=-999;turn()->started=ms();playing=gliding=false;
    send(modelCommand("ask",chatPayload+",\"consent\":false"));
}
void Model::readAsk(const Json& j){
    auto t=turn();
    if(!t||j["id"].num(-1)!=chatId||j["cid"].num(chatCid)!=chatCid)return;
    auto state=j["state"].str();
    if(chatState!="working"&&!(chatState=="confirm"&&t->visualToken&&state=="error"))return;
    if(state!="working"&&state!="confirm"&&state!="error"&&state!="done"&&state!="setup")return;
    if(j["directText"].boolean())directTextEnabled=true;
    auto mid=j["mid"].num(t->mid);
    if(mid>0&&mid!=t->mid){
        if(chatTurn(mid))return; // Late stream item from a finished subturn.
        auto& rows=chats[chatIndex];
        auto initial=std::move(rows.back());rows.pop_back();
        appendPriorTurns(j,&initial);
        if(!chatTurn(initial.mid)){
            // Never replace the earlier answer with an unpaired delta.
            rows.push_back(std::move(initial));return;
        }
        auto next=readChatRow(j,false,&initial);
        next.started=ms();
        rows.push_back(std::move(next));trimChat();t=turn();
    }
    if(j["supplements"].ptr)t->supplements=readAskInputs(j["supplements"]);
    if(j["mode"].ptr)t->mode=j["mode"].str();
    if(!chatPending.empty()){
        auto accepted=j["accepted"].list();
        std::erase_if(chatPending,[&](const AskInput& input){
            const auto key=input.inputId;
            return key==mid||std::any_of(accepted.begin(),accepted.end(),[&](auto item){return item.num()==key;})||
                std::any_of(t->supplements.begin(),t->supplements.end(),[&](const auto& item){return item.inputId==key;});
        });
        if(state=="done"||state=="error"||state=="setup"){
            // A rejection can race the final stream event. Never leave a
            // pending bubble attached to a completed or failed answer.
            for(const auto& input:chatPending)restoreAskInput(input.q);
            if(!chatPending.empty())tell(L"未送达的消息已放回输入框");
            chatPending.clear();
        }
    }
    t->awaitingConsent=state=="confirm"&&!j["visualToken"].num();
    t->remeasure=true;
    if(j["q"].ptr&&!j["q"].str().empty())t->q=wide(j["q"].str());
    if(j["recover"].boolean()){
        restoreAskInput(t->q);
        for(const auto& input:t->supplements)restoreAskInput(input.q);
        tell(L"未完成的问题已放回输入框");
    }
    t->visualToken=state=="confirm"?std::max<int64_t>(0,j["visualToken"].num()):0;
    if((state=="confirm"||state=="setup")&&chatFinding()){
        chatList=0;composition.clear();selecting=false;caret=chatDraft.size();
    }
    if(state=="setup"){
        if(chatDraft.empty())restoreAskInput(t->q);
        chats[chatIndex].pop_back();
        ++configRevision;providerLoaded=true;configuredBase.clear();configuredModel.clear();visionEnabled=historyTools=false;
        chatState="setup";chatPayload.clear();chatPop.clear();chatScroll=0;
        repaint();return;
    }
    chatState=state;
    if(j["activity"].ptr){
        t->activity.clear();
        for(auto item:j["activity"].list()){
            if(t->activity.size()>=40)break;
            auto row=wide(item.str());
            if(!row.empty())t->activity.push_back(std::move(row));
        }
    }
    if(state=="working"||state=="confirm")t->readContext(j);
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
        chatTail=true;chatGlide=-999;chatPop.clear();t->expanded=false;repaint();return;
    }
    // A final message may contain a long list of thumbnails. Keep the reader
    // where they were, even if the last streaming update was near the end.
    chatPayload.clear();
    t->done=state=="done";
    t->unsaved=j["unsaved"].boolean();
    if(t->unsaved)tell(L"部分内容未能保存到本机");
    if(t->done&&!t->unsaved)chatParent.clear();
    // A continuation may need the same time range even after a citation
    // moves the playhead. This is a visible range chip, never an image.
    if(t->done&&t->scope==1&&historyTools&&!chatAttached&&!chatImage){
        imageLane=t->lane;imageAt=t->at;chatNearbyText=t->textOnly;chatAttached=true;
    }
    t->image=t->image&&j["image"].boolean();
    readEvidence(*t,j);
    if(t->reveal>=0&&historyTools){
        if(chatOpen&&sheet=="-"&&chatPop.empty()&&!large&&!playing&&!gliding&&
           pos==t->startPosition&&lane==t->startLane&&t->revision==configRevision){
            const auto& target=t->refs[t->reveal];
            lane=target.lane;move(target.t);pinned=target.marks;t->pick=t->reveal;
        }
    }
    repaint();
}
void Model::readEvidence(AskTurn& entry,const Json& j){
    auto t=&entry;
    t->readContext(j);
    if(t->done)t->proposal=wide(j["proposal"].str());
    t->searched=t->done&&j["searched"].boolean();
    if(!t->searched)return;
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
    if(t->done&&reveal>=0&&size_t(reveal)<slots.size()&&slots[size_t(reveal)]>=0){
        t->reveal=slots[size_t(reveal)];
    }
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
        if(!chatOpen){saveDraft();chatImage=false;}
        else {
            chatStart=ms();caret=chatDraft.size();if(!providerLoaded)loadProvider();
            if(chatState=="loadError")chatFetch(chatLoadCid,chatSeek);
            else if(!chatLoaded&&!chatLoad&&!turn())chatFetch();
        }
        return;
    }
    if(!chatOpen||op=="inert"||op=="find")return;
    if(op=="reload"){
        if(chatState=="loadError"&&!chatLoad)chatFetch(chatLoadCid,chatSeek);
        return;
    }
    if(op=="pinVision"||op=="pinText"){
        // Only change the local text restriction. The host still checks
        // visual policy and asks for any required consent on the next send.
        if(canChangePinMode())chatNearbyText=op=="pinText";
        return;
    }
    if(restoringChat()&&(op=="attach"||op.starts_with("image")||op.starts_with("here")||op=="scope"||op.starts_with("setScope"))){
        tell(chatLoad?L"正在恢复对话":L"请先重试读取对话或新建对话");return;
    }
    if(op=="clear"&&chatFinding()){
        if(asking()){tell(L"请先停止当前回答");return;}
        if(chatRemove!=-1){chatRemove=-1;return;}
        chatRemove=0;chatStore("clear");return;
    }
    if(op=="more"){chatBrowse(true);return;}
    if(op=="findClear"){chatFind.clear();caret=0;composition.clear();selecting=false;chatBrowse();return;}
    if(op.starts_with("remove/")&&chatFinding()){
        auto index=itemIndex(op,7);
        if(index<0||index>=int(chatTitles.size()))return;
        auto cid=chatTitles[index].cid;
        if(asking()){tell(L"请先停止正在进行的回答");return;}
        if(chatRemove!=cid){chatRemove=cid;return;}
        chatRemove=0;chatStore("delete","\"cid\":"+std::to_string(cid));return;
    }
    if(chatFinding()){caret=chatDraft.size();selecting=false;composition.clear();chatList=0;}
    const auto previous=std::exchange(chatPop,string{});
    auto t=turn();
    if(op.starts_with("at/")){
        auto split=op.find('/',3);if(split==string::npos||chatIndex<0)return;
        auto key=op.substr(3,split-3);t=nullptr;
        for(auto& row:chats[chatIndex])if(std::to_string(row.mid)==key){t=&row;break;}
        if(!t)return;
        op=op.substr(split+1);
    }
    if(op=="latest"){
        if(chatNewer&&!asking()){saveDraft();chatFetch(chatCid);return;}
        chatTail=true;chatGlide=-999;chatSeek=0;
    }else if((op=="steer"||op=="queue"||op=="send")&&chatState=="working"){
        if(chatDraft.find_first_not_of(L" \t\r\n")==wstring::npos||!composition.empty())return;
        if(!directTextEnabled||!t||t->image){tell(L"本轮需要确认。草稿已保留，请在回答后发送。");return;}
        if(chatPending.size()>=4){tell(L"正在等待处理，请稍后再发");return;}
        auto inputId=nextChatKey();
        auto mode=op=="queue"?"follow":"steer";
        auto payload=modelCommand("askInput","\"id\":"+std::to_string(chatId)+",\"cid\":"+std::to_string(chatCid)+
            ",\"inputId\":"+std::to_string(inputId)+",\"q\":"+quote(utf(chatDraft))+",\"mode\":"+quote(mode));
        chatPending.push_back({inputId,chatDraft,mode});t->remeasure=true;
        setDraft({});chatTail=true;chatGlide=-999;
        send(payload);
    }else if(op=="stop")cancelAsk();
    else if(op=="local")act("search");
    else if(op=="detach"){
        if(chatAttached&&chatScope==1)chatScope=0;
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
    }else if((op=="see"||op=="skipVision")&&chatState=="confirm"&&t&&t->visualToken>0){
        auto token=std::exchange(t->visualToken,int64_t{0});
        t->answer.clear();t->remeasure=true;chatScroll=0;chatTail=true;chatState="working";
        t->status=op=="see"?L"正在读取画面":L"继续使用文字";
        send(modelCommand("visualDecision","\"token\":"+std::to_string(token)+",\"allow\":"+(op=="see"?"true":"false")));
    }else if((op=="allow"||op=="remember")&&chatState=="confirm"&&t&&!t->visualToken){
        if(op=="remember"&&(!t->canRemember||t->image))return;
        chatState="working";chatTail=true;t->started=ms();t->awaitingConsent=false;t->canRemember=false;t->answer.clear();t->remeasure=true;chatScroll=0;
        send(approvedAsk(chatPayload,op=="remember"));
    }else if(op=="new"){
        if(asking()){tell(L"请先停止当前回答，或等回答结束");return;}
        saveDraft(true);resetChat();chatLoaded=true;
    }else if(op=="scope"&&(chatImage||chatAttached||asking()||!historyTools)){
        return;
    }else if(op=="history"||op=="scope"||op=="tasks"||op=="help"||op=="context"){
        chatMenuScroll=chatMenuLimit=0;
        if(previous!=op)chatPop=op;
        if(chatFinding()){
            saveDraft();
            if(previous!="history"&&previous!="tasks")chatFind.clear();
            caret=chatFind.size();selecting=false;composition.clear();focus.clear();chatBrowse();
        }
    }else if(op.starts_with("history/")||op.starts_with("task/")){
        int i=itemIndex(op,op.find('/')+1);
        if(i<0||i>=int(chatTitles.size()))return;
        const auto item=chatTitles[i];
        if(asking()){tell(L"请先等当前回答结束或停止生成");return;}
        saveDraft(true);resetChat();
        chatFetch(item.cid,op.starts_with("task/")||!chatFind.empty()?item.mid:0);
    }else if(op=="edit"&&t&&!asking()){
        if(!chatDraft.empty()){tell(L"请先处理正在编辑的草稿");return;}
        saveDraft();chatEdit=t->mid;setDraft(t->questionText());chatImage=chatAttached=false;
    }else if(op=="editCancel"){
        if(chatEditCid)chatStore("draft","\"cid\":"+std::to_string(chatEditCid)+",\"draft\":\"\"");
        chatEdit=chatEditCid=0;chatLoadedDraft.clear();setDraft({});
    }else if(op=="proposal"&&t&&t->done&&!t->proposal.empty()){
        chatMenuScroll=chatMenuLimit=0;chatProposal=t->mid;chatPop="proposal";
    }else if(op=="saveProposal"&&previous=="proposal"){
        auto source=chatTurn(chatProposal);
        if(!source||source->proposal.empty())return;
        chatStore("remember","\"text\":"+quote(utf(source->proposal)));
        source->proposal.clear();source->remeasure=true;chatProposal=0;
    }else if(op.starts_with("setScope")){
        if(asking()||chatImage||chatAttached)return;
        chatScope=std::clamp(itemIndex(op,8),0,3);
    }else if(op=="send")sendAsk();
    else if(op=="retry"&&t&&!asking()){
        if(!chatDraft.empty()){tell(L"请先处理正在编辑的草稿");return;}
        if(needsModel()){tell(L"请先在设置中启用模型");return;}
        if(!composition.empty())return;
        chatEdit=t->mid;sendAsk(true);
    }
    else if(op.starts_with("suggest")){
        int i=itemIndex(op,7);auto choices=suggestions();
        if(i>=0&&i<int(choices.size()))setDraft(choices[i]);
#ifdef _WIN32
    }else if(op.starts_with("code/")&&t){
        const auto i=itemIndex(op,5);
        if(i>=0){auto value=renderedAskCode(*t,size_t(i));if(!value.empty())copy(value);}
#endif
    }else if(op=="copy"&&t){
        wstring value=t->answer;
        for(const auto& r:t->refs)value+=L"\r\n"+wide(dateLabel(r.t)+" "+clockLabel(r.t))+L"  "+title(r.app)+(r.lane?L" · 副屏":L" · 主屏");
        copy(value);
    }else if(op=="follow"&&t){
        t->follow=!t->follow;
        chatStore("follow","\"cid\":"+std::to_string(chatCid)+",\"mid\":"+std::to_string(t->mid)+
            ",\"follow\":"+(t->follow?"true":"false"));
        tell(t->follow?L"已加入跟进事项":L"已移除跟进");
    }else if(op=="trace"&&t){t->expanded=!t->expanded;t->remeasure=true;chatTail=false;chatGlide=-999;}
    else if(op.starts_with("seen/")&&t&&t->done){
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
