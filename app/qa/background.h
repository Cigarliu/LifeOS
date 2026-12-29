#pragma once
// QA only. Sample counters on one existing process handle. No archive, IPC,
// capture session, UI automation or network service is involved.
#include <algorithm>
#include <chrono>
#include <cmath>
#include <cstdint>
#include <filesystem>
#include <iomanip>
#include <sstream>
#include <string>
#include <vector>
#ifdef _WIN32
#include <windows.h>
#include <tlhelp32.h>
#include <psapi.h>
#endif

namespace background {
struct Row {
    double end, wall, cpuMs, percent, ws, commit; // elapsed times in milliseconds
};
struct Stats { double mean=0,p95=0,peak=0; };
struct Run {
    unsigned cores;
    std::vector<Row> rows;
    double total() const {return rows.empty()?0:rows.back().end;}
    bool append(double end,double cpuMs,double ws,double commit){
        double wall=end-total();
        if(!cores||wall<500||wall>1500||cpuMs<0||ws<0||commit<0)return false;
        rows.push_back({end,wall,cpuMs,100.*cpuMs/cores/wall,ws,commit});
        return true;
    }
    Stats summarize(double Row::*field)const{
        std::vector<double> values;
        double sum=0;
        for(const auto& r:rows){sum+=r.wall*(r.*field);values.push_back(r.*field);}
        std::sort(values.begin(),values.end());
        return {sum/total(),values[(values.size()*95+99)/100-1],values.back()};
    }
    // Integrate measured rates over actual wall time. Under the piecewise
    // constant-rate assumption an extremum touches a sample boundary.
    double worst(double width)const{
        double best=0;
        auto window=[&](double start){
            if(start<0||start+width>total())return;
            double sum=0;
            for(const auto& r:rows){
                double overlap=std::min(r.end,start+width)-std::max(r.end-r.wall,start);
                if(overlap>0)sum+=overlap*r.percent;
            }
            best=std::max(best,sum/width);
        };
        window(0);
        for(const auto& r:rows){window(r.end);window(r.end-width);}
        return best;
    }
    std::string html(int round=0)const{
        if(rows.size()!=120||total()<120000)return {};
        const auto cpu=summarize(&Row::percent), ws=summarize(&Row::ws), commit=summarize(&Row::commit);
        const auto ten=worst(10000), minute=worst(60000);
        // Rank by the measured per-interval CPU rate, then account for the
        // actual CPU time, including irregular wall intervals and idle samples.
        auto ranked=rows;
        std::stable_sort(ranked.begin(),ranked.end(),[](const Row& a,const Row& b){return a.percent>b.percent;});
        double allMs=0,overMs=0,topMs=0;
        size_t above=0;
        for(size_t i=0;i<ranked.size();++i){
            auto& r=ranked[i];
            allMs+=r.cpuMs;
            if(i<6)topMs+=r.cpuMs;
            if(r.percent>2){++above;overMs+=r.cpuMs;}
        }
        auto share=[&](double part){return allMs>0?part*100/allMs:0.;};
        std::ostringstream out;
        out.imbue(std::locale::classic());
        out<<std::fixed<<std::setprecision(3);
        if(round<=1)out<<R"(<!doctype html><html lang="zh-CN"><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'">
<title>LifeOS · 后台占用实测</title>
<style>body{max-width:940px;margin:32px auto;padding:0 18px;font:15px/1.7 system-ui,'Microsoft YaHei';color:#182940;background:#f6f8fc;font-variant-numeric:tabular-nums}
h1{font-size:25px}h2,summary{font-weight:600;font-size:18px}small,p{color:#53667c}table{border-collapse:collapse;width:100%;background:white}th,td{padding:8px;border-bottom:1px solid #e3eaf2;text-align:right}th:first-child,td:first-child{text-align:left}th{background:#eaf0f7;position:sticky;top:0}svg{width:100%;background:white}text{fill:#53667c;font-size:12px}details{overflow:auto}summary{cursor:pointer}strong{color:#086f63}em,.over td:nth-child(4){color:#b14423;font-style:normal;font-weight:bold}</style>
<h1>LifeOS 0.6.4 · 后台占用实测</h1>)";
        if(round)out<<"<h2>第 "<<round<<" 轮　/　3</h2>";
        out<<(cpu.mean<=2&&minute<=2&&cpu.p95<=2?"<strong>CPU 达标</strong>":"<em>CPU 未达标</em>")
           <<"　平均、最差连续 60 秒和逐秒 P95 均须 ≤ 2%。<br>"
           <<(ws.mean<=120?"<strong>工作集达标</strong>":"<em>工作集未达标</em>")
           <<"　平均工作集须 ≤ 120 MiB。<p>采样 "<<total()/1000
           <<" 秒 · "<<cores<<" 个逻辑处理器 · 120 次采样。仅统计同目录运行的 LifeOS.exe 本进程。</p>"
           <<"<table><tr><th>指标<th>时间加权均值<th>P95<th>峰值";
        auto line=[&](const char* name,Stats v){out<<"<tr><td>"<<name<<"<td>"<<v.mean<<"<td>"<<v.p95<<"<td>"<<v.peak;};
        line("CPU (%)",cpu);line("工作集 (MiB)",ws);line("私有提交 (MiB)",commit);
        out<<"</table><p>最差连续 10 秒 "<<ten<<"%　最差连续 60 秒 "<<minute
           <<"%　单次超过 2% 的样本 "<<above<<" / 120（"<<above*100./120<<"%）</p>"
           <<"<p>CPU 占用最高的 6 个样本消耗了进程 CPU 时间的 "<<share(topMs)
           <<"%，超过 2% 的样本消耗了 "<<share(overMs)<<"%。两组样本可能重叠。</p>";
        double top=std::max(3.,std::ceil(cpu.peak));
        auto y=[&](double p){return 177-153*p/top;};
        out<<R"(<svg viewBox="0 0 860 211" role="img" aria-label="每秒 CPU 占用，橙色虚线为百分之二">
<text x="8" y="25">)"<<int(top)<<"%</text><text x='8' y='181'>0%</text>"
           <<"<path stroke='#dae4f1' d='M50 18 V177 H830' fill='none'/><path stroke='#c86531' stroke-dasharray='5,4' d='M50 "
           <<y(2)<<" H830'/><text x='8' y='"<<y(2)+4<<"'>2%</text><polyline fill='none' stroke='#205fc0' stroke-width='2' points='";
        for(const auto& r:rows)out<<50+780*r.end/total()<<","<<y(r.percent)<<" ";
        out<<"'/>";
        for(int i=0;i<=4;i++)out<<"<text text-anchor='middle' x='"<<50+i*195<<"' y='201'>"<<30*i<<" s</text>";
        out<<"</svg><p>每秒读取累计内核及用户 CPU 时间，按实际墙钟间隔和全部逻辑处理器归一化。滚动窗口按各段重叠时长加权，P95 按样本排序取值。橙线为 2%，单次峰值不单独决定达标与否。</p>"
           <<"<p>请保持正常记录，不要打开回溯。此工具无法判断录制状态，未截图、未打开历史库、不联网。私有提交与工作集不能相加。</p>"
           <<"<details><summary>逐秒数据（120 个样本）</summary><table><tr><th>累计秒<th>间隔 ms<th>CPU ms<th>CPU %<th>工作集 MiB<th>私有提交 MiB";
        for(const auto& r:rows)out<<(r.percent>2?"<tr class=over>":"<tr>")<<"<td>"<<r.end/1000
            <<"<td>"<<r.wall<<"<td>"<<r.cpuMs<<"<td>"<<r.percent<<"<td>"<<r.ws<<"<td>"<<r.commit;
        out<<"</table></details>";
        if(!round||round==3)out<<"</html>";
        return out.str();
    }
};

#ifdef _WIN32
struct Native {
    HANDLE h=nullptr;
    Native()=default;
    Native(const Native&)=delete;
    ~Native(){if(h&&h!=INVALID_HANDLE_VALUE)CloseHandle(h);}
};
using Path=std::filesystem::path;
static bool sameFile(const Path& expected,const Path& actual){
    return CompareStringOrdinal(expected.c_str(),-1,actual.c_str(),-1,TRUE)==CSTR_EQUAL;
}
static int locate(const Path& file,Native& found){
    Native snapshot;
    snapshot.h=CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS,0);
    PROCESSENTRY32W entry{};entry.dwSize=sizeof entry;
    DWORD session=0;
    if(snapshot.h==INVALID_HANDLE_VALUE||!Process32FirstW(snapshot.h,&entry)||
       !ProcessIdToSessionId(GetCurrentProcessId(),&session))return 12;
    do{
        DWORD s=0,id=entry.th32ProcessID;
        if(_wcsicmp(entry.szExeFile,L"LifeOS.exe")||!ProcessIdToSessionId(id,&s)||s!=session)continue;
        Native candidate;
        candidate.h=OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION|SYNCHRONIZE,FALSE,id);
        if(!candidate.h||GetProcessId(candidate.h)!=id)continue;
        std::wstring path(32768,L'\0');
        DWORD size=DWORD(path.size());
        if(!QueryFullProcessImageNameW(candidate.h,0,path.data(),&size))continue;
        path.resize(size);
        if(!sameFile(file,path)||WaitForSingleObject(candidate.h,0)!=WAIT_TIMEOUT)continue;
        if(found.h)return 11;
        std::swap(found.h,candidate.h);
    }while(Process32NextW(snapshot.h,&entry));
    return found.h?0:10;
}
static bool snapshotTime(HANDLE h,uint64_t& ticks){
    FILETIME create,exit,kernel,user;
    if(!GetProcessTimes(h,&create,&exit,&kernel,&user))return false;
    auto raw=[](FILETIME v){return (uint64_t(v.dwHighDateTime)<<32)|v.dwLowDateTime;};
    ticks=raw(kernel)+raw(user);
    return true;
}
static bool save(const Path& folder,const std::string& text,bool office){
    if(text.empty())return false;
    auto path=folder/(office?L"LifeOS-064-office.html":L"LifeOS-064-background.html"),temp=path;
    temp+=L".tmp-"+std::to_wstring(GetCurrentProcessId());
    HANDLE file=CreateFileW(temp.c_str(),GENERIC_WRITE,0,nullptr,CREATE_NEW,FILE_ATTRIBUTE_NORMAL,nullptr);
    if(file==INVALID_HANDLE_VALUE)return false;
    DWORD bytes=0;
    bool ok=WriteFile(file,text.data(),DWORD(text.size()),&bytes,nullptr)&&bytes==text.size();
    CloseHandle(file);
    if(ok&&MoveFileExW(temp.c_str(),path.c_str(),MOVEFILE_REPLACE_EXISTING|MOVEFILE_WRITE_THROUGH))return true;
    DeleteFileW(temp.c_str());
    return false;
}
static int measure(bool office=false){
    std::wstring image(32768,L'\0');
    DWORD size=GetModuleFileNameW(nullptr,image.data(),DWORD(image.size()));
    if(!size||size>=image.size())return 12;
    image.resize(size);
    const auto folder=Path(image).parent_path();
    Native process;
    if(auto code=locate(folder/L"LifeOS.exe",process))return code;
    std::string report;
    for(int round=1;round<=(office?3:1);++round){
        Run data{GetActiveProcessorCount(ALL_PROCESSOR_GROUPS),{}};
        uint64_t prior=0;
        if(!data.cores||!snapshotTime(process.h,prior))return 12;
        using Clock=std::chrono::steady_clock;
        const auto start=Clock::now();
        for(int i=1;i<=120;++i){
            const auto due=start+std::chrono::seconds(i);
            while(Clock::now()<due){
                auto ms=std::chrono::duration<double,std::milli>(due-Clock::now()).count();
                auto wait=WaitForSingleObject(process.h,DWORD(std::max(1.,std::ceil(ms))));
                if(wait!=WAIT_TIMEOUT)return wait==WAIT_OBJECT_0?13:12;
            }
            uint64_t now=0;
            if(!snapshotTime(process.h,now)||now<prior)return 12;
            const double end=std::chrono::duration<double,std::milli>(Clock::now()-start).count();
            PROCESS_MEMORY_COUNTERS_EX mem{};mem.cb=sizeof mem;
            if(!GetProcessMemoryInfo(process.h,reinterpret_cast<PROCESS_MEMORY_COUNTERS*>(&mem),sizeof mem))return 12;
            if(WaitForSingleObject(process.h,0)!=WAIT_TIMEOUT)return 13;
            if(GetActiveProcessorCount(ALL_PROCESSOR_GROUPS)!=data.cores||
               !data.append(end,(now-prior)/10000.,mem.WorkingSetSize/1048576.,mem.PrivateUsage/1048576.))return 14;
            prior=now;
        }
        auto section=data.html(office?round:0);
        if(section.empty())return 14;
        report+=section;
    }
    return save(folder,report,office)?0:15;
}
#endif
} // namespace background

