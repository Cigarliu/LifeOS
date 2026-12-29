#include <windows.h>
#include <wrl.h>
#include <dwmapi.h>
#include <d3d11.h>
#include <dxgi1_4.h>
#include <dcomp.h>
#include <initguid.h>
#include <d2d1_1.h>
#include <d2d1effects.h>
#include <dwrite.h>
#include <wincodec.h>
#include <mfapi.h>
#include <pdh.h>
#include <pdhmsg.h>
#include <psapi.h>
#include <bcrypt.h>
#include <roapi.h>
#include <windowsx.h>
#include <algorithm>
#include <chrono>
#include <cmath>
#include <filesystem>
#include <fstream>
#include <string>
#include <sstream>
#include <vector>
#include <memory>
#include <map>
#include <deque>
#include <functional>
#include <stdexcept>
#include <cstdio>
#include <shlwapi.h>
#include "WebView2.h"
#include "intro.h"
#include "shortcuts.h"
#undef DrawText
using Microsoft::WRL::ComPtr;
using Microsoft::WRL::Callback;
using std::string;
using std::wstring;
using std::vector;
using Bytes=vector<BYTE>;
namespace fs=std::filesystem;
using ClockLab=std::chrono::steady_clock;
static auto epoch=ClockLab::now();
static double ms(){return std::chrono::duration<double,std::milli>(ClockLab::now()-epoch).count();}
static void ensure(bool ok,string what){if(!ok)throw std::runtime_error(what);}
static void checkHr(HRESULT hr,const char* call,int line){
 if(FAILED(hr)){char msg[420];sprintf_s(msg,"L%d %s 0x%08lx",line,call,(unsigned long)hr);throw std::runtime_error(msg);}
}
#define OK(x) checkHr((x),#x,__LINE__)
static wstring wide(const string& s){
 int n=MultiByteToWideChar(CP_UTF8,0,s.data(),(int)s.size(),nullptr,0);
 wstring w(n,0);MultiByteToWideChar(CP_UTF8,0,s.data(),(int)s.size(),w.data(),n);return w;
}
static string utf(const wstring& s){
 int n=WideCharToMultiByte(CP_UTF8,0,s.data(),(int)s.size(),0,0,0,0);
 string b(n,0);WideCharToMultiByte(CP_UTF8,0,s.data(),(int)s.size(),b.data(),n,0,0);return b;
}
static string file(const fs::path& name){
 std::ifstream f(name,std::ios::binary);ensure(bool(f),"missing "+name.string());
 return {std::istreambuf_iterator<char>(f),{}};
}
static constexpr int W=1440,H=900,IW=1920,IH=1080;
static constexpr size_t pixels=size_t(W)*H;
static fs::path dest;
static char group;
static HWND host;
static string errorMsg;
static bool quitting=false,inspectMode=false;
static std::ofstream logFile;
static void record(const string& tag,const string& val){
 logFile<<tag<<"\t"<<val<<"\n"<<std::flush;
}
template<class T> static void metric(string k,T v){record(k,std::to_string(v));}
static void events(){
 MSG msg{};
 while(PeekMessageW(&msg,nullptr,0,0,PM_REMOVE)){
  if(msg.message==WM_QUIT)quitting=true;
  TranslateMessage(&msg);DispatchMessageW(&msg);
 }
 ensure(errorMsg.empty(),errorMsg);
 ensure(!quitting,"cancelled");
}
template<class F> static void until(F done,double limit,const string& what){
 double start=ms();
 while(!done()){
  events();ensure(ms()-start<limit,what+" timeout");
  if(!done())MsgWaitForMultipleObjects(0,nullptr,FALSE,4,QS_ALLINPUT);
 }
}
static void delay(double duration){
 double t=ms();until([&]{return ms()-t>=duration;},duration+1500,"wait");
}
#include "media.h"
#include "canvas.h"
#include "web.h"
#include "bench.h"
