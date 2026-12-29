// Windows 11 24H2, SDK 26100. No vendor APIs. This synchronous path is for the
// isolated cold-storage experiment only. One session = one independent GOP.
#include <windows.h>
#include <d3d11.h>
#include <d3d12.h>
#include <d3d12video.h>
#include <dxgi1_2.h>
#include <wrl/client.h>
#include <algorithm>
#include <cstdio>
#include <cstring>
#include <memory>
#include <type_traits>
#include "av12_obu.h"

namespace av12 {
using Microsoft::WRL::ComPtr;
using Resource = ComPtr<ID3D12Resource>;
constexpr auto codec = D3D12_VIDEO_ENCODER_CODEC_AV1;
constexpr auto format = DXGI_FORMAT_NV12;
constexpr auto fullFrame = D3D12_VIDEO_ENCODER_FRAME_SUBREGION_LAYOUT_MODE_FULL_FRAME;
constexpr auto readVideo = D3D12_RESOURCE_STATE_VIDEO_ENCODE_READ;
constexpr auto writeVideo = D3D12_RESOURCE_STATE_VIDEO_ENCODE_WRITE;
constexpr auto common = D3D12_RESOURCE_STATE_COMMON;
constexpr unsigned bitstreamCap = 8u<<20;
constexpr unsigned qIndex = 64;

struct Resolved {
    D3D12_VIDEO_ENCODER_OUTPUT_METADATA output;
    D3D12_VIDEO_ENCODER_FRAME_SUBREGION_METADATA tile;
    Tiles grid;
    Post post;
};
static_assert(sizeof(Resolved)==sizeof(D3D12_VIDEO_ENCODER_OUTPUT_METADATA)+
              sizeof(D3D12_VIDEO_ENCODER_FRAME_SUBREGION_METADATA)+sizeof(Tiles)+sizeof(Post));

[[noreturn]] void fail(const char* stage, unsigned error) {
    char message[192];
    std::snprintf(message,sizeof message,"%s 0x%08X",stage,error);
    throw std::runtime_error(message);
}
void check(HRESULT r, const char* stage) {
    if (FAILED(r)) fail(stage,static_cast<unsigned>(r));
}
void require(bool condition,const char* stage) {
    if (!condition) throw std::runtime_error(stage);
}

template<class List>
struct Queue {
    ComPtr<ID3D12CommandQueue> queue;
    ComPtr<ID3D12CommandAllocator> arena;
    ComPtr<List> list;
    ComPtr<ID3D12Fence> fence;
    HANDLE complete = nullptr;
    UINT64 serial = 0;
    ~Queue() { if (complete) CloseHandle(complete); }
    void init(ID3D12Device* d, D3D12_COMMAND_LIST_TYPE kind) {
        D3D12_COMMAND_QUEUE_DESC desc{};
        desc.Type = kind;
        check(d->CreateCommandQueue(&desc,IID_PPV_ARGS(&queue)),"queue");
        check(d->CreateCommandAllocator(kind,IID_PPV_ARGS(&arena)),"allocator");
        check(d->CreateCommandList(0,kind,arena.Get(),nullptr,IID_PPV_ARGS(&list)),"command list");
        check(list->Close(),"initial close");
        check(d->CreateFence(0,D3D12_FENCE_FLAG_NONE,IID_PPV_ARGS(&fence)),"fence");
        complete=CreateEventW(nullptr,FALSE,FALSE,nullptr);
        if (!complete) fail("CreateEvent",GetLastError());
    }
    void begin() {
        check(arena->Reset(),"allocator reset");
        if constexpr (std::is_same_v<List,ID3D12GraphicsCommandList>)
            check(list->Reset(arena.Get(),nullptr),"copy reset");
        else check(list->Reset(arena.Get()),"video reset");
    }
    void barrier(ID3D12Resource* texture,D3D12_RESOURCE_STATES from,D3D12_RESOURCE_STATES to,
                 UINT sub = D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES) {
        D3D12_RESOURCE_BARRIER b{};
        b.Type=D3D12_RESOURCE_BARRIER_TYPE_TRANSITION;
        b.Transition={texture,sub,from,to};
        list->ResourceBarrier(1,&b);
    }
    void submit(ID3D12Device* d) {
        check(list->Close(),"command close");
        ID3D12CommandList* work[] = {list.Get()};
        queue->ExecuteCommandLists(1,work);
        check(queue->Signal(fence.Get(),++serial),"signal");
        check(fence->SetEventOnCompletion(serial,complete),"set event");
        DWORD status = WaitForSingleObject(complete,5000);
        check(d->GetDeviceRemovedReason(),"device removed");
        if (status!=WAIT_OBJECT_0 || fence->GetCompletedValue()!=serial)
            fail("GPU wait failed or timed out",status);
    }
};

struct Encoder {
    ComPtr<ID3D12Device> d;
    ComPtr<ID3D12VideoDevice3> video;
    ComPtr<ID3D12VideoEncoder> engine;
    ComPtr<ID3D12VideoEncoderHeap> heap;
    D3D12_VIDEO_ENCODER_AV1_PROFILE mainProfile = D3D12_VIDEO_ENCODER_AV1_PROFILE_MAIN;
    D3D12_VIDEO_ENCODER_PROFILE_DESC profile{};
    D3D12_VIDEO_ENCODER_AV1_CODEC_CONFIGURATION_SUPPORT caps{};
    D3D12_VIDEO_ENCODER_PICTURE_RESOLUTION_DESC size{};
    D3D12_VIDEO_ENCODER_AV1_SEQUENCE_STRUCTURE sequence{0,30};
    D3D12_VIDEO_ENCODER_RATE_CONTROL_CQP cqp{qIndex,qIndex,qIndex};
    D3D12_VIDEO_ENCODER_SEQUENCE_CONTROL_DESC controls{};
    Header header;
    Restoration restoration{};
    Tiles grid{};
    bool array = false;
    UINT index = 0;
    D3D12_PLACED_SUBRESOURCE_FOOTPRINT layout[2]{};
    Resource input, source, dpb[2], stream, opaque, resolved;
    Queue<ID3D12GraphicsCommandList> transfer;
    Queue<ID3D12VideoEncodeCommandList2> encode;
    Bytes packet;
    char details[384] = "D3D12 AV1";
    template<class Query>
    void query(D3D12_FEATURE_VIDEO key,Query& data,const char* stage) {
        check(video->CheckFeatureSupport(key,&data,sizeof data),stage);
    }

