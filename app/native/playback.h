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
// All GPU surfaces, locks, limits and playback state live in lifeos-win.
// The transitional view owns only a cloneable reference to a Rust Arc.
struct ThumbKey { int lane; int64_t at; };
extern "C" {
    bool pb_ui_attach(ID3D11Device*);
    void pb_ui_detach();
    void pb_ui_clear();
    void pb_ui_expect(int,int64_t);
    void pb_ui_prune(const ThumbKey*,size_t);
    void* pb_ui_get(int,int64_t,bool);
    void pb_test_unpin(void*);
    ID3D11Texture2D* pb_test_texture(void*);
}
inline bool attach(ID3D11Device* d){return pb_ui_attach(d);}
inline void detach(){pb_ui_detach();}
inline void clear(){pb_ui_clear();}
inline void expect(int lane,int64_t id){pb_ui_expect(lane,id);}
inline void pruneThumbnails(const std::pair<int,int64_t>* keys,size_t count){
    ThumbKey visible[12]{};
    if(!keys)count=0;
    if(count>12)count=12;
    for(size_t i=0;i<count;++i)visible[i]={keys[i].first,keys[i].second};
    pb_ui_prune(visible,count);
}
class Picture {
    using Image=Microsoft::WRL::ComPtr<ID3D11Texture2D>;
    std::shared_ptr<void> lease;
    Image fixture;
public:
    Picture()=default;
    Picture(Image image):fixture(std::move(image)){}
    explicit Picture(void* p){if(p)lease=std::shared_ptr<void>(p,pb_test_unpin);}
    ID3D11Texture2D* Get()const{return lease?pb_test_texture(lease.get()):fixture.Get();}
    ID3D11Texture2D* operator->()const{return Get();}
    explicit operator bool()const{return Get()!=nullptr;}
    void Reset(){lease.reset();fixture.Reset();}
};
inline Picture get(int lane,int64_t at,bool thumb=false){return Picture(pb_ui_get(lane,at,thumb));}
struct TextureStats {
    uint64_t created, reused, peakBytes; // cache + worker destination, excluding evicted pins
};
extern "C" void pb_test_texture_stats(uint64_t*);
inline TextureStats textureStats(){uint64_t v[3]{}; pb_test_texture_stats(v);return {v[0],v[1],v[2]};}
struct Stats {
    uint64_t direct, staged, hits, bytes, cancelled, warps;
    double decodeMs; // last uncached request, including archive reads
    long failure;    // last failed GPU conversion HRESULT, or zero
    uint64_t sequential, avoided, retries, submitted, budget;
    double firstDecoderMs; // MFT open only, excludes first input/output
};
extern "C" void pb_stats(Stats*);
inline Stats stats(){Stats s{};pb_stats(&s);return s;}
}
