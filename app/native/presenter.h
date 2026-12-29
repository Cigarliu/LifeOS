#pragma once
// Only the UI thread swaps front images. The history worker returns metadata
// and keeps the surfaces in the capped texture cache. A stale completion can
// never overwrite a newer selection or be mistaken for the other display.
using Picture=ComPtr<ID3D11Texture2D>;
struct Display {
    int64_t frontAt=-1, target=-1, pending=0;
    Picture front,next;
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
            ThumbKey key{lane,model.frameAt(lane,t)};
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
        }else if(model.hoverTime>=0)include(model.hoverLane,model.hoverTime);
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
static void forgetFrames(){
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
static int64_t request(int m,int64_t at,bool small){
    auto id=++requestId;
    if(!small){
        if(!entered&&opening.requested<0)opening.requested=intro::elapsed();
        playback::expect(m,id);
    }
    send("{\"cmd\":\"frame\",\"m\":"+std::to_string(m)+",\"t\":"+std::to_string(at)
        +",\"thumb\":"+(small?"true":"false")+",\"id\":"+std::to_string(id)+"}");
    return id;
}
static bool complete(){return !displays[0].pending&&!displays[1].pending;}
static void publish(){
    if(!complete())return;
    bool changed=pendingSince>=0||pairedPosition!=model.pos;
    for(int m=0;m<2;m++){
        auto& d=displays[m];
        changed|=d.frontAt!=d.target;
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
    if(id==thumbId){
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
static void scheduleFrames(){
    // During continuous play finish the current pair before skipping ahead.
    // During scrubbing supersede obsolete GOP work immediately.
    if(model.measuring||!model.timelineReady)return;
    thumbnails.sync();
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