    void init(ID3D11Device* origin, int w, int h, bool screen) {
        require(origin && w>=128 && h>=128 && !(w&1) && !(h&1) && w<=2048 && h<=1152,
                "requires hardware D3D11 and even single-tile NV12 (128..2048 x 128..1152)");
        size={UINT(w),UINT(h)};
        ComPtr<IDXGIDevice> dx;
        ComPtr<IDXGIAdapter> gpu;
        check(origin->QueryInterface(IID_PPV_ARGS(&dx)),"DXGI");
        check(dx->GetAdapter(&gpu),"adapter");
        ComPtr<IDXGIAdapter1> adapter;
        DXGI_ADAPTER_DESC1 desc{};
        check(gpu.As(&adapter),"IDXGIAdapter1");
        check(adapter->GetDesc1(&desc),"DXGI adapter description");
        require(!(desc.Flags&DXGI_ADAPTER_FLAG_SOFTWARE),"unsupported software adapter");
        check(D3D12CreateDevice(gpu.Get(),D3D_FEATURE_LEVEL_11_0,IID_PPV_ARGS(&d)),"D3D12CreateDevice");
        check(d.As(&video),"ID3D12VideoDevice3");
        D3D12_FEATURE_DATA_VIDEO_ENCODER_CODEC c{};
        c.Codec=codec;
        query(D3D12_FEATURE_VIDEO_ENCODER_CODEC,c,"AV1 codec probe");
        require(c.IsSupported,"AV1 encode unsupported on this device/driver");
        profile.DataSize=sizeof mainProfile;
        profile.pAV1Profile=&mainProfile;
        D3D12_FEATURE_DATA_VIDEO_ENCODER_CODEC_CONFIGURATION_SUPPORT cfg{};
        cfg.Codec=codec;
        cfg.Profile=profile;
        cfg.CodecSupportLimits.DataSize=sizeof caps;
        cfg.CodecSupportLimits.pAV1Support=&caps;
        query(D3D12_FEATURE_VIDEO_ENCODER_CODEC_CONFIGURATION_SUPPORT,cfg,"AV1 config probe");
        require(cfg.IsSupported,"AV1 Main unsupported");
        const auto pal=D3D12_VIDEO_ENCODER_AV1_FEATURE_FLAG_PALETTE_ENCODING;
        const auto copy=D3D12_VIDEO_ENCODER_AV1_FEATURE_FLAG_INTRA_BLOCK_COPY;
        const auto flags=caps.SupportedFeatureFlags;
        const auto required=caps.RequiredFeatureFlags;
        const auto luid=d->GetAdapterLuid();
        std::snprintf(details,sizeof details,
            "D3D12 AV1 Main / LUID %08X:%08X / caps palette=%d IntraBC=%d flags=%08X required=%08X",
            unsigned(luid.HighPart),unsigned(luid.LowPart),!!(flags&pal),!!(flags&copy),unsigned(flags),unsigned(required));
        auto enabled=required | D3D12_VIDEO_ENCODER_AV1_FEATURE_FLAG_CDEF_FILTERING |
                              D3D12_VIDEO_ENCODER_AV1_FEATURE_FLAG_ORDER_HINT_TOOLS;
        require((flags&enabled)==enabled,"unsupported AV1 configuration: missing required flags, CDEF or order hints");
        require(!(required&(pal|copy)),"unsupported comparison: driver forces screen tools; no clean C/E comparison");
        if (screen) {
            require((flags&pal)!=0,"E unsupported, requires palette support for per-frame screen signaling");
            enabled |= flags & (pal|copy);
        }

        D3D12_VIDEO_ENCODER_AV1_CODEC_CONFIGURATION settings{enabled,7};
        D3D12_VIDEO_ENCODER_AV1_LEVEL_TIER_CONSTRAINTS level{};
        D3D12_VIDEO_ENCODER_AV1_PROFILE suggested{};
        D3D12_FEATURE_DATA_VIDEO_ENCODER_RESOLUTION_SUPPORT_LIMITS limits{};
        D3D12_FEATURE_DATA_VIDEO_ENCODER_SUPPORT1 s{};
        s.Codec=codec;
        s.InputFormat=format;
        s.CodecConfiguration.DataSize=sizeof settings;
        s.CodecConfiguration.pAV1Config=&settings;
        s.CodecGopSequence.DataSize=sizeof sequence;
        s.CodecGopSequence.pAV1SequenceStructure=&sequence;
        s.RateControl.Mode=D3D12_VIDEO_ENCODER_RATE_CONTROL_MODE_CQP;
        s.RateControl.ConfigParams.DataSize=sizeof cqp;
        s.RateControl.ConfigParams.pConfiguration_CQP=&cqp;
        s.RateControl.TargetFrameRate={30,1};
        s.SubregionFrameEncoding=fullFrame;
        s.ResolutionsListCount=1;
        s.pResolutionList=&size;
        s.MaxReferenceFramesInDPB=1;
        s.SuggestedProfile.DataSize=sizeof suggested;
        s.SuggestedProfile.pAV1Profile=&suggested;
        s.SuggestedLevel.DataSize=sizeof level;
        s.SuggestedLevel.pAV1LevelSetting=&level;
        s.pResolutionDependentSupport=&limits;
        const unsigned sb=(enabled&D3D12_VIDEO_ENCODER_AV1_FEATURE_FLAG_128x128_SUPERBLOCK)?128:64;
        grid.RowCount=grid.ColCount=1;
        grid.ColWidths[0]=(size.Width+sb-1)/sb;
        grid.RowHeights[0]=(size.Height+sb-1)/sb;
        s.SubregionFrameEncodingData.DataSize=sizeof grid;
        s.SubregionFrameEncodingData.pTilesPartition_AV1=&grid;
        query(D3D12_FEATURE_VIDEO_ENCODER_SUPPORT1,s,"AV1 support1");
        if (s.ValidationFlags && limits.SubregionBlockPixelsSize && limits.SubregionBlockPixelsSize!=sb) {
            const UINT block=limits.SubregionBlockPixelsSize;
            grid.ColWidths[0]=(size.Width+block-1)/block;
            grid.RowHeights[0]=(size.Height+block-1)/block;
            s.ValidationFlags={};
            s.SupportFlags={};
            query(D3D12_FEATURE_VIDEO_ENCODER_SUPPORT1,s,"AV1 tile geometry");
        }
        if (!(s.SupportFlags&D3D12_VIDEO_ENCODER_SUPPORT_FLAG_GENERAL_SUPPORT_OK) || s.ValidationFlags)
            fail("AV1 support1 validation",unsigned(s.ValidationFlags));
        require(suggested==mainProfile,"unsupported non-Main profile");
        array = (s.SupportFlags&D3D12_VIDEO_ENCODER_SUPPORT_FLAG_RECONSTRUCTED_FRAMES_REQUIRE_TEXTURE_ARRAYS)!=0;
        controls.PictureTargetResolution=size;
        controls.RateControl=s.RateControl;
        controls.CodecGopSequence=s.CodecGopSequence;
        controls.SelectedLayoutMode=fullFrame;
        controls.FrameSubregionsLayoutData=s.SubregionFrameEncodingData;
        header={size.Width,size.Height,std::max(8u,unsigned(level.Level)),unsigned(level.Tier),unsigned(enabled)};
        if (header.use(D3D12_VIDEO_ENCODER_AV1_FEATURE_FLAG_LOOP_RESTORATION_FILTER))
            restoration=chooseRestoration(caps,sb==128);

        D3D12_VIDEO_ENCODER_DESC e{};
        e.EncodeCodec=codec;
        e.EncodeProfile=profile;
        e.InputFormat=format;
        e.CodecConfiguration=s.CodecConfiguration;
        check(video->CreateVideoEncoder(&e,IID_PPV_ARGS(&engine)),"CreateVideoEncoder");
        D3D12_VIDEO_ENCODER_HEAP_DESC hd{};
        hd.EncodeCodec=codec;
        hd.EncodeProfile=profile;
        hd.EncodeLevel=s.SuggestedLevel;
        hd.ResolutionsListCount=1;
        hd.pResolutionList=&size;
        check(video->CreateVideoEncoderHeap(&hd,IID_PPV_ARGS(&heap)),"CreateVideoEncoderHeap");
        D3D12_FEATURE_DATA_VIDEO_ENCODER_RESOURCE_REQUIREMENTS req{};
        req.Codec=codec;
        req.Profile=profile;
        req.InputFormat=format;
        req.PictureTargetResolution=size;
        query(D3D12_FEATURE_VIDEO_ENCODER_RESOURCE_REQUIREMENTS,req,"AV1 buffers");
        require(req.IsSupported && req.MaxEncoderOutputMetadataBufferSize,"unsupported AV1 buffer allocation");
        allocate(req.MaxEncoderOutputMetadataBufferSize,limits.MaxSubregionsNumber);
        transfer.init(d.Get(),D3D12_COMMAND_LIST_TYPE_COPY);
        encode.init(d.Get(),D3D12_COMMAND_LIST_TYPE_VIDEO_ENCODE);
        size_t n=std::strlen(details);
        std::snprintf(details+n,sizeof details-n,
            " / enabled palette=%d IntraBC(key)=%d autoSeg=%d LR=%d,%d,%d post=%X / CQP target %u / GOP30 / CPU upload + readback",
            !!(enabled&pal),!!(enabled&copy),
            header.use(D3D12_VIDEO_ENCODER_AV1_FEATURE_FLAG_AUTO_SEGMENTATION),
            int(restoration.FrameRestorationType[0]),int(restoration.FrameRestorationType[1]),
            int(restoration.FrameRestorationType[2]),unsigned(caps.PostEncodeValuesFlags),qIndex);
    }

