#pragma once
int64_t Model::nextChatKey(){
    auto now=std::chrono::duration_cast<std::chrono::milliseconds>(
        std::chrono::system_clock::now().time_since_epoch()).count();
    return chatSerial=std::max<int64_t>(now,chatSerial+1);
}
static void chatStore(const string& op,const string& fields={}){
    send(modelCommand("chatStore","\"op\":"+quote(op)+(fields.empty()?"":","+fields)));
}
void Model::saveDraft(){
    if(chatDraft==chatLoadedDraft)return;
    if(!chatCid)chatCid=nextChatKey();
    auto cid=chatCid;
    auto parent=chatParent;
    if(chatEdit){
        // A draft from a branch must never replace the original dialogue.
        auto selected=chatTurn(chatEdit);
        if(!selected)return;
        const auto& rows=chats[chatIndex];
        auto i=size_t(selected-rows.data());
        if(!i&&chatMore)return;
        if(!chatEditCid)chatEditCid=nextChatKey();
        cid=chatEditCid;
        parent=",\"parentCid\":"+std::to_string(chatCid)+",\"parentMid\":"+std::to_string(i?rows[i-1].mid:0);
    }
    chatStore("draft","\"cid\":"+std::to_string(cid)+",\"issued\":"+std::to_string(nextChatKey())+",\"draft\":"+quote(utf(chatDraft))+parent);
    chatLoadedDraft=chatDraft;
}
void Model::resetChat(){
    chats.clear();chatPending.clear();chatIndex=-1;chatThumbs.clear();
    chatEdit=chatEditCid=chatCid=chatSeek=chatLoad=chatProposal=0;chatParent.clear();
    chatState.clear();chatPayload.clear();chatPop.clear();
    chatDebounce=chatImage=chatAttached=chatNewer=chatMore=false;
    chatScope=chatScroll=chatLimit=0;chatTail=true;chatGlide=-999;
    setDraft({});chatLoadedDraft.clear();focus.clear();
}
void Model::suspendAsk(){
    // No text was sent pending this dialog. Restore as a draft, never
    // synthesize a consent payload when the overlay is opened again.
    if(asking()&&turn()&&!turn()->visualToken&&(chatState=="confirm"||turn()->awaitingConsent))cancelAsk();
    saveDraft();resetChat();chatFind.clear();chatTitles.clear();chatList=chatRemove=0;
    chatOpen=chatLoaded=false;provider.eraseKey();
}
void Model::chatFetch(int64_t cid,int64_t seek,int direction){
    if(direction&&(chatLoad||!turn()))return;
    chatLoad=nextChatKey();chatSeek=seek;
    string fields="\"request\":"+std::to_string(chatLoad)+",\"cid\":"+std::to_string(cid);
    if(direction<0)fields+=",\"before\":"+std::to_string(chats[chatIndex].front().mid);
    if(direction>0)fields+=",\"after\":"+std::to_string(turn()->mid);
    if(!direction&&seek)fields+=",\"findMid\":"+std::to_string(seek);
    chatStore("load",fields);
}
void Model::chatBrowse(bool more){
    if(!chatFinding())return;
    chatDebounce=false;
    if(more&&(chatList||!chatListedMore))return;
    if(!more){chatMenuScroll=0;chatListedMore=false;chatTitles.clear();chatRemove=0;}
    chatList=nextChatKey();
    string fields="\"request\":"+std::to_string(chatList)+",\"keyword\":"+quote(utf(chatFind))+
        ",\"follow\":"+(chatPop=="tasks"?"true":"false");
    if(more)fields+=",\"before\":"+std::to_string(chatBefore)+",\"resume\":"+std::to_string(chatResume);
    chatStore("list",fields);
}
static vector<Model::AskInput> readAskInputs(const Json& values){
    vector<Model::AskInput> inputs;
    for(auto item:values.list()){
        auto id=item["inputId"].num();
        auto q=wide(item["q"].str());
        if(id<=0||q.empty()||std::any_of(inputs.begin(),inputs.end(),[&](const auto& i){return i.inputId==id;}))continue;
        inputs.push_back({id,std::move(q),item["mode"].str()});
        if(inputs.size()>=4)break;
    }
    return inputs;
}
Model::AskTurn Model::readChatRow(const Json& row,bool complete,const AskTurn* initial){
    AskTurn t;
    t.mid=row["mid"].num(row["id"].num());
    t.issued=row["issued"].num(t.mid);
    t.q=wide(row["q"].str());t.at=row["at"].num(initial?initial->at:0);
    t.lane=int(std::clamp<int64_t>(row["lane"].num(initial?initial->lane:2),0,2));
    t.textOnly=row["textOnly"].boolean(initial&&initial->textOnly);
    t.mode=row["mode"].str();t.supplements=readAskInputs(row["supplements"]);
    chatSerial=std::max(chatSerial,t.mid);
    for(const auto& input:t.supplements)chatSerial=std::max(chatSerial,input.inputId);
    if(initial){
        t.scope=initial->scope;t.startPosition=initial->startPosition;t.startLane=initial->startLane;
    }
    for(int i=0;i<4;++i)if(row["scope"].str()==scopes[i])t.scope=i;
    // A restored answer can be read or referenced, never auto-retried
    // under a different grant. The host independently validates history.
    t.revision=initial?initial->revision:-1;
    t.follow=row["follow"].boolean();t.image=row["image"].boolean();
    if(complete){
        t.done=true;t.answer=wide(row["text"].str());t.provider=wide(row["model"].str());
        for(auto item:row["activity"].list()){
            if(t.activity.size()>=40)break;
            if(!item.str().empty())t.activity.push_back(wide(item.str()));
        }
        readEvidence(t,row);
    }
    return t;
}
void Model::appendPriorTurns(const Json& j,const AskTurn* initial){
    for(auto row:j["priorTurns"].list()){
        auto mid=row["mid"].num();
        if(mid<=0||mid==j["mid"].num()||chatTurn(mid))continue;
        auto t=readChatRow(row,true,initial);
        if(initial&&mid==initial->mid)t.expanded=initial->expanded;
        chats[chatIndex].push_back(std::move(t));
    }
}
void Model::trimChat(){
    auto& rows=chats[chatIndex];
    if(rows.size()<=64)return;
    const auto remove=rows.size()-64;
    for(size_t i=0;i<remove;++i)chatScroll-=int(rows[i].height?rows[i].height:200);
    chatScroll=std::max(0,chatScroll);chatGlide=-999;
    rows.erase(rows.begin(),rows.begin()+remove);chatMore=true;
}
void Model::readChatStore(const Json& j){
    const auto op=j["op"].str();
    const auto ticket=j["request"].num();
    if(op=="load"&&(!chatLoad||ticket!=chatLoad))return;
    if(op=="list"&&(!chatList||ticket!=chatList||!chatFinding()))return;
    if(op=="load")chatLoad=0;
    if(op=="list")chatList=0;
    auto cid=j["cid"].num();
    if(!j["error"].str().empty()){
        tell(wide(j["error"].str()));repaint();return;
    }
    if(op=="delete"||op=="clear"){
        if(op=="clear"||cid==chatCid){resetChat();chatLoaded=true;chatFind.clear();chatList=chatRemove=0;}
        if(chatFinding())chatBrowse();
        else chatTitles.clear();
        repaint();return;
    }
    if(op=="list"){
        for(auto item:j["threads"].list()){
            if(item["cid"].num()<=0)continue;
            chatTitles.push_back({item["cid"].num(),item["mid"].num(),item["issued"].num(),
                wide(item["title"].str()),item["follow"].boolean()});
        }
        chatBefore=j["before"].num();chatResume=j["resume"].num();
        chatListedMore=j["more"].boolean();
        repaint();return;
    }
    if(op!="load")return;
    bool older=j["before"].num()>0,newer=j["after"].num()>0;
    auto seek=chatSeek;
    if(older||newer){
        if(cid!=chatCid||!turn())return;
    }else{
        // Do not replace text typed while local decryption was pending.
        auto typed=std::move(chatDraft);
        resetChat();chatLoaded=true;chatCid=cid;
        chatLoadedDraft=wide(j["draft"].str());
        setDraft(typed.empty()?chatLoadedDraft:std::move(typed));
        if(cid<=0){repaint();return;}
        chats.emplace_back();chatIndex=0;
    }
    auto& current=chats[chatIndex];
    Conversation rows;
    // Input IDs reflect submission order. A steer can execute ahead of a
    // queued follow-up, so respect the database sequence in both directions.
    for(const auto& row:j["turns"].list()){
        auto mid=row["mid"].num();
        if(mid<=0||chatTurn(mid)||std::any_of(rows.begin(),rows.end(),[&](const auto& t){return t.mid==mid;}))continue;
        rows.push_back(readChatRow(row,true));
    }
    const auto count=rows.size();
    if(older){
        chatMore=count&&j["more"].boolean();
        current.insert(current.begin(),std::make_move_iterator(rows.begin()),std::make_move_iterator(rows.end()));
        // Initial estimated heights are compensated by the viewport when
        // DirectWrite measures these newly visible turns.
        chatScroll+=int(count)*200;chatGlide=-999;
    }else{
        if(!newer)chatMore=j["more"].boolean();
        chatNewer=count&&j["hasNewer"].boolean();
        current.insert(current.end(),std::make_move_iterator(rows.begin()),std::make_move_iterator(rows.end()));
    }
    if(current.size()>64&&!asking()){
        if(older){current.resize(64);chatNewer=true;}
        else trimChat();
    }
    chatSeek=seek;
    if(seek&&!chatTurn(seek)&&chatMore&&count)chatFetch(cid,seek,-1);
    if(!older&&!newer){
        if(auto t=turn()){
            chatState="done";chatScope=t->scope;
            if(!chatNewer&&t->scope==1&&t->at>=first&&t->at<=last){
                imageLane=t->lane;imageAt=t->at;chatNearbyText=t->textOnly;chatAttached=true;
            }
        }
        auto active=j["active"];
        if(active["id"].num()>0&&!chatTurn(active["mid"].num(active["id"].num()))){
            auto t=readChatRow(active,false);t.started=ms();
            if(active["state"].str()=="confirm"&&!active["visualToken"].num()){
                if(chatDraft.empty())setDraft(t.q);
                repaint();return;
            }
            chatId=active["id"].num();chatSerial=std::max(chatSerial,chatId);
            appendPriorTurns(active,nullptr);
            chatPending=readAskInputs(active["pending"]);
            for(const auto& input:chatPending)chatSerial=std::max(chatSerial,input.inputId);
            chatState="working";chatScope=t.scope;
            chatAttached=chatImage=chatNearbyText=false;
            if(t.scope==1&&t.at>=first&&t.at<=last){
                imageLane=t.lane;imageAt=t.at;chatNearbyText=t.textOnly;chatAttached=true;
            }
            current.push_back(std::move(t));trimChat();readAsk(active);
        }
    }
    repaint();
}
