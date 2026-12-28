#pragma once
#include <windows.h>
#include <string>
namespace lifeos {
// 0 off, 1 registered for this file, 4 points to a previous portable location.
// Only change LifeOS's own entry. The OS's StartupApproved policy is untouched.
inline int login_entry(HKEY root,const wchar_t* key,const wchar_t* file,int op) {
    constexpr auto name=L"LifeOS.Rewind";
    const std::wstring command=std::wstring(L"\"")+file+L"\"";
    if(op==1){
        if(command.size()>260)return -2;
        if(RegSetKeyValueW(root,key,name,REG_SZ,command.c_str(),DWORD((command.size()+1)*sizeof(wchar_t)))!=ERROR_SUCCESS)return -1;
    }else if(op==0){
        auto status=RegDeleteKeyValueW(root,key,name);
        if(status!=ERROR_SUCCESS&&status!=ERROR_FILE_NOT_FOUND)return -1;
    }
    wchar_t saved[512]{};DWORD n=sizeof(saved);
    auto status=RegGetValueW(root,key,name,RRF_RT_REG_SZ,nullptr,saved,&n);
    if(status==ERROR_FILE_NOT_FOUND||status==ERROR_PATH_NOT_FOUND)return 0;
    if(status!=ERROR_SUCCESS)return -1;
    return _wcsicmp(saved,command.c_str())==0?1:4;
}
}
