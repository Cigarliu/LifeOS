#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]
#![cfg_attr(not(windows), allow(dead_code))]
#[cfg(any(windows, test))]
mod archive;
#[cfg(any(windows, test))]
mod border;
#[cfg(windows)]
mod capture;
#[cfg(any(windows, test))]
mod db;
#[cfg(windows)]
mod lab;
#[cfg(windows)]
mod native;
#[cfg(windows)]
#[path = "../../src/ocr.rs"]
mod ocr;
#[cfg(windows)]
mod resident;
#[cfg(any(windows, test))]
mod storage;
#[cfg(windows)]
use resident::{cancelled, now};
#[cfg(windows)]
fn main() {
    std::process::exit(resident::run())
}
#[cfg(not(windows))]
fn main() {
    eprintln!("LifeOS requires Windows 11 24H2")
}
