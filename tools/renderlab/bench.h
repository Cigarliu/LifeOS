// Child-only counters. Each group gets a fresh process tree and WebView profile.
static HANDLE tree=nullptr;
struct Stats {
 double peakWS=-1,peakPrivate=-1,vram=-1;
 int processes=0;bool partial=false;
 PDH_HQUERY query=nullptr;PDH_HCOUNTER memory=nullptr;
 Stats(){
   if(!PdhOpenQueryW(nullptr,0,&query))
      PdhAddEnglishCounterW(query,L"\\\\GPU Process Memory(*)\\Dedicated Usage",0,&memory);
 }
 ~Stats(){if(query)PdhCloseQuery(query);}
 void sample(bool poll=false){
   alignas(8) BYTE b[8192]{};
   auto list=reinterpret_cast<JOBOBJECT_BASIC_PROCESS_ID_LIST*>(b);
   if(!tree||!QueryInformationJobObject(tree,JobObjectBasicProcessIdList,b,sizeof b,nullptr)){partial=true;return;}
   double ws=0,p=0;int ok=0;
   auto count=list->NumberOfProcessIdsInList;
   for(DWORD i=0;i<count;i++){
    auto h=OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION|PROCESS_VM_READ,FALSE,DWORD(list->ProcessIdList[i]));
    if(!h){partial=true;continue;}
    PROCESS_MEMORY_COUNTERS_EX c{sizeof(c)};
    if(GetProcessMemoryInfo(h,(PROCESS_MEMORY_COUNTERS*)&c,sizeof(c))){ws+=c.WorkingSetSize;p+=c.PrivateUsage;ok++;}
    else partial=true;
    CloseHandle(h);
   }
   processes=std::max(processes,int(count));
   if(ok){peakWS=std::max(peakWS,ws/1048576.);peakPrivate=std::max(peakPrivate,p/1048576.);}
   if(!poll||!memory||PdhCollectQueryData(query))return;
   DWORD size=0,n=0;
   if(PdhGetFormattedCounterArrayW(memory,PDH_FMT_DOUBLE,&size,&n,nullptr)!=PDH_MORE_DATA||size>16*1024*1024)return;
   Bytes storage(size);auto items=reinterpret_cast<PDH_FMT_COUNTERVALUE_ITEM_W*>(storage.data());
   if(PdhGetFormattedCounterArrayW(memory,PDH_FMT_DOUBLE,&size,&n,items))return;
   double sum=0;bool valid=false;
   for(DWORD i=0;i<n;i++){
     DWORD pid=0;
     if(items[i].FmtValue.CStatus>1||swscanf_s(items[i].szName,L"pid_%lu_",&pid)!=1)continue;
     for(DWORD j=0;j<count;j++)if(list->ProcessIdList[j]==pid){
        valid=true;sum+=items[i].FmtValue.doubleValue;break;
     }
   }
   if(valid)vram=std::max(vram,sum/1048576.);
 }
 double cpu(){
   JOBOBJECT_BASIC_ACCOUNTING_INFORMATION c{};
   if(!tree||!QueryInformationJobObject(tree,JobObjectBasicAccountingInformation,&c,sizeof(c),nullptr))return -1;
   return (c.TotalKernelTime.QuadPart+c.TotalUserTime.QuadPart)/10000.;
 }
 void save(){
   metric("ws",peakWS);metric("commit",peakPrivate);metric("vram",vram);
   metric("processes",processes);metric("partial",partial);
 }
};
static bool dirtyUI=false;
static DWORD dragging=0;
static int dragX=0,dragT=0;
static string hoverID(int x,int y){
 for(auto i=surface.hits.rbegin();i!=surface.hits.rend();i++)
  if(x>=i->r.left&&x<i->r.right&&y>=i->r.top&&y<i->r.bottom)return i->id;
 return "";
}
static LRESULT CALLBACK proc(HWND w,UINT msg,WPARAM wp,LPARAM lp){
 if(msg==WM_TIMER&&wp==intro::tick){intro::update();return 0;}
 if(msg==WM_ERASEBKGND)return 1;
 if(msg==WM_CLOSE){quitting=true;return 0;}
 if(msg==WM_KEYDOWN&&wp==VK_ESCAPE&&!inspectMode){quitting=true;return 0;}
 if(!inspectMode||group!='C')return DefWindowProcW(w,msg,wp,lp);
 auto act=[](string op,int arg=0){model.act(op,arg);dirtyUI=true;};
 int x=GET_X_LPARAM(lp),y=GET_Y_LPARAM(lp);
 if(msg==WM_CHAR&&model.onSearch()){
   if(wp==VK_BACK&&!model.query.empty())model.query.pop_back();
   else if(wp>=32&&wp!=127&&model.query.size()<40)model.query.push_back(wchar_t(wp));
   model.app.clear();model.sheet="search";dirtyUI=true;return 0;
 }
 if(msg==WM_KEYDOWN||msg==WM_SYSKEYDOWN){
   if((lp&(1LL<<30))&&wp!=VK_LEFT&&wp!=VK_RIGHT)return 0;
   if(model.watch&&wp!=VK_ESCAPE){
     auto mod=(GetKeyState(VK_CONTROL)<0?2:0)|(GetKeyState(VK_MENU)<0?1:0)|(GetKeyState(VK_SHIFT)<0?4:0);
     if(wp==VK_TAB&&!(mod&3))act("esc");
     else if(wp<256&&(mod&3)&&wp!=VK_CONTROL&&wp!=VK_MENU&&wp!=VK_SHIFT&&wp!=VK_RWIN&&wp!=VK_LWIN){
       model.bindKey((mod<<8)|int(wp));dirtyUI=true;
     }
     return 0;
   }
   if(msg==WM_SYSKEYDOWN)return DefWindowProcW(w,msg,wp,lp);
   if(model.picker!="-"&&wp!=VK_ESCAPE){
    if(wp==VK_UP||wp==VK_DOWN){
     int cnt=model.picker=="backend"?3:model.picker=="days"?5:7;
     model.option=(model.option+(wp==VK_UP?-1:1)+cnt)%cnt;dirtyUI=true;
    }else if(wp==VK_RETURN||wp==VK_SPACE)act("select",model.option);
    return 0;
   }
   if(model.sheet=="time"&&wp!=VK_ESCAPE){
     if(wp>='0'&&wp<='9'){model.digit(int(wp-'0'));dirtyUI=true;}
     if(wp==VK_RETURN)act("jumpGo");
     if(wp==VK_TAB){model.field=(model.field+1)%3;model.digits=0;dirtyUI=true;}
     return 0;
   }
   if(wp!=VK_ESCAPE&&model.sheet!="-"){
     if(model.onSearch()&&wp==VK_RETURN)act("result");
     if(model.sheet=="welcome"&&(wp==VK_LEFT||wp==VK_RIGHT))act(model.wgc?"mode3":"mode2");
     return 0;
   }
   switch(wp){
    case VK_ESCAPE:act("esc");break;
    case VK_TAB:act(GetKeyState(VK_SHIFT)<0?"backtab":"tab");break;
    case VK_LEFT:act(GetKeyState(VK_SHIFT)<0?"prev2":"previous");break;
    case VK_RIGHT:act(GetKeyState(VK_SHIFT)<0?"next2":"next");break;
    case VK_SPACE:act("space");break;
    case VK_HOME:act("seek",0);break;
    case VK_END:act("seek",1199);break;
    case 'K':if(GetKeyState(VK_CONTROL)<0)act("search");break;
    case 'F':act("fav");break;
    case VK_OEM_PLUS:act("in");break;
    case VK_OEM_MINUS:act("out");break;
    case VK_F1:act("welcome");break;
    case VK_RETURN:if(model.picker=="days")act("selectday");else act(model.onSearch()?"result":"fit");break;
   }
   return 0;
 }
 if(msg==WM_MOUSEWHEEL&&model.sheet=="-"){int sign=GET_WHEEL_DELTA_WPARAM(wp)>0?-1:1;
  if(GET_KEYSTATE_WPARAM(wp)&MK_CONTROL)act("wheel",sign);else act("slide",int(-GET_WHEEL_DELTA_WPARAM(wp)*model.span()/2600.));return 0;
 }
 if(msg==WM_LBUTTONDBLCLK&&model.sheet=="-"){act("dbl",int(x>W/2));return 0;}
 if(msg==WM_RBUTTONUP&&model.sheet=="-"){act("ocrtext");return 0;}
 if(msg==WM_LBUTTONDOWN){
  if(y>H-79&&model.sheet=="-"){SetCapture(w);dragging=1;dragX=x;dragT=model.pos;model.playing=false;}
  return 0;
 }
 if(msg==WM_MOUSEMOVE){
   if(dragging){act("seek",dragT+(dragX-x)*model.span()/W);return 0;}
   string id=hoverID(x,y);
   if(id!=surface.hover){surface.hover=id;dirtyUI=true;}
 }
 if(msg==WM_LBUTTONUP){
  if(dragging){dragging=0;ReleaseCapture();if(abs(x-dragX)<3)act("slide",(x-W/2)*model.span()/W);return 0;}
  string id=hoverID(x,y);
  if(id=="searchEnd")id="esc";
  if(model.watch)act("esc");
  if(model.picker!="-"){
    if(id.starts_with("opt"))act("select",id.back()-'0');else act("esc");
    return 0;
  }
  if(id.starts_with("hit")){act("result",id.back()-'0');return 0;}
  if(id.empty()&&model.sheet!="-")id="esc";
  act(id);return 0;
 }
 return DefWindowProcW(w,msg,wp,lp);
}
struct Lab {
 Stats stats;
 int actions=0,miss=0;
 void present(){
   if(!inspectMode)DwmFlush();
   events();
 }
 string run(string op,int n,bool shot=false){
   if(group=='C'){
    auto prev=model.panel();
    model.act(op,n);
    bool tween=prev!=model.panel()&&model.panel()!="-"&&intro::motion&&shot;
    if(tween){
     auto t=ms();
     for(float u=0;u<1;u=float((ms()-t)/150.)){surface.native(1-std::pow(1-u,3.f));events();}
    }
    surface.native();
   }else browser.act(op,n,shot);
   present();return group=='C'?model.signature():browser.status;
 }
 void test(){
   // Same deterministic seek order. Flush the LRU before each uncached seek.
   double cpu0=stats.cpu(),t=ms();int i=0;
   for(int frame:{345,119,281,42,515,99,222,458,13,496,187,225,379,298,91,564,402,276,528,113}){
     film.cache.clear();
     double s=ms();string status=run("seek",frame*2);metric("seek",ms()-s);
     ensure(status.starts_with("2,"+std::to_string(frame*2)+","),"wrong seek time");stats.sample((++i%6)==0);
   }
   double u=ms();
   // 6 seconds = 4.8 px at this zoom. The production rail ignores < 3 px.
   for(int k=0;k<40;k++){
     double s=ms();string status=run("slide",6);metric("drag",ms()-s);
     ensure(status.starts_with("2,"+std::to_string(232+6*k)+","),"wrong drag time "+status);
     if(k%5==0)stats.sample();
   }
   metric("hz",40000./(ms()-u));
   double cpu1=stats.cpu(),t1=ms();
   metric("cpu",cpu0<0||cpu1<cpu0?-1:(cpu1-cpu0)*100/std::max(1.,t1-t)/GetActiveProcessorCount(ALL_PROCESSOR_GROUPS));
   metric("wall",t1-t);stats.sample(true);
   run("seek",600);
   if(group=='C'){
     model.act("space");
     double start=ms(),last=start,gap=0,elapsed=0,position=model.pos;
     int ticks=0,video=0;
     while(elapsed<1700){
       int previous=model.pos/2;
       position+=model.rate*std::min(.14,(ms()-last)/1000.);
       last=ms();
       model.move(int(position));surface.native();present();ticks++;
       video+=previous!=model.pos/2;
       gap=std::max(gap,ms()-last);elapsed=ms()-start;
     }
     model.act("space");
     ensure(!model.playing&&model.pos>600,"native playback");
     metric("playHz",1000.*ticks/elapsed);metric("playVideo",1000.*video/elapsed);
     metric("gap",gap);metric("advance",position-600);
   }else run("motion",0);
   run("seek",600);
 }
 void inspect(){
   double previous=ms(),base=0,reveal=-1000;
   string panel=model.panel();
   while(!quitting){
    events();
    if(!model.toast.empty()&&ms()>=model.expiry){model.toast.clear();dirtyUI=true;}
    if(panel!=model.panel()){
      panel=model.panel();reveal=intro::motion&&panel!="-"?ms():-1000;
    }
    if(model.playing){
      double t=ms();base+=(t-previous)*model.rate/1000;
      if(base>=1){model.move(model.pos+(int)base);base-=int(base);dirtyUI=true;}
      if(model.pos==1199)model.playing=false;
    }
    previous=ms();
    double u=std::clamp((ms()-reveal)/170.,0.,1.);
    if(dirtyUI||u<1){surface.native(float(1-std::pow(1-u,3)));dirtyUI=u<1;}
    MsgWaitForMultipleObjects(0,nullptr,FALSE,model.playing||dirtyUI?5:70,QS_ALLINPUT);
   }
 }
 void suite(){
   std::ifstream actionsFile("actions.txt");
   string op,shot,expected;int n;
   while(actionsFile>>op>>n>>shot>>expected){
     if(op=="perf"){test();continue;}
     string status;
     if(op=="init")status=group=='C'?model.signature():browser.status;
     else status=run(op,n,shot!="-");
     actions++;
     record("check",op+"|"+expected+"|"+status);
     if(status!=expected){miss++;record("mismatch",op+" "+expected+" vs "+status);}
     if(shot!="-"){
       stats.sample(true);
       auto frame=group=='C'?surface.read():browser.screenshot();
       saveFrame(shot,std::move(frame));record("shot",shot);
     }
   }
   metric("actions",actions);metric("miss",miss);ensure(actions>=40,"empty suite");
   stats.save();film.stats();
 }
};
static void cleanup(){
 browser.close();intro::finish();
 if(host)DestroyWindow(host);
 film.cache.clear();if(film.dec){dec_close(film.dec);film.dec=nullptr;}
 surface=Surface{};processor=Processor{};adapter.Reset();ctx.Reset();gpu.Reset();wic.Reset();
 MFShutdown();RoUninitialize();
}
extern "C" int execute_lab(int mode,int hevc,int manual,const wchar_t* dir){
 group=(char)mode;dest=dir;inspectMode=manual!=0;
 logFile.open(dest/"events.tsv",std::ios::binary);
 try{
   SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
   tree=CreateJobObjectW(nullptr,nullptr);
   if(tree&&!AssignProcessToJobObject(tree,GetCurrentProcess())){CloseHandle(tree);tree=nullptr;}
   OK(RoInitialize(RO_INIT_SINGLETHREADED));OK(MFStartup(MF_VERSION));
   if(group=='P'){
     device();film.open(hevc!=0);for(int lane=0;lane<2;lane++)film.get(lane,29);
     film.stats();cleanup();return 0;
   }
   OK(CoCreateInstance(CLSID_WICImagingFactory,nullptr,CLSCTX_INPROC_SERVER,IID_PPV_ARGS(&wic)));
   WNDCLASSW c{};c.lpfnWndProc=proc;c.hInstance=GetModuleHandleW(nullptr);
   c.lpszClassName=L"LifeOS.RenderingLab";c.style=CS_DBLCLKS;
   c.hCursor=LoadCursorW(nullptr,MAKEINTRESOURCEW(32512));RegisterClassW(&c);
   epoch=ClockLab::now();
   host=CreateWindowExW(WS_EX_TOOLWINDOW|WS_EX_TOPMOST,c.lpszClassName,L"LifeOS · Render Lab",WS_POPUP,
       (GetSystemMetrics(SM_CXSCREEN)-W)/2,(GetSystemMetrics(SM_CYSCREEN)-H)/2,W,H,nullptr,nullptr,c.hInstance,nullptr);
   ensure(host,"create overlay");
   RECT r{};GetWindowRect(host,&r);
   intro::begin(host,r,GetTickCount64());intro::behind();
   device();film.open(hevc!=0);
   if(group!='A')surface.open();
   if(group=='C')surface.native();else browser.init();
   DwmFlush();metric("ready",ms());metric("first",intro::feedback);
   intro::enter();delay(320);
   Lab lab;lab.stats.sample(true);
   if(inspectMode)lab.inspect();else lab.suite();
   cleanup();metric("done",1);return 0;
 }catch(std::exception& e){
   record("error",e.what());
   fprintf(stderr,"Lab %c: %s\n",group,e.what());
   if(host){browser.close();intro::finish();ShowWindow(host,SW_HIDE);}
   return inspectMode&&quitting?0:2;
 }
}
