#include <windows.h>
#include <shobjidl.h>
#include <wrl.h>
#include <string>
#include <winrt/Windows.Foundation.h>
#include <winrt/Windows.ApplicationModel.h>
#include "settings.h"
extern "C" int has_identity() noexcept;

// Called only by the engine worker when the settings surface asks. No registry
// access or StartupTask polling on the capture path.
extern "C" int startup_setting(int op) noexcept {
    try{
        if(has_identity()){
            using namespace winrt::Windows::ApplicationModel;
            winrt::init_apartment(winrt::apartment_type::multi_threaded);
            struct Apartment { ~Apartment(){winrt::uninit_apartment();} } guard;
            auto task=StartupTask::GetAsync(L"LifeOSRewind").get();
            auto state=task.State();
            if(op==1 && state==StartupTaskState::Disabled)state=task.RequestEnableAsync().get();
            if(op==0 && state==StartupTaskState::Enabled){task.Disable();state=task.State();}
            if(state==StartupTaskState::DisabledByPolicy || state==StartupTaskState::DisabledByUser)return 2;
            if(state==StartupTaskState::EnabledByPolicy)return 3;
            return state==StartupTaskState::Enabled?1:0;
        }
        wchar_t file[512]{};
        DWORD len=GetModuleFileNameW(nullptr,file,512);
        if(!len||len>=512)return -1;
        return lifeos::login_entry(HKEY_CURRENT_USER,L"Software\\Microsoft\\Windows\\CurrentVersion\\Run",file,op);
    }catch(...){return -1;}
}

bool choose_history(HWND owner,void(*selected)(const wchar_t*,size_t)) {
    using Microsoft::WRL::ComPtr;
    ComPtr<IFileOpenDialog> picker;
    DWORD options=0;
    if(FAILED(CoCreateInstance(CLSID_FileOpenDialog,nullptr,CLSCTX_INPROC_SERVER,IID_PPV_ARGS(&picker)))||
       FAILED(picker->GetOptions(&options))||
       FAILED(picker->SetOptions(options|FOS_PICKFOLDERS|FOS_FORCEFILESYSTEM|FOS_PATHMUSTEXIST|FOS_DONTADDTORECENT))){
        return false;
    }
    picker->SetTitle(L"选择本地个人目录 · 迁移 LifeOS 历史");
    picker->SetOkButtonLabel(L"选择此目录");
    const HRESULT result=picker->Show(owner);
    if(FAILED(result))return result==HRESULT_FROM_WIN32(ERROR_CANCELLED);
    ComPtr<IShellItem> item;
    PWSTR raw=nullptr;
    if(FAILED(picker->GetResult(&item)) || FAILED(item->GetDisplayName(SIGDN_FILESYSPATH,&raw)))return false;
    std::wstring path(raw);CoTaskMemFree(raw);
    selected(path.c_str(),path.size());
    return true;
}
