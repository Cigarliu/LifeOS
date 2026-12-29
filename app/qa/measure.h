#pragma once
// Opt-in acceptance binary, opened against the read-only archive. Exercise the
// normal presenter, never capture a desktop or serialize user content. All
// timestamps below are elapsed intervals, never real archive positions.
namespace measurement {
static bool stress=false;
extern "C" void benchmark_stress(){stress=true;}
// The only writer is the archive worker. Read the per-request totals via
// SRW lock after final presentation so cancellation cannot race teardown.
static SRWLOCK probeLock=SRWLOCK_INIT;
static double totals[3]{};
static unsigned frameSamples=0;
// Keep only the first bounded, non-content diagnostic per lane across
// the run. The native detail contains enum names, HRESULT and GOP ordinals.
// The synthetic decoder PTS starts from zero at each IDR.
static string firstRetry[2];
extern "C" void benchmark_retry(int lane,int kind,const char* detail){
    if(lane<0||lane>1)return;
    const char* label=kind==1?"MFT":kind==2?"预读上限":kind==3?"帧序号":"输入或读取";
    string text=label;
    if(kind==1||kind==2){
        text+=" · ";
        for(size_t i=0;detail&&i<255&&detail[i];++i){
            char c=detail[i];
            if(c>=' '&&c<='~'&&c!='<'&&c!='>'&&c!='&')text+=c;
        }
    }
    AcquireSRWLockExclusive(&probeLock);
    if(firstRetry[lane].empty())firstRetry[lane].swap(text);
    ReleaseSRWLockExclusive(&probeLock);
}
extern "C" void benchmark_frame(double sql,double decrypt,double rest){
    AcquireSRWLockExclusive(&probeLock);
    totals[0]+=sql;totals[1]+=decrypt;totals[2]+=rest;++frameSamples;
    ReleaseSRWLockExclusive(&probeLock);
}
static double cpuTime(){
    FILETIME start,exit,kernel,user;
    if(!GetProcessTimes(GetCurrentProcess(),&start,&exit,&kernel,&user))return -1;
    auto value=[](FILETIME f){return (uint64_t(f.dwHighDateTime)<<32)|f.dwLowDateTime;};
    return double(value(kernel)+value(user))/10000.;
}
static double cpuShare(double initial,double wall){
    auto n=GetActiveProcessorCount(ALL_PROCESSOR_GROUPS);
    double end=cpuTime();
    return n&&initial>=0&&end>=initial&&wall>0?(end-initial)*100./n/wall:-1;
}
static double percentile(vector<double> x,double q){
    if(x.empty())return -1;
    std::sort(x.begin(),x.end());
    return x[size_t(std::ceil(q*x.size()))-1];
}
static int processCount(){
    auto snap=CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS,0);
    if(snap==INVALID_HANDLE_VALUE)return -1;
    PROCESSENTRY32W e{};e.dwSize=sizeof(e);
    int n=-1;
    if(Process32FirstW(snap,&e)){
        n=1;
        do{if(e.th32ParentProcessID==GetCurrentProcessId())++n;}
        while(Process32NextW(snap,&e));
    }
    CloseHandle(snap);return n;
}
static double productionSize(){
    wchar_t path[32768]{};
    auto n=GetModuleFileNameW(nullptr,path,32768);
    if(!n||n>=32768)return -1;
    std::error_code error;
    auto file=fs::path(path).parent_path()/L"LifeOS.exe";
    auto bytes=fs::file_size(file,error);
    return error?-1:double(bytes);
}
struct Session {
    enum class Phase { Open, Seek, Drag, Prime, Play, Done };
    Phase phase=Phase::Open;
    double started=ms(), issued=0, cpu0=-1, wall0=0, cpuOps=-1, cpuPlay=-1;
    double playTime=0, dragRate=-1, uiRate=-1, pairRate=-1, possible=-1, lastPresent=0;
    double peakWs=-1,privateBytes=-1, sampled=-1000, longest=0, dragWall=0;
    double phaseCommit[6]={-1,-1,-1,-1,-1,-1};
    int processes=-1,width=0,height=0,frameCount=0,pairs=0,loops=0,dragsWithChange=0;
    int64_t first=0,end=0,target=0,prev[2]{},source[2]{},sourceAt=0;
    bool haveTelemetry=false,software=false,processFailure=false,decodeError=false;
    DWORD pdh=ERROR_IO_PENDING;
    telemetry::Sample gpuPeak;
    vector<double> feedback,ready,warm,seeks,drags,delta;
    vector<double> devices,timelines,requests,decodes,presents,canvases,firstDecoder;
    vector<double> dragDecode,dragSubmit,dragFlush,privateOpen;
    bool wrapping=false;
    int reused=0, updates[2]{};
    int64_t priorFrame[2]{};
    uint64_t beforePresent=0,dragPresents=0;
    const size_t cycles=stress?100:6;
    uint32_t seed=0x5a7c30fb;
    // Longest uninterrupted overlap. Adjacent app segments on either screen
    // belong to the same interval. Never jump across a recorded break.
    void overlap(){
        const auto& a=model.runs[0];const auto& b=model.runs[1];
        int64_t start=-1,stop=-1;
        for(size_t i=0,j=0;i<a.size()&&j<b.size();){
            auto x=std::max(a[i].a,b[j].a),y=std::min(a[i].b,b[j].b);
            if(y>x){
                if(x>stop)start=x;
                stop=y;
                if(y-start>=end-first){first=start;end=y;}
            }
            if(a[i].b<b[j].b)++i;else ++j;
        }
    }
    void processSample(){
        int n=processCount();
        if(n<0)processFailure=true;
        processes=std::max(processes,n);
    }
    void sample(bool force=false){
        if(!force&&ms()-sampled<180)return;
        sampled=ms();
        PROCESS_MEMORY_COUNTERS_EX mem{};
        mem.cb=sizeof(mem);
        if(GetProcessMemoryInfo(GetCurrentProcess(),reinterpret_cast<PROCESS_MEMORY_COUNTERS*>(&mem),sizeof mem)){
            peakWs=std::max(peakWs,mem.PeakWorkingSetSize/1048576.);
            const double commit=mem.PrivateUsage/1048576.;
            privateBytes=std::max(privateBytes,commit);
            auto& high=phaseCommit[static_cast<unsigned>(phase)];
            high=std::max(high,commit);
        }
        auto v=telemetry::poll();
        if(v.status!=ERROR_IO_PENDING)pdh=v.status;
        if(v.status==0)haveTelemetry=true;
        auto peak=[](double& a,double b){a=std::max(a,b);};
        peak(gpuPeak.dedicated,v.dedicated);peak(gpuPeak.shared,v.shared);
        peak(gpuPeak.decode,v.decode);peak(gpuPeak.processing,v.processing);
        peak(gpuPeak.copy,v.copy);peak(gpuPeak.gpu3d,v.gpu3d);
    }
    static string fmt(double value,int precision=2){
        if(value<0||!std::isfinite(value))return "缺测";
        std::ostringstream s;s<<std::fixed<<std::setprecision(precision)<<value;return s.str();
    }
    void report(const char* reason){
        phase=Phase::Done;model.playing=false;sample(true);processSample();
        auto stats=playback::stats();
        auto counted=stats.direct+stats.staged;
        bool completed=playTime>=30000&&!decodeError;
        int pass=0,fail=0,missing=0;
        std::ostringstream rows;
        auto row=[&](const char* name,double val,const char* unit,const char* limit,
                     bool covered,bool within,int precision=2){
            bool known=covered&&val>=0&&std::isfinite(val);
            if(!known)++missing;else if(!within)++fail;else ++pass;
            rows<<"<tr><td>"<<name<<"</td><td>"<<fmt(val,precision)<<" "<<unit<<"</td><td>"<<limit
                <<"</td><td class='"<<(!known?"na":within?"ok":"bad")<<"'>"
                <<(!known?"待验证":within?"通过":"未通过")<<"</td></tr>";
        };
        auto info=[&](const char* name,double val,const char* unit,int precision=2){
            rows<<"<tr><td>"<<name<<"</td><td>"<<fmt(val,precision)<<" "<<unit
                <<"</td><td colspan='2'>"<<(val<0?"缺测":"观察项")<<"</td></tr>";
        };
        double initial=ready.empty()?-1:ready[0],hot=percentile(warm,.95),firstPaint=percentile(feedback,1);
        double p95=percentile(drags,.95),maxGap=percentile(delta,1);
        auto size=productionSize();
        row("首次视觉反馈 · 最慢",firstPaint,"ms","≤ 50",feedback.size()==cycles,firstPaint<=50);
        row("进程内首次打开 · 首帧",initial,"ms","≤ 300",!ready.empty(),initial<=300);
        row("连续重开 · P95",hot,"ms","≤ 150",warm.size()+1==cycles,hot<=150);
        row("进程与直接子进程 · 抽样",processes,"个","1",completed&&!processFailure,processes==1,0);
        row("工作集峰值",peakWs,"MiB","≤ 200",completed,peakWs<=200);
        row("私有提交 · 抽样峰值",privateBytes,"MiB","≤ 350",completed,privateBytes<=350);
        row("呼出成功次数",double(ready.size()),"次",stress?"100":"6",true,ready.size()==cycles,0);
        info("呼出阶段私有提交峰值",phaseCommit[0],"MiB");
        info("随机定位私有提交峰值",phaseCommit[1],"MiB");
        info("双屏拖动私有提交峰值",phaseCommit[2],"MiB");
        info("定位首帧私有提交峰值",phaseCommit[3],"MiB");
        info("持续回放私有提交峰值",phaseCommit[4],"MiB");
        info("图形设备复用",reused,"次",0);
        if(!privateOpen.empty()){
            info("首轮私有提交",privateOpen.front(),"MiB");
            info("末轮私有提交",privateOpen.back(),"MiB");
            if(stress&&privateOpen.size()==cycles)info("第 10 轮至末轮私有提交增长",std::max(0.,privateOpen.back()-privateOpen[9]),"MiB");
        }
        info("首个 MFT 初始化 P95",percentile(firstDecoder,.95),"ms");
        info("目标双屏就绪 P95",percentile(dragDecode,.95),"ms");
        info("双屏就绪至提交 P95",percentile(dragSubmit,.95),"ms");
        info("提交后等待 DWM P95",percentile(dragFlush,.95),"ms");
        info("拖动总提交次数",double(dragPresents),"次",0);
        AcquireSRWLockShared(&probeLock);
        double n=frameSamples,sql=totals[0],decrypt=totals[1],rest=totals[2];
        ReleaseSRWLockShared(&probeLock);
        info("成功取帧请求",n,"次",0);
        info("每请求 · SQLite 查询均值",n?sql/n:-1,"ms",3);
        info("每请求 · DPAPI 解密均值",n?decrypt/n:-1,"ms",3);
        info("每请求 · 解码、缓存与其余处理均值",n?rest/n:-1,"ms",3);
        info("定位与拖动 CPU",cpuOps,"%");info("60× 回放 CPU",cpuPlay,"%");
        info("随机双屏定位 P50",percentile(seeks,.5),"ms");info("随机双屏定位 P95",percentile(seeks,.95),"ms");
        info("双屏拖动 P50",percentile(drags,.5),"ms");
        bool dragComplete=drags.size()==40&&dragsWithChange==40;
        row("双屏拖动 P95",p95,"ms","≤ 33.3",dragComplete,p95<=33.3);
        row("双屏拖动吞吐",dragRate,"步/s","≥ 45",dragComplete,dragRate>=45);
        info("双屏均变化的拖动步数",dragsWithChange,"/ 40",0);
        row("持续播放时长",playTime/1000.,"s","≥ 30",playTime>0,completed);
        info("素材时间戳更新上限",possible,"组/s");
        for(int i=0;i<2;i++)info(i?"副屏实际换画":"主屏实际换画",playTime>0?updates[i]*1000./playTime:-1,"帧/s");
        // Only the synthetic fixture guarantees eligible low-delay AVC GOPs.
        // Personal history may legitimately consist of stills or reordered HEVC.
        if(stress){
            row("顺序续解",double(stats.sequential),"次","> 0",completed,stats.sequential>0,0);
            row("解码回退重试",double(stats.retries),"次","0",completed,stats.retries==0,0);
            row("相对逐帧重解少送",double(stats.avoided),"包","> 0",completed,stats.avoided>0,0);
        }else{
            info("顺序续解",double(stats.sequential),"次",0);
            info("解码回退重试",double(stats.retries),"次",0);
            info("相对逐帧重解少送",double(stats.avoided),"包",0);
        }
        for(int i=0;i<2;++i){
            char issue[384]{};
            AcquireSRWLockShared(&probeLock);
            std::snprintf(issue,sizeof issue,"%s",firstRetry[i].c_str());
            ReleaseSRWLockShared(&probeLock);
            if(*issue)rows<<"<tr><td>屏 "<<i+1<<" 首次续解回退</td><td colspan='3'>"<<issue<<"</td></tr>";
        }
        info("实际输入压缩包",double(stats.submitted),"包",0);
        info("末次纹理缓存预算",stats.budget/1048576.,"MiB");
        row("60× 双屏同步换画",pairRate,"组/s","≥ 28",completed&&possible>=28&&loops==0,pairRate>=28);
        row("UI 提交频率",uiRate,"Hz","≥ 58",completed,uiRate>=58);
        info("UI 提交间隔 P95",percentile(delta,.95),"ms");
        row("UI 最长提交间隔",maxGap,"ms","≤ 33.3",completed,maxGap<=33.3);
        row("D3D11 设备",software||stats.warps?1:0,"WARP","0",!ready.empty(),!software&&!stats.warps,0);
        row("纹理直通率",counted?100.*stats.direct/counted:-1,"%","100",completed&&!software&&!stats.warps,
            stats.staged==0&&stats.direct>0);
        info("D3D11 处理",double(stats.direct),"次",0);info("CPU 回退",double(stats.staged),"次",0);
        info("缓存驻留纹理",double(stats.bytes)/1048576.,"MiB");
        row("专用显存峰值",gpuPeak.dedicated,"MiB","须有效",completed&&haveTelemetry,true);
        row("共享显存峰值",gpuPeak.shared,"MiB","须有效",completed&&haveTelemetry,true);
        info("Video Decode 峰值",gpuPeak.decode,"%");info("Video Processing 峰值",gpuPeak.processing,"%");
        info("3D 峰值",gpuPeak.gpu3d,"%");info("Copy 峰值",gpuPeak.copy,"%");
        row("便携正式版体积",size,"B","≤ 5,532,160",size>0,size<=5532160,0);
        std::ofstream file(stress?"LifeOS-052-stress.html":"LifeOS-052-results.html",std::ios::trunc|std::ios::binary);
        file<<R"HTML(<!doctype html><html lang="zh-CN"><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>LifeOS 0.5.2 · 双屏回放</title><style>
body{margin:0 auto;max-width:850px;padding:44px 4vw;background:#f2f5fa;color:#18273d;font:15px/1.7 "Segoe UI","Microsoft YaHei",sans-serif}
h1{font-size:30px;letter-spacing:-.6px;margin:12px 0}small,p,details{color:#50647e}table{border-collapse:collapse;width:100%;background:white;border-radius:13px;overflow:hidden;font-variant-numeric:tabular-nums}
td,th{padding:10px 14px;text-align:right;border-bottom:1px solid #e7edf5}th{background:#233655;color:#fff}td:first-child,th:first-child{text-align:left}.ok{color:#007658}.na{color:#935909}.bad{color:#c23924}summary{cursor:pointer;margin-top:22px}details{overflow-wrap:anywhere}
</style><small>LifeOS 0.5.2　/　Windows 原生回放　/　只读实测</small><h1>双屏回放表现</h1>)HTML";
        file<<(stress?"<p>隔离压力测试 · 合成 1080p AVC 双轨，每屏 930 帧，重复短 GOP。未读取个人历史。</p>":"<p>个人历史 · 最长连续双屏片段，只读播放。</p>");
        file<<"<b>"<<reason<<" · "<<(fail?"存在未达标项":missing?"仍有指标待验证":"本页性能门槛已通过")
            <<"</b><p>"<<pass<<" 项通过　"<<fail<<" 项未通过　"<<missing<<" 项待验证</p>"
            <<"<p>画布 "<<width<<" × "<<height<<"　最长双屏重叠 "<<fmt(longest/1000.,1)
            <<" s　回放循环 "<<loops<<" 次　PDH 末次状态 "<<pdh<<"　GPU 转换 HRESULT "<<stats.failure
            <<"</p><table><tr><th>测量项目</th><th>本机结果</th><th>目标</th><th>判定</th></tr>"<<rows.str()<<"</table>";
        file<<"<p>未导出画面、识别文本、应用名或历史时间。首次打开计时从创建回溯界面开始，"
              "不含操作系统启动进程。重开会释放画面与解码器，短时复用图形设备。展开的首帧里程碑从发起呼出累计，不能相加。每次定位前清空纹理缓存。"
              "定位与拖动等待双屏目标画面提交及 DWM 刷新，拖动每步前进 6 秒。CPU 按全机归一化。</p>"
              "<p>60× 播放统计实际提交的 UI 帧与左右屏时间戳均有变化的已提交画面，无法证明物理显示器逐帧扫描。"
              "静态画面复用、双屏连续历史不足 30 分钟导致循环、或源素材更新上限低于目标时，相关指标仅供参考。"
              "引擎利用率按当前进程每秒采样，缺少某类引擎实例不代表占用为零。设备直通率仅反映目标画面转换。"
              "本页只评估前台性能，完整验收另需视觉、交互、后台与长期稳定性测试。</p>";
        auto series=[&](const char* label,const vector<double>& values){
            file<<"<details><summary>"<<label<<" · "<<values.size()<<" 个样本（ms）</summary>";
            for(auto v:values)file<<fmt(v,3)<<" ";
            file<<"</details>";
        };
        series("反馈",feedback);series("就绪",ready);series("随机定位",seeks);series("双屏拖动",drags);series("播放 UI 间隔",delta);
        series("设备就绪",devices);series("时间轴就绪",timelines);series("申请首帧",requests);
        series("画布就绪",canvases);series("首画面解码就绪",decodes);series("首画面提交",presents);
        series("拖动至双屏就绪",dragDecode);series("拖动提交阶段",dragSubmit);series("等待桌面合成",dragFlush);
        file<<"<p>每请求均值覆盖所有成功取帧，包括缓存命中。续解和纹理计数仅统计最后一次打开。拖动等待包含提交后的 DwmFlush。未达到条件的结果不能作为硬件通过依据。</p>";
        if(!privateOpen.empty()){file<<"<details><summary>每次打开私有提交（MiB）</summary>";for(auto v:privateOpen)file<<fmt(v)<<" ";file<<"</details>";}
        file<<"</html>";file.close();
        PostQuitMessage(file?0:14);
    }
    bool matched()const{
        if(!complete()||dirty||lastDraw<issued)return false;
        for(int m=0;m<2;m++){
            auto expected=model.frameAt(m,target);
            if(expected<0||displays[m].frontAt!=expected||!displays[m].front)return false;
        }
        return true;
    }
    void moveTo(int64_t t){
        target=t;issued=ms();beforePresent=presentCount;model.move(t);repaint();
    }
    void seek(){
        // Stable spread across the available contiguous span, independent of wall-clock dates.
        seed=1664525u*seed+1013904223u;
        forgetFrames();
        moveTo(first+int64_t((end-first-1)*(double(seed)/4294967296.)));
    }
    void countSource(int64_t to){
        if(to<=sourceAt)return;
        for(int m=0;m<2;m++){
            auto& times=model.times[m];
            source[m]+=std::upper_bound(times.begin(),times.end(),to)-
                       std::upper_bound(times.begin(),times.end(),sourceAt);
        }
        sourceAt=to;
    }
    void run(){
        if(phase==Phase::Done)return;
        if(!open||locked){report("测试已取消");return;}
        double now=ms();
        if(now-started>168000){report("超过测试时限");return;}
        if(!entered||!model.timelineReady)return;
        sample();
        if(phase==Phase::Open){
            if(intro::cover||GetTickCount64()-intro::reveal<220)return;
            width=surface.width;height=surface.height;
            if(!model.haveFrames()){report("未找到可用历史，请先在 LifeOS 中记录双屏画面");return;}
            if(!displays[model.lane==1?1:0].front){report("首次回放未能取得有效画面");return;}
            devices.push_back(opening.graphics);timelines.push_back(opening.timeline);
            requests.push_back(opening.requested);canvases.push_back(opening.canvas);
            decodes.push_back(opening.decoded);presents.push_back(opening.presented);
            if(opening.reused)++reused;
            auto d=playback::stats().firstDecoderMs;
            if(d>0)firstDecoder.push_back(d);
            PROCESS_MEMORY_COUNTERS_EX mem{};mem.cb=sizeof(mem);
            if(GetProcessMemoryInfo(GetCurrentProcess(),reinterpret_cast<PROCESS_MEMORY_COUNTERS*>(&mem),sizeof mem))
                privateOpen.push_back(mem.PrivateUsage/1048576.);
            ready.push_back(intro::readyMs);
            if(intro::painted)feedback.push_back(intro::feedbackMs);
            if(ready.size()>1)warm.push_back(intro::readyMs);
            software|=playback::stats().warps!=0;
            processSample();
            if(ready.size()<cycles){dismiss();launch();return;}
            overlap();longest=double(end-first);
            if(end-first<246000){
                report("连续双屏历史不足 4 分 06 秒，无法完成 40 步双屏拖动。建议先记录至少 31 分钟");return;
            }
            telemetry::start();
            model.lane=2;model.zoom=1;model.sheet="-";model.large=false;
            cpu0=cpuTime();wall0=ms();phase=Phase::Seek;seek();return;
        }
        if(phase!=Phase::Play){
            if(!matched()){
                if(now-issued>8000){decodeError=true;report("双屏画面未按时就绪");}
                return;
            }
            const auto preFlush=ms();
            if(FAILED(DwmFlush())){report("DWM 刷新失败");return;}
            now=ms();
            if(phase==Phase::Seek){
                seeks.push_back(now-issued);
                if(seeks.size()<20){seek();return;}
                phase=Phase::Prime;moveTo(first);return;
            }
            if(phase==Phase::Prime&&drags.empty()){
                prev[0]=displays[0].frontAt;prev[1]=displays[1].frontAt;
                phase=Phase::Drag;dragWall=ms();moveTo(first+6000);return;
            }
            if(phase==Phase::Drag){
                if(lastPairReady>=issued&&lastPairReady<=lastDraw){
                    dragDecode.push_back(lastPairReady-issued);
                    dragSubmit.push_back(lastDraw-lastPairReady);
                }
                dragPresents+=presentCount-beforePresent;
                dragFlush.push_back(now-preFlush);
                drags.push_back(now-issued);
                if(prev[0]!=displays[0].frontAt&&prev[1]!=displays[1].frontAt)++dragsWithChange;
                prev[0]=displays[0].frontAt;prev[1]=displays[1].frontAt;
                if(drags.size()<40){moveTo(target+6000);return;}
                dragRate=40000./(now-dragWall);cpuOps=cpuShare(cpu0,now-wall0);
                phase=Phase::Prime;moveTo(first);return;
            }
            processSample();sample(true);
            prev[0]=displays[0].frontAt;prev[1]=displays[1].frontAt;
            priorFrame[0]=prev[0];priorFrame[1]=prev[1];
            sourceAt=first;delta.reserve(2400);phase=Phase::Play;
            cpu0=cpuTime();wall0=lastPresent=ms();
            model.rate=60;model.act("space");repaint();return;
        }
        if(lastDraw<=lastPresent)return;
        ++frameCount;delta.push_back(lastDraw-lastPresent);lastPresent=lastDraw;
        auto& a=displays[0];auto& b=displays[1];
        if(!a.failure.empty()||!b.failure.empty()){decodeError=true;report("播放期间解码失败");return;}
        if(wrapping&&a.frontAt<=model.pos&&b.frontAt<=model.pos)wrapping=false;
        for(int i=0;i<2;i++)if(!wrapping&&displays[i].front&&displays[i].frontAt>priorFrame[i]){
            ++updates[i];priorFrame[i]=displays[i].frontAt;
        }
        if(!wrapping&&a.front&&b.front&&prev[0]<a.frontAt&&prev[1]<b.frontAt){
            ++pairs;prev[0]=a.frontAt;prev[1]=b.frontAt;
        }
        countSource(std::min(model.pos,end-1));
        playTime=lastPresent-wall0;
        if(playTime>=30000){
            cpuPlay=cpuShare(cpu0,playTime);
            uiRate=1000.*frameCount/playTime;pairRate=1000.*pairs/playTime;
            possible=1000.*std::min(source[0],source[1])/playTime;
            report("已完成双屏实测");return;
        }
        if(!model.playing||model.pos>=end-1){
            ++loops;wrapping=true;
            for(int i=0;i<2;i++)prev[i]=priorFrame[i]=model.frameAt(i,first);
            model.move(first);model.act("space");sourceAt=first;repaint();
        }
    }
};
}
static void measureStep(){
    static measurement::Session run;
    run.run();
}
