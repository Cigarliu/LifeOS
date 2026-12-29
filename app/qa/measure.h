#pragma once
// Borrow the presenter's current state only for this call. Rust owns the
// measurement session, sampling, thresholds, report and all timing decisions.
struct MeasurementUi {
    double (*now)();
    int64_t (*frameAt)(int,int64_t);
    void (*segment)(int,size_t,int64_t*,int64_t*);
    const int64_t *times[2]; size_t counts[2],runs[2];
    int64_t pos,frontAt[2];
    uint64_t reveal,present,trace[4];
    double lastDraw,pairReady,ready,feedback,milestones[6];
    int width,height,lane;
    bool open,locked,entered,timeline,cover,have,painted,reused,playing,complete,dirty,front[2],failure[2];
};
static_assert(sizeof(MeasurementUi)==256);
extern "C" int benchmark_step(const MeasurementUi*,int64_t*);
extern "C" void benchmark_issued(double);
static void measureStep() {
    MeasurementUi ui{ms,
        [](int m,int64_t at){return model.frameAt(m,at);},
        [](int m,size_t i,int64_t* a,int64_t* b){const auto& r=model.runs[m][i];*a=r.a;*b=r.b;},
        {model.times[0].data(),model.times[1].data()},{model.times[0].size(),model.times[1].size()},
        {model.runs[0].size(),model.runs[1].size()},model.pos,{displays[0].frontAt,displays[1].frontAt},
        intro::reveal,presentCount,{playbackTrace.issued,playbackTrace.published,playbackTrace.late,playbackTrace.skipped},
        lastDraw,lastPairReady,intro::readyMs,intro::feedbackMs,
        {opening.graphics,opening.timeline,opening.requested,opening.canvas,opening.decoded,opening.presented},
        int(surface.width),int(surface.height),int(model.lane),open,locked,entered,model.timelineReady,
        bool(intro::cover),model.haveFrames(),bool(intro::painted),opening.reused,model.playing,complete(),dirty,
        {bool(displays[0].front),bool(displays[1].front)},{!displays[0].failure.empty(),!displays[1].failure.empty()}};
    int64_t target=0;
    switch(benchmark_step(&ui,&target)){
    case 1: dismiss();launch();break;
    case 6: model.lane=2;model.zoom=1;model.sheet="-";model.large=false;[[fallthrough]];
    case 2: forgetFrames();[[fallthrough]];
    case 3: benchmark_issued(ms());model.move(target);repaint();break;
    case 4: model.rate=60;model.act("space");repaint();break;
    case 5: model.move(target);model.act("space");repaint();break;
    case -1: model.playing=false;PostQuitMessage(0);break;
    case -2: model.playing=false;PostQuitMessage(14);break;
    }
}
