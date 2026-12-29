#pragma once
#include <windows.h>

// ABI declarations for win/src/tray_menu.rs.
extern "C" {
int tray_show(HWND,bool,bool,const wchar_t*,const wchar_t*,const wchar_t*);
bool tray_measure(MEASUREITEMSTRUCT*);
bool tray_draw(const DRAWITEMSTRUCT*);
}
