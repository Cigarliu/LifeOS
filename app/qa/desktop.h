#pragma once
// Called only in acceptance builds and only with the in-memory AVC archive.
// These readbacks are from the application's own composition surface.
static void snap(const string& name,bool reference=false){
    ensure(testDir==L"bridge","no capture of real history");
    surface.native();
    auto pixels=surface.read();
    const char* where=reference?"target/parity":"target/evidence";
    fs::create_directories(where);
    auto path=fs::path(where)/(name+".png");
    ComPtr<IWICImagingFactory> f;
    ComPtr<IWICStream> file;
    ComPtr<IWICBitmapEncoder> enc;
    ComPtr<IWICBitmapFrameEncode> frame;
    WICPixelFormatGUID fmt=GUID_WICPixelFormat32bppBGRA;
    OK(CoCreateInstance(CLSID_WICImagingFactory,nullptr,CLSCTX_INPROC_SERVER,IID_PPV_ARGS(&f)));
    OK(f->CreateStream(&file));OK(file->InitializeFromFilename(path.c_str(),GENERIC_WRITE));
    OK(f->CreateEncoder(GUID_ContainerFormatPng,nullptr,&enc));
    OK(enc->Initialize(file.Get(),WICBitmapEncoderNoCache));
    OK(enc->CreateNewFrame(&frame,nullptr));OK(frame->Initialize(nullptr));
    UINT w=surface.width,h=surface.height;
    OK(frame->SetSize(w,h));OK(frame->SetPixelFormat(&fmt));OK(frame->WritePixels(h,w*4,w*h*4,pixels.data()));
    OK(frame->Commit());OK(enc->Commit());
    fprintf(stderr,"Snapshot %s %ux%u\n",name.c_str(),w,h);
}
#include "parity.h"
static void qaStep(){
    static int index=0;
    static int last=-1;
    if(index!=last){last=index;fprintf(stderr,"UI exercise step %d\n",index);}
    if(!entered||intro::cover||!complete()||thumbId||dirty)return;
    if(testDir==L"welcome"){
        if(index++)return;
        send("{\"cmd\":\"ready\"}");send("{\"cmd\":\"backend\",\"path\":3}");
        char mode[64]{};GetEnvironmentVariableA("LIFEOS_TEST_WELCOME",mode,64);
        string s=mode;
        if(s=="dda"||s=="wgc"){
            model.act(s=="dda"?"mode3":"mode2");model.act("start");model.act("start");
        }else if(s=="escape")SendMessageW(host,WM_KEYDOWN,VK_ESCAPE,0);
        else if(s=="close")model.act("closeView");
        else{model.act("mode2");model.act("cancel");}
        return;
    }
    if(testDir!=L"bridge")return;
    auto act=[](string op,int64_t n=0){model.act(op,n);repaint();};
    auto resize=[](int w,int h){
        SetWindowPos(host,nullptr,0,0,w,h,SWP_NOACTIVATE|SWP_NOZORDER);
        ensure(surface.width==w&&surface.height==h,"resize failed");
        auto p=surface.point(w/2,h/2);
        ensure(std::abs(p.x-720)<1.1&&std::abs(p.y-450)<1.1,"pointer transform");
    };
    switch(index){
    case 0:
        ensure(intro::painted&&gate.ignored>=64,"entry burst");
        exerciseControls();
        parity();
        ensure(displays[0].front&&model.lane==0,"first AVC decode: "+utf(model.frameError[0]));
        snap("single");act("tab");break;
    case 1:
        ensure(displays[1].front&&model.lane==1,"second AVC track");
        snap("secondary");act("tab");break;
    case 2:
        ensure(displays[0].front&&displays[1].front&&model.lane==2,"synchronized tracks");
        snap("dual");
        resize(1920,1080);snap("wide");resize(1080,1920);snap("portrait");resize(W,H);
        act("fav");break;
    case 3:
        if(!model.starred())return;
        snap("star");act("out");snap("zoom");
        // A burst of obsolete requests must settle on the first keyframe.
        for(int j=0;j<24;j++){act(j%2?"oldest":"latest");scheduleFrames();}
        break;
    case 4:
        ensure(displays[0].frontAt==model.first&&displays[1].frontAt==model.first,"stale pair");
        snap("drag");act("view",0);act("dbl");snap("enlarged");act("esc");
        act("when");snap("calendar");act("t1");snap("jump");act("esc");
        act("more");snap("menu");act("keys");snap("keys");act("esc");
        act("screens");snap("screens");act("esc");
        act("diag");snap("diag");act("esc");act("privacy");snap("privacy");act("esc");
        act("prefs");snap("settings");act("backend");snap("picker");act("select",0);
        break;
    case 5:
        if(model.backend!=3)return;
        model.toast.clear();act("hot0");snap("hotkey");
        model.bindKey(0x378);ensure(model.keys[0]==0x378,"rebind");
        act("hot1");model.bindKey(0x378);ensure(model.toast=="duplicate","binding conflict");
        snap("conflict");act("resetKey0");ensure(model.keys[0]==0x320,"restore");
        model.toast.clear();act("gib");snap("gib");act("esc");
        act("days");snap("days");act("select",1);snap("warning");act("esc");
        act("search");break;
    case 6:
        if(model.searching||model.results.empty())return;
        snap("search");act("app/0");break;
    case 7:
        if(model.searching||model.results.empty())return;
        snap("filter");act("appSelect");snap("code");act("appSelect");act("all");
        model.query=L"needle";model.caret=6;model.find(true);repaint();break;
    case 8:
        if(model.searching)return;
        ensure(model.results.size()==1&&model.results[0].text.find(L"needle")!=wstring::npos,"real OCR index query");
        snap("typed");act("hit0");break;
    case 9:{
        ensure(model.lane==0&&displays[0].frontAt==model.first+2000,"result seek");
        snap("result");
        auto original=model;model.sheet="text";model.ocrText=L"needle";snap("text");
        model.sheet="welcome";snap("welcome");model.act("mode2");snap("compatible");
        model=original;model.pos=model.last+5000;snap("gap");model=std::move(original);
        act("pause");break;}
    case 10:
        if(!model.paused)return;
        act("privacy");act("eraseAll");ensure(model.sheet=="confirm","erase confirmation");
        act("confirm");break;
    case 11:
        if(!model.timelineReady||model.haveFrames())return;
        ensure(!displays[0].front&&!displays[1].front&&playback::stats().bytes==0,"cache after erase");
        PostQuitMessage(0);break;
    }
    ++index;
}