    Resource create(D3D12_RESOURCE_DESC desc,D3D12_HEAP_TYPE pool,D3D12_RESOURCE_STATES state) {
        D3D12_HEAP_PROPERTIES props{};
        props.Type=pool;
        props.CreationNodeMask=props.VisibleNodeMask=1;
        Resource resource;
        check(d->CreateCommittedResource(&props,D3D12_HEAP_FLAG_NONE,&desc,state,nullptr,
                                         IID_PPV_ARGS(&resource)),"AV1 allocate");
        return resource;
    }
    Resource buffer(UINT64 bytes,D3D12_HEAP_TYPE pool) {
        D3D12_RESOURCE_DESC desc{};
        desc.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER;
        desc.Width=bytes;
        desc.Height=desc.DepthOrArraySize=desc.MipLevels=desc.SampleDesc.Count=1;
        desc.Layout=D3D12_TEXTURE_LAYOUT_ROW_MAJOR;
        return create(desc,pool,pool==D3D12_HEAP_TYPE_READBACK ? D3D12_RESOURCE_STATE_COPY_DEST :
                                pool==D3D12_HEAP_TYPE_UPLOAD ? D3D12_RESOURCE_STATE_GENERIC_READ : common);
    }
    void allocate(UINT metadataBytes,UINT maxTiles) {
        D3D12_RESOURCE_DESC tex{};
        tex.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D;
        tex.Width=size.Width;
        tex.Height=size.Height;
        tex.DepthOrArraySize=tex.MipLevels=tex.SampleDesc.Count=1;
        tex.Format=format;
        input=create(tex,D3D12_HEAP_TYPE_DEFAULT,common);
        UINT64 bytes=0;
        UINT rows[2]{};
        UINT64 widths[2]{};
        d->GetCopyableFootprints(&tex,0,2,0,layout,rows,widths,&bytes);
        require(bytes && bytes<=bitstreamCap,"invalid NV12 footprints");
        for (UINT i=0;i<2;++i) {
            const auto pitch=layout[i].Footprint.RowPitch;
            require(rows[i]==(size.Height>>i) && widths[i]==size.Width && pitch>=size.Width &&
                    layout[i].Offset<=bytes &&
                    UINT64(rows[i]-1)*pitch+size.Width<=bytes-layout[i].Offset,
                    "NV12 upload plane exceeds allocation");
        }
        source=buffer(bytes,D3D12_HEAP_TYPE_UPLOAD);
        tex.Flags=D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE|D3D12_RESOURCE_FLAG_VIDEO_ENCODE_REFERENCE_ONLY;
        tex.DepthOrArraySize=array ? 2 : 1;
        dpb[0]=create(tex,D3D12_HEAP_TYPE_DEFAULT,common);
        dpb[1]=array ? dpb[0] : create(tex,D3D12_HEAP_TYPE_DEFAULT,common);
        stream=buffer(bitstreamCap,D3D12_HEAP_TYPE_READBACK);
        opaque=buffer(metadataBytes,D3D12_HEAP_TYPE_DEFAULT);
        // ResolveEncoderOutputMetadata specifies the maximum tile count
        // for allocation, but only the actual tile count in the wire layout.
        require(maxTiles<=4096,"invalid driver maximum tile count");
        const UINT extra=std::max(1u,maxTiles)-1;
        resolved=buffer(sizeof(Resolved)+extra*sizeof(D3D12_VIDEO_ENCODER_FRAME_SUBREGION_METADATA),
                        D3D12_HEAP_TYPE_READBACK);
    }

