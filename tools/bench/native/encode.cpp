// Windows-only hardware video encoding. Never enumerate software encoders.
// COM/MF startup and multithread protection of the D3D11 device are owned by
// platform.cpp. All functions below run on the same worker thread.
#include "lab.h"
#include <windows.h>
#include <d3d11.h>
#include <mfapi.h>
#include <mfidl.h>
#include <mferror.h>
#include <mftransform.h>
#include <icodecapi.h>
#include <codecapi.h>
#include <wrl/client.h>
#include <algorithm>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <deque>
#include <memory>
#include <stdexcept>
#include <string>
#include <vector>

namespace {
using Microsoft::WRL::ComPtr;
using Bytes = std::vector<BYTE>;
constexpr int gop = 30;
constexpr GUID adapter_key = {0x1d39518c,0xe220,0x4da8,{0xa0,0x7f,0xba,0x17,0x25,0x52,0xd6,0xb1}};

void check(HRESULT hr, const char* stage) {
    if (SUCCEEDED(hr)) return;
    char msg[160];
    std::snprintf(msg,sizeof(msg),"%s (HRESULT 0x%08X)",stage,static_cast<unsigned>(hr));
    throw std::runtime_error(msg);
}

void write(char* dst, int cap, const char* s) {
    if (dst && cap > 0) std::snprintf(dst,cap,"%s",s);
}

struct Candidates {
    IMFActivate** list = nullptr;
    UINT32 count = 0;
    ~Candidates() {
        for (UINT32 i = 0; i<count; ++i) list[i]->Release();
        CoTaskMemFree(list);
    }
    HRESULT find(ID3D11Device* device, bool hevc, bool pinned) {
        MFT_REGISTER_TYPE_INFO output{MFMediaType_Video,hevc ? MFVideoFormat_HEVC : MFVideoFormat_H264};
        // Ask for video encoders first, negotiate NV12 when configuring each.
        // Some hardware MFTs omit the input subtype at registration.
        if (!pinned)
            return MFTEnumEx(MFT_CATEGORY_VIDEO_ENCODER,MFT_ENUM_FLAG_HARDWARE,nullptr,&output,&list,&count);
        using EnumFn = HRESULT(WINAPI*)(GUID,UINT32,const MFT_REGISTER_TYPE_INFO*,
            const MFT_REGISTER_TYPE_INFO*,IMFAttributes*,IMFActivate***,UINT32*);
        auto fn = reinterpret_cast<EnumFn>(GetProcAddress(GetModuleHandleW(L"mfplat.dll"),"MFTEnum2"));
        if (!fn) return E_NOTIMPL;
        ComPtr<IDXGIDevice> dx;
        ComPtr<IDXGIAdapter> adapter;
        ComPtr<IMFAttributes> attrs;
        DXGI_ADAPTER_DESC desc{};
        if (FAILED(device->QueryInterface(IID_PPV_ARGS(&dx))) || FAILED(dx->GetAdapter(&adapter)) ||
            FAILED(adapter->GetDesc(&desc)) || FAILED(MFCreateAttributes(&attrs,1)) ||
            FAILED(attrs->SetBlob(adapter_key,reinterpret_cast<BYTE*>(&desc.AdapterLuid),sizeof(LUID))))
            return E_FAIL;
        return fn(MFT_CATEGORY_VIDEO_ENCODER,MFT_ENUM_FLAG_HARDWARE,nullptr,&output,attrs.Get(),&list,&count);
    }
};

std::string name(IMFActivate* a) {
    wchar_t n[256]{};
    char utf8[1024]{};
    if (SUCCEEDED(a->GetString(MFT_FRIENDLY_NAME_Attribute,n,256,nullptr)) &&
        WideCharToMultiByte(CP_UTF8,0,n,-1,utf8,sizeof(utf8),nullptr,nullptr)) return utf8;
    return "unnamed hardware MFT";
}

// The probe consumes the first rejected operation before preparing another
// lane. A subsequent rollback must neither erase it nor issue extra COM calls.
#ifdef LIFEOS_ACCEPTANCE
struct QualityFailure {
    const char* stage;
    unsigned hr, expected, vt, actual;
};
thread_local QualityFailure qualityFailure{};
// Set only by the optional synthetic HEVC child. Never treat S_FALSE or an
// error from a different operation as a missing IsModifiable implementation.
thread_local bool probeUnknownQuality=false;
thread_local unsigned probedChanges=0;
constexpr bool probeMissingQuery(bool enabled,HRESULT hr) {
    return enabled && hr==E_NOTIMPL;
}
static_assert(!probeMissingQuery(false,E_NOTIMPL) && !probeMissingQuery(true,S_FALSE)
              && !probeMissingQuery(true,E_FAIL) && probeMissingQuery(true,E_NOTIMPL));
#endif
void rememberQualityFailure(const char* stage,HRESULT hr,ULONG expected=0,
                            const VARIANT* value=nullptr) noexcept {
#ifdef LIFEOS_ACCEPTANCE
    if (!stage || qualityFailure.stage) return;
    unsigned vt=value ? value->vt : VT_EMPTY;
    unsigned actual=vt==VT_UI4 ? value->ulVal : vt==VT_I4 ? unsigned(value->lVal) : 0u;
    qualityFailure={stage,static_cast<unsigned>(hr),static_cast<unsigned>(expected),vt,actual};
#else
    (void)stage; (void)hr; (void)expected; (void)value;
#endif
}

bool control(ICodecAPI* codec, const GUID& key, ULONG v, bool boolean=false,
             const char* stage=nullptr) {
    if (!codec) return false;
    VARIANT arg{};
    if (boolean) { arg.vt=VT_BOOL; arg.boolVal=v ? VARIANT_TRUE : VARIANT_FALSE; }
    else { arg.vt=VT_UI4; arg.ulVal=v; }
    const HRESULT hr=codec->SetValue(&key,&arg);
    if(hr!=S_OK && stage) rememberQualityFailure(stage,hr,v);
    return hr==S_OK;
}

ComPtr<IMFMediaType> media(int w,int h,const GUID& subtype) {
    ComPtr<IMFMediaType> m;
    check(MFCreateMediaType(&m),"create media type");
    check(m->SetGUID(MF_MT_MAJOR_TYPE,MFMediaType_Video),"video type");
    check(m->SetGUID(MF_MT_SUBTYPE,subtype),"video subtype");
    check(MFSetAttributeSize(m.Get(),MF_MT_FRAME_SIZE,w,h),"frame size");
    // The benchmark runs accelerated. Physical sampling intervals live in the
    // independent timeline; use a standard nominal rate for driver negotiation.
    check(MFSetAttributeRatio(m.Get(),MF_MT_FRAME_RATE,30,1),"frame rate");
    check(MFSetAttributeRatio(m.Get(),MF_MT_PIXEL_ASPECT_RATIO,1,1),"aspect");
    check(m->SetUINT32(MF_MT_INTERLACE_MODE,MFVideoInterlace_Progressive),"interlace");
    m->SetUINT32(MF_MT_YUV_MATRIX,MFVideoTransferMatrix_BT601);
    m->SetUINT32(MF_MT_VIDEO_NOMINAL_RANGE,MFNominalRange_16_235);
    return m;
}

// The MF H.264/HEVC elementary stream subtypes use Annex B. A few transforms
// expose only the initial parameter sets in MF_MT_MPEG_SEQUENCE_HEADER. Cache
// parameter NALs, and make each random-access picture independently decodable.
struct Headers {
    Bytes vps,sps,pps;
    bool inspect(const Bytes& b, bool hevc) {
        bool idr=false;
        size_t start=0;
        auto nal = [&](size_t end) {
            if (!start || start>=end) return;
            int type=hevc ? ((b[start]>>1)&63) : (b[start]&31);
            if (hevc ? type==19 || type==20 : type==5) idr=true;
            Bytes* set=hevc && type==32 ? &vps : type==(hevc?33:7) ? &sps : type==(hevc?34:8) ? &pps : nullptr;
            if (!set) return;
            while (end>start && b[end-1]==0) --end;
            set->assign({0,0,0,1});
            set->insert(set->end(),b.begin()+start,b.begin()+end);
        };
        for (size_t i=2;i+1<b.size();++i) {
            if (b[i]==1 && !b[i-1] && !b[i-2]) {
                nal(i-2);
                start=i+1;
            }
        }
        nal(b.size());
        return idr;
    }
    bool complete(bool hevc) const { return !sps.empty() && !pps.empty() && (!hevc || !vps.empty()); }
    void repair(Bytes& b,bool hevc) {
        Headers packet;
        bool idr=packet.inspect(b,hevc);
        bool prefix=idr && !packet.complete(hevc);
        if (!packet.vps.empty()) vps.swap(packet.vps);
        if (!packet.sps.empty()) sps.swap(packet.sps);
        if (!packet.pps.empty()) pps.swap(packet.pps);
        if (!prefix) return;
        if (!complete(hevc)) throw std::runtime_error("Hardware MFT returned an IDR without required parameter sets");
        Bytes access;
        access.reserve(vps.size()+sps.size()+pps.size()+b.size());
        for (const Bytes* part:{&vps,&sps,&pps,&b}) access.insert(access.end(),part->begin(),part->end());
        b.swap(access);
    }
};

// Per-thread, consumed by the isolated hardware acceptance probe. Never
// keep references to a retired transform or a packet in the diagnostics.
thread_local unsigned closedCount=0,confirmedCount=0,timeoutCount=0;
bool confirms(ICodecAPI* c,const GUID& key,ULONG expected,const char* stage) noexcept {
    if(!c)return false;
    VARIANT result{};
    const HRESULT hr=c->GetValue(&key,&result);
    const bool matched=SUCCEEDED(hr)&&
#ifdef LIFEOS_ACCEPTANCE
        (!probeUnknownQuality || hr==S_OK) &&
#endif
        ((result.vt==VT_UI4&&result.ulVal==expected)||
         (result.vt==VT_I4&&ULONG(result.lVal)==expected));
    if(!matched && stage) rememberQualityFailure(stage,hr,expected,&result);
    VariantClear(&result);
    return matched;
}
struct Encoder {
    ComPtr<IMFActivate> activation;
    ComPtr<IMFTransform> mft;
    ComPtr<IMFShutdown> shutdown;
    ComPtr<IMFMediaEventGenerator> events;
    ComPtr<ICodecAPI> codec;
    ComPtr<ID3D11Device> device;
    ComPtr<ID3D11DeviceContext> dc;
    ComPtr<IMFDXGIDeviceManager> manager;
    ComPtr<ID3D11Texture2D> staging;
    MFT_INPUT_STREAM_INFO input{};
    MFT_OUTPUT_STREAM_INFO output{};
    DWORD inId=0,outId=0;
    LONGLONG firstTime=0;
    unsigned w{},h{},sent{},received{},credits{};
    bool hevc=false,streaming=false,draining=false,drained=false;
    Headers headers;
    std::deque<Bytes> ready;
    Bytes packet;
    std::string details;

