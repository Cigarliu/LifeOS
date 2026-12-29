#pragma once
#include <windows.h>
#include <string>

namespace shortcuts {
// The low byte is a Windows VK, the next byte is the modifier mask.
constexpr DWORD defaults[2]={0x320,0x350};
inline bool valid(DWORD v){
    const UINT mods=v>>8,key=v&255;
    if(mods>7||!(mods&(MOD_CONTROL|MOD_ALT)))return false;
    if((mods==MOD_ALT&&(key==VK_F4||key==VK_SPACE))||
       (mods==MOD_CONTROL&&(key=='K'||key=='F')))return false;
    return key==VK_SPACE||(key>='0'&&key<='9')||(key>='A'&&key<='Z')||
           (key>=VK_F1&&key<=VK_F11);
}
inline std::wstring label(DWORD v){
    std::wstring s;
    if((v>>8)&MOD_CONTROL)s+=L"Ctrl + ";
    if((v>>8)&MOD_ALT)s+=L"Alt + ";
    if((v>>8)&MOD_SHIFT)s+=L"Shift + ";
    UINT key=v&255;
    if(key==VK_SPACE)return s+L"Space";
    if(key>=VK_F1)return s+L"F"+std::to_wstring(key-VK_F1+1);
    return s+wchar_t(key);
}

// Timestamp messages at the original key press. Never let a delayed double
// press toggle a window after its first frame arrives, or reopen a closed one.
struct Gate {
    ULONGLONG after[2]{};
    bool opening=false;
    unsigned ignored=0;
    void hold(unsigned action,ULONGLONG now){after[action]=now+350;}
    void start(){opening=true;}
    void settle(ULONGLONG now){opening=false;hold(0,now);}
    bool accept(unsigned action,ULONGLONG now,DWORD stamp){
        const DWORD age=DWORD(now)-stamp;
        if(action>1||(!action&&opening)||age>1000||age>now||now-age<after[action]){
            ++ignored;return false;
        }
        hold(action,now);return true;
    }
};
enum Result {OK=0,INVALID=1,DUPLICATE=2,OCCUPIED=3,STORE_FAILED=4};
struct Bindings {
    HWND owner{};
    HKEY root{};
    DWORD key[2]={defaults[0],defaults[1]};
    int id[2]{};
    static const wchar_t* name(int i){return i?L"PauseKey":L"RewindKey";}
    int reserve(DWORD value){
        int n=1;
        while(n==id[0]||n==id[1])++n;
        return RegisterHotKey(owner,n,(value>>8)|MOD_NOREPEAT,value&255)?n:0;
    }
    void init(HWND w,HKEY reg){
        owner=w;root=reg;
        for(int i=0;i<2;++i){
            DWORD value=0,n=sizeof(value);
            key[i]=root&&RegGetValueW(root,nullptr,name(i),RRF_RT_REG_DWORD,nullptr,&value,&n)==ERROR_SUCCESS
                   &&valid(value)?value:defaults[i];
        }
        if(key[0]==key[1]){key[0]=defaults[0];key[1]=defaults[1];}
        for(int i=0;i<2;++i)id[i]=reserve(key[i]);
    }
    void stop(){
        for(int& n:id){if(n)UnregisterHotKey(owner,n);n=0;}
    }
    Result change(int i,DWORD value,bool temporary=false){
        if(i<0||i>1||!valid(value))return INVALID;
        if(value==key[1-i])return DUPLICATE;
        if(id[i]&&value==key[i])return OK;
        // Acquire first, persist second, release the old registration last.
        int next=reserve(value);
        if(!next)return OCCUPIED;
        if(!temporary&&(!root||RegSetValueExW(root,name(i),0,REG_DWORD,
                    reinterpret_cast<const BYTE*>(&value),sizeof(value))!=ERROR_SUCCESS)){
            UnregisterHotKey(owner,next);return STORE_FAILED;
        }
        if(id[i])UnregisterHotKey(owner,id[i]);
        id[i]=next;key[i]=value;
        return OK;
    }
    int lookup(WPARAM n,LPARAM data)const{
        DWORD value=((LOWORD(data)&7u)<<8)|HIWORD(data);
        for(int i=0;i<2;++i)if(id[i]&&n==WPARAM(id[i])&&value==key[i])return i;
        return -1;
    }
    std::wstring text(int i)const{return id[i]?label(key[i]):L"未注册";}
};
}