    void upload(const BYTE* ptr) {
        void* dst=nullptr;
        D3D12_RANGE empty{};
        check(source->Map(0,&empty,&dst),"NV12 map");
        require(dst!=nullptr,"NV12 map returned no address");
        for (UINT i=0;i<2;++i) {
            BYTE* out=static_cast<BYTE*>(dst)+layout[i].Offset;
            for (UINT y=0;y<(size.Height>>i);++y) {
                std::memcpy(out+y*layout[i].Footprint.RowPitch,ptr,size.Width);
                ptr+=size.Width;
            }
        }
        source->Unmap(0,nullptr);
        transfer.begin();
        // COPY queues promote COMMON to COPY_DEST, then decay at completion.
        for (UINT i=0;i<2;++i) {
            D3D12_TEXTURE_COPY_LOCATION from{}, to{};
            from.pResource=source.Get();
            from.Type=D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT;
            from.PlacedFootprint=layout[i];
            to.pResource=input.Get();
            to.Type=D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX;
            to.SubresourceIndex=i;
            transfer.list->CopyTextureRegion(&to,0,0,0,&from,nullptr);
        }
        transfer.submit(d.Get());
    }
    Picture plan() const {
        Picture p{};
        const bool key=index==0;
        p.FrameType=key?D3D12_VIDEO_ENCODER_AV1_FRAME_TYPE_KEY_FRAME:
                        D3D12_VIDEO_ENCODER_AV1_FRAME_TYPE_INTER_FRAME;
        p.CompoundPredictionType=D3D12_VIDEO_ENCODER_AV1_COMP_PREDICTION_TYPE_SINGLE_REFERENCE;
        p.SuperResDenominator=8;
        p.PictureIndex=p.OrderHint=index;
        p.PrimaryRefFrame=key?7:0;
        // All eight slots alias the same last reconstructed image. Replacing
        // them together keeps the DPB bounded to two ping-pong textures.
        p.RefreshFrameFlags=255;
        for (auto& ref:p.ReferenceFramesReconPictureDescriptors) {
            ref.ReconstructedPictureResourceIndex=key?255:0;
            if (!key) {
                ref.OrderHint=ref.PictureIndex=index-1;
                ref.FrameType=index==1?D3D12_VIDEO_ENCODER_AV1_FRAME_TYPE_KEY_FRAME:
                                         D3D12_VIDEO_ENCODER_AV1_FRAME_TYPE_INTER_FRAME;
            }
        }
        if (header.use(D3D12_VIDEO_ENCODER_AV1_FEATURE_FLAG_PALETTE_ENCODING))
            p.Flags|=D3D12_VIDEO_ENCODER_AV1_PICTURE_CONTROL_FLAG_ENABLE_PALETTE_ENCODING;
        const bool copy=key && header.use(D3D12_VIDEO_ENCODER_AV1_FEATURE_FLAG_INTRA_BLOCK_COPY);
        if (copy) p.Flags|=D3D12_VIDEO_ENCODER_AV1_PICTURE_CONTROL_FLAG_ALLOW_INTRA_BLOCK_COPY;
        if (header.use(D3D12_VIDEO_ENCODER_AV1_FEATURE_FLAG_AUTO_SEGMENTATION))
            p.Flags|=D3D12_VIDEO_ENCODER_AV1_PICTURE_CONTROL_FLAG_ENABLE_FRAME_SEGMENTATION_AUTO;
        for (int mode:{4,0,1,2,3}) {
            if (caps.SupportedInterpolationFilters&(1u<<mode)) {
                p.InterpolationFilter=static_cast<D3D12_VIDEO_ENCODER_AV1_INTERPOLATION_FILTERS>(mode);
                break;
            }
        }
        require(caps.SupportedInterpolationFilters!=0,"no AV1 interpolation modes");
        auto transforms=caps.SupportedTxModes[p.FrameType];
        if (transforms&D3D12_VIDEO_ENCODER_AV1_TX_MODE_FLAG_SELECT)
            p.TxMode=D3D12_VIDEO_ENCODER_AV1_TX_MODE_SELECT;
        else if (transforms&D3D12_VIDEO_ENCODER_AV1_TX_MODE_FLAG_LARGEST)
            p.TxMode=D3D12_VIDEO_ENCODER_AV1_TX_MODE_LARGEST;
        else throw std::runtime_error("no supported lossy AV1 transform");
        p.Quantization.BaseQIndex=qIndex;
        if (!copy) {
            p.FrameRestorationConfig=restoration;
            UINT strength=key?3:5;
            p.LoopFilter.LoopFilterLevel[0]=p.LoopFilter.LoopFilterLevel[1]=strength;
            p.LoopFilter.LoopFilterLevelU=p.LoopFilter.LoopFilterLevelV=strength;
            p.CDEF.CdefDampingMinus3=1;
            p.CDEF.CdefBits=2;
            for (UINT j=1;j<=3;++j) {
                p.CDEF.CdefYPriStrength[j]=j;
                p.CDEF.CdefUVPriStrength[j]=j;
                p.CDEF.CdefYSecStrength[j]=j/2;
                p.CDEF.CdefUVSecStrength[j]=j/2;
            }
        }
        return p;
    }

