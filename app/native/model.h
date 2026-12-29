#pragma once
#include <ctime>
#include <cwctype>
#include <utility>
#include <array>

static void send(const string&);
static void repaint();
static bool complete();
static int64_t request(int lane,int64_t at,bool thumbnail);
static void forgetFrames();
static std::tm clockParts(int64_t t){
    std::tm out{};
    std::time_t sec=static_cast<std::time_t>(std::max<int64_t>(0,t)/1000);
    if(sec<=32503680000LL)localtime_s(&out,&sec);
    return out;
}
static string clockLabel(int64_t t,bool seconds=true){
    auto p=clockParts(t);char b[32]{};
    strftime(b,sizeof b,seconds?"%H:%M:%S":"%H:%M",&p);
    return b;
}
static string dateLabel(int64_t t){
    auto p=clockParts(t);char b[32]{};
    strftime(b,sizeof b,"%Y-%m-%d",&p);
    return b;
}

struct Segment { int64_t a,b; string app; };
struct Gap { int64_t a,b; int reason; };
struct Mark { int lane; int64_t at; float x,y,right,bottom; };
struct Result { int lane; int64_t t; wstring text; int thumbLane; vector<Mark> marks{};
    wstring line; int count=1; int64_t oldest=0; string app;
};
struct SavedSearch {
    bool valid=false;
    wstring query;
    string filter,app,next;
    int selected=0;
    float y=0;
    vector<Result> results;
    size_t caret=0;
    int period=0;
    bool literal=false,textOnly=false;
    wstring label;
    int64_t a=0,b=0;
};
struct Model {
    #include "assistant_state.h"
    #include "model_settings_state.h"
    int excludedCount=0;
    static constexpr int dayOptions[]={1,3,7,14,30,90,365,1095};
    static constexpr int dayCount=8,capacityCount=10;
    int64_t windowStart=0,windowEnd=0,windowId=0,requestedAt=-1,failedWindowAt=-1;
    double windowRequested=0;
    bool earlier=false,later=false,waitingWindow=false,appending=false;
    string nextPage;
    SavedSearch saved;
    int period=0;
    static constexpr const wchar_t* periods[]={L"全部时间",L"今天",L"昨天",L"当前时刻 ±15 分钟",L"当前日期",L"近 7 天"};
    bool literal=false,textOnly=false;
    int64_t from=0,until=0;
    wstring rangeLabel,searchError,fullLine;
    void groupMove(int dir);
    void previewLine(int i);
    bool previewing() const{return sheet=="line";}

    void checkWindow();
    void moreResults();
    bool outside(int64_t t) const{return (earlier&&t<windowStart)||(later&&t>=windowEnd);}
    // Bookmarks can lie between frames, and an Ask scope may start in
    // the middle of a long still. The decoder returns the actual start key.
    std::map<std::pair<int,int64_t>,int64_t> thumbKeys;
    int64_t thumbAt(int m,int64_t t) const{
        if(!outside(t))return frameAt(m,t);
        auto it=thumbKeys.find({m,t});
        return it==thumbKeys.end()?t:it->second;
    }
    void resolveThumb(int m,int64_t t,int64_t actual){
        if(actual<0||actual>=t||!outside(t))return;
        if(thumbKeys.size()>=64)thumbKeys.clear();
        thumbKeys[{m,t}]=actual;
        auto resolve=[&](Result& r){
            if(r.thumbLane==m&&r.t==t)for(auto& mark:r.marks)if(mark.lane==m)mark.at=actual;
        };
        if(onSearch()){
            for(int i=resultOffset;i<int(results.size())&&i<resultOffset+12;++i)resolve(results[i]);
        }else if(chatIndex>=0)for(auto& row:chats[chatIndex])for(auto& r:row.refs)resolve(r);
    }

