#pragma once
// Only the UI thread swaps front images. The history worker returns metadata
// and keeps the surfaces in the capped texture cache. A stale completion can
// never overwrite a newer selection or be mistaken for the other display.
using Picture=playback::Picture;
struct Display {
    int64_t frontAt=-1, target=-1, pending=0;
    Picture front,next;
    // A view of just this display's current texture, scoped to this page.
    ComPtr<ID2D1Bitmap1> bitmap;
    ID3D11Texture2D* mapped=nullptr;
    wstring failure;
};
static Display displays[2];
static int64_t requestId=0,thumbId=0;
static int thumbScreen=-1;
static int64_t thumbAt=-1;
static string decoder;
using ThumbKey=std::pair<int,int64_t>;
struct ThumbnailWindow {
    std::array<ThumbKey,12> keys{};
    std::array<bool,12> attempted{};
    size_t count=0;
    void sync(){
        ThumbnailWindow next;
        auto include=[&](int lane,int64_t t){
            if(lane<0||lane>1||next.count>=next.keys.size())return;
            ThumbKey key{lane,model.thumbAt(lane,t)};
            if(key.second<0)return;
            for(size_t i=0;i<next.count;i++)if(next.keys[i]==key)return;
            next.keys[next.count++]=key;
        };
        if(model.onSearch()){
            int start=std::max(0,model.resultOffset);
            int end=std::min(int(model.results.size()),start+std::clamp(model.visibleResults,0,12));
            for(int i=start;i<end;i++){
                const auto& r=model.results[i];include(r.thumbLane,r.t);
            }
        }else{
            if(model.hoverTime>=0)include(model.hoverLane,model.hoverTime);
            if(model.chatOpen&&!model.large&&model.sheet=="-"&&model.turn()){
                if(model.chatTrace)for(auto& frame:model.turn()->views)include(frame.lane,frame.at);
                for(auto& ref:model.turn()->refs)include(ref.lane,ref.t);
            }
        }
        if(count==next.count&&keys==next.keys)return;
        *this=next;
        playback::pruneThumbnails(keys.data(),count);
        if(thumbId){
            auto end=keys.begin()+count;
            auto found=std::find(keys.begin(),end,ThumbKey{thumbScreen,thumbAt});
            if(found==end)thumbId=0; // stale completions cannot match a new request id
            else attempted[found-keys.begin()]=true;
        }
    }
};
static ThumbnailWindow thumbnails;
static bool dirty=false;
static double pendingSince=-1;
static int64_t pairedPosition=-1;
static void repaint(){dirty=true;}
// A single speculative pair is owned by the UI. Never replace the current
// pair, or publish a future frame from the completion callback.
struct Ahead {
    int lane=-1;
    uint64_t run=0;
    int64_t from=0, due=0;
    struct Slot { int64_t at=-1,id=0; Picture image; } slots[2];
    bool failed=false;
    bool active() const {return lane>=0;}
    bool ready() const {return !slots[0].id&&!slots[1].id;}
    void cancel(){
        for(int i=0;i<2;i++)if(slots[i].id)playback::expect(i,0);
        *this=Ahead{};
    }
};
static Ahead ahead;
#ifdef LIFEOS_ACCEPTANCE
static struct PlaybackTrace {
    uint64_t issued=0, published=0, late=0, skipped=0;
} playbackTrace;
#endif
static void forgetFrames(){
    ahead.cancel();
    for(auto& d:displays)d=Display{};
    thumbnails={};thumbId=0;thumbAt=-1;thumbScreen=-1;decoder.clear();
    pendingSince=coalesceUntil=lastPairReady=-1;pairedPosition=-1;
    playback::clear();
}
#ifdef LIFEOS_ACCEPTANCE
static bool parityRendering=false;
#endif
static Picture picture(int m,int64_t at,bool thumb){
    if(m<0||m>1||at<0)return {};
#ifdef LIFEOS_ACCEPTANCE
    if(thumb&&parityRendering)return displays[m].next;
#endif
    return thumb?playback::get(m,at,true):displays[m].front;
}
static int64_t requestFrame(int m,int64_t at,bool small,bool fast){
    auto id=++requestId;
    if(!small){
        if(!entered&&opening.requested<0)opening.requested=intro::elapsed();
        playback::expect(m,id);
    }
    send("{\"cmd\":\"frame\",\"m\":"+std::to_string(m)+",\"t\":"+std::to_string(at)
        +",\"thumb\":"+(small?"true":"false")+(fast?",\"fast\":true":"")+",\"id\":"+std::to_string(id)+"}");
    return id;
}
static int64_t request(int m,int64_t at,bool small){
    return requestFrame(m,at,small,false);
}
static bool complete(){return !displays[0].pending&&!displays[1].pending;}
static void publish(){
    if(!complete())return;
    bool changed=pendingSince>=0||pairedPosition!=model.pos;
    for(int m=0;m<2;m++){
        auto& d=displays[m];
        changed|=d.frontAt!=d.target;
        if(d.front.Get()!=d.next.Get()){d.bitmap.Reset();d.mapped=nullptr;}
        d.front=d.next;d.frontAt=d.target;
        model.frameError[m]=d.failure;
    }
    if(changed){
        lastPairReady=ms();pairedPosition=model.pos;
        if(!entered&&opening.decoded<0&&(displays[0].front||displays[1].front))opening.decoded=intro::elapsed();
    }
    pendingSince=coalesceUntil=-1;
}
static void acceptFrame(const Json& j){
    auto id=j["id"].num();
    if(id<=0)return;
    if(ahead.active())for(int i=0;i<2;i++){
        auto& slot=ahead.slots[i];
        if(id!=slot.id)continue;
        slot.id=0;
        if(j["m"].num(-1)==i&&j["at"].num(-1)==slot.at){
            slot.image=playback::get(i,slot.at);
            decoder=j["decoder"].str();
        }
        if(!slot.image)ahead.failed=true;
        // The swap happens in scheduleFrames, on the presentation clock.
        return;
    }
    if(id==thumbId){
        if(j["m"].num(-1)==thumbScreen&&j["error"].str().empty())
            model.resolveThumb(thumbScreen,thumbAt,j["at"].num(-1));
        thumbId=0;repaint();return;
    }
    for(int m=0;m<2;m++){
        auto& d=displays[m];
        if(id!=d.pending)continue;
        d.pending=0;
        if(j["m"].num(-1)==m&&j["at"].num(-1)==d.target){
            d.next=playback::get(m,d.target);
            decoder=j["decoder"].str();
        }
        if(!d.next){
            d.failure=wide(j["error"].str());
            if(d.failure.empty())d.failure=L"画面未能就绪，重新定位可重试";
        }
        publish();if(complete())repaint();return;
    }
}
static bool fastPlay(){
    return entered&&model.playing&&model.rate==60&&model.sheet=="-"&&
           !model.measuring&&model.timelineReady&&complete();
}
static bool selectedLane(int i){return model.lane==2||model.lane==i;}
// A foreground action changes the run even when a loop wraps back to
// precisely the same timestamp. Never keep a pair across a recording gap.
static bool continuous(int i,int64_t from,int64_t to){
    while(from<to){
        auto run=model.segment(i,from);
        if(!run||run->b<=from)return false;
        from=run->b;
    }
    return model.frameAt(i,to)>=0;
}
static bool useAhead(){
    if(!ahead.active())return false;
    bool valid=fastPlay()&&model.playRun==ahead.run&&model.lane==ahead.lane&&
               model.pos>=ahead.from&&!ahead.failed;
    for(int i=0;i<2&&valid;i++)if(selectedLane(i))
        valid=continuous(i,ahead.from,model.pos);
    if(!valid){
        ahead.cancel();
        return false;
    }
    if(model.pos<ahead.due||!ahead.ready())return true;
    for(int i=0;i<2;i++)if(selectedLane(i)){
        auto& d=displays[i];
        d.target=ahead.slots[i].at;
        d.next=std::move(ahead.slots[i].image);
        d.failure.clear();
    }
#ifdef LIFEOS_ACCEPTANCE
    ++playbackTrace.published;
    if(model.pos-ahead.due>2000)++playbackTrace.late;
#endif
    publish();
    pairedPosition=ahead.due;
    ahead=Ahead{};
    return true;
}
// Kick the worker *after* Present. It can run while the swap chain waits,
// instead of competing with a new D2D draw on the shared immediate context.
// Follow real timestamps (including still frames and staggered displays).
static void queueAhead(){
    if(!fastPlay()||ahead.active()||thumbId)return;
    int64_t due=model.last+1;
    for(int i=0;i<2;i++)if(selectedLane(i)){
        auto& d=displays[i];
        if(!d.front||d.frontAt<0||d.frontAt>model.pos)return;
        const auto& line=model.times[i];
        auto next=std::upper_bound(line.begin(),line.end(),d.frontAt);
        if(next!=line.end())due=std::min(due,*next);
    }
    if(due>model.last||due>model.pos+2500)return;
    // When late, target the current pair. Do not build a queue of old seeks.
    const auto target=std::max(due,model.pos);
    Ahead plan;
    plan.lane=model.lane;plan.run=model.playRun;
    plan.from=model.pos;plan.due=target;
    for(int i=0;i<2;i++)if(selectedLane(i)){
        if(!continuous(i,displays[i].frontAt,target))return;
        auto& slot=plan.slots[i];
        slot.at=model.frameAt(i,target);
        slot.image=slot.at==displays[i].frontAt?displays[i].front:playback::get(i,slot.at);
    }
    ahead=std::move(plan);
    for(int i=0;i<2;i++)if(selectedLane(i)){
        auto& slot=ahead.slots[i];
        if(!slot.image)slot.id=requestFrame(i,slot.at,false,true);
    }
#ifdef LIFEOS_ACCEPTANCE
    ++playbackTrace.issued;
    if(due<model.pos&&(model.frameAt(0,due)!=model.frameAt(0,target)||
                       model.frameAt(1,due)!=model.frameAt(1,target)))++playbackTrace.skipped;
#endif
}
static void scheduleFrames(){
    // During continuous play finish the current pair before skipping ahead.
    // During scrubbing supersede obsolete GOP work immediately.
    if(model.measuring||!model.timelineReady)return;
    thumbnails.sync();
    if(useAhead())return;
    // A restart at the beginning must never flash the previous end frame.
    if(model.playing&&(displays[0].frontAt>model.pos||displays[1].frontAt>model.pos)){
        for(int i=0;i<2;i++){
            if(displays[i].pending)playback::expect(i,0);
            displays[i]=Display{};
        }
    }
    const bool playingPair=model.playing&&!complete();
    for(int m=0;m<2;m++){
        auto& d=displays[m];
        int64_t at=(model.lane==2||model.lane==m)?model.frameAt(m,model.pos):-1;
        if(at<0){
            if(d.pending)playback::expect(m,0);
            d=Display{};model.frameError[m].clear();
            continue;
        }
        if(playingPair||d.target==at)continue;
        if(d.pending)playback::expect(m,0);
        d.target=at;d.pending=0;d.failure.clear();
        d.next=d.frontAt==at&&d.front?d.front:playback::get(m,at);
        if(!d.next)d.pending=request(m,at,false);
    }
    if(!complete()){
        if(pendingSince<0)pendingSince=ms();
        return;
    }
    publish();
    if(thumbId)return;
    // Bound work even if a large source exceeds the texture budget, a frame
    // fails to decode, or several hits refer to the same physical picture.
    for(size_t i=0;i<thumbnails.count;i++){
        if(thumbnails.attempted[i])continue;
        thumbnails.attempted[i]=true;
        auto [lane,at]=thumbnails.keys[i];
        if(playback::get(lane,at,true))continue;
        thumbAt=at;thumbScreen=lane;thumbId=request(lane,at,true);
        break;
    }
}
