#pragma once
// Opt-in counters for diagnostics and replay QA. Normal recording and playback
// never enumerate the machine's PDH instances. This header has no vendor SDK.
#include <windows.h>
#include <pdh.h>
#include <pdhmsg.h>
#include <cmath>
#include <cwchar>
#include <memory>
#include <vector>
#include <mutex>
#include <algorithm>

namespace telemetry {
struct Sample {
    double dedicated=-1, shared=-1, decode=-1, processing=-1, copy=-1, gpu3d=-1;
    DWORD status=0;
};
namespace detail {
struct Query {
    PDH_HQUERY query=nullptr;
    PDH_HCOUNTER handles[3]{};
    DWORD error=0;
    wchar_t prefix[40]{};
    std::vector<ULONGLONG> buffer;
    Query() {
        swprintf_s(prefix,L"pid_%lu_",GetCurrentProcessId());
        error=PdhOpenQueryW(nullptr,0,&query);
        if (error) return;
        // A single leading slash selects the local machine. English counter
        // names also work on localized Windows via PdhAddEnglishCounterW.
        const wchar_t* paths[]={
            LR"(\GPU Process Memory(*)\Dedicated Usage)",
            LR"(\GPU Process Memory(*)\Shared Usage)",
            LR"(\GPU Engine(*)\Utilization Percentage)"
        };
        for (int i=0;i<3;i++) {
            auto rc=PdhAddEnglishCounterW(query,paths[i],0,&handles[i]);
            if (rc!=ERROR_SUCCESS) {
                handles[i]=nullptr;
                if (!error) error=rc;
            }
        }
    }
    ~Query() { if (query) PdhCloseQuery(query); }
    DWORD read(int kind,Sample& s) {
        if (!handles[kind]) return error;
        DWORD size=0,n=0;
        DWORD rc=PdhGetFormattedCounterArrayW(handles[kind],PDH_FMT_DOUBLE,&size,&n,nullptr);
        if (rc!=DWORD(PDH_MORE_DATA)) return rc?rc:DWORD(PDH_NO_DATA);
        // New browsers and GPU clients may appear between sizing and reading.
        for (int attempt=0;attempt<3;attempt++) {
            if (!size || size>16u*1024*1024) return DWORD(PDH_MORE_DATA);
            buffer.resize((size+7)/8);
            auto items=reinterpret_cast<PDH_FMT_COUNTERVALUE_ITEM_W*>(buffer.data());
            rc=PdhGetFormattedCounterArrayW(handles[kind],PDH_FMT_DOUBLE,&size,&n,items);
            if (rc==DWORD(PDH_MORE_DATA)) continue;
            if (rc!=ERROR_SUCCESS) return rc;
            bool found=false;
            const auto prefixLength=wcslen(prefix);
            for (DWORD i=0;i<n;i++) {
                auto name=items[i].szName;
                const auto& v=items[i].FmtValue;
                if (!name || wcsncmp(name,prefix,prefixLength) || v.CStatus>PDH_CSTATUS_NEW_DATA ||
                    !std::isfinite(v.doubleValue) || v.doubleValue<0) continue;
                if (kind<2) {
                    double& total=kind?s.shared:s.dedicated;
                    total=(std::max)(0.,total)+v.doubleValue/1048576.;
                } else {
                    // Peak per engine type, never sum overlapping engines.
                    auto peak=[&](double& val){val=(std::max)(val,v.doubleValue);};
                    if (wcsstr(name,L"engtype_VideoDecode")) peak(s.decode);
                    else if (wcsstr(name,L"engtype_VideoProcessing")) peak(s.processing);
                    else if (wcsstr(name,L"engtype_Copy")) peak(s.copy);
                    else if (wcsstr(name,L"engtype_3D")) peak(s.gpu3d);
                    else continue;
                }
                found=true;
            }
            return found ? ERROR_SUCCESS : DWORD(PDH_NO_DATA);
        }
        return rc;
    }
    Sample collect() {
        Sample s;
        s.status=error;
        if (!query) return s;
        auto rc=PdhCollectQueryData(query);
        if (rc!=ERROR_SUCCESS) {s.status=rc;return s;}
        for (int i=0;i<3;i++) {
            DWORD result=read(i,s);
            if (result && !s.status) s.status=result;
        }
        return s;
    }
};
// The UI holds one reference, the worker another. Closing the overlay signals
// termination without waiting on a possibly blocked driver or PDH provider.
// A new overlay has its own samples and cannot receive the previous session.
struct Probe {
    HANDLE done=CreateEventW(nullptr,TRUE,FALSE,nullptr);
    std::mutex guard;
    Sample latest;
    ~Probe() { if (done) CloseHandle(done); }
    void write(Sample v) {
        std::lock_guard lock(guard);
        latest=v;
    }
    static DWORD WINAPI run(void* param) noexcept {
        std::unique_ptr<std::shared_ptr<Probe>> p(static_cast<std::shared_ptr<Probe>*>(param));
        auto& self=**p;
        try {
            Query q;
            do {
                self.write(q.collect());
            } while (WaitForSingleObject(self.done,1000)==WAIT_TIMEOUT);
        } catch (...) {
            Sample failed;
            failed.status=ERROR_NOT_ENOUGH_MEMORY;
            self.write(failed);
        }
        return 0;
    }
};
inline std::shared_ptr<Probe> active;
inline DWORD failure=ERROR_NOT_READY;
}

// Lifecycle and poll are serialized by the calling UI thread. The first valid
// utilization reading requires two PDH samples; -1 always means unavailable.
inline void start() noexcept {
    using namespace detail;
    if (active) return;
    try {
        auto p=std::make_shared<Probe>();
        if (!p->done) {failure=GetLastError();return;}
        p->latest.status=ERROR_IO_PENDING;
        auto owner=new std::shared_ptr<Probe>(p);
        HANDLE worker=CreateThread(nullptr,0,Probe::run,owner,0,nullptr);
        if (!worker) {failure=GetLastError();delete owner;return;}
        CloseHandle(worker);
        active=std::move(p);
    } catch (...) {failure=ERROR_NOT_ENOUGH_MEMORY;}
}
inline Sample poll() {
    using namespace detail;
    if (!active) {Sample v;v.status=failure;return v;}
    std::lock_guard lock(active->guard);
    return active->latest;
}
inline void stop() {
    if (detail::active) {
        SetEvent(detail::active->done);
        detail::active.reset();
    }
    detail::failure=ERROR_NOT_READY;
}
}
