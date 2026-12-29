#pragma once
#include <windows.h>
#include <string>

namespace shortcuts {
// The low byte is a Windows VK, the next byte is the modifier mask.
constexpr DWORD defaults[2]={0x320,0x350};
// Mirror shortcutCodes/shortcutNames in the WebView. Keep Windows VK
// values all the way through persistence, including OEM and non-text keys.
inline const wchar_t* namedKey(UINT key){
    switch(key){
    case 0x03:return L"Break";    case 0x08:return L"Backspace";
    case 0x09:return L"Tab";    case 0x0C:return L"Clear";
    case 0x0D:return L"Enter";    case 0x13:return L"Pause";
    case 0x14:return L"CapsLock";    case 0x20:return L"Space";
    case 0x21:return L"PgUp";    case 0x22:return L"PgDn";
    case 0x23:return L"End";    case 0x24:return L"Home";
    case 0x25:return L"←";    case 0x26:return L"↑";
    case 0x27:return L"→";    case 0x28:return L"↓";
    case 0x2C:return L"PrtSc";    case 0x2D:return L"Insert";
    case 0x2E:return L"Delete";    case 0x5D:return L"Menu";
    case 0x6A:return L"Num *";    case 0x6B:return L"Num +";
    case 0x6C:return L"Num ,";    case 0x6D:return L"Num -";
    case 0x6E:return L"Num .";    case 0x6F:return L"Num /";
    case 0x90:return L"NumLock";    case 0x91:return L"ScrollLock";
    case 0xA6:return L"浏览后退";    case 0xA7:return L"浏览前进";
    case 0xA8:return L"刷新";    case 0xA9:return L"停止";
    case 0xAA:return L"搜索";    case 0xAB:return L"收藏夹";
    case 0xAC:return L"主页";    case 0xAD:return L"静音";
    case 0xAE:return L"音量 -";    case 0xAF:return L"音量 +";
    case 0xB0:return L"下一首";    case 0xB1:return L"上一首";
    case 0xB2:return L"停止播放";    case 0xB3:return L"播放/暂停";
    case 0xB4:return L"邮件";    case 0xB5:return L"媒体";
    case 0xB6:return L"应用 1";    case 0xB7:return L"应用 2";
    case 0xBA:return L";";    case 0xBB:return L"=";
    case 0xBC:return L",";    case 0xBD:return L"-";
    case 0xBE:return L".";    case 0xBF:return L"/";
    case 0xC0:return L"`";    case 0xDB:return L"[";
    case 0xDC:return L"\\";    case 0xDD:return L"]";
    case 0xDE:return L"'";    case 0xDF:return L"OEM 8";
    case 0xE2:return L"OEM 102";
    default:return nullptr;
    }
}
inline bool valid(DWORD v){
    const UINT mods=v>>8,key=v&255;
    if(mods>7||!(mods&(MOD_CONTROL|MOD_ALT)))return false;
    if((mods==MOD_ALT&&(key==VK_F4||key==VK_SPACE))||
       (mods==MOD_CONTROL&&(key=='K'||key=='F')))return false;
    if(key==VK_F12||(key==VK_DELETE&&(mods&3)==3))return false;
    return (key>='0'&&key<='9')||(key>='A'&&key<='Z')||
           (key>=VK_NUMPAD0&&key<=VK_NUMPAD9)||(key>=VK_F1&&key<=VK_F24)||
           namedKey(key)!=nullptr;
}
inline std::wstring label(DWORD v){
    std::wstring s;
    if((v>>8)&MOD_CONTROL)s+=L"Ctrl + ";
    if((v>>8)&MOD_ALT)s+=L"Alt + ";
    if((v>>8)&MOD_SHIFT)s+=L"Shift + ";
    UINT key=v&255;
    if(auto name=namedKey(key))return s+name;
    if(key>=VK_NUMPAD0&&key<=VK_NUMPAD9)return s+L"Num "+std::to_wstring(key-VK_NUMPAD0);
    if(key>=VK_F1&&key<=VK_F24)return s+L"F"+std::to_wstring(key-VK_F1+1);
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
