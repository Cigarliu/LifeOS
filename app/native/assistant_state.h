// Native view state. Only the current transcript window and a page of titles
// live here. The host owns durable text, permissions and yoagent context.
struct ViewedFrame {
    int lane;
    int64_t at;
    bool crop;
    Mark area;
};
struct AskInput {
    int64_t inputId=0;
    wstring q;
    string mode;
};
struct AskTurn {
    int64_t visualToken=0,mid=0;
    string mode;
    vector<AskInput> supplements;
    wstring questionText() const{
        // Only for explicit edit, retry and draft recovery. Display and
        // persisted messages keep the separate user inputs.
        wstring value=q;
        for(const auto& item:supplements)value+=L"\n"+item.q;
        return value;
    }
    vector<ViewedFrame> views;
    bool textOnly=false,awaitingConsent=false;
    wstring q,answer,provider,keyword,status,proposal;
    vector<wstring> activity;
    vector<std::pair<size_t,int>> anchors;
    double started=0;
    int scope=0,lane=2,pick=-1,searches=0,reveal=-1;
    int startLane=0;
    int64_t startPosition=0;
    int64_t at=0,issued=0,revision=0;
    // This describes the last request for this message. A count of -1
    // identifies legacy replies without a transcript receipt.
    int64_t used=0,budget=0,contextTurns=-1,contextQuestions=0;
    bool contextReported=false;
    wstring contextNotice;
    void readContext(const Json& j){
        auto window=j["contextMax"].num(),tokens=j["contextUsed"].num();
        if(window>0&&tokens>0){
            used=tokens;budget=window;
            contextReported=j["contextReported"].boolean();
        }
        if(auto n=j["contextTurns"].num(-1);n>=0){
            contextTurns=n;
            contextQuestions=std::max<int64_t>(0,j["contextQuestions"].num());
            contextNotice=wide(j["contextNotice"].str());
        }
        compacted=j["compacted"].boolean(compacted);
    }
    double percent()const{return budget>0?std::min(100.,100.*used/budget):0;}
    wstring usageLabel()const{
        const auto p=percent();
        if(p<.1)return L"<0.1%";
        auto tenth=int(std::round(p*10));
        wstring label=contextReported?L"":L"≈";
        label+=std::to_wstring(tenth/10);
        if(tenth%10)label+=L"."+std::to_wstring(tenth%10);
        return label+L"%";
    }
    vector<Result> refs;
    bool follow=false,done=false,image=false,searched=false,canRemember=false,unsaved=false;
    bool compacted=false,expanded=false,remeasure=true;
    float height=0;
};
struct ChatTitle {
    int64_t cid,mid,issued;
    wstring title;
    bool follow;
};
using Conversation=vector<AskTurn>;
vector<Conversation> chats;
vector<AskInput> chatPending;
vector<ChatTitle> chatTitles;
vector<std::pair<int,int64_t>> chatThumbs;
int chatIndex=-1,chatScroll=0,chatLimit=0,chatScope=0;
int64_t chatId=0,chatCid=0,chatSerial=0,chatLoad=0,chatList=0,chatSeek=0;
int64_t chatRemove=0,chatEdit=0,chatProposal=0;
int imageLane=0;
int64_t imageAt=0;
bool chatNearbyText=false,chatImage=false,chatOpen=false,chatAttached=false;
// Read back the saved policy, never the unsaved dropdown in settings.
string chatVisualPolicy;
int chatMenuScroll=0,chatMenuLimit=0;
bool chatDebounce=false,chatTail=false,chatMore=false,chatListedMore=false,chatLoaded=false,chatNewer=false;
int64_t chatBefore=0,chatResume=0,chatEditCid=0,chatLoadCid=0,chatRestoreRequest=0;
string chatParent;
string chatPop,chatState,chatPayload;
wstring chatDraft,chatFind,chatLoadedDraft;
float chatLeft=0,chatTop=0,chatBottom=0;
double chatStart=-999,chatGlide=-999;
int chatOrigin=0,chatTarget=0;
static constexpr const wchar_t* scopeLabels[]={L"今天",L"前后 15 分钟",L"近 7 天",L"所有记录"};
static constexpr const char* scopes[]={"today","here","week","all"};
bool askRevealing() const{return chatOpen&&intro::motion&&ms()-chatStart<185;}
bool askAnimating() const{return askRevealing()||(chatOpen&&chatGlide>=0&&sheet=="-"&&!large);}
bool askPulsing() const{
    return intro::motion&&chatOpen&&chatState=="working"&&!large&&sheet=="-"&&
        chatPop.empty()&&!onSearch()&&chatLimit-chatScroll<184;
}
bool chatFinding() const{return chatOpen&&!large&&sheet=="-"&&(chatPop=="history"||chatPop=="tasks");}
bool chatEditing() const{return chatOpen&&!large&&sheet=="-"&&chatPop.empty()&&chatState!="confirm";}
bool asking() const{return chatState=="working"||chatState=="confirm";}
bool needsModel() const{return providerLoaded&&configuredModel.empty();}
AskTurn* turn(){return chatIndex<0||chats[chatIndex].empty()?nullptr:&chats[chatIndex].back();}
bool restoringChat() const{return chatState=="loadError"||(chatLoad&&(chatIndex<0||chats[chatIndex].empty()));}
bool canChangePinMode() const{
    return chatEditing()&&!asking()&&!restoringChat()&&chatAttached&&!chatImage&&
        historyTools&&visionEnabled&&(chatVisualPolicy=="ask"||chatVisualPolicy=="always");
}
const AskTurn* chatMeter()const{
    // Older pages may not contain the latest answer. Never present their
    // numbers as current or show future turns when editing an earlier one.
    if(chatIndex<0||(chatNewer&&!chatEdit))return nullptr;
    const auto& rows=chats[chatIndex];
    auto end=rows.end();
    if(chatEdit){
        end=std::find_if(rows.begin(),end,[&](const auto& row){return row.mid==chatEdit;});
        if(end==rows.end())return nullptr;
    }
    // A pending first event may not have any usage data yet. The branch
    // parent is the preceding completed answer, never a failed request.
    while(end!=rows.begin()){
        const auto& t=*--end;
        if(t.budget>0&&(!chatEdit||t.done))return &t;
        if(t.done)break;
    }
    return nullptr;
}
AskTurn* chatTurn(int64_t mid){
    if(chatIndex>=0)for(auto& t:chats[chatIndex])if(t.mid==mid)return &t;
    return nullptr;
}
void readAsk(const Json& j);
AskTurn readChatRow(const Json& row,bool complete,const AskTurn* initial=nullptr);
void appendPriorTurns(const Json& j,const AskTurn* initial);
void trimChat();
void restoreAskInput(const wstring& value);
void rejectAskInput(const Json& j);
void readEvidence(AskTurn& t,const Json& j);
void readChatStore(const Json& j);
void chatFetch(int64_t cid=0,int64_t seek=0,int direction=0);
void chatBrowse(bool more=false);
void saveDraft(bool leaving=false);
void resetChat();
void suspendAsk();
int64_t nextChatKey();
void askAction(string op);
void cancelAsk();
void forgetAsk();
void sendAsk(bool retry=false);
void setDraft(wstring value){chatDraft=std::move(value);caret=chatDraft.size();selecting=false;composition.clear();}
vector<wstring> suggestions();
