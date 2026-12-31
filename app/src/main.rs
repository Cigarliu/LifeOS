#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]
#![cfg_attr(not(windows), allow(dead_code))]
#[cfg(any(test, all(windows, feature = "acceptance")))]
mod activity_check;
#[cfg(any(windows, test))]
mod archive;
#[cfg(any(windows, test))]
mod ask;
#[cfg(any(windows, test))]
mod border;
#[cfg(any(windows, test))]
mod budget;
#[cfg(any(windows, test))]
mod calendar_native;
#[cfg(any(windows, test))]
mod capture;
#[cfg(any(windows, test))]
mod chat_store;
#[cfg(any(windows, test))]
mod continuity;
#[cfg(test)]
mod continuity_tests;
#[cfg(all(windows, feature = "acceptance"))]
mod coverage;
#[cfg(any(windows, test))]
mod db;
#[cfg(any(windows, test))]
use lifeos_core::health;
#[cfg(any(windows, test))]
mod events;
#[cfg(any(test, feature = "acceptance"))]
mod fixtures;
#[cfg(any(windows, test))]
mod indexing;
mod inference;
#[cfg(windows)]
mod lab;
#[cfg(any(windows, test))]
mod mcp;
#[cfg(any(windows, test))]
mod model_config;
#[cfg(windows)]
mod native;
#[cfg(any(windows, test))]
mod notice;
mod ocr;
#[cfg(any(windows, test))]
mod platform;
#[cfg(any(windows, test))]
mod privacy;
#[cfg(any(windows, test))]
mod protocol;
#[cfg(windows)]
mod resident;
#[cfg(any(test, windows))]
mod rich_text;
#[cfg(any(windows, test))]
use archive::storage;
#[cfg(windows)]
mod ui;
#[cfg(any(windows, test))]
mod updater;
#[cfg(windows)]
mod vision;
#[cfg(any(windows, test))]
mod watch;
#[cfg(windows)]
use resident::{cancelled, now};
fn main() {
    let mut args = std::env::args_os().skip(1);
    let mode = args.next();
    #[cfg(windows)]
    if mode.as_deref() == Some(std::ffi::OsStr::new("--mcp")) {
        std::process::exit(mcp::bridge(args));
    }
    #[cfg(windows)]
    if mode.as_deref() == Some(std::ffi::OsStr::new("--recover-archive")) {
        let dir = args.next();
        if args.next().is_some() {
            std::process::exit(2)
        }
        std::process::exit(restore_history(dir.map(Into::into)))
    }
    if mode.as_deref() == Some(std::ffi::OsStr::new("--verify-ocr")) {
        let sample = args.next().and_then(|p| {
            let mut gray = vec![0u8; 512 * 384];
            std::io::Read::read_exact(&mut std::fs::File::open(p).ok()?, &mut gray).ok()?;
            Some(gray)
        });
        let expected = args.next().and_then(|s| s.into_string().ok());
        let ok = sample
            .zip(expected)
            .is_some_and(|(gray, term)| ocr::verify(&gray, &term).is_ok());
        std::process::exit(if ok { 0 } else { 2 });
    }
    #[cfg(all(windows, feature = "acceptance"))]
    if matches!(
        mode.as_ref().and_then(|m| m.to_str()),
        Some("--agent-check" | "--agent-eval")
    ) {
        let Some(local) = std::env::var_os("LOCALAPPDATA") else {
            std::process::exit(2)
        };
        let root = std::path::PathBuf::from(local)
            .join("LifeOS")
            .join("Rewind");
        let result = if mode.as_deref() == Some(std::ffi::OsStr::new("--agent-eval")) {
            ask::field::evaluate(&root)
        } else {
            ask::field::check(&root)
        };
        std::process::exit(if result.is_ok() { 0 } else { 2 });
    } else if mode.as_deref() == Some(std::ffi::OsStr::new("--watch-check")) {
        std::process::exit(watch::report::run());
    } else if mode.as_deref() == Some(std::ffi::OsStr::new("--activity-check")) {
        std::process::exit(activity_check::run());
    } else if mode.as_deref() == Some(std::ffi::OsStr::new("--measure")) {
        std::process::exit(resident::measure(false));
    } else if mode.as_deref() == Some(std::ffi::OsStr::new("--background")) {
        use lifeos_win::background::benchmark_background;
        std::process::exit(unsafe { benchmark_background() });
    } else if mode.as_deref() == Some(std::ffi::OsStr::new("--office")) {
        use lifeos_win::background::benchmark_office;
        std::process::exit(unsafe { benchmark_office() });
    } else if mode.as_deref() == Some(std::ffi::OsStr::new("--background-test")) {
        use lifeos_win::background::benchmark_background_test;
        std::process::exit(benchmark_background_test());
    } else if mode.as_deref() == Some(std::ffi::OsStr::new("--stress")) {
        std::process::exit(resident::measure(true));
    } else if mode.as_deref() == Some(std::ffi::OsStr::new("--coverage")) {
        std::process::exit(coverage::run(false));
    } else if mode.as_deref() == Some(std::ffi::OsStr::new("--quick-coverage")) {
        std::process::exit(coverage::run(true));
    } else if mode.as_deref() == Some(std::ffi::OsStr::new("--hevc-check")) {
        std::process::exit(capture::hevc_check());
    } else if mode.as_deref() == Some(std::ffi::OsStr::new("--hevc-child")) {
        std::process::exit(capture::hevc_child());
    } else {
        std::process::exit(2);
    }
    #[cfg(all(windows, not(feature = "acceptance")))]
    std::process::exit(resident::run());
    #[cfg(not(windows))]
    eprintln!("LifeOS requires Windows 11 24H2")
}

