using Rect=D2D1_RECT_F;
using Color=D2D1_COLOR_F;
static Rect rect(float x,float y,float w,float h){return {x,y,x+w,y+h};}
static Color color(unsigned v){return {float(v>>24)/255.f,float(v>>16&255)/255.f,float(v>>8&255)/255.f,float(v&255)/255.f};}
struct Slot {int lane=0,n=0,isThumb=0;Rect r{};float radius=0;};
struct Shape {
 char kind='?';Rect r{};string id;wstring value;
 float radius=0,stroke=0,font=0;int weight=0;unsigned fill=0,edge=0;
 Slot slot{};ComPtr<ID2D1PathGeometry> path;
};
static string clockLabel(int t,bool seconds=true){
 char b[32];sprintf_s(b,seconds?"15:%02d:%02d":"15:%02d",t/60,t%60);
 return b;
}
struct Model {
 int lane=0,pos=600,zoom=1,rate=30,days=7;
 bool large=false,login=false,ocr=true,watch=false,wgc=false,playing=false;
 int hot=0,bookmark=-1,markedLane=-1;
 int keys[2]={0x320,0x350},gib=2,backend=3,option=0;
 string toast;
 double expiry=0;
 void notice(string id){toast=id;expiry=ms()+1850;}
 int entered[3]={15,10,0},field=-1,digits=0;
 string app;
 wstring query;
 string typedList() const {
   wstring q=query;
   for(auto& ch:q)if(ch>='A'&&ch<='Z')ch+=32;
   static const std::pair<const wchar_t*,const char*> aliases[]={
    {L"vs code","code"},{L"microsoft edge msedge","msedge"},{L"notepad 记事本","notepad"},
    {L"explorer 文件资源管理器","explorer"},{L"photos 照片","photos"},{L"wechat 微信","wechat"}};
   for(auto [title,key]:aliases)if(wstring(title).find(q)!=wstring::npos)return string("typed/")+key;
   return "typed/none";
 }
 vector<Slot> results;
 string sheet="-",picker="-";
 void bindKey(int k){
   if(!watch)return;
   if(!shortcuts::valid(k)){notice("reserved");return;}
   if(keys[1-hot]==k)notice("duplicate");
   else{keys[hot]=k;notice("saved");}
   watch=false;
 }
 void choose(int i){
   if(picker=="days"){
    constexpr int options[]={1,3,7,14,30};days=options[std::clamp(i,0,4)];
   }else if(picker=="gib")gib=1<<std::clamp(i,0,6);
   else if(picker=="backend")backend=3-std::clamp(i,0,2);
   picker="-";
 }
 void jump(){move((entered[0]-15)*3600+entered[1]*60+entered[2]);sheet="-";field=-1;}
 void digit(int d){
   if(field<0)return;
   int n=digits?entered[field]*10+d:d;
   entered[field]=std::min(field==0?23:59,n);
   if(++digits==2){field=(field+1)%3;digits=0;}
 }
 string panel() const{return watch?"hot":picker!="-"?picker:sheet=="text"?"help":sheet;}
 bool starred() const {return bookmark==pos&&markedLane==lane;}
 bool onSearch() const{return sheet=="search"||sheet=="filter";}
 bool modal() const{return sheet=="settings"||sheet=="help"||sheet=="text";}
 int span() const{return zoom==0?600:zoom==1?1800:zoom==2?3600:7200;}
 string signature() const{
  std::ostringstream s;s<<lane<<','<<pos<<','<<zoom<<','<<large<<','<<starred()<<','<<rate<<','<<panel()<<','<<login<<','<<ocr<<','<<days<<','<<(onSearch()?results.size():0)<<','<<keys[0]<<'/'<<keys[1]<<','<<backend<<','<<gib;
  return s.str();
 }
 void move(int v){pos=std::clamp(v,0,1199);}
 void act(string op,int n=0){
  if(op=="esc"){
   if(watch)watch=false;
   else if(picker!="-")picker="-";
   else if(sheet!="-"){if(sheet=="text")days=7;sheet="-";}
   else if(large)large=false;
   else if(inspectMode)quitting=true;
  }else if(watch){
   if(op=="bind")bindKey(0x378);
   else if(op=="chord")bindKey(0x300|n);
   return;
  }
  else if(op=="tab"||op=="backtab")lane=(lane+(op=="tab"?1:2))%3;
  else if(op=="screens")sheet="screens";
  else if(op=="view"||op.starts_with("@")){lane=op=="view"?n:op.back()-'0';sheet="-";}
  else if(op=="latest"||op=="oldest"){move(op=="latest"?1199:0);sheet="-";}
  else if(op=="seek")move(n);
  else if(op=="slide")move(pos+n);
  else if(op=="next2"||op=="prev2")move(pos+(op=="next2"?2:-2));
  else if(op=="next")move((pos/100+1)*100);
  else if(op=="previous")move((pos-1)/100*100);
  else if(op=="fav"||op=="star"){bookmark=starred()?-1:pos;markedLane=lane;}
  else if(op=="speed")rate=rate==30?60:rate==60?120:rate==120?1:rate==1?10:30;
  else if(op=="play"||op=="space")playing=!playing;
  else if(op=="in"||op=="out"||op=="wheel")zoom=std::clamp(zoom+(op=="in"?-1:op=="out"?1:n),0,3);
  else if(op=="scale")zoom=(zoom+1)%4;
  else if(op=="dbl"&&lane==2)lane=n;
  else if(op=="dbl"||op=="fit")large=!large;
  else if(op=="when"){sheet=sheet=="time"?"-":"time";entered[0]=15;entered[1]=pos/60;entered[2]=pos%60;field=-1;}
  else if(op=="t0"||op=="t1"||op=="t2"){field=op.back()-'0';digits=0;}
  else if(op=="jumpGo")jump();
  else if(op=="jumptime"){act("t1");digit(0);digit(8);digit(2);digit(4);jump();}
  else if(op=="more"||op=="status")sheet=sheet=="main"?"-":"main";
  else if(op=="keys"){sheet="help";days=7;}
  else if(op=="prefs"){sheet="settings";days=7;gib=2;}
  else if(op=="backend"||op=="days"||op=="gib"){
   picker=op;option=op=="days"?(days==1?0:days==3?1:days==7?2:days==14?3:4):op=="gib"?int(std::log2(gib)):3-backend;
  }
  else if(op=="picknext")choose(option+1);
  else if(op=="select")choose(n);
  else if(op=="resetKey0"||op=="resetKey1"){
    hot=op.back()-'0';watch=true;bindKey(shortcuts::defaults[hot]);
  }
  else if(op=="dismissNotice")toast.clear();
  else if(op=="hot0"||op=="hot1"){watch=true;hot=op.back()-'0';}
  else if(op=="login")login=!login;
  else if(op=="indexing")ocr=!ocr;
  else if(op=="selectday"&&picker=="days")choose(option-1);
  else if(op=="search"||op=="query"||op=="all"){sheet="search";app.clear();query.clear();playing=false;large=false;}
  else if(op=="typed")query=L"code";
  else if(op=="filter"||op=="code"||op.starts_with("app/")){
   query.clear();
   auto name=op=="code"?"app/code":op=="filter"?"app/msedge":op;
   app=app==name?"":name;sheet=app.empty()?"search":"filter";
  }else if(op=="result"&&n>=0&&n<int(results.size())){
   auto v=results[n];lane=v.lane;move(2*v.n);sheet="-";
  }
  else if(op=="ocrtext"){sheet="text";days=7;}
  else if(op=="welcome")sheet="welcome";
  else if(op=="wgc"||op=="mode2"||op=="mode3")wgc=op!="mode3";
  else if(op=="closeView"){if(inspectMode)quitting=true;}
 }
};
static Model model;
struct Hit {Rect r;string id;};
struct Surface {
 ComPtr<IDCompositionDevice> comp;
 ComPtr<IDCompositionTarget> target;
 ComPtr<IDCompositionVisual> root;
 ComPtr<IDXGISwapChain1> chain;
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
 string hover;
 ComPtr<ID2D1Bitmap1> bitmap(ID3D11Texture2D* t,bool dst=false){
   ComPtr<IDXGISurface> s;OK(t->QueryInterface(IID_PPV_ARGS(&s)));
   auto p=D2D1::BitmapProperties1(dst?D2D1_BITMAP_OPTIONS_TARGET:D2D1_BITMAP_OPTIONS_NONE,
     D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM,D2D1_ALPHA_MODE_IGNORE));
   ComPtr<ID2D1Bitmap1> v;OK(dc->CreateBitmapFromDxgiSurface(s.Get(),&p,&v));return v;
 }
 void open(){
   ComPtr<IDXGIDevice> dx;OK(gpu.As(&dx));
   OK(DCompositionCreateDevice(dx.Get(),IID_PPV_ARGS(&comp)));
   OK(comp->CreateTargetForHwnd(host,FALSE,&target));OK(comp->CreateVisual(&root));
   ComPtr<IDXGIFactory2> f;OK(adapter->GetParent(IID_PPV_ARGS(&f)));
   DXGI_SWAP_CHAIN_DESC1 desc{};
   desc.Width=W;desc.Height=H;desc.Format=DXGI_FORMAT_B8G8R8A8_UNORM;desc.SampleDesc.Count=1;
   desc.BufferUsage=DXGI_USAGE_RENDER_TARGET_OUTPUT;desc.BufferCount=2;
   desc.Scaling=DXGI_SCALING_STRETCH;desc.SwapEffect=DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL;
   desc.AlphaMode=DXGI_ALPHA_MODE_IGNORE;
   OK(f->CreateSwapChainForComposition(gpu.Get(),&desc,nullptr,&chain));
   OK(root->SetContent(chain.Get()));OK(target->SetRoot(root.Get()));OK(comp->Commit());
   OK(D2D1CreateDevice(dx.Get(),nullptr,&d2));OK(d2->CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE,&dc));
   dc->GetFactory(&factory);dc->SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
   OK(dc->CreateSolidColorBrush(D2D1::ColorF(0),&pen));
   OK(DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED,__uuidof(IDWriteFactory),reinterpret_cast<IUnknown**>(write.GetAddressOf())));
   frame=texture(W,H);buffer=bitmap(frame.Get(),true);dc->SetTarget(buffer.Get());
   wash=gradient(false);warm=gradient(true);
   if(group=='C')readStyles();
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
   std::istringstream fileIn(file("ui.vec"));string line,part;
   while(std::getline(fileIn,line)){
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
     if(k=='V'){item.slot.r=item.r;s>>item.slot.radius>>item.slot.lane>>item.slot.n>>item.slot.isThumb;}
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
 void text(Rect r,const wstring& s,float sz,int weight,unsigned fill){
   if(!s.size())return;
   auto& fmt=formats[{int(sz*10),weight}];
   if(!fmt){
    OK(write->CreateTextFormat(L"Segoe UI",nullptr,(DWRITE_FONT_WEIGHT)weight,DWRITE_FONT_STYLE_NORMAL,DWRITE_FONT_STRETCH_NORMAL,sz,L"zh-CN",&fmt));
    fmt->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
    fmt->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
   }
   ComPtr<IDWriteTextLayout> layout;
   OK(write->CreateTextLayout(s.data(),(UINT32)s.size(),fmt.Get(),std::max(1.f,r.right-r.left+10),std::max(1.f,r.bottom-r.top),&layout));
   dc->DrawTextLayout({r.left,r.top},layout.Get(),brush(fill));
 }
 void video(Slot a){
   auto& f=film.get(a.lane,a.n,a.isThumb!=0,group=='B');
   auto pic=bitmap(f.surface.Get());
   // Match the 5:1 sampling phase of the production preview, on the GPU.
   if(a.isThumb){
     auto reduced=bitmap(texture(384,216).Get(),true);dc->SetTarget(reduced.Get());
     auto dst=rect(.4f,.4f,384,216);
     dc->DrawBitmap(pic.Get(),&dst,1,D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR);
     dc->SetTarget(buffer.Get());pic=reduced;
   }
   a.r={std::round(a.r.left),std::round(a.r.top),std::round(a.r.right),std::round(a.r.bottom)};
   if(a.radius>0)for(float i=45;i>0;i-=3)round({a.r.left-i,a.r.top-i*.7f+10,a.r.right+i,a.r.bottom+1.35f*i},a.radius+i,0x192a5302);
   D2D1_ROUNDED_RECT rr{a.r,a.radius,a.radius};
   ComPtr<ID2D1RoundedRectangleGeometry> shape;OK(factory->CreateRoundedRectangleGeometry(&rr,&shape));
   auto props=D2D1::LayerParameters1();props.geometricMask=shape.Get();
   dc->PushLayer(&props,nullptr);
   dc->DrawBitmap(pic.Get(),&a.r,1,D2D1_INTERPOLATION_MODE_LINEAR);
   dc->PopLayer();
   if(a.radius>0)round({a.r.left-.5f,a.r.top-.5f,a.r.right+.5f,a.r.bottom+.5f},a.radius,0xffffffff,1);
 }
 void blur(){
   OK(dc->EndDraw());
   auto t=texture(W,H);ctx->CopyResource(t.Get(),frame.Get());auto bg=bitmap(t.Get());
   ComPtr<ID2D1Effect> effect;OK(dc->CreateEffect(CLSID_D2D1GaussianBlur,&effect));
   effect->SetInput(0,bg.Get());OK(effect->SetValue(D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION,17.f));
   OK(effect->SetValue(D2D1_GAUSSIANBLUR_PROP_BORDER_MODE,D2D1_BORDER_MODE_HARD));
   dc->BeginDraw();dc->DrawImage(effect.Get());
 }
 void hero(Rect r){
   float x=(r.left+r.right)/2,y=r.top+78;
   for(int j=-25;j<=25;j++)round(rect(x+j*8,y+24-(j%5?0:4),1,19),0,0x597dc650);
   D2D1_MATRIX_3X2_F prev;dc->GetTransform(&prev);
   for(int i:{-1,1,0}){
    float m=x+i*55;
    auto mx=D2D1::Matrix3x2F::Rotation(i*13.f,{m,y});dc->SetTransform(mx);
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
 void widget(const string& name){
   auto it=style.find(name);ensure(it!=style.end(),"unknown widget "+name);
   for(const auto& a:it->second){
    auto r=a.r;
    if(a.kind=='P'){
     if(a.fill&255)dc->FillGeometry(a.path.Get(),brush(a.fill));
     if(a.edge&255)dc->DrawGeometry(a.path.Get(),brush(a.edge),a.stroke);
    }else if(a.kind=='R'){
      if(name=="saved"||name=="duplicate"||name=="reserved"){
       // Toast material uses a separate 0 3px 15px shadow in the overlay.
       for(float i=14;i>0;i-=2)
         round({r.left-i,r.top+3-i,r.right+i,r.bottom+3+i},a.radius+i,0x2c325103);
      }
      round(r,a.radius,a.fill,a.stroke);
    }
    else if(a.kind=='S')shadow(r,a.radius);
    else if(a.kind=='L')hero(r);
    else if(a.kind=='H'){
     hits.push_back({r,a.id=="result"?"hit"+std::to_string(model.results.size()):a.id});
     if(hover==a.id)round(r,10,0x3377ff25);
    }else if(a.kind=='V'){
     auto slot=a.slot;
     if(!slot.isThumb){slot.n=model.pos/2;if(model.large)slot.lane=model.lane;}
     else if(model.onSearch())model.results.push_back(slot);
     video(slot);
    }else if(a.kind=='T'){
     auto t=a.value;
     // Optical baseline of the compact, vertically centred 13px notification.
     if(a.id=="toast"){r.top+=1;r.bottom+=1;}
     if(a.id=="query"&&model.onSearch()&&!model.query.empty())t=model.query;
     if(a.id=="time")t=wide(clockLabel(model.pos));
     if(a.id=="speed")t=std::to_wstring(model.rate)+L"×";
     if(a.id=="scale")t=model.zoom==0?L"10 分钟":model.zoom==1?L"30 分钟":model.zoom==2?L"1 小时":L"全部";
     if(a.id=="t1"||a.id=="t2"||a.id=="t0"){
       int i=a.id[1]-'0';if(i==model.field)round(r,7,0x176affff,1.5f);
       r.left+=11;t=std::to_wstring(100+model.entered[i]).substr(1);
     }
     if(name=="settings"||name=="expanded"||name=="warning"||name.starts_with("hotkey")){
       if(t==L"7 天"||t==L"3 天")t=std::to_wstring(model.days)+L" 天";
       if(t==L"2 GiB"||t==L"4 GiB")t=std::to_wstring(model.gib)+L" GiB";
       if(t==L"DDA · 桌面复制"&&model.backend!=3)t=model.backend==2?L"WGC · 限频":L"WGC · 原速";
       if(a.id=="hot0"||a.id=="hot1"){
         int id=a.id.back()-'0';
         if(!model.watch||id!=model.hot)t=shortcuts::label(model.keys[id]);
       }
     }
     text(r,t,a.font,a.weight,a.fill);
    }
   }
 }
 static unsigned accent(int i){
   static UINT colors[]={0x3188ebff,0x5864eeff,0x12b887ff,0xf5ab2cff,0x12bac4ff,0xc55bddff};
   return colors[i%6];
 }
 void timeline(){
   const bool dual=model.lane==2;
   float scale=float(W)/model.span(),base=826.f;
   for(int m=0;m<2;m++)if(dual||m==model.lane){
    float y=base+(dual?6+19.f*m:14),h=dual?7.f:10;
    round(rect(0,y,W,h),4,0x6b759d21);
    for(int i=0;i<12;i++){
     int app=(i+2*m)%6;
     const float x=W/2+(i*100-model.pos)*scale;
     if(x>W||x+100*scale<0)continue;
     round(rect(x+1,y,100*scale-2,h),4,accent(app));
     round(rect(x+2,y,100*scale-4,1),1,0xffffff36);
     if(100*scale>=(dual?23:31)){
       const float c=x+50*scale+2;
       auto r=rect(c-11,y+(h-22)/2+1,22,22);
       round(rect(c-13,y+(h-26)/2,26,26),7,dual?0xffffff7a:0xfffffff0);
       round(r,5,accent(app));r.left+=4;text(r,wstring(1,L"MV微文记照"[app]),13,650,0xffffffff);
     }
    }
   }
   int step=model.zoom==0?60:model.zoom==1?180:model.zoom==2?300:720;
   for(int i=0;i<1200;i+=step/10){
     const float x=W/2+(i-model.pos)*scale;
     if(x<-30||x>W+30)continue;
     round(rect(x,base+39,1,i%step?4:7),0,0x39456350);
     if(!(i%step))text(rect(x-15,base+50,44,15),wide(clockLabel(i,false)),12,500,0x374564c9);
   }
   round(rect(W/2-2,base-7,4,39),2,0x27426026);
   round(rect(W/2-1,base-7,2,39),1,0xffffffff);
   round(rect(W/2-4,base-10,8,8),4,0xffffffff);
 }
 void begin(bool large,bool welcome){
   hits.clear();dc->BeginDraw();dc->Clear(D2D1::ColorF(0x101421));
   if(!large){auto destRect=rect(0,0,W,H);dc->DrawBitmap(welcome?warm.Get():wash.Get(),&destRect,1,D2D1_INTERPOLATION_MODE_LINEAR);}
 }
 void finish(){
   OK(dc->EndDraw());ComPtr<ID3D11Texture2D> dst;
   OK(chain->GetBuffer(0,IID_PPV_ARGS(&dst)));ctx->CopyResource(dst.Get(),frame.Get());
   OK(chain->Present(1,0));
 }
 void hybrid(const vector<Slot>& list,bool obscure,bool welcome){
   begin(!list.empty()&&list.front().radius==0,welcome);
   for(auto& s:list)video(s);
   if(obscure)blur();
   finish();
 }
 void native(float show=1){
   const auto& s=model.sheet;
   begin(model.large,s=="welcome");
   if(s=="welcome")widget(model.wgc?"compatible":"welcome");
   else if(model.onSearch()){
     model.results.clear();widget(!model.query.empty()?model.typedList():model.app.empty()?"search":model.app=="app/msedge"?"filter":model.app);
   }
   else if(model.large)widget("large");
   else{
     string m=std::to_string(model.lane);
     widget("head"+m);widget("video"+m);if(model.lane==2)widget("labels"+std::to_string((model.pos/100)%6));
     widget("controls");widget(model.starred()?"marked":"star");widget(model.playing?"pause":"play");timeline();
     if(model.modal())blur();
     if(s!="-"){
       hits.clear();
       if(show<1)dc->SetTransform(D2D1::Matrix3x2F::Scale(.98f+.02f*show,.98f+.02f*show,{W/2,H/2}));
       if(s=="main")widget("menu");
       else if(s=="screens")widget("screens"+m);
       else if(s=="help")widget("keys");
       else if(s=="time")widget("calendar");
       else if(s=="settings"){
         widget(model.watch?(model.hot?"hotkey1":"hotkey"):model.days<7||model.gib<2?"warning":model.days>7||model.gib>2?"expanded":"settings");
         for(const auto& h:hits)if(h.id=="login"||h.id=="indexing"){
           bool v=h.id=="login"?model.login:model.ocr;
           round(h.r,12,v?0x2176f7ff:0xaebbd0ff);round(rect(h.r.left+(v?19:3),h.r.top+3,18,18),9,0xffffffff);
         }
         if(model.picker!="-"){
           hits.clear();widget(model.picker=="backend"?"picker":model.picker);
           if(inspectMode)for(auto& h:hits)if(h.id=="opt"+std::to_string(model.option))round(h.r,9,0x3783f9b0,1.5f);
         }
       }else if(s=="text")widget("text");
       dc->SetTransform(D2D1::Matrix3x2F::Identity());
     }
   }
   if(!model.toast.empty()&&ms()<model.expiry)widget(model.toast);
   finish();
 }
 Bytes read(){
   auto t=texture(W,H,D3D11_USAGE_STAGING);ctx->CopyResource(t.Get(),frame.Get());
   D3D11_MAPPED_SUBRESOURCE v{};OK(ctx->Map(t.Get(),0,D3D11_MAP_READ,0,&v));
   Bytes b(pixels*4);
   for(int i=0;i<H;i++)memcpy(b.data()+size_t(i)*W*4,(BYTE*)v.pData+size_t(i)*v.RowPitch,W*4);
   ctx->Unmap(t.Get(),0);return b;
 }
};
static Surface surface;