    uint64_t playRun=0;
    int lane=0,zoom=1,rate=30,days=7,hot=0;
    int64_t pos=0,first=0,last=0;
    int keys[2]={0x320,0x350},gib=2,backend=3,option=0;
    bool large=false,login=false,ocr=true,watch=false,wgc=false,playing=false;
    bool paused=false,report=false,failed[2]{},busy=false,appsOpen=false,timelineReady=false;
    int transparency=0;
    vector<Mark> pinned;
    static constexpr float rowPitch=270.13f, firstRow=211.14f, clipTop=197.f;
    float clipBottom=882.f,scrollY=0,scrollTarget=0,scrollOrigin=0;
    double scrollStarted=0;
    bool slidingBar=false;
    float grabY=0;
    float contentHeight() const {return float((results.size()+2)/3)*rowPitch+6;}
    float maxScroll() const {return std::max(0.f,contentHeight()-(clipBottom-clipTop));}
    float barSize() const {float h=clipBottom-clipTop;return std::max(36.f,h*h/std::max(h,contentHeight()));}
    float barRange() const {return std::max(1.f,clipBottom-clipTop-barSize());}
    float barY() const {return clipTop+barRange()*scrollY/std::max(1.f,maxScroll());}
    bool scrolling() const {return editingSearch()&&scrollTarget!=scrollY;}
    void advanceScroll(){
        if(!onSearch())return;
        scrollTarget=std::clamp(scrollTarget,0.f,maxScroll());
        if(scrolling()){
            float k=std::clamp(float((ms()-scrollStarted)/155.),0.f,1.f);
            scrollY=k>=1?scrollTarget:scrollTarget+(scrollOrigin-scrollTarget)*(1-k)*(1-k)*(1-k);
        }
        scrollY=std::clamp(scrollY,0.f,maxScroll());
        int row=std::max(0,int((scrollY+clipTop-firstRow+21.f)/rowPitch));
        resultOffset=row*3;
        int rows=int(std::ceil((clipBottom+scrollY-firstRow)/rowPitch))-row;
        visibleResults=std::clamp(rows*3,3,12);
    }
    void scrollTo(float y,bool animated){
        scrollTarget=std::clamp(y,0.f,maxScroll());
        scrollOrigin=scrollY;
        scrollStarted=ms();
        if(!animated)scrollY=scrollTarget;
        advanceScroll();
    }
    void scrollBy(float dy,bool animated){
        focus.clear();
        scrollTo(scrollTarget+dy,animated);
        int row=std::max(0,int(std::ceil((scrollTarget+clipTop-firstRow)/rowPitch)));
        selected=std::min(row*3,std::max(0,int(results.size())-1));
    }
    int resultOffset=0,appOffset=0,selected=0;
    int visibleResults=6,visibleApps=8,cols=3,scroll=0,scrollMax=0,startup=0;
    bool selecting=false,searching=false;
    bool measuring=false;
    vector<std::pair<int,int64_t>> probeList;
    vector<double> probeTimes;
    int64_t probeID=0;
    double probeStarted=0;
    wstring probeNote;
    void startProbe();
    void nextProbe();
    void stopProbe(const wstring& note);
    bool measured(const Json& result);
    bool gliding=false;
    int64_t glideOrigin=0,glideTarget=0;
    double glideAt=0;
    bool dragging=false,dragMoved=false,tracking=false;
    int64_t dragOrigin=0;
    float dragX=0;
    wchar_t pendingHigh=0;
    string pressed;
    size_t caret=0;
    wstring composition,appTerm;
    vector<int> appMatches;
    bool appSelected=false;
    void matchApps();
    string diag,focus;
    int64_t hoverTime=-1;
    int hoverLane=0;
    float hoverX=0;
    bool shortHistory() const{return last-first<600000;}
    bool haveFrames() const{return earlier||later||!runs[0].empty()||!runs[1].empty();}
    enum class DayState { Empty, Unknown, Recorded };
    DayState calendarDay(int64_t a,int64_t b)const{
        if(a<0||b<=a||!haveFrames()||b<=first||a>last)return DayState::Empty;
        for(const auto& line:runs){
            auto j=std::lower_bound(line.begin(),line.end(),a,[](const Segment& v,int64_t t){return v.b<=t;});
            if(j!=line.end()&&j->a<b)return DayState::Recorded;
        }
        // Only the current timeline window has been read. A day outside it
        // is still navigable, but we must not claim it contains a recording.
        if((earlier&&a<windowStart)||(later&&b>windowEnd))return DayState::Unknown;
        return DayState::Empty;
    }
    void clearSearch();
    void selectResult(int i);
    void copy(const wstring& text);
    int year=1970,month=1,day=1,entered[3]{},field=-1,digits=0;
    int64_t textId=0,findId=0;
    double expiry=0,lastTick=0,findDue=0;
    double remainder=0;
    vector<int64_t> times[2];
    vector<Segment> runs[2];
    vector<Gap> gaps;
    vector<std::pair<int,int64_t>> stars;
    std::map<string,string> icons;
    vector<string> apps;
    vector<Result> results;
    wstring ocrText,folder,message,query,history,error,confirmation,diagnostics,frameError[2];
    string sheet="-",picker="-",app,filter,toast,confirmAction,previousSheet="-";
    string border;
    int originalDays=7,originalGib=2;
    string panel() const{return watch?"hot":picker!="-"?picker:sheet;}
    bool statusLeft=false;
    string menuReturn="-";
    bool editingSearch() const{return sheet=="search"||sheet=="filter";}
    bool onSearch() const{return editingSearch()||(sheet=="main"&&menuReturn!="-")||(previewing()&&previousSheet!="-");}
    bool monthAllowed(int step) const{
        auto t=clockParts(step<0?first:last);
        int edge=(t.tm_year+1900)*12+t.tm_mon;
        int next=year*12+month-1+step;
        return step<0?next>=edge:next<=edge;
    }
    bool enabled(const string& id) const{
        if(id=="previous")return pos>first;
        if(id=="next")return pos<last;
        if(id=="in")return zoom>0;
        if(id=="out")return zoom<3;
        if(id=="monthPrev"||id=="earlier")return monthAllowed(-1);
        if(id=="monthNext"||id=="later")return monthAllowed(1);
        if(id=="@1"||id=="@2")return !runs[1].empty();
        if(id=="play"||id=="star"||id=="fit"||id=="when")return haveFrames();
        return true;
    }
    void adjustTime(int delta){
        if(field<0||field>2)return;
        int count=field?60:24;
        entered[field]=(entered[field]+delta+count)%count;
        digits=0;
    }
    bool modal() const{return previewing()||sheet=="model"||sheet=="settings"||sheet=="help"||sheet=="text"||sheet=="confirm"||sheet=="diag";}
    bool moving() const{return measuring||gliding||playing||(waitingWindow&&!onSearch())||findDue!=0||!toast.empty();}
    bool starred() const;
    bool tick();
    int64_t span() const;
    int64_t frameAt(int m,int64_t t) const;
    const Segment* segment(int m,int64_t t) const;
    static wstring title(const string& name);
    wstring gap(int m,int64_t t) const;
    void move(int64_t t);
    void glide(int64_t target,bool animated);
    void notice(const string& name);
    void tell(const wstring& body);
    void choose(int index);
    void bindKey(int k);
    void digit(int d);
    void jump();
    void act(string op,int64_t n=0);
    void update(const Json& j);
    void find(bool immediate=false);
    void schedule();
    void ask(wstring body,string action);
    void changeMonth(int n);
    void readTimeline(const Json& j);
};
static Model model;

static string folded(string value){
    auto w=wide(value);
    if(!w.empty())CharLowerBuffW(w.data(),static_cast<DWORD>(w.size()));
    return utf(w);
}
wstring Model::title(const string& name){
    static const std::map<string,wstring> aliases={
        {"msedge",L"Microsoft Edge"},{"code",L"VS Code"},{"explorer",L"文件资源管理器"},
        {"wechat",L"微信"},{"weixin",L"微信"},{"chrome",L"Chrome"},{"notepad",L"记事本"},{"photos",L"照片"},
        {"firefox",L"Firefox"}};
    auto i=aliases.find(folded(name));
    return i==aliases.end()?wide(name):i->second;
}
static int monthLength(int y,int m){
    constexpr int table[]={31,28,31,30,31,30,31,31,30,31,30,31};
    return m==2&&y%4==0&&(y%100!=0||y%400==0)?29:table[std::clamp(m,1,12)-1];
}
static int64_t asLocal(int y,int m,int d,int hh,int mm,int ss){
    if(y<1970||y>2999||m<1||m>12||d<1||d>monthLength(y,m)||hh<0||hh>23||mm<0||mm>59||ss<0||ss>59)return -1;
    std::tm v{};v.tm_year=y-1900;v.tm_mon=m-1;v.tm_mday=d;
    v.tm_hour=hh;v.tm_min=mm;v.tm_sec=ss;v.tm_isdst=-1;
    auto t=std::mktime(&v);
    if(t<0||v.tm_hour!=hh||v.tm_mday!=d)return -1;
    return int64_t(t)*1000;
}
static bool parseDate(wstring s,int64_t cursor,int64_t& a,int64_t& b){
    // Exact date and time grammar; leave other input untouched for full-text search.
    size_t offset=0;
    auto take=[&](wchar_t c){
        if(offset<s.size()&&s[offset]==c){++offset;return true;}
        return false;
    };
    auto num=[&](int maxDigits){
        int n=0,digits=0;
        while(digits<maxDigits&&offset<s.size()&&s[offset]>=L'0'&&s[offset]<=L'9'){
            n=n*10+s[offset++]-L'0';++digits;
        }
        return digits?n:-1;
    };
    auto now=clockParts(cursor);int y=now.tm_year+1900,m=now.tm_mon+1,d=now.tm_mday;
    bool dated=false;
    if(s.starts_with(L"今天")||s.starts_with(L"昨天")){
        now=clockParts(int64_t(std::time(nullptr))*1000);
        now.tm_hour=12;now.tm_isdst=-1;
        if(s[0]==L'昨')--now.tm_mday;
        if(std::mktime(&now)<0)return false;
        y=now.tm_year+1900;m=now.tm_mon+1;d=now.tm_mday;offset=2;dated=true;
    }else if(s.size()>=8&&(s[4]==L'-'||s[4]==L'/')){
        y=num(4);if(!take(L'-')&&!take(L'/'))return false;
        m=num(2);if(!take(L'-')&&!take(L'/'))return false;
        d=num(2);dated=true;
    }
    if(dated&&offset==s.size()){
        a=asLocal(y,m,d,0,0,0);
        if(++d>monthLength(y,m)){d=1;if(++m>12){m=1;y++;}}
        b=asLocal(y,m,d,0,0,0);return a>=0&&b>a;
    }
    if(dated&&!take(L' '))return false;
    int hh=num(2);if(!take(L':'))return false;
    int mm=num(2);bool exact=take(L':');int ss=exact?num(2):0;
    if(offset!=s.size())return false;
    a=asLocal(y,m,d,hh,mm,ss);b=a+(exact?1000:60000);return a>=0;
}

