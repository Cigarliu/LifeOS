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
static std::set<std::pair<int,int64_t>> missing;
static bool dirty=false;
static void repaint(){dirty=true;}
static void forgetFrames(){
    for(auto& d:displays)d=Display{};
    missing.clear();thumbId=0;decoder.clear();
    playback::clear();
}
#ifdef LIFEOS_ACCEPTANCE
static bool parityRendering=false;
#endif
static Picture picture(int m,int64_t at,bool thumb){
    if(m<0||m>1||at<0)return {};
#ifdef LIFEOS_ACCEPTANCE
    if(thumb&&parityRendering)return displays[m].front;
#endif
    return thumb?playback::get(m,at,true):displays[m].front;
}
static int64_t request(int m,int64_t at,bool small){
    auto id=++requestId;
    if(!small)playback::expect(m,id);
    send("{\"cmd\":\"frame\",\"m\":"+std::to_string(m)+",\"t\":"+std::to_string(at)
        +",\"thumb\":"+(small?"true":"false")+",\"id\":"+std::to_string(id)+"}");
    return id;
}
static bool complete(){return !displays[0].pending&&!displays[1].pending;}
static void publish(){
    if(!complete())return;
    for(int m=0;m<2;m++){
        auto& d=displays[m];
        d.front=d.next;d.frontAt=d.target;
        model.frameError[m]=d.failure;
    }
}
static void acceptFrame(const Json& j){
    auto id=j["id"].num();
    if(id<=0)return;
    if(id==thumbId){
        if(!playback::get(thumbScreen,thumbAt,true)){
            if(missing.size()>=128)missing.clear();
            missing.emplace(thumbScreen,thumbAt);
        }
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
    if(!complete())return;
    publish();
    if(thumbId)return;
    auto thumb=[](int lane,int64_t t){
        auto at=model.frameAt(lane,t);
        if(at<0||missing.count({lane,at})||playback::get(lane,at,true))return false;
        thumbAt=at;thumbScreen=lane;thumbId=request(lane,at,true);return true;
    };
    if(model.onSearch()){
        for(int i=model.resultOffset;i<int(model.results.size())&&i<model.resultOffset+model.visibleResults;i++){
            auto& r=model.results[i];if(thumb(r.thumbLane,r.t))break;
        }
    }else if(model.hoverTime>=0)thumb(model.hoverLane,model.hoverTime);
}
