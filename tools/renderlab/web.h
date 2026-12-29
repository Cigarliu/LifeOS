static ComPtr<IWICImagingFactory> wic;
static void saveFrame(const string& name,Bytes data){
 ensure(data.size()==pixels*4,"pixel count");
 for(size_t i=3;i<data.size();i+=4)data[i]=255;
 std::ofstream raw(dest/(name+".raw"),std::ios::binary);
 raw.write((char*)data.data(),data.size());ensure(bool(raw),"write comparison frame");
 ComPtr<IWICStream> stream;OK(wic->CreateStream(&stream));
 OK(stream->InitializeFromFilename((dest/(name+".png")).c_str(),GENERIC_WRITE));
 ComPtr<IWICBitmapEncoder> encoder;OK(wic->CreateEncoder(GUID_ContainerFormatPng,nullptr,&encoder));
 OK(encoder->Initialize(stream.Get(),WICBitmapEncoderNoCache));
 ComPtr<IWICBitmapFrameEncode> p;OK(encoder->CreateNewFrame(&p,nullptr));
 OK(p->Initialize(nullptr));OK(p->SetSize(W,H));auto format=GUID_WICPixelFormat32bppBGRA;
 OK(p->SetPixelFormat(&format));ensure(format==GUID_WICPixelFormat32bppBGRA,"output format");
 OK(p->WritePixels(H,W*4,(UINT)data.size(),data.data()));OK(p->Commit());OK(encoder->Commit());
}
static Bytes unpackPNG(IStream* stream){
 LARGE_INTEGER zero{};OK(stream->Seek(zero,STREAM_SEEK_SET,nullptr));
 ComPtr<IWICBitmapDecoder> d;OK(wic->CreateDecoderFromStream(stream,nullptr,WICDecodeMetadataCacheOnLoad,&d));
 ComPtr<IWICBitmapFrameDecode> p;OK(d->GetFrame(0,&p));
 UINT w=0,h=0;OK(p->GetSize(&w,&h));ensure(w==W&&h==H,"unexpected WebView raster size");
 ComPtr<IWICFormatConverter> f;OK(wic->CreateFormatConverter(&f));OK(f->Initialize(p.Get(),GUID_WICPixelFormat32bppPBGRA,WICBitmapDitherTypeNone,nullptr,0,WICBitmapPaletteTypeCustom));
 Bytes a(pixels*4);OK(f->CopyPixels(nullptr,W*4,(UINT)a.size(),a.data()));return a;
}
template<class F> static HRESULT safeEvent(F fn){
 try{fn();}catch(std::exception& e){errorMsg=e.what();}
 return S_OK;
}
struct Browser {
 ComPtr<ICoreWebView2Controller> controller;
 ComPtr<ICoreWebView2> view;
 ComPtr<ICoreWebView2Controller2> bg;
 std::deque<string> messages;
 string status;
 bool waiting=false;
 void handle(const string& p){
  std::istringstream s(p);
  string op;s>>op;
  if(op=="need"){
   int id,m,n,thumb;ensure(bool(s>>id>>m>>n>>thumb),"frame endpoint");
   auto& f=film.get(m,n,thumb!=0);
   if(group=='A')film.bytes+=f.jpeg.size();
   auto json=L"{\"type\":\"frame\",\"id\":"+std::to_wstring(id)+L",\"index\":"+std::to_wstring(n)+L",\"image\":\""+(group=='A'?wide(f.jpeg):L"plane")+L"\"}";
   OK(view->PostWebMessageAsJson(json.c_str()));
  }else if(op=="motion"){
   int ticks,video;double elapsed,gap,distance;
   ensure(bool(s>>ticks>>video>>elapsed>>gap>>distance)&&elapsed>0&&distance>0,"playback");
   metric("playHz",1000.*ticks/elapsed);metric("playVideo",1000.*video/elapsed);
   metric("gap",gap);metric("advance",distance);
  }else if(op=="ack"||op=="plane"){
   int clear;ensure(bool(s>>status>>clear),"incomplete state");
   if(group=='B'){
    vector<Slot> slots;
    Slot v;float x,y,w,h;
    while(s>>v.lane>>v.n>>v.isThumb>>x>>y>>w>>h>>v.radius){
      ensure(w>0&&h>0&&w<W*2&&h<H*2,"bad plane geometry");
      v.r=rect(x,y,w,h);slots.push_back(v);
    }
    const bool welcome=status.find("welcome")!=string::npos;
    ensure(welcome||!slots.empty(),"missing DComp video layout");
    surface.hybrid(slots,!clear,welcome);
   }
   if(op=="ack")waiting=false;
  }else if(op=="error")throw std::runtime_error(p.substr(0,240));
 }
 void dispatch(){
   while(!messages.empty()){auto p=std::move(messages.front());messages.pop_front();handle(p);}
 }
 void wait(){
  until([&]{dispatch();return !waiting;},30000,"wait for "+status);
 }
 void init(){
   waiting=true;
   auto user=dest/L"wv";
   auto envDone=Callback<ICoreWebView2CreateCoreWebView2EnvironmentCompletedHandler>([this](HRESULT hr,ICoreWebView2Environment* env)->HRESULT{
    return safeEvent([&]{
     OK(hr);ensure(env,"WebView2 runtime missing");
     auto made=Callback<ICoreWebView2CreateCoreWebView2ControllerCompletedHandler>([this](HRESULT hr2,ICoreWebView2Controller* c)->HRESULT{
       return safeEvent([&]{
        OK(hr2);controller=c;ensure(c,"controller");
        OK(c->get_CoreWebView2(&view));OK(controller.As(&bg));
        OK(bg->put_DefaultBackgroundColor(group=='A'?COREWEBVIEW2_COLOR{255,212,227,250}:COREWEBVIEW2_COLOR{0,0,0,0}));
        ComPtr<ICoreWebView2Controller3> c3;
        if(SUCCEEDED(controller.As(&c3))){
         OK(c3->put_ShouldDetectMonitorScaleChanges(FALSE));OK(c3->put_RasterizationScale(1.0));
        }
        OK(c->put_Bounds(RECT{0,0,W,H}));OK(c->put_ZoomFactor(1));OK(c->put_IsVisible(TRUE));
        ComPtr<ICoreWebView2Settings> settings;OK(view->get_Settings(&settings));
        settings->put_AreDefaultContextMenusEnabled(FALSE);settings->put_AreDevToolsEnabled(FALSE);
        settings->put_AreDefaultScriptDialogsEnabled(FALSE);settings->put_IsStatusBarEnabled(FALSE);
        EventRegistrationToken token{};
        OK(view->add_WebMessageReceived(Callback<ICoreWebView2WebMessageReceivedEventHandler>(
         [this](auto*,ICoreWebView2WebMessageReceivedEventArgs* e)->HRESULT{
           LPWSTR p=nullptr;
           if(SUCCEEDED(e->TryGetWebMessageAsString(&p))&&p){messages.push_back(utf(p));CoTaskMemFree(p);}
           return S_OK;
         }).Get(),&token));
        OK(view->add_NavigationStarting(Callback<ICoreWebView2NavigationStartingEventHandler>(
        [first=true](auto*,ICoreWebView2NavigationStartingEventArgs* e) mutable ->HRESULT{
            if(!first)e->put_Cancel(TRUE);first=false;return S_OK;
        }).Get(),&token));
        OK(view->add_NewWindowRequested(Callback<ICoreWebView2NewWindowRequestedEventHandler>(
        [](auto*,ICoreWebView2NewWindowRequestedEventArgs* e)->HRESULT{e->put_Handled(TRUE);return S_OK;}).Get(),&token));
        auto html=wide(file(group=='A'?"a.html":"b.html"));
        OK(view->NavigateToString(html.c_str()));
       });
     });
     ComPtr<ICoreWebView2Environment10> e;ComPtr<ICoreWebView2ControllerOptions> opts;
     if(SUCCEEDED(env->QueryInterface(IID_PPV_ARGS(&e)))&&SUCCEEDED(e->CreateCoreWebView2ControllerOptions(&opts))){
       opts->put_IsInPrivateModeEnabled(TRUE);OK(e->CreateCoreWebView2ControllerWithOptions(host,opts.Get(),made.Get()));
     }else OK(env->CreateCoreWebView2Controller(host,made.Get()));
    });
   });
   OK(CreateCoreWebView2EnvironmentWithOptions(nullptr,user.c_str(),nullptr,envDone.Get()));
   wait();
 }
 void act(const string& op,int n,bool save){
   waiting=true;
   string s="{\"type\":\"lab\",\"op\":\""+op+"\",\"n\":"+std::to_string(n)+",\"shot\":"+(save?"true":"false")+"}";
   OK(view->PostWebMessageAsJson(wide(s).c_str()));wait();
 }
 Bytes screenshot(){
   ComPtr<IStream> stream;OK(CreateStreamOnHGlobal(nullptr,TRUE,&stream));
   auto result=std::make_shared<HRESULT>(E_PENDING);
   OK(view->CapturePreview(COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG,stream.Get(),
     Callback<ICoreWebView2CapturePreviewCompletedHandler>([result](HRESULT hr)->HRESULT{*result=hr;return S_OK;}).Get()));
   until([&]{return *result!=E_PENDING;},15000,"CapturePreview");OK(*result);
   auto pixelsWeb=unpackPNG(stream.Get());
   if(group=='B'){
     // Recompose the two real, independent rendering surfaces. Never sample
     // the desktop or another process. PBGRA requires premultiplied blending.
     auto bgPixels=surface.read();size_t transparent=0;
     for(size_t i=0;i<pixels*4;i+=4){
       int a=255-pixelsWeb[i+3];transparent+=a>0;
       for(int j=0;j<3;j++)pixelsWeb[i+j]=(BYTE)std::min(255,int(pixelsWeb[i+j])+(a*bgPixels[i+j]+127)/255);
     }
     if(transparent<1000&&status.find("welcome")==string::npos)
       record("evidenceWarning","WebView2 CapturePreview alpha unavailable");
   }
   return pixelsWeb;
 }
 void close(){if(controller)controller->Close();view.Reset();bg.Reset();controller.Reset();}
};
static Browser browser;
