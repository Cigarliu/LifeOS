#pragma once
#include <windows.h>
#include <string>
extern "C" {
extern const DWORD shortcut_defaults[2];
bool shortcut_valid(DWORD);
void shortcut_label(DWORD,wchar_t*,size_t);
}

// ABI declarations for win/src/shortcuts.rs.
namespace shortcuts {
inline constexpr auto& defaults=shortcut_defaults;
inline bool valid(DWORD value){return shortcut_valid(value);}
inline std::wstring label(DWORD value){
    wchar_t text[128]{};
    shortcut_label(value,text,128);
    return text;
}
struct Gate {
    ULONGLONG after[2]{};
    bool opening{};
    unsigned ignored{};
};
struct Bindings {
    HWND owner{};
    HKEY root{};
    DWORD key[2]{defaults[0],defaults[1]};
    int id[2]{};
};
}
extern "C" {
void gate_hold(shortcuts::Gate*,unsigned,ULONGLONG);
void gate_start(shortcuts::Gate*);
void gate_settle(shortcuts::Gate*,ULONGLONG);
bool gate_accept(shortcuts::Gate*,unsigned,ULONGLONG,DWORD);
void bindings_init(shortcuts::Bindings*,HWND,HKEY);
void bindings_stop(shortcuts::Bindings*);
int bindings_change(shortcuts::Bindings*,int,DWORD,bool);
int bindings_lookup(const shortcuts::Bindings*,WPARAM,LPARAM);
void bindings_text(const shortcuts::Bindings*,unsigned,wchar_t*,size_t);
}
