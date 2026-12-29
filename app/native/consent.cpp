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
extern "C" void border_dialog(unsigned request, Complete complete) noexcept {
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