#include "search_time.h"
int64_t Model::span() const{
    static constexpr int64_t narrow[]={30000,120000,300000,600000};
    static constexpr int64_t wideSpan[]={600000,1800000,3600000};
    if(shortHistory())return narrow[zoom];
    return zoom==3?std::max<int64_t>(7200000,(last-first)*105/100):wideSpan[zoom];
}
const Segment* Model::segment(int m,int64_t t) const{
    if(m<0||m>1)return nullptr;
    const auto& line=runs[m];
    auto i=std::upper_bound(line.begin(),line.end(),t,[](int64_t time,const Segment& s){return time<s.a;});
    if(i==line.begin())return nullptr;
    --i;return t<i->b?&*i:nullptr;
}
int64_t Model::frameAt(int m,int64_t t) const{
    auto s=segment(m,t);
    if(!s)return -1;
    const auto& line=times[m];
    auto i=std::upper_bound(line.begin(),line.end(),t);
    if(i==line.begin())return -1;
    --i;return *i>=s->a||(earlier&&s->a==windowStart&&*i<windowStart)?*i:-1;
}
wstring Model::gap(int m,int64_t t) const{
    if(m<0||m>1)return L"屏幕不可用";
    if(!haveFrames()){
        if(!error.empty())return L"记录未就绪 · 请查看硬件诊断";
        return paused?L"已暂停记录":L"还没有记录 · 返回桌面后自动开始";
    }
    if(outside(t))return failedWindowAt==t?L"历史定位超时，请重新选择时刻":L"正在定位…";
    if(segment(m,t))return frameError[m];
    auto i=std::upper_bound(gaps.begin(),gaps.end(),t,[](int64_t v,const Gap& g){return v<g.a;});
    if(i!=gaps.begin()){
        --i;
        static const wchar_t* causes[]={L"",L"当时正在查看回溯",L"当时已暂停记录",L"当时已锁屏或断开会话",
            L"当时采集中断，正在重连",L"当时 LifeOS 已退出",L"当时正在进行采集对比",L"当时在等待采集就绪",L"隐私保护 · 已排除应用正在运行",L"此时段记录不完整"};
        if((i->b==0||t<i->b)&&i->reason>0&&i->reason<10)return causes[i->reason];
    }
    if(runs[m].empty())return L"此屏幕没有保留记录";
    if(!earlier&&t<runs[m].front().a)return L"早于本屏首条记录";
    if(!later&&t>=runs[m].back().b)return L"晚于本屏最后一条记录";
    return L"此时段没有保留画面";
}
void Model::glide(int64_t target,bool animated){
    pinned.clear();
    auto bounded=std::clamp(target,first,last);
    if(!animated||bounded==pos||std::abs(bounded-pos)>span()*3/4){move(bounded);return;}
    playing=false;hoverTime=-1;
    gliding=true;glideOrigin=pos;glideTarget=bounded;glideAt=ms();
}
void Model::move(int64_t t){
    pinned.clear();gliding=false;playing=false;
    pos=std::clamp(t,first,last);failedWindowAt=-1;
    hoverTime=-1;
}
bool Model::starred() const{
    const auto i=std::lower_bound(stars.begin(),stars.end(),pos+849,[](auto& s,int64_t t){return s.second>t;});
    for(auto k=i;k!=stars.end()&&k->second>pos-850;++k)if(k->first==lane)return true;
    return false;
}
void Model::notice(const string& name){
    toast=name;expiry=ms()+1850;
}
void Model::tell(const wstring& body){
    message=body;notice("message");
}
void Model::readTimeline(const Json& j){
    if(measuring)stopProbe(L"历史已更新，自测已停止");
    const bool window=j["windowId"].num()>0;
    const bool reset=!timelineReady||!haveFrames();
    waitingWindow=false;failedWindowAt=-1;
    earlier=j["hasEarlier"].boolean();later=j["hasLater"].boolean();
    windowStart=j["windowStart"].num();windowEnd=j["windowEnd"].num();
    if(!window){
        ++windowId;saved={};thumbKeys.clear();requestedAt=-1;
        excludedCount=int(j["excluded"].size());
        if(onSearch()){clearSearch();sheet="-";}
        paused=j["paused"].boolean();ocr=j["ocr"].boolean(true);report=j["report"].boolean();
        backend=int(j["backend"].num(3));
        border=j["border"]["pending"].boolean()?"pending":j["border"]["allowed"].boolean()?"allowed":"";
        folder=wide(j["prefs"]["folder"].str());
        transparency=int(std::clamp<int64_t>(j["prefs"]["transparency"].num(),0,35));
        originalDays=days=int(j["prefs"]["days"].num(7));
        originalGib=gib=int(j["prefs"]["gib"].num(2));
        error=wide(j["error"].str());
        history=wide(j["diag"]["历史库"].str());
        diag=j["diag"].dump();diagnostics.clear();
        for(const auto& [k,v]:j["diag"].items()){
            auto value=v.str();if(value.empty())value=v.dump();
            diagnostics+=wide(k+"    "+value)+L"\n";
        }
        if(!error.empty())diagnostics+=L"异常    "+error+L"\n";
    }
    for(int m=0;m<2;m++){
        runs[m].clear();times[m].clear();frameError[m].clear();
        const auto& line=j["times"][m].list();times[m].reserve(line.size());
        for(const auto& t:line)if(t.num()>=0&&(times[m].empty()||t.num()>times[m].back()))times[m].push_back(t.num());
    }
    gaps.clear();apps.clear();icons.clear();
    std::map<string,int64_t> latest;
    first=INT64_MAX;last=0;
    for(const auto& row:j["runs"].list()){
        auto a=row[0].num(),b=row[1].num();int m=int(row[2].num(-1));
        if(m<0||m>1||a<0||b<=a||b>32503680000000LL||(!runs[m].empty()&&a<runs[m].back().a))continue;
        string name=row[3].str();
        runs[m].push_back({a,b,name});
        latest[name]=std::max(latest[name],b);
        first=std::min(first,a);last=std::max<int64_t>(last,b-1);
    }
    if(j["maxTime"].num()>j["minTime"].num()){
        first=j["minTime"].num();last=j["maxTime"].num()-1;
    }
    if(!haveFrames())first=last=int64_t(std::time(nullptr))*1000;
    for(const auto& row:j["gaps"].list())gaps.push_back({row[0].num(),row[1].num(),int(row[2].num())});
    for(const auto& [name,v]:j["icons"].items())latest.try_emplace(name,0);
    for(const auto& [name,ts]:latest){
        apps.push_back(name);
        if(auto icon=j["icons"][name].str();!icon.empty())icons.emplace(name,std::move(icon));
    }
    std::stable_sort(apps.begin(),apps.end(),[&](const auto& a,const auto& b){return latest.at(a)>latest.at(b);});
    if(window){
        if(!outside(pos)&&saved.valid&&saved.selected<int(saved.results.size())&&saved.results[saved.selected].t==pos)
            for(auto& mark:pinned)mark.at=frameAt(mark.lane,pos);
        if(appsOpen)matchApps();
        return;
    }
    if(reset){
        zoom=shortHistory()?0:1;
        lane=frameAt(0,last)<0&&frameAt(1,last)>=0?1:0;
    }
    if(!earlier&&!later&&runs[1].empty())lane=0;
    move(reset?last:pos);
    timelineReady=true;
    if(!error.empty())tell(L"记录未就绪 · 请查看硬件诊断");
}
void Model::update(const Json& j){
    string kind=j["type"].str();
    if(kind=="timeline"&&j["windowId"].num()>0&&(j["windowId"].num()!=windowId||!waitingWindow))return;
    if(kind=="modelConfig"||kind=="modelSaved"||kind=="modelError"||kind=="modelResult"){
        providerMessage(j);repaint();return;
    }
    if(kind=="copied"&&j["return"].boolean()&&previewing()){send("close");return;}
    if(kind=="privacy")excludedCount=int(j["excluded"].size());
    else if(kind=="ask"){readAsk(j);if(j["unsaved"].boolean())tell(L"回答未能保存到本机");return;}
    else if(kind=="chatStore"){if(!memoryMessage(j))readChatStore(j);return;}
    else if(kind=="askRejected"){
        if(chatId==j["id"].num()){
            auto pending=chatDraft;
            if(!pending.empty())pending+=L" ";
            setDraft(pending+wide(j["q"].str()));tell(L"补充未送达，已放回输入框");
        }
        return;
    }
    else if(kind=="keys"){
        for(int m=0;m<2;m++){
            keys[m]=int(j["values"][m].num(keys[m]));
            failed[m]=!j["active"][m].boolean(j["active"][m].num(1)!=0);
        }
        const int result=int(j["result"].num(-1));
        if(result>=0){
            watch=false;
            if(result==0)notice("saved");
            else if(result==2)notice("duplicate");
            else if(result==3)tell(L"该组合已被其他应用或系统占用，原设置未变");
            else if(result==4)tell(L"未能保存，原设置未变");
            else if(result==5)tell(L"已停止录入快捷键");
            else notice("reserved");
        }
    }else if(sheet=="welcome")return;
    else if(kind=="timeline")readTimeline(j);
    else if(kind=="enter"){
        diagnostics+=L"回溯呼出    原生首绘 "+std::to_wstring(j["feedback"].num())+L" ms · 就绪 "+std::to_wstring(j["ready"].num())+L" ms\n";
        if(j["settings"].boolean(j["settings"].num()!=0))act("prefs");
    }else if(kind=="settings")act("prefs");
    else if(kind=="beginLab")send("close");
    else if(kind=="hits"){
        if(!onSearch()||j["id"].num()!=findId)return;
        searchError=wide(j["error"].str());
        if(!appending)results.clear();
        appending=searching=false;
        nextPage=j["next"].size()==2?j["next"].dump():string{};
        for(const auto& v:j["rows"].list()){
            int m=int(v[0].num(-1)),thumb=int(v[3].num(m==2?0:m));
            int64_t t=v[1].num(-1);
            if(thumb<0||thumb>1||m<0||m>2||t<first||t>last)continue;
            Result item{m,t,wide(v[2].str()),thumb};
            item.line=wide(v[5].str());item.count=int(v[6].num(1));item.oldest=v[7].num();item.app=v[8].str();
            for(auto u:v[4].list()){
                if(u.size()!=5||item.marks.size()>=32)break;
                auto k=u[0].num(-1),x=u[1].num(-1),y=u[2].num(-1),r=u[3].num(-1),b=u[4].num(-1);
                if(k<0||k>1||(m!=2&&k!=m)||x<0||y<0||r>10000||b>10000||r<=x||b<=y)continue;
                auto time=thumbAt(int(k),t);
                if(time<0)continue;
                item.marks.push_back({int(k),time,float(x)/10000,float(y)/10000,float(r)/10000,float(b)/10000});
            }
            results.push_back(std::move(item));
        }
    }else if(kind=="text"){
        if(sheet=="text"&&textId==j["id"].num()){
            ocrText=wide(j["text"].str());
            if(ocrText.empty())ocrText=L"未识别到文字";
        }
    }else if(kind=="startup"){
        startup=int(j["code"].num(-1));
        login=startup==1||startup==3||startup==4;
        if(startup<0)tell(L"无法访问启动项，请检查路径或系统策略");
        else if(startup==2)tell(L"已被 Windows 禁用，请在系统启动应用中检查");
        else if(startup==3)tell(L"系统策略要求启动");
        else if(startup==4)tell(L"启动项指向其他位置，可关闭后重新开启");
    }else if(kind=="move")busy=j["busy"].boolean();
    else if(kind=="target")ask(L"迁移本地历史、文字索引和收藏，校验通过后移除原库。请使用个人本地目录。\n"+wide(j["path"].str()),"moveApproved");
    if((kind=="timeline"&&j["stars"].ptr)||kind=="stars"){
        stars.clear();
        for(const auto& pair:j["stars"].list())stars.emplace_back(int(pair[0].num()),pair[1].num());
        std::sort(stars.begin(),stars.end(),[](const auto& a,const auto& b){return a.second>b.second;});
    }
    if(!j["message"].str().empty())tell(wide(j["message"].str()));
    repaint();
}