    ~Encoder() {
        if (streaming) {
            if (!drained) mft->ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH,0);
            mft->ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING,0);
        }
        // DrainComplete only covers samples. Keep the MFT, event generator,
        // device manager and context alive while async shutdown is pending.
        // ShutdownObject removes the activation cache's own MFT reference.
        if (activation) activation->ShutdownObject();
        if (shutdown) {
            MFSHUTDOWN_STATUS state=MFSHUTDOWN_INITIATED;
            HRESULT hr=shutdown->GetShutdownStatus(&state);
            if (hr==MF_E_INVALIDREQUEST) {
                shutdown->Shutdown();
                hr=shutdown->GetShutdownStatus(&state);
            }
            const ULONGLONG end=GetTickCount64()+1500;
            while (hr==S_OK && state==MFSHUTDOWN_INITIATED && GetTickCount64()<end) {
                Sleep(2);
                hr=shutdown->GetShutdownStatus(&state);
            }
            if (streaming && hr==S_OK) {
                if (state==MFSHUTDOWN_COMPLETED) ++confirmedCount;
                else ++timeoutCount;
            }
        }
        if (streaming) ++closedCount;
        events.Reset(); codec.Reset(); shutdown.Reset(); mft.Reset();
        activation.Reset(); manager.Reset();
    }

    void readHeader() {
        ComPtr<IMFMediaType> type;
        UINT32 n=0;
        if (FAILED(mft->GetOutputCurrentType(outId,&type)) ||
            FAILED(type->GetBlobSize(MF_MT_MPEG_SEQUENCE_HEADER,&n)) || !n || n>65536) return;
        Bytes b(n);
        if (SUCCEEDED(type->GetBlob(MF_MT_MPEG_SEQUENCE_HEADER,b.data(),n,nullptr)))
            headers.inspect(b,hevc);
    }

    void open(IMFActivate* a, ID3D11Device* d, int width, int height, bool isHevc,
              int quality, bool pinned, bool dxgi) {
        device=d; device->GetImmediateContext(&dc);
        w=width; h=height; hevc=isHevc;
        activation=a;
        check(a->ActivateObject(IID_PPV_ARGS(&mft)),"activate hardware MFT");
        mft.As(&shutdown);
        ComPtr<IMFAttributes> attrs;
        check(mft->GetAttributes(&attrs),"MFT attributes");
        if (!MFGetAttributeUINT32(attrs.Get(),MF_TRANSFORM_ASYNC,FALSE))
            throw std::runtime_error("MFT did not declare asynchronous hardware operation");
        check(attrs->SetUINT32(MF_TRANSFORM_ASYNC_UNLOCK,TRUE),"MF_TRANSFORM_ASYNC_UNLOCK");
        check(mft.As(&events),"hardware MFT event interface");
        attrs->SetUINT32(MF_LOW_LATENCY,TRUE);
        mft.As(&codec);
        DWORD ni=0,no=0;
        check(mft->GetStreamCount(&ni,&no),"MFT stream count");
        if (ni!=1 || no!=1) throw std::runtime_error("Unexpected multi-stream encoder");
        HRESULT ids=mft->GetStreamIDs(1,&inId,1,&outId);
        if (ids!=E_NOTIMPL) check(ids,"stream identifiers");
        if (dxgi) {
            if (!MFGetAttributeUINT32(attrs.Get(),MF_SA_D3D11_AWARE,FALSE))
                throw std::runtime_error("No D3D11 texture input on this MFT");
            UINT token=0;
            check(MFCreateDXGIDeviceManager(&token,&manager),"create DXGI manager");
            check(manager->ResetDevice(d,token),"attach D3D11 device");
            check(mft->ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER,reinterpret_cast<ULONG_PTR>(manager.Get())),
                  "attach DXGI manager");
        }

        control(codec.Get(),CODECAPI_AVLowLatencyMode,1,true);
        auto out=media(w,h,hevc ? MFVideoFormat_HEVC : MFVideoFormat_H264);
        UINT32 bitrate = w*h*45/10; // nominal 0.15 bits/pixel at 30 fps
        check(out->SetUINT32(MF_MT_AVG_BITRATE,bitrate),"target bitrate");
        // A number of hardware encoders require an explicit profile.
        out->SetUINT32(MF_MT_MPEG2_PROFILE,hevc ? 1u : 100u); // HEVC Main / AVC High
        auto in=media(w,h,MFVideoFormat_NV12);
        in->SetUINT32(MF_MT_DEFAULT_STRIDE,w);
        in->SetUINT32(MF_MT_SAMPLE_SIZE,w*h*3/2);
        in->SetUINT32(MF_MT_ALL_SAMPLES_INDEPENDENT,TRUE);
        in->SetUINT32(MF_MT_FIXED_SIZE_SAMPLES,TRUE);
        auto controls = [&] {
            bool mode=control(codec.Get(),CODECAPI_AVEncCommonRateControlMode,eAVEncCommonRateControlMode_Quality);
            bool qualitySet=mode && control(codec.Get(),CODECAPI_AVEncCommonQuality,quality);
            return mode ? qualitySet ? "Q"+std::to_string(quality) : std::string("quality mode (driver level)")
                        : std::string("driver RC, requested ")+std::to_string(bitrate)+" bps";
        };
        std::string rc=controls();
        bool b0=control(codec.Get(),CODECAPI_AVEncMPVDefaultBPictureCount,0);
        bool g=control(codec.Get(),CODECAPI_AVEncMPVGOPSize,gop);
        HRESULT hr=mft->SetOutputType(outId,out.Get(),0);
        bool inputFirst=hr==MF_E_TRANSFORM_TYPE_NOT_SET;
        if (inputFirst) {
            check(mft->SetInputType(inId,in.Get(),0),"NV12 input type");
            hr=mft->SetOutputType(outId,out.Get(),0);
        }
        if (FAILED(hr)) {
            out->DeleteItem(MF_MT_MPEG2_PROFILE);
            check(mft->SetOutputType(outId,out.Get(),0),"video output type");
        }
        if (!inputFirst) check(mft->SetInputType(inId,in.Get(),0),"NV12 input type");
        if (!b0) b0=control(codec.Get(),CODECAPI_AVEncMPVDefaultBPictureCount,0);
        if (!g) g=control(codec.Get(),CODECAPI_AVEncMPVGOPSize,gop);
        if (rc.find("driver")!=std::string::npos) rc=controls();
        check(mft->GetInputStreamInfo(inId,&input),"input stream info");
        check(mft->GetOutputStreamInfo(outId,&output),"output stream info");
        readHeader();
        check(mft->ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING,0),"begin stream");
        streaming=true;
        check(mft->ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM,0),"start stream");
        wait(true);
        details="HW MFT / "+name(a)+(pinned?" / adapter LUID":" / system hardware list (adapter unverified)")
                 +(manager?" / D3D11 NV12":" / NV12 CPU staging")+" / "+rc
                 +(g?" / GOP30":" / driver GOP")+(b0?" / B0":" / driver B");
    }

    // Input samples can remain in the driver after ProcessInput returns. The
    // video processor reuses its texture; give the MFT a separate lifetime.
    ComPtr<IMFMediaBuffer> makeInput(ID3D11Texture2D* src) {
        if (!src) throw std::runtime_error("Missing NV12 texture");
        D3D11_TEXTURE2D_DESC desc{};
        src->GetDesc(&desc);
        if (desc.Width!=w || desc.Height!=h || desc.Format!=DXGI_FORMAT_NV12)
            throw std::runtime_error("Unexpected encoder texture format or size");
        ComPtr<IMFMediaBuffer> buf;
        desc.BindFlags=desc.MiscFlags=desc.CPUAccessFlags=0;
        desc.Usage=D3D11_USAGE_DEFAULT;
        if (manager) {
            ComPtr<ID3D11Texture2D> own;
            check(device->CreateTexture2D(&desc,nullptr,&own),"allocate NV12 sample");
            dc->CopyResource(own.Get(),src);
            check(MFCreateDXGISurfaceBuffer(__uuidof(ID3D11Texture2D),own.Get(),0,FALSE,&buf),"wrap NV12 sample");
        } else {
            if (!staging) {
                desc.Usage=D3D11_USAGE_STAGING;
                desc.CPUAccessFlags=D3D11_CPU_ACCESS_READ;
                check(device->CreateTexture2D(&desc,nullptr,&staging),"allocate staging NV12");
            }
            const DWORD length=w*h*3/2;
            check(MFCreateAlignedMemoryBuffer(std::max<DWORD>(length,input.cbSize),input.cbAlignment,&buf),"input memory");
            dc->CopyResource(staging.Get(),src);
            D3D11_MAPPED_SUBRESOURCE map{};
            check(dc->Map(staging.Get(),0,D3D11_MAP_READ,0,&map),"read NV12");
            BYTE* data=nullptr;
            DWORD capacity=0;
            HRESULT locked=buf->Lock(&data,&capacity,nullptr);
            if (SUCCEEDED(locked)) {
                if (!data || !map.pData || capacity<length || map.RowPitch<w) locked=E_UNEXPECTED;
                else for (size_t y=0;y<h*3/2;++y)
                    std::memcpy(data+y*w,static_cast<BYTE*>(map.pData)+y*map.RowPitch,w);
                HRESULT unlocked=buf->Unlock();
                if (SUCCEEDED(locked)) locked=unlocked;
            }
            dc->Unmap(staging.Get(),0);
            check(locked,"lock NV12 memory");
        }
        check(buf->SetCurrentLength(w*h*3/2),"input length");
        return buf;
    }

    void outputOne() {
        MFT_OUTPUT_DATA_BUFFER raw{};
        raw.dwStreamID=outId;
        ComPtr<IMFSample> sample;
        if (!(output.dwFlags & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES))) {
            ComPtr<IMFMediaBuffer> b;
            check(MFCreateSample(&sample),"output sample");
            check(MFCreateAlignedMemoryBuffer(std::max<DWORD>(output.cbSize,w*h*2),output.cbAlignment,&b),"output memory");
            check(sample->AddBuffer(b.Get()),"add output buffer");
            raw.pSample=sample.Get();
        }
        DWORD status=0;
        HRESULT hr=mft->ProcessOutput(0,1,&raw,&status);
        if (raw.pEvents) raw.pEvents->Release();
        if (raw.pSample && raw.pSample!=sample.Get()) sample.Attach(raw.pSample);
        if (hr==MF_E_TRANSFORM_STREAM_CHANGE) {
            ComPtr<IMFMediaType> available;
            check(mft->GetOutputAvailableType(outId,0,&available),"stream change");
            check(mft->SetOutputType(outId,available.Get(),0),"renegotiate output");
            check(mft->GetOutputStreamInfo(outId,&output),"new stream info");
            readHeader();
            return;
        }
        check(hr,"hardware ProcessOutput");
        if (!raw.pSample || (raw.dwStatus & MFT_OUTPUT_DATA_BUFFER_NO_SAMPLE)==MFT_OUTPUT_DATA_BUFFER_NO_SAMPLE) return;
        LONGLONG pts=0;
        if (SUCCEEDED(sample->GetSampleTime(&pts))) {
            // Some drivers apply a constant start-time offset. A change in
            // relative order still invalidates timeline and quality metrics.
            if (!received) firstTime=pts;
            if (std::abs((pts-firstTime)-LONGLONG(received)*10000000/30)>160000)
                throw std::runtime_error("MFT reordered or dropped frames; aborting timeline comparison");
        }
        ComPtr<IMFMediaBuffer> b;
        check(sample->ConvertToContiguousBuffer(&b),"video packet");
        DWORD n=0;
        check(b->GetCurrentLength(&n),"video packet length");
        if (!n || n>128u*1024*1024) throw std::runtime_error("Invalid hardware packet length");
        Bytes bytes(n);
        BYTE* data=nullptr;
        DWORD capacity=0,actual=0;
        check(b->Lock(&data,&capacity,&actual),"lock encoded bytes");
        if(!data||actual!=n||actual>capacity){
            b->Unlock();
            throw std::runtime_error("Invalid encoded sample extent");
        }
        std::memcpy(bytes.data(),data,n);
        check(b->Unlock(),"unlock encoded bytes");
        if (bytes.size()<4 || bytes[0] || bytes[1] || (bytes[2]!=1 && (bytes[2] || bytes[3]!=1)))
            throw std::runtime_error("Hardware MFT did not produce an Annex B stream");
        if (!received) readHeader();
        headers.repair(bytes,hevc);
        ready.push_back(std::move(bytes));
        ++received;
    }

    // Exactly one ProcessInput per NeedInput credit and one ProcessOutput per
    // HaveOutput event. Never make a blocking GetEvent call on a driver.
    bool pump() {
        ComPtr<IMFMediaEvent> ev;
        HRESULT hr=events->GetEvent(MF_EVENT_FLAG_NO_WAIT,&ev);
        if (hr==MF_E_NO_EVENTS_AVAILABLE) return false;
        check(hr,"encoder event queue");
        MediaEventType kind=0;
        check(ev->GetType(&kind),"event type");
        HRESULT result=S_OK;
        check(ev->GetStatus(&result),"event status");
        check(result,"hardware encoder event");
        if (kind==METransformNeedInput) ++credits;
        else if (kind==METransformHaveOutput) outputOne();
        else if (kind==METransformDrainComplete) drained=true;
        else if (kind==MEError) throw std::runtime_error("Media Foundation encoder error event");
        return true;
    }

    void wait(bool inputNeeded) {
        ULONGLONG until=GetTickCount64()+5000;
        while (inputNeeded ? !credits : !drained && ready.empty()) {
            if (GetTickCount64()>=until)
                throw std::runtime_error(inputNeeded?"MFT input event timeout":"MFT drain timeout");
            if (!pump()) Sleep(1);
        }
    }
    void submit(ID3D11Texture2D* texture) {
        if (draining) throw std::runtime_error("Cannot submit after drain");
        wait(true);
        ComPtr<IMFSample> sample;
        check(MFCreateSample(&sample),"input sample");
        auto buf=makeInput(texture);
        check(sample->AddBuffer(buf.Get()),"add NV12 buffer");
        auto pts=static_cast<LONGLONG>(sent)*10000000/30;
        check(sample->SetSampleTime(pts),"sample timestamp");
        check(sample->SetSampleDuration((LONGLONG(sent)+1)*10000000/30-pts),"sample duration");
        if (!(sent%gop)) control(codec.Get(),CODECAPI_AVEncVideoForceKeyFrame,1);
        check(mft->ProcessInput(inId,sample.Get(),0),"hardware ProcessInput");
        ++sent; --credits;
        for (int i=0;i<32 && pump();++i) {}
    }
    void drain() {
        if (!draining) {
            check(mft->ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM,inId),"end of input");
            check(mft->ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN,0),"drain hardware MFT");
            draining=true;
        }
        wait(false);
        if (drained && sent!=received) throw std::runtime_error("MFT output count differs from submitted frames");
    }
};

