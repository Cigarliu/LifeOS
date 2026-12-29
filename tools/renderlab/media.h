#include <d3d10.h>
// Lab hook invoked only for a validated NV12 DXGI output (see prepare.py).
static bool labSurface(ID3D11Texture2D*,UINT);
#include "generated/decode.inc"
extern "C" size_t transfer(const BYTE*,BYTE*,size_t,int);
static ComPtr<ID3D11Device> gpu;
static ComPtr<ID3D11DeviceContext> ctx;
static ComPtr<IDXGIAdapter> adapter;
static bool warp=false;
static void device(){
 UINT f=D3D11_CREATE_DEVICE_BGRA_SUPPORT;
 HRESULT hr=D3D11CreateDevice(nullptr,D3D_DRIVER_TYPE_HARDWARE,nullptr,f|D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
   nullptr,0,D3D11_SDK_VERSION,&gpu,nullptr,&ctx);
 if(FAILED(hr))hr=D3D11CreateDevice(nullptr,D3D_DRIVER_TYPE_HARDWARE,nullptr,f,nullptr,0,D3D11_SDK_VERSION,&gpu,nullptr,&ctx);
 if(FAILED(hr)){
  warp=true;OK(D3D11CreateDevice(nullptr,D3D_DRIVER_TYPE_WARP,nullptr,f,nullptr,0,D3D11_SDK_VERSION,&gpu,nullptr,&ctx));
 }
 ComPtr<IDXGIDevice> dev;OK(gpu.As(&dev));OK(dev->GetAdapter(&adapter));
 DXGI_ADAPTER_DESC desc{};OK(adapter->GetDesc(&desc));
 ComPtr<IDXGIAdapter1> a1;DXGI_ADAPTER_DESC1 desc1{};
 if(SUCCEEDED(adapter.As(&a1))&&SUCCEEDED(a1->GetDesc1(&desc1)))warp|=(desc1.Flags&DXGI_ADAPTER_FLAG_SOFTWARE)!=0;
 warp|=(desc.VendorId==0x1414&&desc.DeviceId==0x8c)||wstring(desc.Description)==L"Microsoft Basic Render Driver";
 record("adapter",utf(desc.Description));metric("warp",warp);
 ComPtr<ID3D10Multithread> protection;
 if(SUCCEEDED(ctx.As(&protection)))protection->SetMultithreadProtected(TRUE);
}
static ComPtr<ID3D11Texture2D> texture(UINT w,UINT h,UINT usage=D3D11_USAGE_DEFAULT){
 D3D11_TEXTURE2D_DESC d{};d.Width=w;d.Height=h;
 d.Format=DXGI_FORMAT_B8G8R8A8_UNORM;d.MipLevels=d.ArraySize=d.SampleDesc.Count=1;
 d.Usage=(D3D11_USAGE)usage;
 if(usage==D3D11_USAGE_STAGING)d.CPUAccessFlags=D3D11_CPU_ACCESS_READ;
 else d.BindFlags=D3D11_BIND_RENDER_TARGET|D3D11_BIND_SHADER_RESOURCE;
 ComPtr<ID3D11Texture2D> t;OK(gpu->CreateTexture2D(&d,nullptr,&t));return t;
}
struct Processor {
 ComPtr<ID3D11VideoDevice> dev;
 ComPtr<ID3D11VideoContext> context;
 ComPtr<ID3D11VideoProcessorEnumerator> en;
 ComPtr<ID3D11VideoProcessor> vp;
 UINT w=0,h=0;
 void blit(ID3D11Texture2D* in,UINT index,ID3D11Texture2D* out){
  D3D11_TEXTURE2D_DESC desc{};in->GetDesc(&desc);
  if(!vp||w!=desc.Width||h!=desc.Height){
   dev.Reset();context.Reset();en.Reset();vp.Reset();
   w=desc.Width;h=desc.Height;
   OK(gpu.As(&dev));OK(ctx.As(&context));
   D3D11_VIDEO_PROCESSOR_CONTENT_DESC c{};
   c.InputFrameFormat=D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE;c.InputWidth=w;c.InputHeight=h;
   c.OutputWidth=IW;c.OutputHeight=IH;c.InputFrameRate=c.OutputFrameRate={30,1};
   c.Usage=D3D11_VIDEO_USAGE_PLAYBACK_NORMAL;
   OK(dev->CreateVideoProcessorEnumerator(&c,&en));
   OK(dev->CreateVideoProcessor(en.Get(),0,&vp));
   RECT r{0,0,IW,IH};
   context->VideoProcessorSetStreamSourceRect(vp.Get(),0,TRUE,&r);
   context->VideoProcessorSetStreamDestRect(vp.Get(),0,TRUE,&r);
   context->VideoProcessorSetOutputTargetRect(vp.Get(),TRUE,&r);
   context->VideoProcessorSetStreamFrameFormat(vp.Get(),0,D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE);
   D3D11_VIDEO_PROCESSOR_COLOR_SPACE cs{};cs.YCbCr_Matrix=0;cs.Nominal_Range=1;
   context->VideoProcessorSetStreamColorSpace(vp.Get(),0,&cs);
   cs.Nominal_Range=2;context->VideoProcessorSetOutputColorSpace(vp.Get(),&cs);
  }
  D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC i{};i.ViewDimension=D3D11_VPIV_DIMENSION_TEXTURE2D;
  i.Texture2D.ArraySlice=index/desc.MipLevels;i.Texture2D.MipSlice=index%desc.MipLevels;
  ComPtr<ID3D11VideoProcessorInputView> iv;
  OK(dev->CreateVideoProcessorInputView(in,en.Get(),&i,&iv));
  D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC o{};o.ViewDimension=D3D11_VPOV_DIMENSION_TEXTURE2D;
  ComPtr<ID3D11VideoProcessorOutputView> ov;
  OK(dev->CreateVideoProcessorOutputView(out,en.Get(),&o,&ov));
  D3D11_VIDEO_PROCESSOR_STREAM s{};s.Enable=TRUE;s.pInputSurface=iv.Get();
  OK(context->VideoProcessorBlt(vp.Get(),ov.Get(),0,1,&s));
 }
};
static Processor processor;
static ID3D11Texture2D* sink=nullptr;
static bool usedBlit=false;
static string fallback;
static bool labSurface(ID3D11Texture2D* input,UINT slice){
 if(!sink)return false;
 try{processor.blit(input,slice,sink);return usedBlit=true;}
 catch(std::exception& e){fallback=e.what();return false;}
}
struct Frame {
 int m,n;bool thumb;
 ComPtr<ID3D11Texture2D> surface;
 string jpeg;
};
struct Film {
 vector<Bytes> packets[2];
 void* dec=nullptr;
 std::deque<Frame> cache;
 Bytes nv;
 int direct=0,staged=0,hits=0,count=0;
 long long bytes=0;
 double decodeMs=0,transferMs=0;
 bool bypass=false;
 string path;
 ~Film(){if(dec)dec_close(dec);}
 void open(bool hevc){
  for(int lane=0;lane<2;lane++){
   std::ifstream f(std::to_string(lane)+(hevc?".hevc":".h264"),std::ios::binary);
   for(int j=0;j<60;j++){
     UINT n=0;f.read((char*)&n,4);
     ensure(n&&n<8*1024*1024,"fixture size");Bytes pkt(n);
     f.read((char*)pkt.data(),n);ensure(bool(f),"short packet");
     packets[lane].push_back(std::move(pkt));
   }
  }
  char info[512]{};
  dec=dec_open(gpu.Get(),IW,IH,hevc,info,512);ensure(dec!=nullptr,info);
 }
 Frame& get(int lane,int serial,bool thumb=false,bool compose=false){
  ensure(lane>=0&&lane<=1&&serial>=0&&serial<=600,"invalid frame index");
  if(!bypass)for(auto& x:cache)if(x.n==serial&&x.m==lane&&x.thumb==thumb){if(!compose)hits++;return x;}
  if(cache.size()>=12)cache.pop_front();
  auto& item=cache.emplace_back(Frame{lane,serial,thumb});
  if(group!='A')item.surface=texture(IW,IH);
  int index=serial%60;usedBlit=false;
  nv.resize(IW*IH*3/2);char info[512]{};
  double t=ms();sink=item.surface.Get();
  for(int i=(index/30)*30;i<=index;i++){
    auto& pkt=packets[lane][i];
    if(!dec_frame(dec,pkt.data(),(int)pkt.size(),i==index?nv.data():nullptr,info,512)){
      sink=nullptr;throw std::runtime_error(info);
    }
  }
  sink=nullptr;path=info;decodeMs+=ms()-t;t=ms();count++;
  if(usedBlit){direct++;return item;}
  staged++;
  Bytes out(size_t(IW)*IH*4);
  size_t length=transfer(nv.data(),out.data(),out.size(),group=='A'?int(thumb):2);
  ensure(length>0&&length<=out.size(),"Rust pixel conversion failed");
  if(group=='A'){
    item.jpeg.assign((char*)out.data(),length);
    size_t size=0;for(auto& x:cache)size+=x.jpeg.size();
    while(size>12000000&&cache.size()>1){size-=cache.front().jpeg.size();cache.pop_front();}
  }else ctx->UpdateSubresource(item.surface.Get(),0,nullptr,out.data(),IW*4,0);
  transferMs+=ms()-t;return cache.back();
 }
 void stats(){
  record("decoder",path);record("fallback",fallback);
  metric("direct",direct);metric("staged",staged);metric("cache",hits);
  metric("frames",count);metric("base64",bytes);metric("decode",decodeMs);metric("transfer",transferMs);
 }
};
static Film film;