#[cfg(windows)]
fn restore_history(given: Option<std::path::PathBuf>) -> i32 {
    use std::{os::windows::ffi::OsStringExt, path::PathBuf};
    use windows::{
        core::{w, HSTRING},
        Win32::UI::WindowsAndMessaging::*,
    };
    let dialog = |body: &str, flags| unsafe {
        MessageBoxW(None, &HSTRING::from(body), w!("LifeOS · 恢复备份"), flags)
    };
    let warn = |body: &str, code| {
        dialog(body, MB_OK | MB_ICONWARNING);
        code
    };
    if unsafe { ui::shell::measurement_guard() } != 1 {
        return warn("请先从托盘退出 LifeOS，再恢复备份。", 4);
    }
    let Some(local) = std::env::var_os("LOCALAPPDATA") else {
        return 2;
    };
    let root = PathBuf::from(local).join("LifeOS/Rewind");
    if !root.is_dir() {
        return warn(
            "找不到本机数据目录。请使用备份时的 Windows 账户，先运行一次 LifeOS 后从托盘退出。",
            3,
        );
    }
    let safety="将暂停录制，保留并暂停规则，清除所打开库的判断服务配置和密钥，并重置聊天模型发送与记忆授权。请核对保留期限，恢复录制或应用新的保留设置会按规则清理过期数据。";
    if let Ok(Some(previous)) = storage::previous_location(&root) {
        let body=format!("要切回上次恢复前的历史库吗？\n{}\n\n选择“是”切回原库并保留当前副本。{safety}\n选择“否”可另选一份备份。只有最近一次切回入口会保留，如需回到原库，请先切回再恢复其他备份。",previous.display());
        match dialog(&body, MB_YESNOCANCEL | MB_ICONQUESTION | MB_DEFBUTTON3) {
            IDYES => {
                if storage::return_to_previous(&root, &previous).is_err() {
                    return warn("未切换。请确认原库完整且磁盘已连接。", 7);
                }
                dialog(
                    &format!(
                        "已切回原库。\n{}\n请重新打开 LifeOS 核对记录。",
                        previous.display()
                    ),
                    MB_OK | MB_ICONINFORMATION,
                );
                return 0;
            }
            IDNO => (),
            _ => return 6,
        }
    }
    let dir = if let Some(p) = given {
        p
    } else {
        match lifeos_win::settings::restore_folder() {
            Ok(Some(path)) => PathBuf::from(std::ffi::OsString::from_wide(&path)),
            Ok(None) => return 6,
            Err(_) => return warn("无法打开备份目录选择器。", 7),
        }
    };
    if !dir.join("LifeOS.snapshot").is_file() || !dir.join("history.db").is_file() {
        return warn("请选取同时包含 LifeOS.snapshot 和 history.db 的目录。", 7);
    }
    let old = storage::resolve(&root)
        .ok()
        .filter(|p| p.is_file())
        .map_or("原位置不可用，无法直接切回".to_string(), |v| {
            v.display().to_string()
        });
    let target = root.join(format!("Recovered-{}", now()));
    let question=format!("从以下本机备份恢复？\n{}\n\n新副本\n{}\n\n当前历史库将保留\n{old}\n\n{safety}\n校验和复制期间请耐心等待。",dir.display(),target.display());
    if dialog(&question, MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2) != IDYES {
        return 6;
    }
    if storage::restore(&root, &dir, &target).is_err() {
        return warn(
            "未切换到备份。请检查 Windows 账户、磁盘可用空间和备份完整性。",
            7,
        );
    }
    dialog(&format!("已恢复至独立副本。\n{}\n\n请重新启动 LifeOS 核对。如需切回可用的原库，请退出后再次打开恢复工具。",target.display()),MB_OK|MB_ICONINFORMATION);
    0
}
