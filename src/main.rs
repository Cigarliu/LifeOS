#![cfg_attr(
    all(windows, feature = "desktop", not(test)),
    windows_subsystem = "windows"
)]
#[cfg(windows)]
mod capture;
#[cfg(windows)]
mod engine;
#[cfg(windows)]
mod host;
mod model;
#[cfg(windows)]
mod native;
#[cfg(windows)]
mod ocr;
#[cfg(windows)]
mod probe;
#[cfg(windows)]
mod qa;
#[cfg(windows)]
mod store;
#[cfg(all(windows, feature = "desktop"))]
mod ui;
#[cfg(all(windows, feature = "desktop"))]
fn main() {
    use windows::{
        core::{w, HSTRING},
        Win32::{
            Foundation::{GetLastError, ERROR_ALREADY_EXISTS},
            System::Threading::CreateMutexW,
            UI::WindowsAndMessaging::*,
        },
    };
    let args: Vec<_> = std::env::args_os().collect();
    if args.get(1).is_some_and(|v| v == "--self-test") {
        let r = engine::mta(qa::run);
        let ok = r.is_ok();
        let output = r.unwrap_or_else(|e| format!("FAIL {e}"));
        let wrote = args
            .get(2)
            .is_some_and(|p| std::fs::write(p, &output).is_ok());
        std::process::exit(if ok && wrote { 0 } else { 1 });
    }
    if probe::enabled() {
        let root = match engine::mta(probe::seed) {
            Ok(p) => p,
            Err(e) => {
                probe::write(&e);
                std::process::exit(1)
            }
        };
        let result = ui::run(Some(root.clone()));
        let _ = std::fs::remove_dir_all(root);
        if let Err(e) = result {
            probe::write(&e);
            std::process::exit(1);
        }
        return;
    }
    let warn = |s: &str| unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(s),
            w!("LifeOS"),
            MB_OK | MB_ICONINFORMATION,
        );
    };
    let Ok(_instance) = (unsafe { CreateMutexW(None, false, w!("Local\\LifeOS.Memory.1")) }) else {
        warn("无法创建会话锁。");
        return;
    };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        warn("LifeOS 正在运行，请从托盘打开，或按 Ctrl + Alt + Space。");
        return;
    }
    if let Err(e) = ui::run(None) {
        warn(&e);
    }
}
#[cfg(not(all(windows, feature = "desktop")))]
fn main() {
    println!("LifeOS requires Windows with the desktop feature.")
}
