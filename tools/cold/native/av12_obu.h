#pragma once
// AV1 spec sections 5.5, 5.9 and 5.11. D3D12 Video supplies *tile data*,
// not a playable file. Keep the contract deliberately small: Main 8-bit,
// one spatial/temporal layer, one tile, no resizes, no B frames or superres.
// https://microsoft.github.io/DirectX-Specs/d3d/D3D12_Video_Encoding_AV1.html
#include <cstdint>
#include <stdexcept>
#include <vector>

namespace av12 {
using Bytes = std::vector<uint8_t>;
using Picture = D3D12_VIDEO_ENCODER_AV1_PICTURE_CONTROL_CODEC_DATA;
using Post = D3D12_VIDEO_ENCODER_AV1_POST_ENCODE_VALUES;
using Tiles = D3D12_VIDEO_ENCODER_AV1_PICTURE_CONTROL_SUBREGIONS_LAYOUT_DATA_TILES;
using Restoration = D3D12_VIDEO_ENCODER_AV1_RESTORATION_CONFIG;
using Capabilities = D3D12_VIDEO_ENCODER_AV1_CODEC_CONFIGURATION_SUPPORT;

// One Y unit size, shared U/V size (Y or Y/2) for this 4:2:0 stream.
// Enumerate only representable combinations. A plane with no supported
// filter stays disabled. The exact same values feed the driver and OBU.
inline Restoration chooseRestoration(const Capabilities& caps,bool largeSB) {
    Restoration best{};
    unsigned count=0;
    for (int y=4;y>=(largeSB?3:2);--y) {
        for (int uv=y;uv>=y-1;--uv) {
            Restoration candidate{};
            unsigned enabled=0;
            for (unsigned plane=0;plane<3;++plane) {
                int unit=plane?uv:y;
                // SupportedRestorationParams[type-1][plane] contains
                // size flags. A size enum of zero means disabled.
                for (int type : {2,3,1}) {
                    if (!(caps.SupportedRestorationParams[type-1][plane] & (1u<<(unit-1))))
                        continue;
                    candidate.FrameRestorationType[plane]=
                        static_cast<D3D12_VIDEO_ENCODER_AV1_RESTORATION_TYPE>(type);
                    candidate.LoopRestorationPixelSize[plane]=
                        static_cast<D3D12_VIDEO_ENCODER_AV1_RESTORATION_TILESIZE>(unit);
                    ++enabled;
                    break;
                }
            }
            if (enabled>count) { best=candidate; count=enabled; }
        }
    }
    return best;
}

struct Bits {
    Bytes bytes;
    unsigned pos = 0;
    void put(uint64_t v, int count = 1) {
        if (v >> count) throw std::runtime_error("AV1 field out of range");
        for (int i = count - 1; i >= 0; --i) {
            if (!(pos & 7)) bytes.push_back(0);
            bytes.back() |= uint8_t(((v >> i) & 1) << (7 - (pos++ & 7)));
        }
    }
    void signedField(int64_t v, int n) {
        const auto half = int64_t(1) << (n - 1);
        if (v < -half || v >= half) throw std::runtime_error("AV1 signed field overflow");
        put(uint64_t(v) & ((1u << n)-1), n);
    }
    void delta(int64_t value) {
        put(value != 0);
        if (value) signedField(value, 7);
    }
    void append(Bytes& packet, unsigned type, size_t extra = 0) const {
        packet.push_back(uint8_t((type << 3) | 2));
        size_t n = bytes.size() + extra;
        do {
            packet.push_back(uint8_t((n & 127) | (n >= 128 ? 128 : 0)));
            n >>= 7;
        } while (n);
        packet.insert(packet.end(), bytes.begin(), bytes.end());
    }
};

struct Header {
    unsigned width = 0, height = 0, level = 0, tier = 0;
    unsigned features = 0;
    bool use(unsigned flag) const { return (features & flag) != 0; }

