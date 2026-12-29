#pragma once
namespace telemetry {
struct Sample {
    double dedicated, shared, decode, processing, copy, gpu3d;
    DWORD status;
};
static_assert(sizeof(Sample)==56);
extern "C" void telemetry_start();
extern "C" void telemetry_stop();
extern "C" void telemetry_poll(Sample*);
inline void start() { telemetry_start(); }
inline void stop() { telemetry_stop(); }
inline Sample poll() { Sample s{}; telemetry_poll(&s); return s; }
}
