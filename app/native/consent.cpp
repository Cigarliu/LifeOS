// This module only negotiates the documented WGC capability. It never changes
// machine settings or calls the session setter itself.
#include <windows.h>
#include <appmodel.h>
#include <winrt/Windows.Foundation.h>
#include <winrt/Windows.Foundation.Metadata.h>
#include <winrt/Windows.Graphics.Capture.h>
#include <winrt/Windows.Security.Authorization.AppCapabilityAccess.h>

namespace f = winrt::Windows::Foundation;
namespace wgc = winrt::Windows::Graphics::Capture;
namespace privacy = winrt::Windows::Security::Authorization::AppCapabilityAccess;
using Complete = void(*)(unsigned,int);

extern "C" int has_identity() noexcept {
    UINT32 n=0;
    return GetCurrentPackageFullName(&n,nullptr)==ERROR_INSUFFICIENT_BUFFER;
}

// Run on the Win32 STA. Use a single async operation for the process, never a
// request per monitor. A positive result is the only grant accepted by Rust.
extern "C" void border_dialog(unsigned request, bool ask, Complete complete) noexcept {
    if(ask){
        const int choice=MessageBoxW(nullptr,
            L"是否向 Windows 申请无黄边采集？\n\n"
            L"LifeOS 将记录本机所有活动屏幕，保存于本地。允许后，主屏和副屏都将请求关闭系统采集边框。"
            L"托盘图标和暂停快捷键 Ctrl + Alt + P 会保留。\n\n"
            L"选择“否”会保留系统黄边并继续记录。可在硬件诊断中更改。",
            L"LifeOS · 屏幕采集提示",MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2|MB_SETFOREGROUND|MB_TOPMOST);
        if(choice!=IDYES){complete(request,-1);return;}
    }
    try{
        using f::Metadata::ApiInformation;
        if(!ApiInformation::IsPropertyPresent(L"Windows.Graphics.Capture.GraphicsCaptureSession",L"IsBorderRequired")||
           !ApiInformation::IsMethodPresent(L"Windows.Graphics.Capture.GraphicsCaptureAccess",L"RequestAccessAsync")){
            complete(request,-2);return;
        }
        auto grant=wgc::GraphicsCaptureAccess::RequestAccessAsync(wgc::GraphicsCaptureAccessKind::Borderless);
        grant.Completed([complete,request](auto const& op,f::AsyncStatus status) noexcept {
            try{
                if(status==f::AsyncStatus::Completed){
                    complete(request,static_cast<int>(op.GetResults()));
                }else {
                    auto hr=op.ErrorCode();
                    complete(request,FAILED(hr)?int(hr):int(E_ABORT));
                }
            }catch(...){complete(request,static_cast<int>(winrt::to_hresult()));}
        });
    }catch(...){complete(request,static_cast<int>(winrt::to_hresult()));}
}

// A check never prompts. For an identity package revalidate when recreating a
// session after a pause, monitor change, or lock. The OS also enforces revocation.
extern "C" int check_border_access() noexcept {
    try{
        return static_cast<int>(privacy::AppCapability::Create(L"graphicsCaptureWithoutBorder").CheckAccess());
    }catch(...){return static_cast<int>(winrt::to_hresult());}
}
