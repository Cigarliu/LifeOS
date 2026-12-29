// Members of Model. Conversations have the lifetime of the open overlay.
// No prompt, citation or task is serialized into the user's history.
struct ViewedFrame {
    int lane;
    int64_t at;
    bool crop;
    Mark area;
};
struct AskTurn {
    int64_t visualToken=0;
    vector<ViewedFrame> views;
    bool textOnly=false;
    wstring q,answer,provider,keyword;
    wstring status;
    vector<wstring> activity;
    vector<std::pair<size_t,int>> anchors;
    double started=0;
    int scope=0,lane=2,pick=-1,searches=0,reveal=-1;
    int startLane=0;
    int64_t startPosition=0;
    int64_t at=0,issued=0,revision=0;
    vector<Result> refs;
    bool follow=false,done=false,image=false,searched=false,canRemember=false;
};
using Conversation=vector<AskTurn>;
vector<Conversation> chats;
int chatCursor=-1,chatIndex=-1,chatScroll=0,chatLimit=0,chatScope=0;
int64_t chatId=0;
int imageLane=0;
int64_t imageAt=0;
bool chatNearbyText=false,chatImage=false,chatOpen=false,chatTrace=false,chatAttached=false;
int chatMenuScroll=0,chatMenuLimit=0;
bool chatTail=false;
string chatPop,chatState,chatPayload;
wstring chatDraft;
float chatLeft=0,chatTop=0,chatBottom=0;
double chatStart=-999;
static constexpr const wchar_t* scopeLabels[]={L"今天",L"前后 15 分钟",L"近 7 天",L"所有记录"};
static constexpr const char* scopes[]={"today","here","week","all"};
bool askAnimating() const{return chatOpen&&intro::motion&&ms()-chatStart<185;}
bool askPulsing() const{
    return intro::motion&&chatOpen&&chatState=="working"&&!large&&sheet=="-"&&
        chatPop.empty()&&!onSearch()&&chatScroll<184;
}
bool chatEditing() const{return chatOpen&&!large&&sheet=="-"&&chatPop.empty()&&chatState!="confirm";}
bool asking() const{return chatState=="working"||chatState=="confirm";}
bool needsModel() const{return providerLoaded&&configuredModel.empty();}
AskTurn* turn(){return chatIndex<0||chats[chatIndex].empty()?nullptr:chatCursor<0?&chats[chatIndex].back():&chats[chatIndex][chatCursor];}
void readAsk(const Json& j);
void askAction(string op);
void cancelAsk();
void forgetAsk();
void sendAsk(bool retry=false);
void setDraft(wstring value){chatDraft=std::move(value);caret=chatDraft.size();selecting=false;composition.clear();}
vector<wstring> suggestions();
