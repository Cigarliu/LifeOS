#pragma once
#include <windows.h>
#include <d3d11.h>
#include <wrl/client.h>
#include <cstdint>
#include <memory>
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
// Keep the lease, not just its borrowed COM pointer, through the last draw.
// This accounts for front/next and any other callers without inspecting the
// driver's COM reference count. Creation from a ComPtr is for UI fixtures.
class Picture {
    using Image = Microsoft::WRL::ComPtr<ID3D11Texture2D>;
    std::shared_ptr<Image> image;
public:
    Picture() = default;
    Picture(Image texture) {
        if (texture) image=std::make_shared<Image>(std::move(texture));
    }
    ID3D11Texture2D* Get() const {return image ? image->Get() : nullptr;}
    ID3D11Texture2D* operator->() const {return Get();}
    explicit operator bool() const {return Get()!=nullptr;}
    void Reset() {image.reset();}
    // Only queried by the cache with its lookup/publication mutex held.
    bool exclusive() const {return image.use_count()==1;}
};
Picture get(int lane, int64_t at, bool thumb = false);
struct TextureStats {
    uint64_t created, reused, peakBytes; // cache + worker destination, excluding evicted pins
};
TextureStats textureStats();
struct Stats {
    uint64_t direct, staged, hits, bytes, cancelled, warps;
    double decodeMs; // last uncached request, including archive reads
    long failure;    // last failed GPU conversion HRESULT, or zero
    uint64_t sequential, avoided, retries, submitted, budget;
    double firstDecoderMs; // MFT open only, excludes first input/output
};
Stats stats();
}
