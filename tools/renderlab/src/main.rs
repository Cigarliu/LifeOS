#![cfg_attr(not(windows), allow(dead_code))]
use base64::prelude::*;
use jpeg_encoder::{ColorType, Encoder, SamplingFactor};
use serde_json::{json, Value};
use std::{
    fs, io,
    path::Path,
    process::{Child, Command},
    time::Instant,
};
type Res<T> = Result<T, String>;
include!("../generated/transfer.rs");
mod report;
#[no_mangle]
pub unsafe extern "C" fn transfer(nv: *const u8, out: *mut u8, cap: usize, mode: i32) -> usize {
    if nv.is_null() || out.is_null() {
        return 0;
    }
    let b = unpack(
        std::slice::from_raw_parts(nv, 1920 * 1080 * 3 / 2),
        1920,
        1080,
    );
    let result = if mode == 2 {
        b
    } else {
        match image(&b, 1920, 1080, mode == 1) {
            Ok(v) => v.into_bytes(),
            Err(_) => return 0,
        }
    };
    if result.len() > cap {
        return 0;
    }
    std::ptr::copy_nonoverlapping(result.as_ptr(), out, result.len());
    result.len()
}
#[cfg(windows)]
fn verify() -> io::Result<()> {
    #[link(name = "bcrypt")]
    extern "system" {
        fn BCryptHash(
            handle: usize,
            key: *const u8,
            keysize: u32,
            src: *const u8,
            n: u32,
            dest: *mut u8,
            len: u32,
        ) -> i32;
    }
    let inputs: &[(&str, [u8; 32])] = include!("../generated/inputs.rs");
    for (file, expected) in inputs {
        let data = fs::read(file)?;
        let mut hash = [0; 32];
        // BCRYPT_SHA256_ALG_HANDLE, available on Windows 10+.
        let hr = unsafe {
            BCryptHash(
                0x41,
                std::ptr::null(),
                0,
                data.as_ptr(),
                data.len() as u32,
                hash.as_mut_ptr(),
                32,
            )
        };
        if hr != 0 || hash != *expected {
            return Err(io::Error::other(format!("Unexpected input {file}, {hr:x}")));
        }
    }
    Ok(())
}
#[cfg(windows)]
fn render(group: &str, hevc: bool, inspect: bool, dir: &Path) -> i32 {
    use std::os::windows::ffi::OsStrExt;
    extern "C" {
        fn execute_lab(mode: i32, hevc: i32, manual: i32, dir: *const u16) -> i32;
    }
    let path = dir.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    unsafe {
        execute_lab(
            group.as_bytes()[0] as i32,
            hevc as i32,
            inspect as i32,
            path.as_ptr(),
        )
    }
}
fn run(group: &str, hevc: bool, root: &Path) -> io::Result<bool> {
    let dir = root.join(group);
    fs::create_dir_all(&dir)?;
    let mut child: Child = Command::new(std::env::current_exe()?)
        .arg("--unit")
        .arg(group)
        .arg(if hevc { "hevc" } else { "h264" })
        .arg(&dir)
        .spawn()?;
    let start = Instant::now();
    loop {
        if let Some(result) = child.try_wait()? {
            return Ok(result.success());
        }
        if start.elapsed().as_secs() > 180 {
            child.kill()?;
            child.wait()?;
            fs::write(dir.join("timeout"), "180 s")?;
            return Ok(false);
        }
        std::thread::sleep(std::time::Duration::from_millis(100))
    }
}
#[cfg(windows)]
fn main() -> io::Result<()> {
    let app = std::env::current_exe()?;
    let dir = app.parent().unwrap();
    std::env::set_current_dir(dir)?;
    let args: Vec<_> = std::env::args_os().collect();
    let arg = |i: usize| args.get(i).and_then(|x| x.to_str()).unwrap_or("");
    verify()?;
    if arg(1) == "--unit" && args.len() == 5 && matches!(arg(2), "P" | "A" | "B" | "C") {
        std::process::exit(render(arg(2), arg(3) == "hevc", false, Path::new(&args[4])));
    }
    let ci = arg(1) == "--ci";
    let root = dir.join(if ci {
        "evidence".to_string()
    } else {
        format!(
            "Run-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_millis()
        )
    });
    fs::create_dir(&root)?;
    let hevc = run("P", true, &root)?;
    if !hevc {
        fs::rename(root.join("P"), root.join("HEVC-probe"))?;
    }
    if !hevc && !run("P", false, &root)? {
        return Err(io::Error::other(
            "No usable Windows AVC/HEVC decoder. See P/events.tsv",
        ));
    }
    if arg(1) == "--inspect" {
        std::process::exit(render("C", hevc, true, &root));
    }
    let mut ok = true;
    for g in ["A", "B", "C"] {
        println!("LifeOS 0.4.5   {g} / A B C");
        ok &= run(g, hevc, &root)?;
        std::thread::sleep(std::time::Duration::from_millis(1100));
        let _ = fs::remove_dir_all(root.join(g).join("wv"));
    }
    ok &= report::write(&root, hevc, ci)?;
    let report = root.join("LifeOS-Render-ABC.html");
    println!("{}", report.display());
    if ci {
        if !ok {
            return Err(io::Error::other("Render lab failed. Inspect events.tsv"));
        }
    } else {
        if !ok {
            eprintln!("Incomplete measurements. Check the report and events.tsv.");
        }
        let system = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        Command::new(Path::new(&system).join("explorer.exe"))
            .arg(&report)
            .spawn()?;
    }
    Ok(())
}
#[cfg(not(windows))]
fn main() {
    println!("Requires Windows 11 x64");
}