    void transitionDPB(UINT which,D3D12_RESOURCE_STATES from,D3D12_RESOURCE_STATES to) {
        if (array) {
            for (UINT plane=0;plane<2;++plane)
                encode.barrier(dpb[which].Get(),from,to,which+2*plane);
        } else encode.barrier(dpb[which].Get(),from,to);
    }

    void submit(Picture& pic) {
        UINT current=index&1, previous=current^1;
        UINT prevSub=array?previous:0;
        ID3D12Resource* prev=dpb[previous].Get();
        D3D12_VIDEO_ENCODER_ENCODEFRAME_INPUT_ARGUMENTS in{};
        in.pInputFrame=input.Get();
        in.SequenceControlDesc=controls;
        auto& control=in.PictureControlDesc;
        control.Flags=D3D12_VIDEO_ENCODER_PICTURE_CONTROL_FLAG_USED_AS_REFERENCE_PICTURE;
        control.PictureControlCodecData.DataSize=sizeof pic;
        control.PictureControlCodecData.pAV1PicData=&pic;
        if (index) control.ReferenceFrames={1,&prev,&prevSub};
        D3D12_VIDEO_ENCODER_ENCODEFRAME_OUTPUT_ARGUMENTS out{};
        out.Bitstream.pBuffer=stream.Get();
        out.ReconstructedPicture={dpb[current].Get(),array?current:0};
        out.EncoderOutputMetadata.pBuffer=opaque.Get();
        D3D12_VIDEO_ENCODER_RESOLVE_METADATA_INPUT_ARGUMENTS desc{
            codec,profile,format,size,out.EncoderOutputMetadata};
        D3D12_VIDEO_ENCODER_RESOLVE_METADATA_OUTPUT_ARGUMENTS dst{};
        dst.ResolvedLayoutMetadata.pBuffer=resolved.Get();
        encode.begin();
        encode.barrier(opaque.Get(),common,writeVideo);
        encode.barrier(input.Get(),common,readVideo);
        transitionDPB(current,common,writeVideo);
        if (index) transitionDPB(previous,common,readVideo);
        // Compressed stream and resolved metadata target CPU READBACK heaps.
        encode.list->EncodeFrame(engine.Get(),heap.Get(),&in,&out);
        encode.barrier(input.Get(),readVideo,common);
        transitionDPB(current,writeVideo,common);
        if (index) transitionDPB(previous,readVideo,common);
        encode.barrier(opaque.Get(),writeVideo,readVideo);
        encode.list->ResolveEncoderOutputMetadata(&desc,&dst);
        encode.barrier(opaque.Get(),readVideo,common);
        encode.submit(d.Get());
    }
    static void read(ID3D12Resource* src,void* target,size_t offset,size_t bytes) {
        const auto capacity=src->GetDesc().Width;
        require(offset<=capacity && bytes<=capacity-offset,"invalid AV1 readback range");
        D3D12_RANGE range{offset,offset+bytes}, noWrite{};
        void* data=nullptr;
        check(src->Map(0,&range,&data),"AV1 readback");
        require(data!=nullptr,"AV1 readback returned no address");
        std::memcpy(target,static_cast<const BYTE*>(data)+offset,bytes);
        src->Unmap(0,&noWrite);
    }