    void sequence(Bytes& out) const {
        Bits b;
        // Main profile, no timing/initial display delay, operating point 0
        b.put(0, 3+1+1+1+1+5+12);
        b.put(level, 5);
        if (level > 7) b.put(tier);
        b.put(0xff, 8);
        b.put(width-1, 16);
        b.put(height-1, 16);
        b.put(0); // no frame IDs
        b.put(use(D3D12_VIDEO_ENCODER_AV1_FEATURE_FLAG_128x128_SUPERBLOCK));
        b.put(use(D3D12_VIDEO_ENCODER_AV1_FEATURE_FLAG_FILTER_INTRA));
        b.put(use(D3D12_VIDEO_ENCODER_AV1_FEATURE_FLAG_INTRA_EDGE_FILTER));
        b.put(use(D3D12_VIDEO_ENCODER_AV1_FEATURE_FLAG_INTERINTRA_COMPOUND));
        b.put(use(D3D12_VIDEO_ENCODER_AV1_FEATURE_FLAG_MASKED_COMPOUND));
        b.put(use(D3D12_VIDEO_ENCODER_AV1_FEATURE_FLAG_WARPED_MOTION));
        b.put(use(D3D12_VIDEO_ENCODER_AV1_FEATURE_FLAG_DUAL_FILTER));
        b.put(1); // order hints enabled
        b.put(use(D3D12_VIDEO_ENCODER_AV1_FEATURE_FLAG_JNT_COMP));
        b.put(use(D3D12_VIDEO_ENCODER_AV1_FEATURE_FLAG_FRAME_REFERENCE_MOTION_VECTORS));
        b.put(4, 3); // per-picture screen tools, no integer MV forcing
        b.put(7, 3); // 8-bit order hints
        b.put(0); b.put(1); // no superres, CDEF
        b.put(use(D3D12_VIDEO_ENCODER_AV1_FEATURE_FLAG_LOOP_RESTORATION_FILTER));
        b.put(0, 2); // 8 bpc, color
        b.put(1); // BT.601, matching the common stimulus
        b.put(6, 8); b.put(6, 8); b.put(6, 8);
        b.put(0, 3); // limited range, unknown chroma siting
        b.put(1); b.put(0); // separate_uv_delta_q, no film grain
        b.put(1); // trailing_one_bit
        b.append(out, 1);
    }

    static void segmentation(Bits& b, const Post& meta, bool fresh) {
        const auto& s = meta.SegmentationConfig;
        if (s.NumSegments > 8) throw std::runtime_error("AV1 invalid segment count");
        b.put(s.NumSegments != 0);
        if (!s.NumSegments) return;
        if (!fresh) {
            b.put(s.UpdateMap);
            if (s.UpdateMap) b.put(s.TemporalUpdate);
            b.put(s.UpdateData);
            if (!s.UpdateData) return;
        }
        for (unsigned i=0;i<8;++i) {
            const auto& seg=s.SegmentsData[i];
            for (unsigned j=0;j<8;++j) {
                // D3D12 reserves mode 0 for DISABLED. The flags are
                // 1-based, but the feature values and AV1 syntax are not.
                bool active = i < s.NumSegments && (seg.EnabledFeatures & (1u<<(j+1)));
                b.put(active);
                if (!active) continue;
                if (j<5) b.signedField(seg.FeatureValue[j], j==0 ? 9 : 7);
                if (j==5) b.put(seg.FeatureValue[j], 3);
            }
        }
    }
    void restoration(Bits& b,const Restoration& cfg) const {
        int y=0,uv=0;
        for (unsigned i=0;i<3;++i) {
            auto type=cfg.FrameRestorationType[i];
            b.put(type,2);
            if (type==D3D12_VIDEO_ENCODER_AV1_RESTORATION_TYPE_DISABLED) continue;
            int unit=cfg.LoopRestorationPixelSize[i];
            if (unit<1 || unit>4 || (i && uv && uv!=unit))
                throw std::runtime_error("AV1 inconsistent restoration size");
            (i?uv:y)=unit;
        }
        if (!y && !uv) return;
        const int minY=use(D3D12_VIDEO_ENCODER_AV1_FEATURE_FLAG_128x128_SUPERBLOCK)?3:2;
        if (!y) y=uv<minY?minY:uv;
        if (y<minY || (uv && uv!=y && uv+1!=y))
            throw std::runtime_error("AV1 unsupported restoration size");
        if (minY==2) b.put(y>2);
        if (y>2) b.put(y==4);
        if (uv) b.put(uv<y);
    }
    static void filters(Bits& b, const Post& meta) {
        const auto& f = meta.LoopFilter;
        for (auto v:f.LoopFilterLevel) b.put(v, 6);
        if (f.LoopFilterLevel[0] || f.LoopFilterLevel[1]) {
            b.put(f.LoopFilterLevelU,6); b.put(f.LoopFilterLevelV,6);
        }
        b.put(f.LoopFilterSharpnessLevel,3);
        b.put(f.LoopFilterDeltaEnabled);
        if (f.LoopFilterDeltaEnabled) {
            const bool changed = f.UpdateRefDelta || f.UpdateModeDelta;
            b.put(changed);
            if (changed) {
                for (unsigned i=0;i<10;++i) {
                    auto mask = i<8 ? f.UpdateRefDelta : f.UpdateModeDelta;
                    bool set = (mask >> (i%8)) & 1;
                    b.put(set);
                    if (set) b.signedField(i<8 ? f.RefDeltas[i] : f.ModeDeltas[i-8], 7);
                }
            }
        }
        const auto& c = meta.CDEF;
        // Some drivers return physical secondary strength 4, signalled as 3.
        auto secondary=[](uint64_t s) { return s==4 ? 3u : s; };
        b.put(c.CdefDampingMinus3,2); b.put(c.CdefBits,2);
        for (unsigned i=0;i<(1u<<c.CdefBits);++i) {
            b.put(c.CdefYPriStrength[i],4); b.put(secondary(c.CdefYSecStrength[i]),2);
            b.put(c.CdefUVPriStrength[i],4); b.put(secondary(c.CdefUVSecStrength[i]),2);
        }
    }