int next(void* handle,void* texture,bool drain,const unsigned char** data,int* len,char* err,int cap) {
    if (data) *data=nullptr;
    if (len) *len=0;
    try {
        if (!handle || !data || !len) throw std::runtime_error("Invalid MFT arguments");
        auto& enc=*static_cast<Encoder*>(handle);
        if (drain) enc.drain();
        else if (texture) enc.submit(static_cast<ID3D11Texture2D*>(texture));
        else for (int i=0;i<32 && enc.pump();++i) {}
        if (enc.ready.empty()) return 2;
        enc.packet=std::move(enc.ready.front());
        enc.ready.pop_front();
        *data=enc.packet.data();
        *len=static_cast<int>(enc.packet.size());
        return 1;
    } catch (const std::exception& e) { write(err,cap,e.what()); return 0; }
}
} // namespace

extern "C" void* enc_open(void* device,int width,int height,int hevc,int cq,char* info,int cap) {
    try {
        if (!device || width<2 || height<2 || width>8192 || height>8192 || ((width|height)&1) || cq<1 || cq>100)
            throw std::runtime_error("MFT requires a D3D11 device, even dimensions and quality 1..100");
        auto* d=static_cast<ID3D11Device*>(device);
        std::string fault=hevc?"No HEVC hardware MFT registered":"No H.264 hardware MFT registered";
        for (bool pinned:{true,false}) {
            Candidates found;
            HRESULT hr=found.find(d,hevc!=0,pinned);
            if (pinned && FAILED(hr)) continue;
            check(hr,"MFTEnumEx hardware");
            for (bool dxgi:{true,false}) for (unsigned i=0;i<found.count;++i) {
                auto* a=found.list[i];
                try {
                    auto enc=std::make_unique<Encoder>();
                    enc->open(a,d,width,height,hevc!=0,cq,pinned,dxgi);
                    write(info,cap,enc->details.c_str());
                    return enc.release();
                } catch (const std::exception& e) {
                    fault=name(a)+(dxgi?" / DXGI: ":" / CPU staging: ")+e.what();
                }
            }
        }
        write(info,cap,fault.c_str());
    } catch (const std::exception& e) { write(info,cap,e.what()); }
    return nullptr;
}
extern "C" int enc_frame(void* h,void* t,const unsigned char** data,int* len,char* err,int cap) {
    return next(h,t,false,data,len,err,cap);
}
// Collect asynchronous output without draining or waiting for another desktop change.
extern "C" void enc_force(void* h) { if(h) control(static_cast<Encoder*>(h)->codec.Get(),CODECAPI_AVEncVideoForceKeyFrame,1); }
extern "C" int enc_poll(void* h,const unsigned char** data,int* len,char* err,int cap) {
    return next(h,nullptr,false,data,len,err,cap);
}
extern "C" int enc_flush(void* h,const unsigned char** data,int* len,char* err,int cap) {
    return next(h,nullptr,true,data,len,err,cap);
}
extern "C" void enc_close(void* h) { delete static_cast<Encoder*>(h); }
// The recorder borrows a packet only until DPAPI and SQLite finish. Release
// the backing storage at that point, even if the desktop is static for hours.
// Queued packets and the VPS/SPS/PPS needed for later IDRs stay untouched.
extern "C" void enc_release_packet(void* h) noexcept {
    if(h) Bytes{}.swap(static_cast<Encoder*>(h)->packet);
}