    void frame(const BYTE* nv12) {
        require(nv12 && index<30,"bad NV12 pointer or AV1 GOP exceeded");
        auto pic=plan();
        upload(nv12);
        submit(pic);
        Resolved m{};
        read(resolved.Get(),&m,0,sizeof m);
        if (m.output.EncodeErrorFlags) fail("EncodeFrame flags",unsigned(m.output.EncodeErrorFlags));
        require(m.output.WrittenSubregionsCount==1,"AV1 driver returned non-single-tile frame");
        UINT64 total=m.output.EncodedBitstreamWrittenBytesCount;
        require(total<=bitstreamCap && m.tile.bSize<=total && m.tile.bSize>m.tile.bStartOffset,
                "AV1 tile exceeds bitstream bounds");
        size_t bytes=size_t(m.tile.bSize-m.tile.bStartOffset);
        // Driver changes are authoritative only for fields it advertises.
        auto& p=m.post;
        auto mask=caps.PostEncodeValuesFlags;
        if (!(mask&D3D12_VIDEO_ENCODER_AV1_POST_ENCODE_VALUES_FLAG_QUANTIZATION))
            p.Quantization=pic.Quantization;
        if (!(mask&D3D12_VIDEO_ENCODER_AV1_POST_ENCODE_VALUES_FLAG_QUANTIZATION_DELTA))
            p.QuantizationDelta=pic.QuantizationDelta;
        if (!(mask&D3D12_VIDEO_ENCODER_AV1_POST_ENCODE_VALUES_FLAG_LOOP_FILTER))
            p.LoopFilter=pic.LoopFilter;
        if (!(mask&D3D12_VIDEO_ENCODER_AV1_POST_ENCODE_VALUES_FLAG_LOOP_FILTER_DELTA))
            p.LoopFilterDelta=pic.LoopFilterDelta;
        if (!(mask&D3D12_VIDEO_ENCODER_AV1_POST_ENCODE_VALUES_FLAG_CDEF_DATA))
            p.CDEF=pic.CDEF;
        if (!(mask&D3D12_VIDEO_ENCODER_AV1_POST_ENCODE_VALUES_FLAG_PRIMARY_REF_FRAME))
            p.PrimaryRefFrame=pic.PrimaryRefFrame;
        if (!(mask&D3D12_VIDEO_ENCODER_AV1_POST_ENCODE_VALUES_FLAG_REFERENCE_INDICES))
            for (UINT j=0;j<7;++j) p.ReferenceIndices[j]=pic.ReferenceIndices[j];
        if (!(mask&D3D12_VIDEO_ENCODER_AV1_POST_ENCODE_VALUES_FLAG_COMPOUND_PREDICTION_MODE))
            p.CompoundPredictionType=pic.CompoundPredictionType;
        if (!(pic.Flags&D3D12_VIDEO_ENCODER_AV1_PICTURE_CONTROL_FLAG_ENABLE_FRAME_SEGMENTATION_AUTO))
            p.SegmentationConfig={};
        packet.clear();
        Bits{}.append(packet,2); // temporal delimiter
        if (index==0) header.sequence(packet);
        header.frame(packet,pic,p,bytes);
        auto offset=packet.size();
        packet.resize(offset+bytes);
        read(stream.Get(),packet.data()+offset,size_t(m.tile.bStartOffset),bytes);
        ++index;
    }
};

void message(char* out,int cap,const char* context,const char* reason=nullptr) {
    if (out && cap>0)
        std::snprintf(out,cap,"%s%s%s",context,reason?" / ":"",reason?reason:"");
}
} // namespace av12

