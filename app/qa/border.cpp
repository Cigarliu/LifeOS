#include <initializer_list>
// Linked by cargo test only. Exercise the actual production session loop.
#include "../../tools/bench/native/border.h"
struct ProbeStream {
    struct Session {
        bool required=true, reject=false, fail=false, read_error=false;
        int writes=0, reads=0;
        void IsBorderRequired(bool v) {
            ++writes;
            if(fail)throw 1;
            if(!reject) required=v;
        }
        bool IsBorderRequired(){
            ++reads;
            if(read_error) throw 2;
            return required;
        }
    } session;
};
extern "C" int check_session_policy() {
    for (int count : {1,2}) for(int run=0;run<6;run++){
        ProbeStream streams[2]{};
        bool allow=run!=0;
        auto& last=streams[count-1].session;
        last.reject=run==2;
        last.fail=run==3;
        last.read_error=run==4;
        int states[2]{},starts=0;
        bool order=true;
        lifeos::start_sessions(streams,count,allow,states,[&](int i){
            if(i!=starts++)order=false;
            for(int j=0;j<count;++j)if(streams[j].session.writes!=int(allow))order=false;
        });
        if (!order || starts!=count) return 1;
        for(int i=0;i<count;i++){
            bool error=(run==3||run==4)&&i==count-1;
            int expected=error?-1:(!allow||(run==2&&i==count-1))?1:2;
            if(states[i]!=expected)return 2;
            if(streams[i].session.writes!=int(allow))return 3;
        }
        if(count==1&&(states[1]||streams[1].session.writes||streams[1].session.reads))return 4;
    }
    return 0;
}

#ifdef _WIN32
#include "../native/settings.h"
extern "C" int test_startup_entry(){
    auto key=L"Software\\LifeOS-QA-"+std::to_wstring(GetCurrentProcessId());
    const wchar_t* exe=L"C:\\test dir\\应用\\LifeOS.exe";
    HKEY h=nullptr;DWORD disposition=0;
    if(RegCreateKeyExW(HKEY_CURRENT_USER,key.c_str(),0,nullptr,REG_OPTION_VOLATILE,KEY_ALL_ACCESS,nullptr,&h,&disposition)!=ERROR_SUCCESS)return 1;
    RegCloseKey(h);
    if(disposition!=REG_CREATED_NEW_KEY)return 2;
    auto entry=[&](int op,const wchar_t* file){return lifeos::login_entry(HKEY_CURRENT_USER,key.c_str(),file,op);};
    bool ok=entry(-1,exe)==0 && entry(1,exe)==1 && entry(-1,exe)==1 &&
        entry(-1,L"D:\\LifeOS.exe")==4 && entry(1,std::wstring(300,L'x').c_str())==-2 &&
        entry(0,exe)==0 && entry(-1,exe)==0;
    RegDeleteKeyW(HKEY_CURRENT_USER,key.c_str());return ok?0:3;
}
#endif
