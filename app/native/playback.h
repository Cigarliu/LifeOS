#pragma once
#include <windows.h>
#include <d3d11.h>
#include <wrl/client.h>
#include <cstdint>
#include <utility>

namespace playback {
// The overlay owns the device. The history worker owns its decoder, never
// touches D2D, and publishes only immutable BGRA surfaces on this device.
bool attach(ID3D11Device* device);
void detach();
void clear();
// Publish the latest positive request id BEFORE sending a foreground seek.
// A newer request on one screen does not cancel the other screen.
void expect(int lane, int64_t id);
void pruneThumbnails(const std::pair<int,int64_t>* visible, size_t n);
// Retain this reference until the next complete pair is ready for display.
Microsoft::WRL::ComPtr<ID3D11Texture2D> get(int lane, int64_t at, bool thumb = false);
struct Stats {
    uint64_t direct, staged, hits, bytes, cancelled, warps;
    double decodeMs; // last uncached request, including archive reads
    long failure;    // last failed GPU conversion HRESULT, or zero
    uint64_t sequential, avoided, retries, submitted, budget;
    double firstDecoderMs; // MFT open only, excludes first input/output
};
Stats stats();
}