extern "C" void* av12_open(void* origin,int w,int h,int screen,char* info,int cap) {
    std::unique_ptr<av12::Encoder> e;
    try {
        e=std::make_unique<av12::Encoder>();
        e->init(static_cast<ID3D11Device*>(origin),w,h,screen!=0);
        av12::message(info,cap,e->details);
        return e.release();
    } catch (const std::exception& x) {
        av12::message(info,cap,e?e->details:"D3D12 AV1",x.what());
    } catch (...) { av12::message(info,cap,"D3D12 AV1 open failed"); }
    return nullptr;
}

extern "C" int av12_frame(void* handle,const unsigned char* nv12,const unsigned char** data,
                          int* len,char* info,int cap) {
    auto* e=static_cast<av12::Encoder*>(handle);
    if (!e || !data || !len) return 0;
    *data=nullptr; *len=0;
    try {
        e->frame(nv12);
        *data=e->packet.data();
        *len=static_cast<int>(e->packet.size());
        return 1;
    } catch (const std::exception& x) { av12::message(info,cap,e->details,x.what()); }
    catch (...) {av12::message(info,cap,"D3D12 AV1 frame failed");}
    return 0;
}
extern "C" void av12_close(void* handle) { delete static_cast<av12::Encoder*>(handle); }

// Golden OBU regression, independent of the CI runner's GPU/codec extensions.
// The two tiles were produced locally by libaom (128x128 solid teal IP pair,
// 8-bit 4:2:0, real-time mode). The rebuilt packets were decoded externally
// and matched both original YUV frames, each 24,576 bytes. This checks the
// client's wire format only. Never use this vector for a hardware result.
extern "C" int av12_selftest() {
    using namespace av12;
    try {
        constexpr uint8_t golden[]={
            0x12,0x00,0x0a,0x10,0x00,0x00,0x00,0x43,0xfc,0x01,0xfc,0x01,0xfc,0x02,0x4e,0x88,
            0x30,0x30,0x30,0xa0,0x32,0x1c,0x10,0x00,0x40,0xe0,0x00,0x00,0x20,0x00,0x00,0xb4,
            0x4f,0xac,0x16,0x4f,0x85,0x7b,0xe5,0x83,0xff,0x61,0xaf,0x5d,0x1b,0x18,0x96,0x7d,
            0xe3,0x6c,0x12,0x00,0x32,0x14,0x30,0x01,0x1f,0xe0,0x00,0x00,0x00,0x8a,0x00,0x06,
            0x18,0x61,0x84,0x82,0x00,0x00,0x00,0x96,0xd0,0x48
        };
        Header h{128,128,8,0,0};
        Picture pic{};
        Post m{};
        pic.TxMode=D3D12_VIDEO_ENCODER_AV1_TX_MODE_LARGEST;
        m.LoopFilter.LoopFilterDeltaEnabled=1;
        m.Quantization.BaseQIndex=14;
        Bytes out;
        Bits{}.append(out,2);
        h.sequence(out);
        h.frame(out,pic,m,19);
        out.insert(out.end(),golden+31,golden+50);
        Bits{}.append(out,2);
        pic.FrameType=D3D12_VIDEO_ENCODER_AV1_FRAME_TYPE_INTER_FRAME;
        pic.OrderHint=1;
        pic.RefreshFrameFlags=255;
        m.LoopFilter.LoopFilterLevel[0]=m.LoopFilter.LoopFilterLevel[1]=6;
        m.LoopFilter.LoopFilterLevelU=m.LoopFilter.LoopFilterLevelV=6;
        m.CDEF.CdefDampingMinus3=1;
        m.CDEF.CdefYPriStrength[0]=1;
        m.Quantization.BaseQIndex=80;
        h.frame(out,pic,m,3);
        out.insert(out.end(),golden+71,golden+74);
        if (out.size()!=sizeof golden || std::memcmp(out.data(),golden,sizeof golden)) return 0;
        // Separate screen-content vector. The libaom tile (3065 bytes)
        // from a repeated 512x512 text pattern decoded to identical YUV with
        // this header. Only the header bytes are needed to guard IntraBC.
        out.clear();
        Header sc{512,512,8,0,D3D12_VIDEO_ENCODER_AV1_FEATURE_FLAG_128x128_SUPERBLOCK};
        Picture key{};
        key.TxMode=D3D12_VIDEO_ENCODER_AV1_TX_MODE_SELECT;
        key.Flags=D3D12_VIDEO_ENCODER_AV1_PICTURE_CONTROL_FLAG_ENABLE_PALETTE_ENCODING |
                  D3D12_VIDEO_ENCODER_AV1_PICTURE_CONTROL_FLAG_ALLOW_INTRA_BLOCK_COPY;
        Post screenMeta{};
        screenMeta.Quantization.BaseQIndex=19;
        Bits{}.append(out,2);
        sc.sequence(out);
        sc.frame(out,key,screenMeta,3065);
        if (out!=Bytes{0x12,0x00,0x0a,0x10,0x00,0x00,0x00,0x43,0xfc,0x07,0xfc,0x07,0xfd,0x02,
                       0x4e,0x88,0x30,0x30,0x30,0xa0,0x32,0xfe,0x17,0x14,0x00,0xa0,0x98,0x08})
            return 0;
        // Simulate the mandatory restoration + auto segmentation tools
        // reported by the field device, independent of the CI adapter.
        Capabilities caps{};
        caps.SupportedRestorationParams[1][0]=D3D12_VIDEO_ENCODER_AV1_RESTORATION_SUPPORT_FLAG_128x128;
        caps.SupportedRestorationParams[2][1]=D3D12_VIDEO_ENCODER_AV1_RESTORATION_SUPPORT_FLAG_64x64;
        caps.SupportedRestorationParams[0][2]=D3D12_VIDEO_ENCODER_AV1_RESTORATION_SUPPORT_FLAG_64x64;
        auto lr=chooseRestoration(caps,false);
        Bits rb;
        h.restoration(rb,lr);
        // WIENER / SGRPROJ / SWITCHABLE, lr_unit_shift=1, lr_uv_shift=1.
        if (rb.pos!=9 || rb.bytes!=Bytes{0xb6,0x80}) return 0;
        Post segmented{};
        auto& sg=segmented.SegmentationConfig;
        sg.NumSegments=1;
        sg.SegmentsData[0].EnabledFeatures=D3D12_VIDEO_ENCODER_AV1_SEGMENTATION_MODE_FLAG_ALT_Q |
                                          D3D12_VIDEO_ENCODER_AV1_SEGMENTATION_MODE_FLAG_ALT_GLOBALMV;
        sg.SegmentsData[0].FeatureValue[0]=-1;
        Bits ab;
        Header::segmentation(ab,segmented,true);
        // Enabled, first feature enabled, signed -1 (9 bits), six disabled
        // features, global motion enabled, seven unused segments.
        if (ab.pos!=74 || ab.bytes!=Bytes{0xff,0xe0,0x40,0,0,0,0,0,0,0}) return 0;
        out.clear();
        Bits{}.append(out,6,32767);
        if (out!=Bytes{0x32,0xff,0xff,0x01}) return 0;
        m.CDEF.CdefBits=4;
        try { h.frame(out,pic,m,3); }
        catch (const std::runtime_error&) { return 1; }
        return 0;
    } catch (...) { return 0; }
}
