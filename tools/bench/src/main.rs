#[cfg(all(windows, test))]
mod decoder_test;
#[cfg(windows)]
mod engine;
#[cfg(windows)]
mod native;
#[cfg(windows)]
#[path = "../../../src/ocr.rs"]
mod ocr;
mod plan;
mod quality;
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
fn document(data: &Value) -> String {
    let payload = data
        .to_string()
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026");
    include_str!("report.html").replace("/*PAYLOAD*/", &payload)
}
fn work(exe: &Path, tmp: &Path, name: &str, flags: &str) -> Value {
    let dir = tmp.join(name);
    let run = || -> Result<Value, String> {
        fs::create_dir(&dir).map_err(|e| e.to_string())?;
        let mut proc = Command::new(exe)
            .current_dir(&dir)
            .args(["--worker", name, flags])
            .spawn()
            .map_err(|e| e.to_string())?;
        let t = Instant::now();
        loop {
            if let Some(status) = proc.try_wait().map_err(|e| e.to_string())? {
                if !status.success() {
                    return Err(format!("worker {status}"));
                }
                break;
            }
            if t.elapsed() > Duration::from_secs(if name == "probe" { 60 } else { 150 }) {
                let _ = proc.kill();
                let _ = proc.wait();
                return Err("worker timed out".into());
            }
            std::thread::sleep(Duration::from_millis(80));
        }
        let raw = fs::read(dir.join("row.json")).map_err(|e| e.to_string())?;
        serde_json::from_slice(&raw).map_err(|e| e.to_string())
    };
    let out = run().unwrap_or_else(|e| json!({"status":"error","reason":e}));
    let _ = fs::remove_dir_all(&dir);
    out
}

#[cfg(windows)]
fn worker(name: &str, flags: &str) -> Result<(), String> {
    let output = if name == "probe" {
        engine::probe()
    } else {
        let (g, c) = name.split_at(1);
        let group = g.chars().next().ok_or("group")?;
        let case: usize = c.parse().map_err(|_| "case")?;
        if !('A'..='F').contains(&group) || case > 2 {
            return Err("Invalid worker".into());
        }
        let bits: Vec<bool> = flags.bytes().map(|x| x == b'1').collect();
        engine::run(group, case, Some(&bits))
            .unwrap_or_else(|e| json!({"status":"error","reason":e}))
    };
    fs::write("row.json", output.to_string()).map_err(|e| e.to_string())
}
fn parent(smoke: bool, wgc_only: bool) -> Result<(), Box<dyn std::error::Error>> {
    let exe = std::env::current_exe()?;
    let ts = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();
    let kind = if wgc_only { "WGC" } else { "AF" };
    let id = format!("LifeOS-{kind}-{ts}-{}", std::process::id());
    let tmp = std::env::temp_dir().join(&id);
    fs::create_dir(&tmp)?;
    let mut dest = if smoke {
        PathBuf::from("smoke")
    } else {
        exe.parent().unwrap().join("results")
    };
    if fs::create_dir_all(&dest).is_err() || fs::write(dest.join(format!("{id}.html")), "").is_err()
    {
        dest =
            PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("No writable results directory")?)
                .join("LifeOS-Bench/results");
        fs::create_dir_all(&dest)?;
    }
    let path = dest.join(format!("{id}.html"));
    println!(
        "LifeOS  /  Windows capture lab     v{}\n",
        env!("CARGO_PKG_VERSION")
    );
    println!("仅处理内置合成画面。测试窗口短暂显示期间请勿移动、最小化或锁屏。");
    println!("结果保存在 {}\n", path.display());
    let check = if smoke {
        json!({})
    } else {
        println!("Windows Graphics Capture · 采集变化信号…");
        work(&exe, &tmp, "probe", "")
    };
    let flags: String = check["flags"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|v| if v == true { '1' } else { '0' })
        .collect();
    let mut data = json!({"ts":ts as u64,"version":env!("CARGO_PKG_VERSION"),"commit":option_env!("GITHUB_SHA").unwrap_or("local"),
 "exeSize":fs::metadata(&exe)?.len(),"diag":check,"smoke":smoke,"wgcOnly":wgc_only,"ticks":plan::N,"cases":plan::CASES,"results":[],"complete":false});
    let n = if wgc_only {
        0
    } else if smoke {
        1
    } else {
        18
    };
    if wgc_only {
        data["complete"] = json!(true);
        fs::write(&path, document(&data))?;
    }
    if !smoke && flags.len() != plan::N {
        println!(
            "WGC 预采集未通过  {}",
            data["diag"]["reason"].as_str().unwrap_or("缺少真实信号")
        );
        if !wgc_only {
            println!("A–F 编解码测试继续运行，变化信号采用脚本。")
        }
    }
    for i in 0..n {
        let case = i / 6;
        let group = (b'A' + (i % 6) as u8) as char;
        let (w, h, s) = plan::CASES[case];
        print!("[{:02}/{n}] {group}    {w} × {h}   × {s}   ", i + 1);
        std::io::Write::flush(&mut std::io::stdout())?;
        let mut row = work(&exe, &tmp, &format!("{group}{case}"), &flags);
        row["group"] = json!(group);
        row["case"] = json!(case);
        println!(
            "{}   {}",
            row["status"].as_str().unwrap_or("?"),
            row["reason"].as_str().unwrap_or("")
        );
        data["results"].as_array_mut().unwrap().push(row);
        data["complete"] = json!(i + 1 == n);
        fs::write(&path, document(&data))?;
    }
    let _ = fs::remove_dir(&tmp);
    println!("\n报告已保存  {}\n", path.display());
    if smoke {
        let row = &data["results"][0];
        if row["status"] != "ok"
            || row["count"] != plan::N
            || row["streams"][0]["replay"]["pictures"]
                .as_array()
                .map_or(0, Vec::len)
                != 3
        {
            return Err("JPEG workstation smoke failed".into());
        }
    } else if !std::env::args().any(|v| v == "--no-open") {
        let _ = Command::new("explorer.exe").arg(&path).spawn();
        std::thread::sleep(Duration::from_secs(4));
    }
    Ok(())
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().collect();
    #[cfg(windows)]
    if args.get(1).map(String::as_str) == Some("--worker") && args.len() == 4 {
        return worker(&args[2], &args[3]).map_err(Into::into);
    }
    if cfg!(not(windows)) {
        return Err("Windows x64 required".into());
    }
    let smoke = args.iter().any(|v| v == "--smoke");
    parent(smoke, !smoke && args.iter().any(|v| v == "--wgc"))
}
#[cfg(test)]
mod tests {
    #[test]
    fn json_in_html_is_inert() {
        let page = super::document(&serde_json::json!({"label":"</script><img src=x>"}));
        assert!(!page.contains("</script><img src=x>"));
        assert!(page.contains("\\u003c/script"));
        assert!(!page.contains("/*PAYLOAD*/"));
    }
}

#[cfg(windows)]
extern crate lifeos_win;
