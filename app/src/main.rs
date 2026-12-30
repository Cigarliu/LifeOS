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
#[cfg(all(windows, feature = "acceptance"))]
mod coverage;
#[cfg(any(windows, test))]
mod db;
#[cfg(any(windows, test))]
use lifeos_core::health;
#[cfg(any(test, feature = "acceptance"))]
mod fixtures;
#[cfg(any(windows, test))]
mod indexing;
mod inference;
#[cfg(windows)]
mod lab;
#[cfg(any(windows, test))]
mod model_config;
#[cfg(windows)]
mod native;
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