    void frame(Bytes& out, const Picture& pic, const Post& meta, size_t tileBytes) const {
        const bool key = pic.FrameType == D3D12_VIDEO_ENCODER_AV1_FRAME_TYPE_KEY_FRAME;
        const bool screen = pic.Flags & D3D12_VIDEO_ENCODER_AV1_PICTURE_CONTROL_FLAG_ENABLE_PALETTE_ENCODING;
        const bool copy = pic.Flags & D3D12_VIDEO_ENCODER_AV1_PICTURE_CONTROL_FLAG_ALLOW_INTRA_BLOCK_COPY;
        Bits b;
        b.put(0); b.put(pic.FrameType,2); b.put(1);
        if (!key) b.put(0); // no error resilient inter frames
        b.put(0); b.put(screen); b.put(0); // CDF update, screen tools, same size
        b.put(pic.OrderHint,8);
        if (!key) {
            b.put(meta.PrimaryRefFrame,3);
            b.put(pic.RefreshFrameFlags,8);
            b.put(0);
            for (auto r:meta.ReferenceIndices) b.put(r,3);
        }
        b.put(0); // render size == video size
        if (key) {
            if (screen) b.put(copy);
        } else {
            b.put(0); // standard precision
            const bool sw = pic.InterpolationFilter == D3D12_VIDEO_ENCODER_AV1_INTERPOLATION_FILTERS_SWITCHABLE;
            b.put(sw);
            if (!sw) b.put(pic.InterpolationFilter,2);
            b.put(0); // fixed motion mode
            if (use(D3D12_VIDEO_ENCODER_AV1_FEATURE_FLAG_FRAME_REFERENCE_MOTION_VECTORS)) b.put(0);
        }
        b.put(0); // frame-level CDF update allowed
        b.put(1); // uniform single tile
        const unsigned sb = use(D3D12_VIDEO_ENCODER_AV1_FEATURE_FLAG_128x128_SUPERBLOCK) ? 128 : 64;
        if (width>sb) b.put(0);
        if (height>sb) b.put(0);
        const auto& q = meta.Quantization;
        if (!q.BaseQIndex) throw std::runtime_error("AV1 driver returned unexpected lossless mode");
        b.put(q.BaseQIndex,8);
        b.delta(q.YDCDeltaQ);
        bool diff = q.UDCDeltaQ!=q.VDCDeltaQ || q.UACDeltaQ!=q.VACDeltaQ;
        b.put(diff);
        b.delta(q.UDCDeltaQ); b.delta(q.UACDeltaQ);
        if (diff) { b.delta(q.VDCDeltaQ); b.delta(q.VACDeltaQ); }
        b.put(q.UsingQMatrix);
        if (q.UsingQMatrix) { b.put(q.QMY,4); b.put(q.QMU,4); b.put(q.QMV,4); }
        segmentation(b,meta,key || meta.PrimaryRefFrame==7);
        b.put(meta.QuantizationDelta.DeltaQPresent);
        if (meta.QuantizationDelta.DeltaQPresent) {
            b.put(meta.QuantizationDelta.DeltaQRes,2);
            if (!copy) {
                auto& d = meta.LoopFilterDelta;
                b.put(d.DeltaLFPresent);
                if (d.DeltaLFPresent) { b.put(d.DeltaLFRes,2); b.put(d.DeltaLFMulti); }
            }
        }
        if (!copy) {
            filters(b,meta);
            if (use(D3D12_VIDEO_ENCODER_AV1_FEATURE_FLAG_LOOP_RESTORATION_FILTER))
                restoration(b,pic.FrameRestorationConfig);
        }
        b.put(pic.TxMode == D3D12_VIDEO_ENCODER_AV1_TX_MODE_SELECT);
        if (!key) {
            if (meta.CompoundPredictionType) throw std::runtime_error("AV1 unexpected compound prediction");
            b.put(0);
            if (use(D3D12_VIDEO_ENCODER_AV1_FEATURE_FLAG_WARPED_MOTION)) b.put(0);
        }
        b.put(0); // reduced_tx_set
        if (!key) b.put(0,7); // identity global motion
        // OBU_FRAME, zero pad to byte alignment (no trailing_one_bit).
        b.append(out,6,tileBytes);
    }
};
} // namespace av12
