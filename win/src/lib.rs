#![cfg(windows)]
#[cfg(feature = "acceptance")]
pub mod background;
pub mod bridge;
#[cfg(feature = "bench")]
pub mod capture;
pub mod consent;
pub mod convert;
#[cfg(feature = "acceptance")]
pub mod coverage;
pub mod decode;
pub mod desktop;
pub mod duplication;
pub mod encode;
pub mod foreground;
pub mod intro;
#[cfg(all(feature = "acceptance", feature = "playback"))]
pub mod measure;
#[cfg(feature = "playback")]
pub mod nv12;
pub mod platform;
#[cfg(feature = "playback")]
pub mod playback;
pub mod protection;
#[cfg(feature = "bench")]
pub mod roi;
#[cfg(feature = "bench")]
pub mod scene;
pub mod settings;
pub mod shortcuts;
pub mod telemetry;
pub mod trace;
pub mod tray_menu;
pub mod vision;

pub const APP_ICON: windows::core::PCWSTR = windows::core::PCWSTR(101u16 as _);

// LoadIconW returns a shared icon. Window classes keep it for their lifetime.
pub fn class_icon() -> windows::Win32::UI::WindowsAndMessaging::HICON {
    use windows::Win32::{
        System::LibraryLoader::GetModuleHandleW, UI::WindowsAndMessaging::LoadIconW,
    };
    unsafe {
        GetModuleHandleW(None)
            .and_then(|module| LoadIconW(Some(module.into()), APP_ICON))
            .unwrap_or_default()
    }
}