static string modelCommand(const string& cmd,const string& extra={}){
    return "{\"cmd\":"+quote(cmd)+(extra.empty()?"":","+extra)+"}";
}
static int itemIndex(const string& id,size_t at){
    if(at>=id.size())return -1;
    int n=0;
    for(size_t i=at;i<id.size();++i){
        if(id[i]<'0'||id[i]>'9'||n>100000)return -1;
        n=n*10+id[i]-'0';
    }
    return n;
}
void Model::copy(const wstring& text){
    if(!text.empty())send(modelCommand("clip","\"text\":"+quote(utf(text))));
}
void Model::matchApps(){
    appMatches.clear();appOffset=0;focus.clear();
    auto q=folded(utf(appTerm));
    for(size_t i=0;i<apps.size();++i){
        const auto& name=apps[i];
        if(q.empty()||folded(name).find(q)!=string::npos||folded(utf(title(name))).find(q)!=string::npos)
            appMatches.push_back(int(i));
    }
    if(!appMatches.empty())focus="app/"+std::to_string(appMatches.front());
}
void Model::clearSearch(){
    menuReturn="-";period=0;literal=textOnly=false;rangeLabel.clear();searchError.clear();fullLine.clear();
    ++findId;findDue=0;searching=appending=false;nextPage.clear();
    query.clear();composition.clear();pendingHigh=0;caret=0;selecting=false;filter.clear();app.clear();
    appMatches.clear();appTerm.clear();appSelected=false;
    scrollY=scrollTarget=0;slidingBar=false;results.clear();appsOpen=false;resultOffset=appOffset=selected=0;
    send(modelCommand("cancelFind"));
}
void Model::selectResult(int i){
    if(i<0||i>=int(results.size()))return;
    selected=i;focus="results";
    float y=firstRow+(i/cols)*rowPitch;
    scrollTo(std::clamp(scrollTarget,y+260-clipBottom,y-clipTop-10),intro::motion);
}
void Model::find(bool immediate){
    pinned.clear();scrollY=scrollTarget=0;slidingBar=false;
    ++findId;results.clear();searchError.clear();appending=false;nextPage.clear();resultOffset=selected=0;searching=true;focus.clear();
    send(modelCommand("cancelFind"));
    findDue=ms()+130;
    if(immediate)schedule();
}
void Model::schedule(){
    findDue=0;
    if(!onSearch())return;
    wstring term=query;
    const auto begin=term.find_first_not_of(L" \t\n\r");
    term=begin==wstring::npos?L"":term.substr(begin,term.find_last_not_of(L" \t\n\r")-begin+1);
    int64_t a=0,b=0;
    const bool date=searchTime(term,pos,period,literal,rangeLabel,a,b);
    if(appending){a=from;b=until;}else{from=a;until=b;}
    if(date&&!earlier&&!later&&!windowEnd){
        if(filter=="star"){
            for(const auto& [m,t]:stars){
                if(t<a||t>=b)continue;
                for(int k=0;k<2;++k){
                    if(m!=k&&m!=2)continue;
                    const auto s=segment(k,t);
                    if(!s||(!app.empty()&&app!=s->app))continue;
                    results.push_back({m,t,L"收藏",k});break;
                }
                if(results.size()>=60)break;
            }
        }else{
            for(int k=0;k<2;k++){
                if(!filter.empty()&&filter!="all"&&filter!=std::to_string(k))continue;
                const auto& line=runs[k];int count=0;
                auto end=std::lower_bound(line.begin(),line.end(),b,[](const Segment& s,int64_t t){return s.a<t;});
                while(end!=line.begin()&&count<60){
                    auto& s=*--end;
                    if(s.b<=a)break;
                    if(!app.empty()&&s.app!=app)continue;
                    results.push_back({k,std::max(s.a,a),L"时间定位",k});++count;
                }
            }
            std::sort(results.begin(),results.end(),[](const Result& x,const Result& y){return x.t>y.t;});
            if(results.size()>60)results.resize(60);
        }
        searching=false;return;
    }
    const string needle=folded(utf(term));
    string extra=date?",\"from\":"+std::to_string(a)+",\"until\":"+std::to_string(b):"";
    if(appending)extra+=",\"before\":"+nextPage;
    string aliases;
    if(!needle.empty())for(const auto& name:apps){
        if(folded(utf(title(name))).find(needle)==string::npos)continue;
        if(!aliases.empty())aliases+=',';
        aliases+=quote(name);
    }
    send(modelCommand("find","\"id\":"+std::to_string(findId)+",\"q\":"+quote(needle)
        +",\"filter\":"+quote((textOnly?string("text"):string{})+filter)+",\"app\":"+quote(folded(app))+",\"aliases\":["+aliases+"]"+extra));
}
void Model::previewLine(int i){
    auto& rows=editingSearch()?results:saved.results;
    if(i<0||i>=int(rows.size())||rows[i].line.empty()){tell(L"无法确定唯一命中行，请查看原画面");return;}
    fullLine=rows[i].line;previousSheet=sheet;
    sheet="line";focus="copyLine";scroll=0;playing=gliding=false;
}
void Model::groupMove(int dir){
    if(!saved.valid||saved.selected>=int(saved.results.size()))return;
    const auto& r=saved.results[saved.selected];
    if(r.count<=1||r.oldest>r.t||outside(pos))return;
    auto& list=times[r.thumbLane];
    auto it=std::lower_bound(list.begin(),list.end(),pos);
    if(dir<0){if(it==list.begin())return;--it;}
    else if(it!=list.end()&&*it==pos)++it;
    if(it==list.end()||*it<r.oldest||*it>r.t)return;
    lane=r.lane;move(*it);
    if(pos==r.t)pinned=r.marks;
}
void Model::moreResults(){
    if(nextPage.empty()||searching||findDue||!editingSearch()||scrollTarget+rowPitch<maxScroll())return;
    appending=searching=true;++findId;schedule();
}
void Model::checkWindow(){
    if(!timelineReady||(!earlier&&!later)||measuring||onSearch()||failedWindowAt==pos)return;
    if(waitingWindow){
        if(ms()-windowRequested<10000)return;
        waitingWindow=false;failedWindowAt=requestedAt;tell(L"历史定位超时，请重新选择时刻");repaint();
        if(requestedAt==pos)return;
    }
    const auto margin=std::clamp<int64_t>((windowEnd-windowStart)/8,0,90000);
    if(!outside(pos)&&!(earlier&&pos<windowStart+margin)&&!(later&&pos>=windowEnd-margin))return;
    // Across a long idle gap one side may contain no frames close to the
    // cursor. Do not request an identical window on every repaint.
    if(!outside(pos)&&requestedAt>=0&&std::abs(pos-requestedAt)<std::max<int64_t>(1,margin/2))return;
    waitingWindow=true;failedWindowAt=-1;requestedAt=pos;windowRequested=ms();
    send(modelCommand("window","\"id\":"+std::to_string(++windowId)+",\"at\":"+std::to_string(pos)));
}
// One outstanding decode at a time, stratified over the full local archive.
// Only the elapsed intervals are kept. The measured range ends when the
// surface is ready; it excludes presentation and monitor scan-out.
void Model::startProbe(){
    if(measuring){stopProbe(L"已停止自测");return;}
    if(!timelineReady||!complete()){tell(L"等待当前画面就绪，再开始自测");return;}
    int laneCount=int(!times[0].empty())+int(!times[1].empty());
    if(!laneCount){tell(L"当前历史没有画面");return;}
    for(const auto& samples:times)if(!samples.empty()&&samples.size()<20){
        tell(L"每个屏幕至少需要 20 个录制时刻");return;
    }
    uint32_t seed=uint32_t(GetTickCount64());
    auto pick=[&](size_t n){seed=seed*1664525u+1013904223u;return size_t(seed)%n;};
    probeTimes.clear();probeList.clear();
    const size_t groups=20/laneCount;
    for(int m=0;m<2;m++)if(!times[m].empty()){
        const auto& samples=times[m];
        for(size_t k=0;k<groups;k++){
            auto start=k*samples.size()/groups,end=(k+1)*samples.size()/groups;
            probeList.emplace_back(m,samples[start+pick(end-start)]);
        }
    }
    for(size_t n=probeList.size();n>1;n--)std::swap(probeList[n-1],probeList[pick(n)]);
    measuring=true;playing=gliding=false;
    nextProbe();
}
void Model::nextProbe(){
    auto i=probeTimes.size();
    if(i==20){
        std::sort(probeTimes.begin(),probeTimes.end());
        auto fmt=[](double t){return std::to_wstring(int(std::round(t)));};
        stopProbe(L"随机定位 20 次 · P50 "+fmt(probeTimes[9])+L" ms · P95 "+fmt(probeTimes[18])+L" ms");
        return;
    }
    probeNote=L"正在定位  "+std::to_wstring(i+1)+L" / 20";
    auto [m,t]=probeList[i];
    probeStarted=ms();probeID=request(m,t,false);
}
void Model::stopProbe(const wstring& note){
    if(!measuring)return;
    measuring=false;probeID=0;probeNote=note;
    probeList.clear();probeTimes.clear();
    forgetFrames();repaint();
}
bool Model::measured(const Json& result){
    if(!measuring||probeID!=result["id"].num())return false;
    auto [m,t]=probeList[probeTimes.size()];
    if(result["at"].num(-1)!=t||result["m"].num(-1)!=m||!result["error"].str().empty()){
        stopProbe(L"自测未通过 · 未收到目标画面");return true;
    }
    probeTimes.push_back(ms()-probeStarted);nextProbe();repaint();
    return true;
}
bool Model::tick(){
    const auto now=ms();bool changed=false;
    if(measuring&&now-probeStarted>8000){stopProbe(L"自测未通过 · 定位超时");changed=true;}
    if(!toast.empty()&&now>=expiry){toast.clear();changed=true;}
    if(findDue&&now>=findDue){schedule();changed=true;}
    if(gliding){
        // Time-based ease-out avoids stepping controls through a GPU stall.
        double r=1-std::clamp((now-glideAt)/155.,0.,1.);
        pos=glideTarget+int64_t(double(glideOrigin-glideTarget)*r*r*r);
        if(pos==glideTarget)gliding=false;
        changed=true;
    }
    if(playing){
        const auto elapsed=std::clamp(now-lastTick,0.,140.)*rate+remainder;
        const auto jumpMs=int64_t(elapsed);
        lastTick=now;remainder=elapsed-double(jumpMs);
        pos=std::min(last,pos+jumpMs);if(pos>=last)playing=false;
        changed=true;
    }
    return changed;
}
void Model::bindKey(int k){
    if(!watch)return;
    if(!shortcuts::valid(k)){notice("reserved");return;}
    watch=false;
    send("keySet"+std::to_string(hot)+":"+std::to_string(k));
}
void Model::choose(int i){
    auto id=picker;picker="-";
    if(id=="range"){
        period=std::clamp(i,0,5);literal=false;find(true);
    }else if(id=="days"){
        days=dayOptions[std::clamp(i,0,dayCount-1)];
    }else if(id=="gib")gib=1<<std::clamp(i,0,capacityCount-1);
    else if(id=="backend")send(modelCommand("backend","\"path\":"+std::to_string(3-std::clamp(i,0,2))));
}
void Model::changeMonth(int n){
    if(!monthAllowed(n))return;
    int target=(year*12+month-1)+n;
    if(target<1970*12||target>=3000*12)return;
    year=target/12;month=target%12+1;
    day=std::min(day,monthLength(year,month));
}
void Model::digit(int d){
    if(field<0||field>2||d<0||d>9)return;
    const int v=digits?entered[field]*10+d:d;
    entered[field]=std::min(field==0?23:59,v);
    if(++digits==2){field=std::min(field+1,2);digits=0;}
    focus="t"+std::to_string(field);
}
void Model::jump(){
    const auto t=asLocal(year,month,day,entered[0],entered[1],entered[2]);
    if(t<0){tell(L"此时间不存在，请检查日期和时区");return;}
    if(t<first-999||t>last){tell(L"超出记录范围");return;}
    move(t);sheet="-";field=-1;
}
void Model::ask(wstring body,string action){
    playing=gliding=false;scroll=0;
    previousSheet=sheet;confirmation=std::move(body);confirmAction=std::move(action);
    sheet="confirm";focus="cancel";picker="-";
}
void Model::act(string op,int64_t n){
    using std::to_string;
    hoverTime=-1;focus.clear();gliding=false;
    if(op=="cancel"||op=="searchEnd")op="esc";
    if(sheet=="main"){
        sheet=std::exchange(menuReturn,string{"-"});
        statusLeft=false;
        if(op=="esc"||op=="status"||op=="more")return;
    }
    if(measuring&&op!="measure"&&op!="diagCopy"&&op!="copy")stopProbe(L"已停止自测");
    if(op.starts_with("cfg/")){providerAction(op.substr(4));return;}
    if(sheet=="model"){if(op=="esc")providerAction("esc");return;}
    if(op=="excludeApps"&&(sheet=="settings"||sheet=="welcome")){cancelAsk();send(modelCommand("privacy"));return;}
    if(sheet=="welcome"){
        if(op=="mode2"||op=="wgc")wgc=true;
        if(op=="mode3")wgc=false;
        if(op=="start")send(wgc?"startWGC":"startDDA");
        if(op=="esc"||op=="closeView")send("close");
        return;
    }
    if(sheet=="confirm"){
        if(op!="esc"&&op!="confirm")return;
        auto action=std::exchange(confirmAction,string{});
        sheet=previousSheet;
        if(op=="confirm")send(action=="moveApproved"?modelCommand(action):action);
        else if(action=="moveApproved")send(modelCommand("moveCancel"));
        return;
    }
    if(op.starts_with("ask/")&&(sheet=="-"||editingSearch())){askAction(op.substr(4));return;}
    if(previewing()){
        if(op=="esc"){sheet=previousSheet;fullLine.clear();scroll=0;}
        else if(op=="copyLine"&&!fullLine.empty())send(modelCommand("clip","\"return\":true,\"text\":"+quote(utf(fullLine))));
        return;
    }
    if(op=="esc"){
        if(watch){watch=false;send("keyCancel");}
        else if(picker!="-")picker="-";
        else if(appsOpen){appsOpen=false;composition.clear();}
        else if(sheet!="-"){
            if(onSearch()){clearSearch();if(chatOpen)caret=chatDraft.size();}
            if(sheet=="settings"){days=originalDays;gib=originalGib;}
            sheet="-";field=-1;scroll=0;
        }else if(large)large=false;
        else if(chatOpen&&chatState=="confirm"&&chatPop.empty())cancelAsk();
        else if(saved.valid){
            sheet=saved.app.empty()?"search":"filter";
            query=std::move(saved.query);caret=std::min(saved.caret,query.size());
            period=saved.period;literal=saved.literal;textOnly=saved.textOnly;
            rangeLabel=std::move(saved.label);from=saved.a;until=saved.b;
            filter=std::move(saved.filter);app=std::move(saved.app);
            nextPage=std::move(saved.next);selected=saved.selected;results=std::move(saved.results);
            scrollTo(saved.y,false);focus="results";saved={};
        }else if(chatOpen)askAction(chatPop.empty()?"toggle":"dismiss");
        else send("close");
        return;
    }
    if(watch){
        if(op=="chord")bindKey(int(n)|0x300);
        return;
    }
    if(picker!="-"){
        if(op=="select")choose(int(n));
        else if(op.starts_with("opt"))choose(itemIndex(op,3));
        else picker="-";
        return;
    }
    if(op=="closeView")send("close");
    else if(op=="tab"||op=="backtab"){
        if(!runs[1].empty())lane=(lane+(op=="tab"?1:2))%3;
    }else if(op=="screens"){playing=false;sheet=sheet=="screens"?"-":"screens";}
    else if(op=="view"||op.starts_with("@")){
        int value=op=="view"?int(n):itemIndex(op,1);
        if(value==0||((value==1||value==2)&&!runs[1].empty()))lane=value;
        sheet="-";
    }else if(op=="latest"||op=="oldest"){
        if(onSearch())clearSearch();
        move(op=="latest"?last:first);sheet="-";
    }else if(op=="seek")move(n);
    else if(op=="slide")move(pos+n);
    else if(op=="next2"||op=="prev2")move(pos+(op=="next2"?2000:-2000));
    else if(op=="next"||op=="previous"||op.starts_with("gap")){
        bool forward=op=="next"||op.starts_with("gapNext");
        int pick=op.starts_with("gap")?op.back()-'0':lane;
        auto target=forward?(later?windowEnd:last):(earlier?windowStart-1:first);
        for(int i=0;i<2;i++)if(i==pick||pick==2){
            const auto& list=runs[i];
            if(forward){
                auto it=std::upper_bound(list.begin(),list.end(),pos,[](int64_t t,const Segment& v){return t<v.a;});
                if(it!=list.end())target=std::min(target,it->a);
            }else{
                auto it=std::lower_bound(list.begin(),list.end(),pos,[](const Segment& v,int64_t t){return v.a<t;});
                if(it!=list.begin()){--it;target=std::max(target,op.starts_with("gap")?it->b-1:it->a);}
            }
        }
        move(target);
    }else if(op=="fav"||op=="star"){
        playing=false;if(!haveFrames())return;
        auto t=pos;bool add=true;
        for(auto [m,at]:stars)if(m==lane&&at>pos-850&&at<pos+850){t=at;add=false;break;}
        send(modelCommand("star","\"m\":"+to_string(lane)+",\"t\":"+to_string(t)+",\"add\":"+(add?"true":"false")));
    }else if(op=="speed")rate=rate==30?60:rate==60?120:rate==120?1:rate==1?10:30;
    else if(op=="play"||op=="space"){
        if(!haveFrames())return;
        playing=!playing;
        if(playing){++playRun;pinned.clear();if(pos>=last-1)pos=first;lastTick=ms();remainder=0;}
    }else if(op=="in"||op=="out"||op=="wheel")zoom=std::clamp(zoom+(op=="in"?-1:op=="out"?1:int(n)),0,3);
    else if(op=="scale")zoom=(zoom+1)%4;
    else if(op=="dbl"&&lane==2)lane=n?1:0;
    else if((op=="fit"||op=="dbl")&&haveFrames())large=!large;
    else if(op=="when"&&haveFrames()){
        playing=false;
        sheet=sheet=="time"?"-":"time";auto p=clockParts(pos);
        year=p.tm_year+1900;month=p.tm_mon+1;day=p.tm_mday;
        entered[0]=p.tm_hour;entered[1]=p.tm_min;entered[2]=p.tm_sec;field=-1;digits=0;
    }else if(op=="t0"||op=="t1"||op=="t2"){field=op[1]-'0';digits=0;focus=op;}
    else if(op=="jumpGo")jump();
    else if(op=="monthPrev"||op=="earlier")changeMonth(-1);
    else if(op=="monthNext"||op=="later")changeMonth(1);
    else if(op.starts_with("date"))day=std::clamp(itemIndex(op,4),1,monthLength(year,month));
    else if(op=="more"||op=="status"){
        playing=false;statusLeft=op=="status";
        menuReturn=editingSearch()?sheet:"-";sheet="main";
    }
    else if(op=="keys"||op=="diag"||op=="privacy"||op=="prefs"){
        if(onSearch())clearSearch();
        large=playing=false;scroll=0;
        sheet=op=="keys"?"help":op=="prefs"?"settings":op;
        if(op=="prefs"){days=originalDays;gib=originalGib;send(modelCommand("startup"));}
    }else if(op=="pause"||op=="ocr"||op=="indexing"){
        if(op!="indexing"&&!editingSearch())sheet="-";
        send(modelCommand(op=="pause"?"pause":"ocr"));
    }else if((op=="glassLess"||op=="glassMore")&&sheet=="settings"){
        int val=std::clamp(transparency+(op=="glassLess"?-7:7),0,35);
        if(val!=transparency)send(modelCommand("transparency","\"value\":"+to_string(val)));
    }else if(op=="login"){
        if(startup!=0&&startup!=1&&startup!=4){tell(L"请在 Windows 启动应用中检查");return;}
        send(modelCommand("startup",login?"\"enable\":false":"\"enable\":true"));
    }else if(op=="choose"||op=="folder"){
        if(!busy)send("chooseFolder");
    }else if(op=="access"||op=="requestBorder"||op=="keepBorder"){
        if(backend==3)act("prefs");
        else if(border=="pending")tell(L"等待 Windows 授权");
        else if(border=="allowed")send(modelCommand("keepBorder"));
        else ask(L"允许后，所有活动屏幕都将请求关闭系统采集黄边。仍可使用快捷键或托盘暂停。",modelCommand("requestBorder"));
    }else if(op=="apply"){
        bool reduce=days<originalDays||gib<originalGib;
        auto cmd=modelCommand("retention","\"days\":"+to_string(days)+",\"gib\":"+to_string(gib)+",\"confirm\":"+(reduce?"true":"false"));
        if(reduce)ask(L"缩短保留范围会立即清理较早的画面和文字。收藏所在的视频段会保留。继续吗？",cmd);
        else send(cmd);
    }else if(op=="eraseAll"||op=="eraseRecent"){
        bool all=op=="eraseAll";
        ask(all?L"永久删除全部画面、文字、收藏和对话？已保存的个人偏好仍会保留。此操作无法撤销。":L"永久删除最近 15 分钟的画面、文字及对应收藏？此操作无法撤销。",
            modelCommand("erase",all?"\"all\":true":"\"all\":false"));
    }else if(op=="lab"||op=="labRun"){
        if(paused||!backend||border=="pending"){tell(L"请先确认采集方式并恢复记录");return;}
        ask(L"请关闭敏感内容。将暂停个人历史并在两块屏幕上依次测试三种采集方式，每组 60 秒。临时加密库会自动清理，报告仅含设备与统计信息。打开回溯可中止。",modelCommand("labRun"));
    }else if(op=="labOpen"&&report)send(modelCommand("labOpen"));
    else if(op=="measure"&&sheet=="diag")startProbe();
    else if(op=="diagCopy"||op=="copy")copy(probeNote.empty()?diagnostics:diagnostics+L"\n"+probeNote);
    else if(op=="backend"||op=="days"||op=="gib"){
        picker=op;
        option=op=="days"?std::min(dayCount-1,int(std::lower_bound(dayOptions,dayOptions+dayCount,days)-dayOptions)):
            op=="gib"?std::clamp(int(std::log2(std::max(gib,1))),0,capacityCount-1):std::clamp(3-backend,0,2);
    }else if(op=="resetKey0"||op=="resetKey1"){
        hot=op.back()-'0';watch=true;bindKey(shortcuts::defaults[hot]);
    }else if(op=="hot0"||op=="hot1"){
        hot=op.back()-'0';watch=true;send("keyWatch"+to_string(hot));
    }else if(op=="dismissNotice")toast.clear();
    else if(op=="query"&&onSearch()){appsOpen=false;focus.clear();}
    else if(op=="search"||op=="query"||op=="stars"){
        saved={};period=0;literal=textOnly=false;rangeLabel.clear();composition.clear();playing=large=false;sheet="search";app.clear();query.clear();caret=0;selecting=false;
        filter=op=="stars"?"star":"";find(true);
    }else if(op=="appSelect"){
        appsOpen=!appsOpen;appOffset=0;appTerm.clear();composition.clear();appSelected=selecting=false;
        if(appsOpen)matchApps();
    }
    else if(op=="all"||op.starts_with("app/")){
        int i=itemIndex(op,4);
        auto choice=i>=0&&i<int(apps.size())?apps[i]:"";
        app=app==choice?"":choice;appsOpen=false;composition.clear();sheet=app.empty()?"search":"filter";find(true);
    }else if(op=="timeSearch"){
        picker="range";option=period;
    }else if(op=="literal"){
        literal=!literal;period=0;find(true);
    }else if(op=="textOnly"){
        textOnly=!textOnly;find(true);
    }else if(op=="favoriteFilter"){
        filter=filter.starts_with("star")?filter.substr(4):"star"+filter;find(true);
    }else if(op.starts_with("filter")){
        int i=itemIndex(op,6);
        if(i==3)filter="star";
        else filter=string(i>0&&filter.starts_with("star")?"star":"")+(i==1?"0":i==2?"1":"");
        find(true);
    }else if(op=="nextPage"||op=="prevPage"){
        scrollBy((op=="nextPage"?1.f:-1.f)*rowPitch*2,intro::motion);
    }else if(op.starts_with("line/")){
        previewLine(itemIndex(op,5));
    }else if(op=="previewLine"&&saved.valid){
        previewLine(saved.selected);
    }else if(op=="groupBack"||op=="groupForward"){
        groupMove(op=="groupBack"?-1:1);
    }else if(op=="result"||op.starts_with("hit")){
        int i=op=="result"?int(n):itemIndex(op,3);
        if(i<0||i>=int(results.size()))return;
        lane=results[i].lane;move(results[i].t);pinned=results[i].marks;
        saved={true,query,filter,app,nextPage,i,scrollY,std::move(results),caret,period,literal,textOnly,rangeLabel,from,until};
        clearSearch();sheet="-";
    }else if(op=="ocrtext"){
        int m=lane==2?int(n):lane;
        const auto t=frameAt(m,pos);if(t<0){tell(L"此刻没有可识别的画面");return;}
        playing=large=false;sheet="text";ocrText=L"正在识别屏幕文字…";scroll=0;
        send(modelCommand("text","\"m\":"+to_string(m)+",\"t\":"+to_string(t)+",\"id\":"+to_string(++textId)));
    }else if(op=="copyText"||op=="textCopy")copy(ocrText);
}

#include "assistant_actions.h"
#include "model_settings.h"