// A rejected control is not sufficient proof that the driver kept its old
// quality. Return -1 if we cannot positively restore Q82. The owner drains
// and restarts the encoder before it can submit another frame in this case.
extern "C" int enc_quality(void* h,unsigned q) noexcept {
    auto* enc=static_cast<Encoder*>(h);
    if(!enc || !enc->hevc || enc->draining || (q!=70 && q!=82))return -1;
    auto* codec=enc->codec.Get();
    const auto& key=CODECAPI_AVEncCommonQuality;
    const auto& rc=CODECAPI_AVEncCommonRateControlMode;
    auto verified=[&](ULONG v,const char* modeStage=nullptr,const char* qualityStage=nullptr) {
        return confirms(codec,rc,eAVEncCommonRateControlMode_Quality,modeStage)
            && confirms(codec,key,v,qualityStage);
    };
    if(!codec) {
#ifdef LIFEOS_ACCEPTANCE
        qualityFailure.stage="ICodecAPI.unavailable";
#endif
        return q==70?0:-1;
    }
    if(!verified(q==70?82:70,"GetValue.initial.rateControl","GetValue.initial.quality"))
        return q==70?0:-1;
    const HRESULT modifiable=codec->IsModifiable(&key);
#ifdef LIFEOS_ACCEPTANCE
    if(probeMissingQuery(probeUnknownQuality,modifiable)) {
        ++probedChanges;
    } else
#endif
    if(modifiable!=S_OK) {
        rememberQualityFailure("IsModifiable.quality",modifiable);
        return q==70?0:-1;
    }
    if(control(codec,key,q,false,"SetValue.quality")
       && verified(q,"GetValue.changed.rateControl","GetValue.changed.quality")
       && control(codec,CODECAPI_AVEncVideoForceKeyFrame,1,false,"SetValue.forceKeyFrame"))return 1;
    if(q==70 && (verified(82) || (control(codec,key,82)&&verified(82))))return 0;
    return -1;
}
extern "C" void enc_shutdown_stats(unsigned* out) noexcept {
    out[0]=closedCount;out[1]=confirmedCount;out[2]=timeoutCount;
}
#ifdef LIFEOS_ACCEPTANCE
extern "C" void enc_probe_unknown_quality() noexcept { probeUnknownQuality=true; }
extern "C" unsigned enc_probe_count() noexcept { return probedChanges; }
// All stage names are string literals. No native allocations cross the ABI.
extern "C" const char* enc_take_quality_failure(unsigned* out) noexcept {
    const auto failure=qualityFailure;
    qualityFailure={};
    out[0]=failure.hr; out[1]=failure.expected; out[2]=failure.vt; out[3]=failure.actual;
    return failure.stage;
}
#include "../../../app/native/hevc_trace.h"
#endif
