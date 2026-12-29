#pragma once
#include <wincrypt.h>
#include <tuple>

// LifeOS native renderer. All geometry uses logical 1440 x 900 coordinates.
// The canvas extends on either side on wide panels; the video retains its
// actual aspect ratio. Pointer conversion is the inverse of the paint matrix.
using Rect=D2D1_RECT_F;
using Color=D2D1_COLOR_F;
static Rect rect(float x,float y,float w,float h){return {x,y,x+w,y+h};}
static Color color(unsigned v){return {float(v>>24)/255.f,float(v>>16&255)/255.f,float(v>>8&255)/255.f,float(v&255)/255.f};}
struct Shape {
 char kind='?';Rect r{};string id;wstring value;
 float radius=0,stroke=0,font=0;int weight=0;unsigned fill=0,edge=0;
 ComPtr<ID2D1PathGeometry> path;
};
struct Hit {Rect r;string id;};
struct Surface {
 // Only factories and a disconnected HWND binding may outlive the page.
 // No swap chain, context, texture, text layout or app data belongs here.
 struct Binding {
   ComPtr<IDCompositionDevice> comp;
   ComPtr<IDCompositionTarget> target;
   ComPtr<ID2D1Factory1> factory;
   ComPtr<IDWriteFactory> write;
 };
 ComPtr<IDCompositionDevice> comp;
 ComPtr<IDCompositionTarget> target;
 ComPtr<IDCompositionVisual> root;
 ComPtr<IDXGISwapChain1> chain;
 bool alpha=false;
 HANDLE pace=nullptr,playTimer=nullptr;
 double nextPlay=0;
 bool clocked=false;
 // The latency handle is a queue-depth signal, not a refresh clock. It may
 // already be signalled many times after manual seeks. Keep Present from
 // blocking the protected D3D11 context or racing ahead of the next decode.
 // No timer thread, busy wait, or system-wide change to timer resolution.
 bool waitForPlay(){
   clocked=false;
   if(!model.playing||model.rate!=60||!pace){nextPlay=0;return false;}
   if(!playTimer){
     constexpr DWORD highResolution=0x2; // CREATE_WAITABLE_TIMER_HIGH_RESOLUTION
     playTimer=CreateWaitableTimerExW(nullptr,nullptr,highResolution,TIMER_MODIFY_STATE|SYNCHRONIZE);
     if(!playTimer)return false;
   }
   constexpr double period=1000./60.;
   const double now=ms();
   if(!nextPlay||now-nextPlay>=period)nextPlay=now;
   if(nextPlay>now){
     LARGE_INTEGER due{};
     due.QuadPart=-LONGLONG(std::ceil((nextPlay-now)*10000.));
     if(!SetWaitableTimer(playTimer,&due,0,nullptr,nullptr,FALSE))return false;
     auto result=MsgWaitForMultipleObjectsEx(1,&playTimer,40,QS_ALLINPUT,MWMO_INPUTAVAILABLE);
     if(result==WAIT_OBJECT_0+1)return true;
     if(result!=WAIT_OBJECT_0)return false;
   }
   // Decode completions may have arrived on the same tick. Service them
   // before the draw so a finished pair does not wait an extra refresh.
   MSG pending{};
   if(PeekMessageW(&pending,nullptr,SEND,SEND,PM_NOREMOVE))return true;
   nextPlay+=period;
   if(nextPlay-ms()<period*.5)nextPlay=ms()+period;
   clocked=true;
   WaitForSingleObject(pace,0);
   return false;
 }
 ComPtr<ID2D1Device> d2;
 ComPtr<ID2D1DeviceContext> dc;
 ComPtr<ID2D1Factory> factory;
 ComPtr<IDWriteFactory> write;
 ComPtr<ID2D1SolidColorBrush> pen;
 ComPtr<ID3D11Texture2D> frame;
 ComPtr<ID2D1Bitmap1> buffer,wash,warm;
 std::map<string,vector<Shape>> style;
 std::map<std::pair<int,int>,ComPtr<IDWriteTextFormat>> formats;
 vector<Hit> hits;
 string hover,tipId;
 double tipDue=0;
 HWND windowOwner=nullptr;
 ComPtr<ID2D1Bitmap1> bitmap(ID3D11Texture2D* t,bool dst=false){
   ComPtr<IDXGISurface> s;OK(t->QueryInterface(IID_PPV_ARGS(&s)));
   auto p=D2D1::BitmapProperties1(dst?D2D1_BITMAP_OPTIONS_TARGET:D2D1_BITMAP_OPTIONS_NONE,
     D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM,dst&&alpha?D2D1_ALPHA_MODE_PREMULTIPLIED:D2D1_ALPHA_MODE_IGNORE));
   ComPtr<ID2D1Bitmap1> v;OK(dc->CreateBitmapFromDxgiSurface(s.Get(),&p,&v));return v;
 }
 int width=0,height=0;
 float scale=1,left=0,top=0,offsetY=0;
 using Mat=D2D1::Matrix3x2F;
 Mat base=Mat::Identity();
 ComPtr<ID3D11Device> gpu;
 ComPtr<ID3D11DeviceContext> ctx;
 ComPtr<IWICImagingFactory> wic;
 std::map<string,ComPtr<ID2D1Bitmap1>> badges;
 using LayoutKey=std::tuple<wstring,int,int,int,int>;
 std::map<LayoutKey,ComPtr<IDWriteTextLayout>> layouts;
 D2D1_POINT_2F point(int px,int py) const{
   return {left+px/scale,top+py/scale};
 }
 void close(Binding* keep=nullptr){
   if(windowOwner){KillTimer(windowOwner,141);KillTimer(windowOwner,142);}
   if(pace)CloseHandle(pace);
   if(playTimer)CloseHandle(playTimer);
   if(dc)dc->SetTarget(nullptr);
   bool unbound=root&&SUCCEEDED(root->SetContent(nullptr));
   if(target)unbound=SUCCEEDED(target->SetRoot(nullptr))&&unbound;
   if(comp)unbound=SUCCEEDED(comp->Commit())&&unbound;
   if(keep&&unbound&&comp&&target&&factory&&write&&SUCCEEDED(factory.As(&keep->factory))){
     keep->comp=std::move(comp);keep->target=std::move(target);keep->write=std::move(write);
   }
   *this=Surface{};
 }
 ComPtr<ID3D11Texture2D> texture(UINT w,UINT h,bool staging=false){
   D3D11_TEXTURE2D_DESC d{};
   d.Width=w;d.Height=h;d.MipLevels=d.ArraySize=d.SampleDesc.Count=1;
   d.Format=DXGI_FORMAT_B8G8R8A8_UNORM;
   if(staging){d.Usage=D3D11_USAGE_STAGING;d.CPUAccessFlags=D3D11_CPU_ACCESS_READ;}
   else d.BindFlags=D3D11_BIND_SHADER_RESOURCE|D3D11_BIND_RENDER_TARGET;
   ComPtr<ID3D11Texture2D> t;OK(gpu->CreateTexture2D(&d,nullptr,&t));return t;
 }
 void open(HWND window,ID3D11Device* device,Binding binding={}){
   const bool reuse=windowOwner==window&&device==gpu.Get()&&chain&&dc;
   if(comp&&!reuse)close();
   windowOwner=window;
   RECT bounds{};GetClientRect(window,&bounds);
   width=bounds.right;height=bounds.bottom;
   ensure(width>0&&height>0&&device,"Empty native surface");
   scale=std::min(float(width)/W,float(height)/H);
   float x=std::round((width-W*scale)*.5f),y=std::round((height-H*scale)*.5f);
   left=-x/scale;top=-y/scale;
   base=Mat::Scale(scale,scale)*Mat::Translation(x,y);
   if(reuse){
     // Retain the composition target while crossing monitors. Releasing and
     // immediately rebinding the same HWND can race the DWM commit.
     DXGI_SWAP_CHAIN_DESC1 desc{};OK(chain->GetDesc1(&desc));
     dc->SetTarget(nullptr);buffer.Reset();frame.Reset();
     OK(chain->ResizeBuffers(0,width,height,DXGI_FORMAT_UNKNOWN,desc.Flags));
     frame=texture(width,height);buffer=bitmap(frame.Get(),true);dc->SetTarget(buffer.Get());
     hits.clear();hover.clear();
     return;
   }
   gpu=device;gpu->GetImmediateContext(&ctx);
   ComPtr<IDXGIAdapter> adapter;
   ComPtr<IDXGIDevice> dx;OK(gpu.As(&dx));OK(dx->GetAdapter(&adapter));
   comp=std::move(binding.comp);target=std::move(binding.target);
   if(!comp)OK(DCompositionCreateDevice(dx.Get(),IID_PPV_ARGS(&comp)));
   if(!target)OK(comp->CreateTargetForHwnd(window,FALSE,&target));
   OK(comp->CreateVisual(&root));
   ComPtr<IDXGIFactory2> f;OK(adapter->GetParent(IID_PPV_ARGS(&f)));
   DXGI_SWAP_CHAIN_DESC1 desc{};
   desc.Width=width;desc.Height=height;desc.Format=DXGI_FORMAT_B8G8R8A8_UNORM;desc.SampleDesc.Count=1;
   desc.BufferUsage=DXGI_USAGE_RENDER_TARGET_OUTPUT;desc.BufferCount=2;
   desc.Scaling=DXGI_SCALING_STRETCH;desc.SwapEffect=DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL;
   desc.AlphaMode=DXGI_ALPHA_MODE_PREMULTIPLIED;
   desc.Flags=DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT;
   if(FAILED(f->CreateSwapChainForComposition(gpu.Get(),&desc,nullptr,&chain))){
     desc.Flags=0;
     if(FAILED(f->CreateSwapChainForComposition(gpu.Get(),&desc,nullptr,&chain))){
       desc.AlphaMode=DXGI_ALPHA_MODE_IGNORE;
       OK(f->CreateSwapChainForComposition(gpu.Get(),&desc,nullptr,&chain));
     }
   }else{
     ComPtr<IDXGISwapChain2> sync;
     if(SUCCEEDED(chain.As(&sync))&&SUCCEEDED(sync->SetMaximumFrameLatency(1)))
       pace=sync->GetFrameLatencyWaitableObject();
   }
   alpha=desc.AlphaMode==DXGI_ALPHA_MODE_PREMULTIPLIED;
   OK(root->SetContent(chain.Get()));OK(target->SetRoot(root.Get()));OK(comp->Commit());
   auto f2=std::move(binding.factory);
   if(!f2)OK(D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED,__uuidof(ID2D1Factory1),nullptr,reinterpret_cast<void**>(f2.GetAddressOf())));
   OK(f2->CreateDevice(dx.Get(),&d2));
   // Bound D2D's transient cache independently of the history texture pool.
   d2->SetMaximumTextureMemory(16ull<<20);
   OK(d2->CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE,&dc));
   dc->GetFactory(&factory);dc->SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
   OK(dc->CreateSolidColorBrush(D2D1::ColorF(0),&pen));
   write=std::move(binding.write);
   if(!write)OK(DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED,__uuidof(IDWriteFactory),reinterpret_cast<IUnknown**>(write.GetAddressOf())));
   frame=texture(width,height);buffer=bitmap(frame.Get(),true);dc->SetTarget(buffer.Get());
   wash=gradient(false);
   readStyles();
 }
 ComPtr<ID2D1Bitmap1> gradient(bool welcome){
   // Procedural gradient, independent of pictures from the test scenes.
   constexpr int w=240,h=150;
   vector<UINT> bg(w*h);
   for(int y=0;y<h;y++)for(int x=0;x<w;x++){
    float a=float(x)/w,b=float(y)/h;
    using intro::mix;
    auto radial=[&](float x0,float y0,float k){
      return intro::ramp(1-std::hypot((a-x0)/std::max(x0,1-x0),(b-y0)/std::max(y0,1-y0))/k);
    };
    float t=.775f*a+.225f*b;
    UINT p=t<.43f?mix(0xb1cef7,0xe3defc,t/.43f):mix(0xe3defc,0xffddd5,(t-.43f)/.52f);
    p=mix(p,0xa4eaff,radial(.02f,.87f,.57f));
    p=mix(p,0xded7fc,radial(1,.85f,.57f));
    p=mix(p,t<.43f?mix(0x7898bd,0xb6aab8,t/.43f):mix(0xb6aab8,0x7f8ba1,(t-.43f)/.57f),.24f);
    p=mix(p,0xffffff,std::max((.35f-b)*.41f,(b-.71f)*.75f));
    p=mix(p,0xfff6ef,.44f*radial(.96f,.06f,.37f));p=mix(p,0xf7fcff,.69f*radial(.49f,.99f,.57f));
    if(welcome){
      t=.65f*a+.35f*b;
      p=t<.51f?mix(0xb2cff7,0xe5e4fe,t/.51f):mix(0xe5e4fe,0xe2d9fc,(t-.51f)/.49f);
      p=mix(p,0xffe1d5,radial(.93f,0,.55f));
      p=mix(p,0x9ce8ff,.67f*radial(.12f,.86f,.54f));
    }
    bg[y*w+x]=p|0xff000000;
   }
   ComPtr<ID2D1Bitmap1> bmp;
   auto prop=D2D1::BitmapProperties1(D2D1_BITMAP_OPTIONS_NONE,D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM,D2D1_ALPHA_MODE_IGNORE));
   OK(dc->CreateBitmap(D2D1::SizeU(w,h),bg.data(),w*4,&prop,&bmp));return bmp;
 }
 void readStyles(){
   std::istringstream fileIn{nativeStyle()};string line,part;
   while(std::getline(fileIn,line)){
    // A CR left by a Windows checkout becomes a second line in DirectWrite.
    // Centering that paragraph cuts the first line in half.
    if(!line.empty()&&line.back()=='\r')line.pop_back();
    std::istringstream s(line);char k=0;
    if(!(s>>k))continue;
    if(k=='@'){s>>part;continue;}
    auto& item=style[part].emplace_back();item.kind=k;
    if(k=='P'){
      int n=0;s>>std::hex>>item.fill>>item.edge>>std::dec>>item.stroke>>n;
      ensure(n>=2&&n<10000,"invalid vector");
      OK(factory->CreatePathGeometry(&item.path));ComPtr<ID2D1GeometrySink> g;
      OK(item.path->Open(&g));
      for(int j=0;j<n;j++){
       D2D1_POINT_2F p{};s>>p.x>>p.y;
       if(!j)g->BeginFigure(p,D2D1_FIGURE_BEGIN_FILLED);else g->AddLine(p);
      }
      g->EndFigure(D2D1_FIGURE_END_OPEN);OK(g->Close());
    }else{
     float x=0,y=0,w=0,h=0;s>>x>>y>>w>>h;item.r=rect(x,y,w,h);
     if(k=='H')s>>item.id;
     if(k=='S')s>>item.radius;
     if(k=='R')s>>item.radius>>std::hex>>item.fill>>std::dec>>item.stroke;

     if(k=='T'){
      s>>item.font>>item.weight>>std::hex>>item.fill>>std::dec>>item.id;
      string t;std::getline(s,t);item.value=wide(t.size()?t.substr(1):"");
     }
    }
    ensure(!s.fail(),"style parse "+part+" "+line.substr(0,60));
   }
 }
 ID2D1SolidColorBrush* brush(UINT c){pen->SetColor(color(c));return pen.Get();}
 void round(Rect r,float radius,UINT fill,float border=0){
   D2D1_ROUNDED_RECT rr{r,radius,radius};
   if(border>0)dc->DrawRoundedRectangle(&rr,brush(fill),border);else dc->FillRoundedRectangle(&rr,brush(fill));
 }
 void shadow(Rect r,float radius){
   for(float i=28;i>0;i-=2)round({r.left-i,r.top-i*.48f,r.right+i,r.bottom+1.45f*i},radius+i,0x23376204);
 }
 void hero(Rect r){
   float x=(r.left+r.right)/2,y=r.top+78;
   for(int j=-25;j<=25;j++)round(rect(x+j*8,y+24-(j%5?0:4),1,19),0,0x597dc650);
   D2D1_MATRIX_3X2_F prev;dc->GetTransform(&prev);
   for(int i:{-1,1,0}){
    float m=x+i*55;
    auto mx=D2D1::Matrix3x2F::Rotation(i*13.f,{m,y});dc->SetTransform(mx*base);
    if(i){
     round(rect(m-36,y-36,72,72),19,i==1?0x986af6ff:0x589bfcff);
     for(float dy:{-23.f,22.f})round(rect(m-27,y+dy,54,2),1,0xffffff9f);
    }else{
     shadow(rect(x-47,y-47,94,94),24);
     round(rect(x-47,y-47,94,94),25,0xfbfcffff);
     for(float j=0;j<2;j++){
      ComPtr<ID2D1PathGeometry> g;OK(factory->CreatePathGeometry(&g));ComPtr<ID2D1GeometrySink> b;OK(g->Open(&b));
      b->BeginFigure({x-26+22*j,y},D2D1_FIGURE_BEGIN_FILLED);
      b->AddLine({x+3+22*j,y-20});b->AddLine({x+3+22*j,y+20});b->EndFigure(D2D1_FIGURE_END_CLOSED);OK(b->Close());
      dc->FillGeometry(g.Get(),brush(j?0x7552f2ff:0x1671f5ff));
     }
    }
   }
   dc->SetTransform(prev);
 }
 // Repeated labels, ticks and hotkeys share layouts. The bound also limits
 // transient search input, app captions and high speed playback timestamps.
 ComPtr<IDWriteTextLayout> layout(const wstring& t,float sz,int weight,float w,float h,bool wrap=false){
   if(layouts.size()>=320)layouts.clear();
   auto& fmt=formats[{int(sz*10),weight}];
   if(!fmt){
     OK(write->CreateTextFormat(L"Segoe UI",nullptr,(DWRITE_FONT_WEIGHT)weight,DWRITE_FONT_STYLE_NORMAL,DWRITE_FONT_STRETCH_NORMAL,sz,L"zh-CN",&fmt));
     fmt->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
     fmt->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
   }
   auto& p=layouts[{t,int(sz*10),weight,int(w*10),wrap?-int(h*10):int(h*10)}];
   if(!p){
     OK(write->CreateTextLayout(t.data(),(UINT32)t.size(),fmt.Get(),std::max(1.f,w),std::max(1.f,h),&p));
     if(wrap){
       p->SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
       p->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
     }
   }
   return p;
 }
 float measure(const wstring& s,float sz=13,int weight=400){
   DWRITE_TEXT_METRICS m{};auto l=layout(s,sz,weight,2048,30);
   l->GetMetrics(&m);return m.widthIncludingTrailingWhitespace;
 }
 // Keep compact labels aligned without breaking a UTF-16 surrogate pair.
 wstring fitLabel(const wstring& original,float width,float size,int weight){
   auto line=original.substr(0,512);
   for(auto& ch:line)if(ch==L'\n'||ch==L'\r'||ch==L'\t')ch=L' ';
   if(original.size()==line.size()&&measure(line,size,weight)<=width)return line;
   size_t lo=0,hi=line.size();
   const auto ellipsis=measure(L"…",size,weight);
   while(lo<hi){
     auto mid=(lo+hi+1)/2;
     if(measure(line.substr(0,mid),size,weight)+ellipsis<=width)lo=mid;else hi=mid-1;
   }
   if(lo&&line[lo-1]>=0xd800&&line[lo-1]<=0xdbff)--lo;
   return line.substr(0,lo)+L"…";
 }
 void chevron(float x,float y,bool up,UINT fill=0x627799ff){
   float d=up?-1.75f:1.75f;
   dc->DrawLine({x-3.5f,y-d},{x,y+d},brush(fill),1.25f);
   dc->DrawLine({x,y+d},{x+3.5f,y-d},brush(fill),1.25f);
 }
 void text(Rect r,const wstring& t,float sz=13,int weight=400,UINT fill=0x192338ff,int align=0){
   if(t.empty())return;
   float w=r.right-r.left,h=r.bottom-r.top;
   auto l=layout(t,sz,weight,w+10,h);
   if(align){
     DWRITE_TEXT_METRICS m{};l->GetMetrics(&m);
     r.left+=std::max(0.f,(w-m.width)*(align==1?.5f:1.f));
   }
   dc->DrawTextLayout({r.left,r.top},l.Get(),brush(fill),D2D1_DRAW_TEXT_OPTIONS_CLIP);
 }
 void hit(Rect r,const string& id,bool feedback=true){
   hits.push_back({{r.left,r.top+offsetY,r.right,r.bottom+offsetY},id});
   if(hover!=id||!feedback||id=="query"||id=="appFilter"||id=="status")return;
   const auto h=r.bottom-r.top;
   const bool topButton=id=="screens"||id=="more"||id=="closeView";
   const bool capsule=topButton||id=="when"||id=="speed"||id=="scale"||
       id=="indexing"||id=="login"||id.starts_with("filter")||std::abs(r.right-r.left-h)<1;
   float corner=capsule?h*.5f:(id=="all"||id.starts_with("app/")?13.f:10.f);
   if(topButton||model.sheet=="-"){
      round(r,corner,model.pressed==id?0xffffff90:0xffffffc4);
   }else if(id.starts_with("filter")||id.starts_with("app/")||id=="all"||id=="appSelect"){
      round(r,corner,0xffffffef,1.5f);
   }else if(id=="login"||id=="indexing")round(r,corner,0xffffffaf,1.4f);
   else round(r,corner,model.pressed==id?0x2573db20:0x4286db12);
 }
 void closeButton(Rect r,const string& id="esc"){
   const float x=(r.left+r.right)*.5f,y=(r.top+r.bottom)*.5f;
   const bool hot=hover==id;
   if(hot)round(r,10,0x4268de12);
   auto pen=brush(hot?0x3565d8ff:0x566b8fff);
   dc->DrawLine({x-4,y-4},{x+4,y+4},pen,1.35f);
   dc->DrawLine({x+4,y-4},{x-4,y+4},pen,1.35f);
   hit(r,id,false);
 }
 void button(Rect r,const string& id,const wstring& title,bool primary=false){
   const bool hot=hover==id,pressed=hot&&model.pressed==id;
   round(r,11,primary?(pressed?0x174fc7ff:hot?0x195feaff:0x236ef6ff):
                      pressed?0xdde9ffff:hot?0xffffffff:0xffffffaf);
   if(hot&&!primary)round(r,11,0x8eb0ff8c,1);
   hit(r,id,false);
   text(r,title,13,550,primary?0xffffffff:0x245eaaff,1);
 }
 Rect viewport() const{return {left,top,left+width/scale,top+height/scale};}
 static UINT accent(const string& app){
   // Retain the app colors already learned by 0.4 users. Avoid allocations
   // in the per-frame timeline loop for common process names.
   static constexpr UINT colors[]={0x5864eeff,0x12b887ff,0x3188ebff,0xf5ab2cff,0xc55bddff,0x12bac4ff,0xfb7d76ff};
   static constexpr const char* known[]={"code","wechat","msedge","explorer","photos","notepad","weixin"};
   for(int i=0;i<7;++i)if(!_stricmp(app.c_str(),known[i]))return colors[i==6?1:i];
   unsigned h=0;for(unsigned char c:app)h+=c>='A'&&c<='Z'?c+32:c;
   return colors[h%7];
 }
 ComPtr<ID2D1Bitmap1> decodeIcon(const string& value){
   // Only per-app 32px legacy icon blobs use WIC. No video pixels on CPU.
   if(value.empty()||value.size()>32768)return {};
   BYTE data[24576]{};DWORD bytes=sizeof(data);
   if(!CryptStringToBinaryA(value.data(),DWORD(value.size()),CRYPT_STRING_BASE64,data,&bytes,nullptr,nullptr))return {};
   if(!wic&&FAILED(CoCreateInstance(CLSID_WICImagingFactory,nullptr,CLSCTX_INPROC_SERVER,IID_PPV_ARGS(&wic))))return {};
   ComPtr<IWICStream> stream;ComPtr<IWICBitmapDecoder> decoder;
   ComPtr<IWICBitmapFrameDecode> im;ComPtr<IWICFormatConverter> converter;
   UINT w=0,h=0;
   if(FAILED(wic->CreateStream(&stream))||FAILED(stream->InitializeFromMemory(data,bytes))||
      FAILED(wic->CreateDecoderFromStream(stream.Get(),nullptr,WICDecodeMetadataCacheOnLoad,&decoder))||
      FAILED(decoder->GetFrame(0,&im))||FAILED(im->GetSize(&w,&h))||w!=32||h!=32||
      FAILED(wic->CreateFormatConverter(&converter))||
      FAILED(converter->Initialize(im.Get(),GUID_WICPixelFormat32bppPBGRA,WICBitmapDitherTypeNone,nullptr,0,WICBitmapPaletteTypeCustom)))return {};
   ComPtr<ID2D1Bitmap1> bmp;
   dc->CreateBitmapFromWicBitmap(converter.Get(),nullptr,&bmp);
   return bmp;
 }
 void icon(Rect r,const string& app){
   if(badges.size()>=256)badges.clear();
   auto it=badges.find(app);
   if(it==badges.end()){
     auto j=model.icons.find(app);
     it=badges.emplace(app,j==model.icons.end()?ComPtr<ID2D1Bitmap1>{}:decodeIcon(j->second)).first;
   }
   if(it->second)dc->DrawBitmap(it->second.Get(),&r,1,D2D1_INTERPOLATION_MODE_LINEAR);
   else{
     round(r,5,accent(app));
     auto s=model.title(app);
     if(s.size())text(r,s.substr(0,1),(r.bottom-r.top)*.57f,650,0xffffffff,1);
   }
 }
 // Fit, don't distort mixed-DPI, rotated or uneven monitor images.
 void highlight(Rect r,int lane,int64_t at,const vector<Mark>& marks,bool thumb){
   for(const auto& m:marks){
     if(m.lane!=lane||m.at!=at)continue;
     float w=r.right-r.left,h=r.bottom-r.top,pad=thumb?1.35f:2.2f;
     Rect ink={std::max(r.left,r.left+m.x*w-pad),std::max(r.top,r.top+m.y*h-pad),
               std::min(r.right,r.left+m.right*w+pad),std::min(r.bottom,r.top+m.bottom*h+pad)};
     float curve=std::min(thumb?2.f:4.f,(ink.bottom-ink.top)/3);
     round(ink,curve,thumb?0xffcd2795:0xffdc485e);
     round(ink,curve,0xee9905f0,thumb?1.35f:1.65f);
   }
 }
 // DirectWrite resolves ligatures and bidirectional text in the actual
 // snippet. It is never used to infer positions in an archived bitmap.
 void snippet(Rect r,const wstring& prefix,const wstring& value){
   auto label=prefix+value;
   auto begin=model.query.find_first_not_of(L" \r\n\t");
   if(begin==wstring::npos){text(r,label,12,400,0x42516eff);return;}
   auto q=model.query.substr(begin,model.query.find_last_not_of(L" \r\n\t")-begin+1);
   auto l=layout(label,12,400,r.right-r.left+10,r.bottom-r.top);
   dc->PushAxisAlignedClip(r,D2D1_ANTIALIAS_MODE_ALIASED);
   for(size_t i=prefix.size();i+q.size()<=label.size();){
     if(CompareStringOrdinal(label.data()+i,int(q.size()),q.data(),int(q.size()),TRUE)!=CSTR_EQUAL){++i;continue;}
     DWRITE_HIT_TEST_METRICS parts[16]{};UINT32 n=0;
     if(SUCCEEDED(l->HitTestTextRange(UINT32(i),UINT32(q.size()),r.left,r.top,parts,16,&n))){
       for(UINT32 j=0;j<n;j++)round(rect(parts[j].left-1,r.top,parts[j].width+2,16),3,0xffdb65af);
     }
     i+=q.size();
   }
   dc->DrawTextLayout({r.left,r.top},l.Get(),brush(0x293c58ff),D2D1_DRAW_TEXT_OPTIONS_CLIP);
   dc->PopAxisAlignedClip();
 }
 Rect video(Rect area,int lane,int64_t moment,float radius,bool thumb=false,const Result* item=nullptr){
   auto at=thumb?model.thumbAt(lane,moment):model.frameAt(lane,moment);
   auto tex=at>=0?picture(lane,at,thumb):Picture{};
   auto r=area;
   if(tex){
     D3D11_TEXTURE2D_DESC d{};tex->GetDesc(&d);
     auto k=std::min((r.right-r.left)/d.Width,(r.bottom-r.top)/d.Height);
     r=rect((r.left+r.right-k*d.Width)*.5f,(r.top+r.bottom-k*d.Height)*.5f,k*d.Width,k*d.Height);
   }
   auto snap=[&](float v){return std::round(v*scale)/scale;};
   r={snap(r.left),snap(r.top),snap(r.right),snap(r.bottom)};
   if(radius>0&&thumb&&radius>=10){
     // Small cards share the soft search shadow. Never do this overdraw
     // on full-resolution video during playback.
     for(float i=45;i>0;i-=3)round({r.left-i,r.top-i*.7f+10,r.right+i,r.bottom+1.35f*i},radius+i,0x192a5302);
   }else if(radius>0&&!thumb){
     // Stroke the penumbra only. Overdrawing entire display-sized rectangles
     // repeatedly is surprisingly expensive on integrated adapters.
     for(int n=0;n<8;++n){
       float i=1.5f+n*3,dy=3+i*.20f;
       round({r.left-i,r.top-i+dy,r.right+i,r.bottom+i+dy},radius+i,
             0x192a5300u+(n==0?24:19-n*2),4.5f);
     }
   }
   if(!thumb)hit(r,"video"+std::to_string(lane),false);
   if(tex){
     ComPtr<ID2D1Bitmap1> pic;
     if(thumb)pic=bitmap(tex.Get());
     else{
       auto& display=displays[lane];
       if(display.mapped!=tex.Get()||!display.bitmap){
         display.bitmap=bitmap(tex.Get());display.mapped=tex.Get();
       }
       pic=display.bitmap;
     }
     // Linear sampling with the original aspect ratio and snapped edges.
     // A rounded bitmap brush avoids a temporary masked layer for every
     // monitor on every refresh. Highlights retain their original clip.
     if(radius>0&&!thumb&&model.pinned.empty()){
       auto sz=pic->GetSize();
       auto mx=Mat::Scale((r.right-r.left)/sz.width,(r.bottom-r.top)/sz.height)*Mat::Translation(r.left,r.top);
       auto bp=D2D1::BrushProperties(1.f,mx);
       D2D1_BITMAP_BRUSH_PROPERTIES1 props{D2D1_EXTEND_MODE_CLAMP,D2D1_EXTEND_MODE_CLAMP,D2D1_INTERPOLATION_MODE_LINEAR};
       ComPtr<ID2D1BitmapBrush1> fill;
       OK(dc->CreateBitmapBrush(pic.Get(),&props,&bp,&fill));
       D2D1_ROUNDED_RECT rr{r,radius,radius};
       dc->FillRoundedRectangle(&rr,fill.Get());
     }else{
     if(radius>0){
       D2D1_ROUNDED_RECT rr{r,radius,radius};
       ComPtr<ID2D1RoundedRectangleGeometry> shape;OK(factory->CreateRoundedRectangleGeometry(&rr,&shape));
       auto props=D2D1::LayerParameters1();props.geometricMask=shape.Get();
       dc->PushLayer(&props,nullptr);
     }
     dc->DrawBitmap(pic.Get(),&r,1,D2D1_INTERPOLATION_MODE_LINEAR);
     if(item)highlight(r,lane,at,item->marks,true);
     else if(!thumb&&displays[lane].frontAt==at&&!model.pinned.empty())
         highlight(r,lane,at,model.pinned,false);
     if(radius>0)dc->PopLayer();
     }
   }else{
     round(r,radius,0xf5f8ffdd);
     const float x=(r.left+r.right)/2,y=(r.top+r.bottom)/2;
     const auto& error=model.frameError[lane];
     auto title=!model.timelineReady?L"正在打开回溯…":at<0?model.gap(lane,moment):
       thumb||error.empty()?L"正在载入画面…":error;
     if(!thumb||radius>=10)text(rect(r.left+12,y-32,r.right-r.left-24,32),title,thumb?13:18,550,0x233659ff,1);
     if(!thumb&&at<0&&model.timelineReady&&!model.outside(moment)){
       auto& line=model.runs[lane];
       auto next=std::upper_bound(line.begin(),line.end(),moment,[](int64_t t,const Segment& s){return t<s.a;});
       auto stamp=[](int64_t t){return dayLabel(t)+L" "+wide(clockLabel(t));};
       wstring range;
       if(next!=line.begin())range=stamp((next-1)->b)+(next==line.end()?L" 之后":L"  –  ");
       if(next!=line.end())range+=stamp(next->a)+(next==line.begin()?L" 之前":L"");
       text(rect(x-200,y+2,400,24),range,13,450,0x41577dff,1);
       if(!line.empty()){
         if(model.runs[lane].front().a<moment)button(rect(x-116,y+37,110,32),"gapPrev"+std::to_string(lane),L"上一个片段");
         if(model.runs[lane].back().b>moment)button(rect(x+6,y+37,110,32),"gapNext"+std::to_string(lane),L"下一个片段");
       }
     }
   }
   if(radius>0)round({r.left-.5f,r.top-.5f,r.right+.5f,r.bottom+.5f},radius,0xffffffff,1);
   return r;
 }
 #include "assistant_paint.h"
 void monitors(){
   if(model.large){
     auto r=viewport();
     if(model.lane<2)video(r,model.lane,model.pos,0);
     else for(int i=0;i<2;++i){
       auto area=r;
       if(width>=height){if(i)area.left=720;else area.right=720;}
       else {if(i)area.top=450;else area.bottom=450;}
       video(area,i,model.pos,0);
     }
     return;
   }
   if(model.chatOpen){askMonitors();return;}
   if(model.lane!=2){video({left+35,top+84,W-left-35,H-top-142},model.lane,model.pos,14.4f);return;}
   bool stacked=height>width;
   for(int i=0;i<2;i++){
     auto area=stacked?Rect{32,i?439.f:top+84,W-32,i?H-top-182:376.f}:
       Rect{i?729.72f:left+23,top+105,i?W-left-23:710.28f,H-top-163};
     Rect r=video(area,i,model.pos,10);
     auto seg=model.segment(i,model.pos);
     const auto name=seg?model.title(seg->app):wstring{};
     float w=std::min(300.f,measure(name,13,500)),x=(r.left+r.right-w-(seg?80.f:36.f))*.5f,y=r.bottom+20;
     text(rect(x,y,40,22),i?L"副屏 2":L"主屏 1",12,500,0x263750ff);
     if(seg){icon(rect(x+52,y+1,20,20),seg->app);text(rect(x+80,y,w,22),name,13,500,0x283857ff);}
   }
 }
 static wstring dayLabel(int64_t moment){
   auto v=clockParts(moment);
   return std::to_wstring(v.tm_mon+1)+L"月"+std::to_wstring(v.tm_mday)+L"日";
 }
 void searchField(Rect r,const Shape& a){
   auto value=model.query;
   auto i=std::min(model.caret,value.size());
   if(!model.appsOpen)value.insert(i,model.composition);
   auto offset=measure(value.substr(0,i),14);
   auto after=offset+(model.appsOpen?0:measure(model.composition,14));
   auto x=r.left-std::max(0.f,after-(r.right-r.left)+6);
   dc->PushAxisAlignedClip(r,D2D1_ANTIALIAS_MODE_ALIASED);
   if(value.empty())text(r,a.value,a.font,a.weight,a.fill);
   else{
     if(model.selecting)round(rect(x,r.top+9,measure(value,14),23),2,0x2176f729);
     text(rect(x,r.top,8192,41),value,14);
     if(after>offset)round(rect(x+offset,r.top+32,after-offset,1),0,0x2176f7ff);
   }
   if(!model.appsOpen)round(rect(x+after,r.top+11,1.4f,19),.5f,0x2176f7ff);
   dc->PopAxisAlignedClip();
 }
 wstring registeredChord(int k)const{
   return model.failed[k]?wstring(L"未注册"):shortcuts::label(model.keys[k]);
 }
 bool customWelcomeKeys()const{
   return model.failed[0]||model.failed[1]||model.keys[0]!=shortcuts::defaults[0]||model.keys[1]!=shortcuts::defaults[1];
 }
 void welcomeKeys(){
   const auto label=L"回溯   "+registeredChord(0)+L"        暂停   "+registeredChord(1);
   float size=12;
   while(size>9&&measure(label,size,450)>416)size-=.5f;
   text(rect(510,672,420,22),label,size,450,0x53658aff,1);
 }
 void binding(const string& name,const Shape& a,Rect r,int option){
   auto t=a.value;auto id=a.id;
   UINT fill=a.fill;int align=0;
   float sz=a.font;
   auto fitChord=[&]{
     float space=r.right-r.left-2;
     if(measure(t,sz,a.weight)<=space)return;
     // Preserve every modifier and the final key, even with a long OEM name.
     for(auto pos=t.find(L" + ");pos!=wstring::npos;pos=t.find(L" + ",pos+1))
        t.replace(pos,3,L"+");
     while(sz>8&&measure(t,sz,a.weight)>space)sz-=.5f;
   };
   if(id=="time")t=wide(clockLabel(model.pos));
   if(id=="day"){t=dayLabel(model.pos);align=1;}
   if(id=="speed"){t=std::to_wstring(model.rate)+L"×";r.right=r.left+29;}
   if(id=="query"&&model.onSearch()){searchField(r,a);return;}
   if(id=="scale"){
     static const wchar_t* labels[]={L"10 分钟",L"30 分钟",L"1 小时",L"全部",L"30 秒",L"2 分钟",L"5 分钟",L"10 分钟"};
     t=labels[model.zoom+(model.shortHistory()?4:0)];align=1;
   }
   if(name=="calendar"){
     if(id=="month"){t=std::to_wstring(model.year)+L" 年 "+std::to_wstring(model.month)+L" 月";align=1;}
     if(id=="t1"||id=="t2"||id=="t0"){
       auto i=id[1]-'0';
       if(i==model.field)round(r,7,0x176affff,1.5f);
       t=std::to_wstring(100+model.entered[i]).substr(1);align=1;
     }
     if(r.left>795&&r.top>670){r.left-=24;align=2;t=r.top>700?wide(clockLabel(model.last)):dayLabel(model.first);}
   }
   if(name=="settings"||name=="expanded"||name=="warning"||name.starts_with("hotkey")){
     if(id=="pathNote"){
       t=model.backend==3?L"所有屏幕，无黄边":model.border=="allowed"?L"已申请无黄边":L"默认显示系统黄边";
       r.right=658;
     }
     if(id=="folder"){
       t=model.folder;r.right=868;
       if(measure(t,12)>365&&t.size()>32)t=t.substr(0,7)+L"…"+t.substr(t.size()-25);
     }
     if(t.find(L"MiB")!=wstring::npos||id=="history"){r.left=620;align=2;t=model.history;}
     if(id=="days"||t.ends_with(L" 天")){t=std::to_wstring(model.days)+L" 天";r.right=r.left+53;}
     if(id=="gib"||t.ends_with(L" GiB")){t=std::to_wstring(model.gib)+L" GiB";r.right=r.left+60;}
     if(id=="backend"||t.starts_with(L"DDA")){
        t=model.backend==3?L"DDA · 桌面复制":model.backend==2?L"WGC · 限频":L"WGC · 原速";
        r.right=r.left+105;
     }
     if(id=="hot0"||id=="hot1"){
       int k=id.back()-'0';
       if(!model.watch||k!=model.hot)t=shortcuts::label(model.keys[k]);
       if(model.failed[k])fill=0xb34e2fff;
       r.left=782;r.right=910;align=1;
       fitChord();
     }
     if(t==L"呼出或收回回溯"&&model.failed[0]){t+=L"    注册失败";r.right+=121;fill=0xb34e2fff;}
     if(t==L"暂停或恢复记录"&&model.failed[1]){t+=L"    注册失败";r.right+=121;fill=0xb34e2fff;}
   }
   if(name=="menu"){
     if(r.left<1200&&r.top>120){r.top+=1;r.bottom+=1;}
     if(r.left>1220&&r.top>122&&r.top<148){t=registeredChord(1);r.left=1213;align=2;fitChord();}
     if(r.left>1250&&r.top>236&&r.top<266){t=std::to_wstring(model.stars.size())+L" 个";r.left=1218;align=2;}
     if(t==L"已开启"&&!model.ocr)t=L"已关闭";
     if(t==L"暂停自动记录"&&model.paused)t=L"恢复自动记录";
     if(t==L"回溯期间暂停"&&model.paused)t=L"记录已暂停";
   }
   if(name=="keys"){
     // Font fallback on mixed Latin/CJK lines needs a little more descent
     // than the lower-row English keycaps.
     float dy=(r.left<700&&t.find(L'/')!=wstring::npos)?0.f:1.f;
     r.top+=dy;r.bottom+=dy;
     if(r.left>700&&r.top<305){
       int k=r.top>260;auto label=registeredChord(k);
       r.left=r.right-1-std::min(216.f,measure(label,sz,a.weight));
       t=label;if(measure(t,sz,a.weight)>216)fitChord();
     }
   }
   if(option>=0&&a.weight>=500)fill=(option==model.option)?0x165fdaff:0x253857ff;
   if(id=="toast"){r.top++;r.bottom++;}
   text(r,t,sz,a.weight,fill,align);
 }
 void widget(const string& name){
   auto it=style.find(name);ensure(it!=style.end(),"unknown widget "+name);
   const bool picker=name=="picker"||name=="days"||name=="gib";
   const bool primaryOnly=name=="screens0"&&model.runs[1].empty();
   const bool customKeys=(name=="welcome"||name=="compatible")&&customWelcomeKeys();
   bool disabled=false;
   int option=-1;
   for(auto& a:it->second){
     auto r=a.r;auto id=a.id;
     if(customKeys&&r.top>670&&(a.kind=='R'||a.kind=='T'))continue;
     if(primaryOnly){
       if(id=="@1")break;
       if(a.kind=='S'||a.kind=='R')r.bottom-=78;
     }
     if(name=="search"&&r.top>=87)break;
     if(name=="calendar"&&r.top>435&&r.top<607)continue;
     if(a.kind=='P'){
       if(picker&&a.edge==0x165fdaff)continue;
       auto tint=[&](UINT v){return disabled?(v&0xffffff00u)|((v&255)*38/100):v;};
       if(a.fill&255)dc->FillGeometry(a.path.Get(),brush(tint(a.fill)));
       if(a.edge&255)dc->DrawGeometry(a.path.Get(),brush(tint(a.edge)),a.stroke);
     }else if(a.kind=='R'){
       auto fill=a.fill;
       if(fill==0x12a777ff)fill=!model.error.empty()?0xe67355ff:model.paused?0x8392aeff:fill;
       if(r.right==W&&r.bottom==H)r=viewport();
       if(picker&&fill==0xd9e7ffff)continue;
       if(name=="keys"&&r.top>220){
         if(r.left<700){r.top+=.5f;r.bottom+=.5f;}
         if(r.left>700&&r.top<300){
           int k=r.top>265;
           r.left=r.right-std::min(230.f,measure(registeredChord(k),12,500)+14);
         }
       }
       round(r,a.radius,fill,a.stroke);
     }else if(a.kind=='S')shadow(r,a.radius);
     else if(a.kind=='L')hero(r);
     else if(a.kind=='H'){
       if(id=="earlier")id="monthPrev";
       if(id=="later")id="monthNext";
       if(id=="copyText")id="textCopy";
       disabled=!model.enabled(id);
       if(disabled)continue;
       if(picker&&id.starts_with("opt")){
         option=id.back()-'0';
         if(option==model.option){
           round(r,11,0xd9e7ffff);
           text(rect(r.right-29,(r.top+r.bottom)/2-12,24,24),L"✓",14,600,0x165fdaff,1);
         }
       }
       hit(r,id);
     }else if(a.kind=='T')binding(name,a,r,option);
   }
   if(customKeys)welcomeKeys();
 }
 void calendar(){
   widget("calendar");
   int y=model.year,m=model.month;
   int start=(clockParts(asLocal(y,m,1,12,0,0)).tm_wday+6)%7;
   int total=monthLength(y,m);
   float h=start+total>35?28.f:34.f;
   for(int i=0;i<total;i++){
     int n=start+i;
     auto r=rect(576+41.42f*(n%7),436.44f+h*(n/7),39.42f,h-2);
     int64_t a=asLocal(y,m,i+1,0,0,0),b=i+1==total?asLocal(y+(m==12),m==12?1:m+1,1,0,0,0):asLocal(y,m,i+2,0,0,0);
     auto state=model.calendarDay(a,b);
     if(model.day==i+1)round(r,10,0x166bf3ff);
     if(state!=Model::DayState::Empty)hit(r,"date"+std::to_string(i+1));
     const auto fill=state==Model::DayState::Recorded?0x182744ff:state==Model::DayState::Unknown?0x50678fff:0x18274461;
     text(r,std::to_wstring(i+1),13,400,model.day==i+1?0xffffffff:fill,1);
   }
 }
 void settings(){
   bool changed=model.days!=model.originalDays||model.gib!=model.originalGib;
   bool reduced=model.days<model.originalDays||model.gib<model.originalGib;
   widget(model.watch?(model.hot?"hotkey1":"hotkey"):!changed?"settings":reduced?"warning":"expanded");
   float y=345,header=176.22f;
   for(auto& h:hits){
     if(h.id=="login"||h.id=="indexing"){
       bool v=h.id=="login"?model.login:model.ocr;
       round(h.r,12,v?(hover==h.id?0x1269ebff:0x2176f7ff):(hover==h.id?0x94a8c6ff:0xaebbd0ff));round(rect(h.r.left+(v?19:3),h.r.top+3,18,18),9,0xffffffff);
     }
     if(h.id=="backend")y=h.r.top;
     if(h.id=="esc")header=h.r.top;
   }
   auto exclusions=model.excludedCount?L"排除应用 · "+std::to_wstring(model.excludedCount):L"排除应用  ›";
   button(rect(545,header,81,30),"cfg/open",L"模型配置  ›");
   button(rect(633,header,94,30),"excludeApps",exclusions);
   text(rect(740,header,50,30),L"桌面透出",12,450,0x536784ff,2);
   round(rect(799,header,106,30),15,0xffffffb0);
   text(rect(826,header,52,30),std::to_wstring(model.transparency)+L"%",13,500,0x243752ff,1);
   for(int k=0;k<2;k++){
     Rect r=rect(799+76.f*k,header,30,30);
     bool enabled=k?model.transparency<35:model.transparency>0;
     if(enabled)hit(r,k?"glassMore":"glassLess");
     text(r,k?L"+":L"−",16,450,enabled?0x235bb5ff:0x74819a72,1);
   }
   if(model.backend!=3)button(rect(678,y,116,31),"access",model.border=="allowed"?L"恢复黄边":model.border=="pending"?L"正在申请":L"申请无黄边");
   if(model.busy){
     auto banner=rect(533,header+37,374,34);
     round(banner,12,0xe9f1ffff);text(banner,L"正在迁移本地历史…",13,500,0x1767e7ff,1);
   }
   if(model.picker!="-"){
     hits.clear();
     if(model.picker=="backend")widget("picker");
     else{
       bool day=model.picker=="days";
       int count=day?model.dayCount:model.capacityCount;
       auto menu=rect(day?743.f:839.f,y+297-36*count-12,110,36*count+12);
       shadow(menu,15);round(menu,15,0xf8faffff);round(menu,15,0xffffffef,1);
       for(int i=0;i<count;++i){
         auto id="opt"+std::to_string(i);
         auto row=rect(menu.left+5,menu.top+6+i*36,100,35);
         auto label=std::to_wstring(day?model.dayOptions[i]:1<<i)+(day?L" 天":L" GiB");
         if(hover==id||i==model.option)round(row,10,i==model.option?0xdceaffff:0x2374ec13);
         text(row,label,13,500,i==model.option?0x215cbfff:ink,1);hit(row,id,false);
       }
     }
   }
 }
 void rail(){
   const bool dual=model.lane==2;
   const float y=826.f-top;
   int64_t span=std::max<int64_t>(1,model.span());
   float unit=float(W-2*left)/span;
   int64_t delta=int64_t((W/2-left+50)/unit);
   auto low=model.pos-delta,high=model.pos+delta;
   auto at=[&](int64_t t){return W*.5f+float(t-model.pos)*unit;};
   for(int m=0;m<2;++m)if(dual||m==model.lane){
     auto& runs=model.runs[m];
     float yy=y+(dual?6+19.f*m:14),h=dual?7.f:10.f;
     round(rect(left,yy,W-2*left,h),4,0x6b759d21);
     auto j=std::lower_bound(runs.begin(),runs.end(),low,[](const Segment& v,int64_t t){return v.b<=t;});
     float end=left-40;
     for(;j!=runs.end()&&j->a<high;++j){
       if(j->app=="idle")continue;
       float x=at(j->a),x2=at(j->b);
       if(x<end&&x2<end+2)continue;
       end=x+1.4f;
       float a=std::max(left-12,x),b=std::min(W-left+12,x2);
       if(b<a)continue;
       round(rect(a+1,yy,std::max(2.f,b-a-2),h),4,accent(j->app));
       if(b-a>8)round(rect(a+2,yy,b-a-4,1),1,0xffffff36);
       float c=(x+x2)/2+2;
       if(x2-x>=(dual?23:31)&&c>=left-12&&c<W-left+12){
         round(rect(c-13,yy+(h-26)/2,26,26),7,dual?0xffffff7a:0xfffffff0);
         icon(rect(c-11,yy+(h-22)/2+1,22,22),j->app);
       }
     }
   }
   int64_t major=model.shortHistory()?(model.zoom==0?5000:model.zoom==1?15000:model.zoom==2?30000:60000):
      model.zoom==0?60000:model.zoom==1?180000:model.zoom==2?300000:((span+599999)/600000)*60000;
   int64_t part=major/10;
   for(int64_t t=std::max(low,model.first)/part*part;t<=std::min(model.last,high);t+=part){
      if(t<model.first)continue;
      float x=at(t);
      round(rect(x,y+39,1,t%major?4:7),0,0x39456350);
      if(!(t%major)){
        auto label=wide(clockLabel(t,span<600000));
        if(span>86400000)label=dayLabel(t)+L"  "+label;
        text(rect(x-58,y+50,116,17),label,12,500,0x374564c9,1);
      }
   }
   round(rect(W/2-2,y-7,4,39),2,0x27426026);
   round(rect(W/2-1,y-7,2,39),1,0xffffffff);
   round(rect(W/2-4,y-10,8,8),4,0xffffffff);
   if(model.hoverTime>=0&&model.sheet=="-"&&!model.playing){
      float x=std::clamp(model.hoverX,left+130,W-left-130);
      Rect r=rect(x-124,y-198,248,177);
      shadow(r,15);round(r,15,0xf6f9fffa);
      video(rect(x-116,y-190,232,130.5f),model.hoverLane,model.hoverTime,11,true);
      text(rect(x-110,y-54,220,25),dayLabel(model.hoverTime)+L"    "+wide(clockLabel(model.hoverTime)),13,500,0x263958ff,1);
   }
 }
 void search(){
   widget("search");
   static const wchar_t* labels[]={L"全部",L"主屏",L"副屏",L"收藏"};
   int active=model.filter.ends_with("0")?1:model.filter.ends_with("1")?2:0;
   auto toggle=[&](float x,float w,const string& id,const wstring& label,bool active){
     Rect r=rect(x,90,w,34);
     bool hot=hover==id;
     round(r,17,active?(hot?0x2e436aff:0x22304cff):hot?0xffffffe6:0xffffff69);
     auto labelBox=r;
     if(id=="timeSearch"){
        labelBox.right-=14;chevron(r.right-15,r.top+17,model.picker=="range",active?0xffffffff:0x536785ff);
     }
     text(labelBox,fitLabel(label,labelBox.right-labelBox.left-12,13,400),13,400,active?0xffffffff:0x192338ff,1);
     hit(r,id,false);
   };
   for(int n=0;n<3;++n)toggle(170.f+62*n,54,"filter"+std::to_string(n),labels[n],active==n);
   toggle(356,54,"favoriteFilter",labels[3],model.filter.starts_with("star"));
   toggle(418,83,"textOnly",L"仅查文字",model.textOnly);
   wstring scope=model.rangeLabel.empty()?model.periods[model.period]:model.rangeLabel;
   auto w=std::min(200.f,measure(scope,13)+47);
   toggle(509,w,"timeSearch",scope,model.period||!model.rangeLabel.empty());
   if(model.literal||!model.rangeLabel.empty())toggle(517+w,95,"literal",model.literal?L"按时间解析":L"整串搜索",model.literal);
   int count=int(model.results.size());
   text(rect(1010,90,260,34),model.searching?L"正在搜索…":std::to_wstring(count)+(model.nextPage.empty()?L" 个时刻":L"+ 个时刻"),13,400,0x505c77ff,2);
   auto chip=[&](float x,const wstring& label,const string& name,int index){
      float w=std::min(182.f,measure(label,13,500)+(index<0?53.f:54.f));
      Rect r=rect(x,147.14f,w,38);
      bool on=model.app==name;
      round(r,13,on?0xffffffff:0xffffff7d);
      round(rect(x+.5f,147.5f,w-1,37),13,on?0x4f91ffff:0xffffff90,1);
      if(index>=0)icon(rect(x+14,157.14f,18,18),name);
      else text(rect(x+13,156,17,20),L"▦",16,500,0x1463dbff,1);
      text(rect(x+(index<0?39:40),157.64f,w-48,17),fitLabel(label,w-48,13,500),13,500,on?0x1463dbff:0x263958ff);
      hit(r,index>=0?"app/"+std::to_string(index):"all");
      return x+w+8;
   };
   float x=chip(170,L"全部应用","",-1);
   // Always show a selected app chip, even when picked from the overflow list.
   auto it=std::find(model.apps.begin(),model.apps.end(),model.app);
   if(it!=model.apps.end())x=chip(x,model.title(*it),*it,int(it-model.apps.begin()));
   for(int i=0;i<int(model.apps.size())&&i<5;++i){
      auto& name=model.apps[i];if(name==model.app)continue;
      auto label=model.title(name);
      if(x+std::min(182.f,measure(label,13,500)+54.f)>1126)break;
      x=chip(x,label,name,i);
   }
   auto more=rect(1148,147,122,38);
   round(more,13,0xffffff7d);round(more,13,0xffffff90,1);
   text(rect(more.left,more.top,103,38),L"更多应用 · "+std::to_wstring(model.apps.size()),13,500,0x263958ff,1);
   chevron(more.right-16,more.top+19,model.appsOpen);
   hit(more,"appSelect");
   model.cols=3;model.visibleApps=8;
   float listTop=model.clipTop,listBottom=model.clipBottom;
   dc->PushAxisAlignedClip({127,listTop,1313,listBottom},D2D1_ANTIALIAS_MODE_ALIASED);
   if(count==0&&!model.searching){
       text(rect(250,390,940,40),model.searchError.empty()?L"可检索的记录中没有匹配的时刻":model.searchError,17,500,0x40567bff,1);
       if(model.searchError.empty())text(rect(250,431,940,31),model.ocr?L"尚未完成文字识别的画面可能未显示。可回到原画面右键识别。":L"文字索引已暂停，仍可搜索已有文字。",13,400,muted,1);
   }
   for(int j=0;j<model.visibleResults&&model.resultOffset+j<count;++j){
     int i=model.resultOffset+j;
     auto& item=model.results[i];int lane=item.thumbLane;
     auto seg=model.segment(lane,item.t);
     string app=seg?seg->app:item.app;
     float xx=170+373.f*(j%3),y=model.firstRow+model.rowPitch*(i/3)-model.scrollY;
     Rect r=rect(xx,y,354,249);
     string id="hit"+std::to_string(i);
     r.top=std::max(r.top,listTop);r.bottom=std::min(r.bottom,listBottom);
     if(r.bottom<=r.top)continue;
     hit(r,id,false);
     auto view=video(rect(xx,y,354,199.125f),lane,item.t,12,true,&item);
     if(hover==id)round(view,12,0xffffffef,3);
     else if(model.selected==i&&model.focus=="results")round(view,12,0x2779f6cf,2.5f);
     if(item.count>1){
        auto label=wide(clockLabel(item.oldest))+L" – "+wide(clockLabel(item.t))+L"  ·  "+std::to_wstring(item.count)+L" 帧";
        auto group=rect(xx+10,y+10,207,26);round(group,12,0x1e3158d9);text(group,label,12,500,0xffffffff,1);
     }
     if(!item.line.empty()){
        Rect c=rect(xx+267,y+161,77,28);
        auto key="line/"+std::to_string(i);
        round(c,13,hover==key?0x456bfeff:0x243a60df);
        text(c,L"复制此行",12,500,0xffffffff,1);
        c.top=std::max(c.top,listTop);c.bottom=std::min(c.bottom,listBottom);
        if(c.bottom>c.top)hit(c,key,false);
     }
     icon(rect(xx+1,y+209,18,18),app);
     text(rect(xx+27,y+210.13f,192,17),fitLabel(model.title(app),187,13,550),13,550);
     text(rect(xx+219,y+210.63f,134,16),dayLabel(item.t)+L" "+wide(clockLabel(item.t)),12,500,0x3b4c67ff,2);
     snippet(rect(xx+27,y+232.13f,314,16),item.lane==0?L"主屏 · ":item.lane==1?L"副屏 · ":L"双屏 · ",
          item.text.empty()?L"应用名称 · "+wide(app):item.text.substr(0,120));
   }
   dc->PopAxisAlignedClip();
   if(model.maxScroll()>0){
     bool active=hover=="resultBar"||model.slidingBar;
     round(rect(active?1284.f:1286.f,model.barY(),active?6.f:4.f,model.barSize()),3,active?0x24385765:0x24385732);
     hit({1278,listTop,1298,listBottom},"resultBar",false);
   }
   if(model.appsOpen){
      hits.clear();
      const int matches=int(model.appMatches.size());
      auto r=rect(990,195,280,36.f*std::clamp(matches,1,model.visibleApps)+65);
      shadow(r,18);round(r,18,0xf6f9fffc);round(r,18,0xffffffff,1);
      auto field=rect(1007,203,220,31);
      hit(field,"appFilter",false);
      auto term=model.appTerm+model.composition;
      const auto len=measure(term,13);
      auto tx=field.left-std::max(0.f,len-208);
      dc->PushAxisAlignedClip(field,D2D1_ANTIALIAS_MODE_ALIASED);
      if(model.appSelected)round(rect(tx,208,len,21),2,0x2176f729);
      if(term.empty())text(rect(1012,203,210,31),L"搜索应用",13,400,0x65708bff);
      else text(rect(tx,203,4500,31),term);
      if(!model.composition.empty())round(rect(tx+measure(model.appTerm),228,measure(model.composition),1),0,0x2176f7ff);
      round(rect(tx+len,210,1.4f,17),.5f,0x2176f7ff);
      dc->PopAxisAlignedClip();
      round(rect(1006,237,244,1),0,0x34487621);
      if(!matches)text(rect(1007,243,240,36),L"没有匹配的应用",13,400,0x637595ff,1);
      closeButton(rect(1230,203,30,30),"appSelect");
      for(int n=0;n<model.visibleApps&&model.appOffset+n<matches;++n){
        int i=model.appMatches[model.appOffset+n];
        if(i<0||i>=int(model.apps.size()))continue;
        auto& key=model.apps[i];
        Rect row=rect(999,243+n*36.f,260,36);
        if(key==model.app)round(row,10,0xd9e7ffff);
        hit(row,"app/"+std::to_string(i));
        icon(rect(1010,row.top+8,20,20),key);
        text(rect(1043,row.top,189,36),model.title(key));
      }
      if(matches>model.visibleApps){
        float k=36.f*model.visibleApps/float(matches);
        round(rect(1260,243+model.appOffset*k,3,std::max(4.f,model.visibleApps*k)),2,0x39456350);
      }
   }
 }
 void searchPeriod(){
   hits.clear();
   Rect menu=rect(509,131,185,228);
   shadow(menu,15);round(menu,15,0xf8faffff);round(menu,15,0xffffffef,1);
   for(int i=0;i<6;++i){
     auto id="opt"+std::to_string(i);
     Rect row=rect(514,137+36*i,175,35);
     if(hover==id||model.option==i)round(row,10,0x297bf721);
     text(rect(row.left+14,row.top,145,35),model.periods[i],13,500,i==model.period?indigo:ink);
     if(model.period==i)askIcon(row.right-15,row.top+18,"check",indigo);
     hit(row,id,false);
   }
 }
 void searchReturn(){
    if(!model.saved.valid||model.saved.selected>=int(model.saved.results.size()))return;
    const auto& item=model.saved.results[model.saved.selected];
    button(rect(198,24,112,36),"esc",L"‹  返回结果");
    if(item.count>1&&model.pos>=item.oldest&&model.pos<=item.t){
        button(rect(316,24,72,36),"groupBack",L"‹  上一帧");
        button(rect(394,24,72,36),"groupForward",L"下一帧  ›");
    }
    if(!item.line.empty()&&model.pos==item.t)button(rect(958,24,96,36),"previewLine",L"复制此行");
 }
 void paragraph(Rect r,const wstring& body,float size=14,bool scroll=true){
   if(body.empty())return;
   auto p=layout(body,size,400,r.right-r.left-9,800000,true);
   DWRITE_TEXT_METRICS m{};p->GetMetrics(&m);
   float h=r.bottom-r.top,dy=0;
   if(scroll){
     model.scrollMax=std::max(0,int(std::ceil((m.height-h)/20)));
     model.scroll=std::clamp(model.scroll,0,model.scrollMax);
     dy=std::min(std::max(0.f,m.height-h),20.f*model.scroll);
     if(model.scrollMax>0)round(rect(r.right-3,r.top+dy*h/m.height,3,std::max(4.f,h*h/m.height)),1.5f,0x37477750);
   }
   dc->PushAxisAlignedClip(r,D2D1_ANTIALIAS_MODE_ALIASED);
   dc->DrawTextLayout({r.left,r.top-dy},p.Get(),brush(0x283954ff));
   dc->PopAxisAlignedClip();
 }
 void card(Rect r,const wstring& title,bool modal=true){
   if(modal)round(viewport(),0,0x2a325524);
   shadow(r,24);
   round(r,24,0xf6f9fff6);
   round(r,24,0xffffffee,1);
   text(rect(r.left+27,r.top+20,r.right-r.left-100,32),title,19,620);
   if(model.sheet!="confirm"){
     auto close=rect(r.right-53,r.top+21,30,30);
     closeButton(close);
   }
 }
 #include "diagnosis.h"
 #include "model_settings_paint.h"
 void dialog(){
   if(model.previewing()){
     card(rect(425,247,590,406),L"命中行");
     paragraph(rect(453,328,532,204),model.fullLine,15);
     text(rect(453,548,510,23),L"仅复制上方完整文字，成功后返回桌面。",12,400,muted);
     button(rect(700,591,106,36),"esc",L"取消");
     button(rect(819,591,165,36),"copyLine",L"复制此行  Ctrl + Enter",true);
   }else if(model.sheet=="diag"){
     diagnosticPanel();
   }else if(model.sheet=="privacy"){
     privacyPanel();
   }else if(model.sheet=="confirm"){
     card(rect(460,307,520,286),L"请确认");
     paragraph(rect(487,380,466,120),model.confirmation,14);
     button(rect(731,527,105,37),"cancel",L"取消");
     button(rect(848,527,105,37),"confirm",L"确认",true);
   }else if(model.sheet=="text"){
     widget("text");
     paragraph(rect(533,307,374,277),model.ocrText);
   }
 }
 // The Gaussian blur runs on a reduced GPU surface. Neither painting nor
 // transitions require a readback to staging.
 void blur(){
   OK(dc->EndDraw());
   int sw=std::max(1,width/4),sh=std::max(1,height/4);
   auto small=bitmap(texture(sw,sh).Get(),true);
   dc->SetTransform(Mat::Identity());
   dc->SetTarget(small.Get());dc->BeginDraw();
   auto dest=rect(0,0,float(sw),float(sh));
   dc->DrawBitmap(buffer.Get(),&dest,1,D2D1_INTERPOLATION_MODE_LINEAR);
   OK(dc->EndDraw());
   ComPtr<ID2D1Effect> effect;OK(dc->CreateEffect(CLSID_D2D1GaussianBlur,&effect));
   effect->SetInput(0,small.Get());
   OK(effect->SetValue(D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION,4.25f*scale));
   OK(effect->SetValue(D2D1_GAUSSIANBLUR_PROP_BORDER_MODE,D2D1_BORDER_MODE_HARD));
   dc->SetTarget(buffer.Get());dc->BeginDraw();
   dc->SetTransform(Mat::Scale(float(width)/sw,float(height)/sh));
   dc->DrawImage(effect.Get());
   dc->SetTransform(base);
 }
 void tooltip(){
   static const std::map<string,wstring> tips={
      {"ask/toggle",L"Ask LifeOS · Ctrl + J"},{"ask/history",L"对话与跟进"},{"ask/new",L"新对话"},
      {"ask/help",L"检索与隐私"},{"ask/attach",L"添加画面或文字"},{"ask/detach",L"移除附件"},
      {"ask/scope",L"历史检索范围"},{"ask/stop",L"停止生成"},{"ask/copy",L"复制回答与时间"},
      {"ask/retry",L"从这里重新提问，保留原对话"},{"ask/edit",L"编辑问题并创建分支"},
      {"ask/context",L"查看前文与上下文用量"},{"ask/latest",L"返回最新消息"},
      {"ask/steer",L"补充当前问题 · Enter"},{"ask/queue",L"回答完成后继续 · Ctrl + Enter"},{"ask/send",L"发送问题 · Enter　换行 · Shift + Enter"},
      {"status",L"回溯期间暂停记录，返回桌面后继续"},{"screens",L"切换显示器 · Tab"},
      {"more",L"更多操作"},{"closeView",L"返回桌面 · Esc"},{"previous",L"上一段 · ←"},
      {"play",L"播放回溯 · 空格"},{"next",L"下一段 · →"},{"speed",L"每秒回放的历史时间"},
      {"when",L"跳转时间"},{"star",L"收藏此刻 · F"},{"fit",L"放大画面 · 双击"},
      {"out",L"缩小时间轴"},{"scale",L"时间轴可见跨度"},{"in",L"放大时间轴"}};
   auto lookup=hover;
   if(hover.starts_with("ask/at/")){
      auto slash=hover.find('/',7);if(slash!=string::npos)lookup="ask/"+hover.substr(slash+1);
   }
   const auto it=tips.find(lookup);
   if(model.sheet!="-"||model.large||!model.pressed.empty()||it==tips.end()||
      (!model.chatPop.empty()&&hover.starts_with("ask/"))){
      if(!tipId.empty()){tipId.clear();KillTimer(windowOwner,141);}
      return;
   }
   if(hover!=tipId){
      tipId=hover;tipDue=ms()+430;
      SetTimer(windowOwner,141,460,nullptr);return;
   }
   if(ms()<tipDue)return;
   for(const auto& h:hits)if(h.id==hover){
      auto label=it->second;
      if(hover=="ask/attach"&&!model.visionEnabled)label=L"添加附近的文字";
      if(hover=="ask/attach"&&!model.historyTools)label=L"添加截图";
      if(hover=="ask/stop"&&model.chatState=="confirm")label=L"取消发送";
      if(hover=="ask/detach"&&!model.chatImage)label=L"移除所选范围";
      if(hover=="ask/send"&&model.chatDraft.find_first_not_of(L" \r\n\t")==wstring::npos)label=L"请先输入问题";
      if(hover=="status"&&model.paused)label=L"已暂停记录";
      if(hover=="status"&&!model.error.empty())label=model.error;
      if(hover=="star"&&model.starred())label=L"取消收藏 · F";
      if(hover=="play"&&model.playing)label=L"暂停回溯 · 空格";
      float w=std::min(540.f,measure(label,12,500)+24);
      float x=std::clamp((h.r.left+h.r.right-w)*.5f,left+8,W-left-8-w);
      Rect dst=rect(x,h.r.top>85?h.r.top-38:h.r.bottom+8,w,30);
      round(dst,10,0x23304af1);text(dst,fitLabel(label,w-20,12,500),12,500,0xffffffff,1);
      break;
   }
 }
 void notice(){
   if(model.toast.empty()||ms()>=model.expiry)return;
   if(model.toast=="duplicate"||model.toast=="reserved"||model.toast=="saved"){widget(model.toast);return;}
   const auto& t=model.message;
   float w=std::clamp(measure(t)+36,134.f,820.f);
   Rect r=rect(720-w/2,711,w,39);
   shadow(r,18);round(r,18,0x23304af1);text(r,fitLabel(t,w-26,13,450),13,450,0xffffffff,1);
 }
 float washOpacity()const{
   // Only the main backdrop may reveal the live desktop. The swap chain
   // never contains the desktop itself. Video inputs ignore source alpha.
   if(!alpha||model.sheet!="-"||model.large||welcoming||locked||dialogOpen||
      !model.timelineReady||!model.error.empty())return 1.f;
#ifdef LIFEOS_ACCEPTANCE
   if(!testDir.empty()&&!checkTransparency)return 1.f;
#endif
   for(int m=0;m<2;m++)if((model.lane==2||model.lane==m)&&!displays[m].front)return 1.f;
   return 1.f-std::clamp(model.transparency,0,35)*.01f;
 }
 void native(float show=1){
   const float opacity=washOpacity();
   hits.clear();dc->BeginDraw();dc->SetTransform(base);
   dc->Clear(opacity<1.f?D2D1::ColorF(0.f,0.f,0.f,0.f):D2D1::ColorF(0x101421));
   const auto& s=model.sheet;
   if(!model.large||s!="-"){
     auto dest=viewport();
     if(s=="welcome"&&!warm)warm=gradient(true);
     dc->DrawBitmap(s=="welcome"?warm.Get():wash.Get(),&dest,opacity,D2D1_INTERPOLATION_MODE_LINEAR);
   }
   if(s=="welcome"){
     widget(model.wgc?"compatible":"welcome");
     button(rect(501,199,115,30),"excludeApps",model.excludedCount?L"排除应用 · "+std::to_wstring(model.excludedCount):L"排除应用  ›");
     hit(rect(511,607,166,44),"cancel");
     hit(rect(687,607,242,44),"start");
   }else{
     auto lane=std::to_string(model.lane);
     if(model.onSearch())search();
     else monitors();
     if(!model.onSearch()&&!model.large){
       offsetY=top;
       dc->SetTransform(Mat::Translation(0,offsetY)*base);
       widget("head"+lane);askLaunch();searchReturn();
       offsetY=-top;
       dc->SetTransform(Mat::Translation(0,offsetY)*base);
       widget("controls");widget(model.starred()?"marked":"star");widget(model.playing?"pause":"play");
       offsetY=0;dc->SetTransform(base);if(model.chatOpen)askPane();rail();
     }
     if(model.picker=="range"&&model.editingSearch())searchPeriod();
     if(s!="-"&&!model.editingSearch()){
       if(model.modal()&&s!="diag")blur();
       hits.clear();
       const float dy=(s=="main"||s=="screens")?(model.onSearch()?0:top):s=="time"?-top:0;
       const float dx=s=="main"&&model.statusLeft?43.19f-1078.81f:0.f;
       D2D1_POINT_2F anchor{720,450};
       if(s=="main")anchor={model.statusLeft?1078.81f:1350.81f,70.56f};
       else if(s=="diag"||s=="privacy")anchor={1350.81f,70.56f};
       else if(s=="screens")anchor={1304.81f,70.56f};
       else if(s=="time")anchor={720,764};
       const float z=.98f+.02f*std::clamp(show,0.f,1.f);
       dc->SetTransform(Mat::Scale(z,z,anchor)*Mat::Translation(dx,dy)*base);
       if(s=="main")widget("menu");
       else if(s=="screens")widget("screens"+lane);
       else if(s=="help")widget("keys");
       else if(s=="time")calendar();
       else if(s=="settings")settings();
       else if(s=="model")modelEditor();
       else dialog();
       // Align pointer and keyboard targets even while the sheet opens.
       for(auto& h:hits){
          auto r=h.r;
          const float x=dx+anchor.x*(1-z),y=dy+anchor.y*(1-z);
          h.r={r.left*z+x,r.top*z+y,r.right*z+x,r.bottom*z+y};
       }
       dc->SetTransform(base);
     }
   }
   if(!model.focus.empty()&&!model.focus.starts_with("cfg/field")){
     for(const auto& h:hits)if(h.id==model.focus)round(h.r,8,0x3487fcb0,1.4f);
   }
   tooltip();notice();
   OK(dc->EndDraw());ComPtr<ID3D11Texture2D> dst;
   OK(chain->GetBuffer(0,IID_PPV_ARGS(&dst)));
   ctx->CopyResource(dst.Get(),frame.Get());
   OK(chain->Present(clocked&&model.playing&&model.rate==60?0:1,0));
   ++presentCount;
 }
 // Explicit evidence capture only, never called by the playback loop.
 vector<BYTE> read(bool flatten=true){
   auto t=texture(width,height,true);
   ctx->CopyResource(t.Get(),frame.Get());
   vector<BYTE> b(size_t(width)*height*4);
   D3D11_MAPPED_SUBRESOURCE v{};
   OK(ctx->Map(t.Get(),0,D3D11_MAP_READ,0,&v));
   for(int i=0;i<height;i++)memcpy(b.data()+size_t(i)*width*4,(BYTE*)v.pData+size_t(i)*v.RowPitch,width*4);
   ctx->Unmap(t.Get(),0);
   if(flatten)for(size_t i=3;i<b.size();i+=4)b[i]=255;
   return b;
 }
};
static Surface surface;
static wstring renderedAskCode(const Model::AskTurn& t,size_t index){return surface.askCodeText(t,index);}
