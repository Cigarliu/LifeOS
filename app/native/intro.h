#pragma once
#include <windows.h>
#include <dwmapi.h>
#include <chrono>

// The Win32 shell observes the same single-thread status block as the
// Rust window procedure, including during synchronous window messages.
namespace intro {
constexpr UINT tick = 82;
struct Status {
    HWND cover;
    ULONGLONG started, reveal;
    unsigned feedback, ready;
    double feedbackMs, readyMs;
    int motion, painted;
};
static_assert(sizeof(Status)==56);
inline Status status{};
inline const auto& cover=status.cover;
inline const auto& started=status.started;
inline const auto& reveal=status.reveal;
inline const auto& feedback=status.feedback;
inline const auto& ready=status.ready;
inline const auto& feedbackMs=status.feedbackMs;
inline const auto& readyMs=status.readyMs;
inline const auto& motion=status.motion;
inline const auto& painted=status.painted;
extern "C" {
    void intro_trigger(double);
    double intro_elapsed();
    void intro_begin(HWND,const RECT*,ULONGLONG,const wchar_t*,Status*);
    void intro_finish();
    void intro_behind();
    void intro_enter();
    void intro_update();
    void intro_gradient(UINT*,int,int,int);
}
struct Trigger {
    void operator=(std::chrono::steady_clock::time_point at) const {
        intro_trigger(std::chrono::duration<double,std::milli>(std::chrono::steady_clock::now()-at).count());
    }
};
inline constexpr Trigger triggered{};
inline double elapsed(){return intro_elapsed();}
inline void begin(HWND host,RECT bounds,ULONGLONG at,const wchar_t* hint=nullptr){
    intro_begin(host,&bounds,at,hint,&status);
}
inline void finish(){intro_finish();}
inline void behind(){intro_behind();}
inline void enter(){intro_enter();}
inline void update(){intro_update();}
}
