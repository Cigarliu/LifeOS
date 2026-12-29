extern crate self as lifeos;
pub type Res<T> = Result<T, String>;
#[allow(dead_code)]
#[path = "../../../app/src/budget.rs"]
mod budget;
#[allow(dead_code)]
#[path = "../../../app/src/inference.rs"]
mod inference;
#[allow(dead_code)]
#[path = "../../../app/src/ocr.rs"]
mod ocr;
const W: usize = 1920;
const H: usize = 1080;
const N: usize = 30;
const SIZE: usize = W * H * 3 / 2;
#[cfg(windows)]
mod meter;
mod metrics;
#[cfg(windows)]
mod native;
mod report;
mod research;
mod runner;
mod segment;
#[cfg(windows)]
mod suite;
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
fn stamp() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}
fn io(e: std::io::Error) -> String {
    e.to_string()
}
struct Temp(PathBuf);
impl Temp {
    fn new() -> Res<Self> {
        let dir = std::env::temp_dir().join(format!(
            "LifeOS-cold-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        fs::create_dir(&dir).map_err(io)?;
        Ok(Self(dir))
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn failure(id: char, e: &str) -> Value {
    let skip = e.strip_prefix("SKIP:");
    json!({"id":id,"status":if skip.is_some(){"skip"}else{"error"},"error":skip.unwrap_or(e).trim()})
}
fn new_file(path: &Path, data: &[u8]) -> Res<()> {
    let mut f = fs::File::create_new(path).map_err(io)?;
    f.write_all(data).and_then(|_| f.sync_all()).map_err(io)
}
fn launch() -> Res<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    #[cfg(windows)]
    if args.len() == 2 && args[0] == "--meter" {
        let pid = args[1]
            .to_str()
            .and_then(|s| s.parse().ok())
            .filter(|&i| i != 0)
            .ok_or("无效测量进程")?;
        return meter::worker(pid);
    }
    if args.len() == 3
        && (args[0] == "--worker" || args[0] == "--seek-worker")
        && (args[2] == "default" || args[2] == "compat")
    {
        let s = args[1].to_str().unwrap_or("");
        if s.len() == 1 && "RABCDEFGHK".contains(s) {
            return runner::worker(
                s.chars().next().unwrap(),
                args[0] == "--seek-worker",
                args[2] == "compat",
            );
        }
        return Err("未知试验".into());
    }
    let silent = args.first().is_some_and(|s| s == "--no-open");
    if !args.is_empty() && (!silent || args.len() != 1) {
        return Err("Usage: LifeOS-Cold.exe [--no-open]".into());
    }
    let start = stamp();
    let dir = Temp::new()?;
    println!("LifeOS   /   COLD STORAGE LAB     ·     0.5.3 R3\n离线合成桌面，对照 60 帧。请保持接通电源，避免同时运行其他测试。");
    let mut rows: Vec<Value> = vec![];
    for id in "RABCDEFGHK".chars() {
        if id == 'K'
            && !(rows[3]["status"] == "ok"
                && rows[3]["lanes"][0]["d12"] == false
                && rows[5]["status"] == "ok")
        {
            break;
        }
        print!("  {id}    ");
        let _ = std::io::stdout().flush();
        let mut row = if matches!(id, 'D' | 'G' | 'H') && rows[1]["status"] != "ok" {
            failure(id, "SKIP: 缺少 A 组通过验证的 HEVC 片段")
        } else {
            runner::execute(
                &dir.0,
                id,
                matches!(id, 'D' | 'G' | 'H') && rows[1]["compat"] == true,
            )
            .unwrap_or_else(|e| failure(id, &e))
        };
        if row["status"] == "ok" {
            if let Err(e) = report::summarize(&mut row, &rows) {
                row = failure(id, &e)
            }
        }
        println!(
            "{}   {}",
            row["status"].as_str().unwrap_or("?"),
            row["error"].as_str().unwrap_or("")
        );
        for key in ["firstFailure", "seekError", "shutdownError"] {
            if let Some(v) = row[key].as_str() {
                println!("       {key} · {v}")
            }
        }
        rows.push(row);
    }
    let data = json!({"revision":3,"version":env!("STAMP"),"time":start as u64,"ms":stamp().saturating_sub(start) as u64,"rows":rows});
    let path = std::env::current_dir()
        .map_err(io)?
        .join(format!("LifeOS-Cold-{start}.html"));
    new_file(&path, report::html(&data).as_bytes())?;
    println!("报告已生成  {}", path.display());
    #[cfg(windows)]
    if !silent {
        use std::os::windows::ffi::OsStrExt;
        #[link(name = "shell32")]
        extern "system" {
            fn ShellExecuteW(
                h: usize,
                verb: *const u16,
                file: *const u16,
                args: usize,
                dir: usize,
                show: i32,
            ) -> isize;
        }
        let wide = path
            .as_os_str()
            .encode_wide()
            .chain([0])
            .collect::<Vec<_>>();
        unsafe {
            ShellExecuteW(0, std::ptr::null(), wide.as_ptr(), 0, 0, 1);
        }
    }
    if data["rows"][0]["status"] != "ok" {
        return Err("基准画面生成失败，详见报告".into());
    }
    Ok(())
}
fn main() {
    if let Err(e) = launch() {
        eprintln!("{e}");
        std::process::exit(1)
    }
}