#ifdef _WIN32
extern "C" int benchmark_office() noexcept {
    try{return background::measure(true);}catch(...){return 16;}
}
extern "C" int benchmark_background() noexcept {
    try{return background::measure();}catch(...){return 16;}
}
#endif
extern "C" int benchmark_background_test() noexcept {
    try {
        using namespace background;
        Run a{8,{}},b{8,{}},c{8,{}},spikes{8,{}},idle{8,{}},boundary{8,{}};
        if(a.append(0,0,0,0)||a.append(2000,100,0,0)||!a.html().empty())return 1;
        for(int i=1;i<=120;i++){
            if(!a.append(i*1000.,i>70&&i<=80?960.:40.,122.,304.)||
               !b.append(i*1000.,160.,120.,220.)||
               !spikes.append(i*1000.,i<=7?240.:0.,100.,200.)||
               !boundary.append(i*1000.,i<=6?240.:0.,100.,200.)||
               !idle.append(i*1000.,0.,120.1,200.))return 2;
            double end=i*1000.+(i%2?100.:0.);
            if(!c.append(end,(end-c.total())*.08,12.,30.))return 3;
        }
        auto value=a.summarize(&Row::percent);
        auto nearValue=[](double v,double want){return std::abs(v-want)<1e-7;};
        if(!nearValue(value.mean,175./120)||value.peak!=12||value.p95!=12||
           !nearValue(a.worst(10000),12)||!nearValue(a.worst(60000),145./60)||
           !nearValue(c.worst(10000),1)||!nearValue(c.worst(60000),1))return 4;
        const auto triple=b.html(1)+a.html(2)+c.html(3);
        if(triple.find("第 3 轮")==std::string::npos||triple.find("CPU 未达标")==std::string::npos||
           triple.find("</html>")!=triple.size()-7||triple.find("<!doctype",1)!=std::string::npos)return 8;
        auto result=a.html();
        if(result.find("CPU 未达标")==std::string::npos||result.find("10 / 120")==std::string::npos||
           b.html().find("CPU 达标")==std::string::npos||result.find("<polyline")==std::string::npos)return 5;
        if(spikes.worst(60000)>2||spikes.html().find("CPU 未达标")==std::string::npos||
           spikes.html().find("工作集达标")==std::string::npos||
           spikes.html().find("85.714%")==std::string::npos||
           spikes.html().find("消耗了 100.000%")==std::string::npos||
           boundary.html().find("CPU 达标")==std::string::npos||
           b.html().find("工作集达标")==std::string::npos||
           idle.html().find("工作集未达标")==std::string::npos||
           idle.html().find("CPU 达标")==std::string::npos||
           idle.html().find("CPU 时间的 0.000%")==std::string::npos)return 7;
#ifdef _WIN32
        if(!sameFile(L"C:\\apps\\LifeOS.exe",L"c:\\APPS\\lifeos.exe")||
           sameFile(L"C:\\apps\\LifeOS.exe",L"C:\\other\\LifeOS.exe"))return 6;
#endif
        return 0;
    }catch(...){return 16;}
}
