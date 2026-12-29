// Standalone dual-monitor laboratory. No file format for desktop pixels or
// encoded packets. Only counters and device/codec diagnostics reach the HTML.
#![cfg_attr(not(windows), allow(dead_code))]
use serde_json::{json, Value};
#[cfg(windows)]
use std::time::{SystemTime, UNIX_EPOCH};
use std::{fs, path::PathBuf};
#[cfg(windows)]
#[path = "efg_live.rs"]
mod live;
type Res<T> = Result<T, String>;
type Size = (i32, i32);
const INTERVAL: u64 = 2000;
const TICKS: usize = 30;
const THRESHOLD: usize = 40;
const VERSION: &str = "0.3.0";
const GROUPS: [char; 3] = ['E', 'F', 'G'];
fn processors() -> usize {
    std::thread::available_parallelism().map_or(1, usize::from)
}
fn tiles((w, h): Size) -> usize {
    (w as usize).div_ceil(32) * (h as usize).div_ceil(32)
}
#[derive(Debug, PartialEq, Eq, Copy, Clone)]
enum Action {
    Skip,
    Keep,
    Full,
    Sparse,
    Bypass,
}
fn action(group: char, first: bool, active: usize, all: usize) -> Action {
    if first {
        Action::Keep
    } else if active == 0 {
        Action::Skip
    } else if group == 'E' {
        Action::Keep
    } else if group == 'F' {
        Action::Full
    } else if active * 100 >= THRESHOLD * all {
        Action::Bypass
    } else {
        Action::Sparse
    }
}
fn audit(kept: &[usize], truth: &[bool]) -> (usize, usize) {
    let mut lost = 0;
    let mut extra = 0;
    for (i, &changed) in truth.iter().enumerate() {
        let saved = kept.binary_search(&i).is_ok();
        lost += usize::from(changed && !saved);
        extra += usize::from(!changed && saved);
    }
    (lost, extra)
}
fn p95(xs: &[f64]) -> Option<f64> {
    let mut sorted = xs.to_vec();
    sorted.sort_by(f64::total_cmp);
    sorted
        .get((sorted.len() * 95).div_ceil(100).saturating_sub(1))
        .copied()
}
#[derive(Default)]
struct Bitstream {
    count: usize,
    bytes: u64,
    idrs: usize,
}
impl Bitstream {
    fn add(&mut self, packet: &[u8]) -> Res<()> {
        let idr = packet
            .windows(4)
            .any(|p| p[..3] == [0, 0, 1] && matches!((p[3] >> 1) & 63, 19 | 20));
        if self.count == 0 && !idr {
            return Err("HEVC 首包缺少独立 IDR，拒绝计入有效结果".into());
        }
        self.idrs += usize::from(idr);
        self.count += 1;
        self.bytes += packet.len() as u64;
        Ok(())
    }
    fn validate(&self, expected: usize) -> Res<()> {
        if self.count != expected || self.bytes == 0 || self.idrs == 0 {
            Err(format!(
                "HEVC 包数异常，已送入 {expected}，实际收到 {}",
                self.count
            ))
        } else {
            Ok(())
        }
    }
}
fn blank(ts: u64, ci: bool) -> Value {
    json!({"version":VERSION,"commit":option_env!("GITHUB_SHA").unwrap_or("local"),"ts":ts,
 "complete":false,"status":"running","reason":"","ci":ci,"gpu":"","build":0,"processors":processors(),
 "dims":[],"intervalMs":INTERVAL,"thresholdPct":THRESHOLD,"cacheMiB":0,"pairedCapture":null,
 "paired":[],"live":[],"timeline":[]})
}
fn finish(d: &mut Value, result: Res<()>) {
    let mut why = vec![];
    let mut ok = 0;
    for key in ["paired", "live"] {
        for row in d[key].as_array().unwrap() {
            if row["status"] == "ok" {
                ok += 1;
                if key == "paired"
                    && row["streams"]
                        .as_array()
                        .is_some_and(|a| a.iter().any(|s| s["misses"].as_u64().unwrap_or(1) > 0))
                {
                    why.push(format!(
                        "{} 组有漏帧，不能把少存的画面计为收益",
                        row["group"].as_str().unwrap_or("?")
                    ));
                }
            } else {
                why.push(format!(
                    "{} / {} · {}",
                    key,
                    row["group"].as_str().unwrap_or("?"),
                    row["reason"].as_str().unwrap_or("失败")
                ))
            }
        }
    }
    if let Some(reference) = d["paired"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["status"] == "ok")
    {
        for i in 0..2 {
            let codec = reference["streams"][i]["encoder"].as_str();
            if ["paired", "live"].iter().any(|key| {
                d[*key]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|r| r["status"] == "ok" && r["streams"][i]["encoder"].as_str() != codec)
            }) {
                why.push(format!(
                    "屏幕 {} 的编码器或协商参数不一致，暂停收益比较",
                    i + 1
                ));
            }
        }
    }
    let cancelled = matches!(result.as_ref().err().map(String::as_str), Some("cancelled"));
    if let Err(e) = result {
        why.push(if cancelled {
            "已按请求停止采集".into()
        } else {
            e
        })
    }
    let status = if cancelled {
        "cancelled"
    } else if ok == 6 && why.is_empty() {
        "ok"
    } else if ok > 0 {
        "partial"
    } else {
        "error"
    };
    d["status"] = json!(status);
    d["reason"] = json!(why.join(" · "));
    d["complete"] = json!(true);
}
fn html(d: &Value) -> String {
    let text = d
        .to_string()
        .replace('&', "\\u0026")
        .replace('<', "\\u003c")
        .replace('>', "\\u003e");
    include_str!("efg.html").replace("/*PAYLOAD*/", &text)
}
fn destination(id: &str) -> std::io::Result<PathBuf> {
    let exe = std::env::current_exe()?;
    let mut dirs = vec![exe.parent().unwrap().join("results")];
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        dirs.push(PathBuf::from(local).join("LifeOS-EFG/results"))
    }
    for dir in dirs {
        if fs::create_dir_all(&dir).is_err() {
            continue;
        }
        let path = dir.join(format!("{id}.html"));
        if fs::File::create_new(&path).is_ok() {
            return Ok(path);
        }
    }
    Err(std::io::Error::other("无法创建报告文件"))
}
#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    let ci = args.len() == 1 && args[0] == "--check-report";
    if !ci && !args.is_empty() {
        return Err("双击 LifeOS-EFG.exe 运行，命令行参数不受支持".into());
    }
    let ts = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64;
    let path = destination(&format!("LifeOS-EFG-{ts}-{}", std::process::id()))?;
    let mut data = blank(ts, ci);
    let mut save = |d: &Value| fs::write(&path, html(d)).map_err(|e| e.to_string());
    save(&data)?;
    println!(
        "LifeOS   /   E F G     Windows 双屏实测     v{VERSION}\n报告位置  {}\n",
        path.display()
    );
    if ci {
        finish(&mut data, Err("CI · 仅验证错误报告，不采集个人桌面".into()));
    } else {
        println!("5 秒后开始采集两台显示器，约 4–5 分钟。请关闭敏感内容，保持桌面解锁。");
        println!("桌面和 HEVC 码流仅在内存中处理。只保存本地统计报告，不上传。");
        println!("正常使用两块屏幕即可。按 Ctrl+C 提前结束。\n");
        let r = live::run(&mut data, &mut save);
        finish(&mut data, r);
    }
    save(&data)?;
    println!("{}  {}\n{}", data["status"], data["reason"], path.display());
    if !ci && data["status"] != "cancelled" {
        let _ = std::process::Command::new("explorer.exe")
            .arg(&path)
            .spawn();
        std::thread::sleep(std::time::Duration::from_secs(2));
    }
    Ok(())
}
#[cfg(not(windows))]
fn main() {
    eprintln!("Requires Windows 11 24H2 x64")
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn policy_boundaries() {
        for g in GROUPS {
            assert_eq!(action(g, true, 0, 100), Action::Keep);
            assert_eq!(action(g, false, 0, 100), Action::Skip)
        }
        assert_eq!(action('E', false, 1, 100), Action::Keep);
        assert_eq!(action('F', false, 99, 100), Action::Full);
        assert_eq!(action('G', false, 39, 100), Action::Sparse);
        assert_eq!(action('G', false, 40, 100), Action::Bypass);
        assert_eq!(tiles((1920, 1080)), 2040);
    }
    #[test]
    fn loss_not_savings() {
        assert_eq!(audit(&[0, 1, 3], &[true, false, true, true]), (1, 1));
        let mut d = blank(1, false);
        d["paired"] = json!([{"status":"ok","group":"G","streams":[{"misses":1}]}]);
        finish(&mut d, Ok(()));
        assert_eq!(d["status"], "partial");
        assert!(d["reason"].as_str().unwrap().contains("漏帧"));
    }
    #[test]
    fn mismatched_encoders_block_comparison() {
        let mut d = blank(0, false);
        for set in ["paired", "live"] {
            for g in GROUPS {
                d[set].as_array_mut().unwrap().push(json!({"group":g,"status":"ok","streams":[{"encoder":"A","misses":0},{"encoder":"B","misses":0}]}))
            }
        }
        finish(&mut d, Ok(()));
        assert_eq!(d["status"], "ok");
        d["paired"][2]["streams"][0]["encoder"] = json!("C");
        finish(&mut d, Ok(()));
        assert_eq!(d["status"], "partial");
    }
    #[test]
    fn hevc_counts_are_checked() {
        let mut r = Bitstream::default();
        assert!(r.add(&[0, 0, 1, 2, 1]).is_err());
        r.add(&[0, 0, 0, 1, 38, 1]).unwrap();
        r.add(&[0, 0, 1, 2, 1]).unwrap();
        assert!(r.validate(3).is_err());
        r.validate(2).unwrap();
        assert_eq!((r.idrs, r.bytes), (1, 11));
    }
    #[test]
    fn partial_and_cancelled_are_not_success() {
        let mut d = blank(0, false);
        finish(&mut d, Err("cancelled".into()));
        assert_eq!(d["status"], "cancelled");
        let mut d = blank(0, false);
        finish(&mut d, Err("driver failure".into()));
        assert_eq!(d["status"], "error")
    }
    #[test]
    fn neutralize_markup() {
        let page = html(&json!({"gpu":"</script><img src=x>"}));
        assert!(
            !page.contains("<img src=x>")
                && page.contains("\\u003c/script")
                && !page.contains("/*PAYLOAD*/")
        );
    }
    #[test]
    fn percentile_and_rate() {
        assert_eq!(p95(&[]), None);
        assert_eq!(p95(&[12., 3., 11.]), Some(12.))
    }
}

#[cfg(windows)]
extern crate lifeos_win;
