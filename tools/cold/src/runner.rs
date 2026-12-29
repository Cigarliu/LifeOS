//! A fresh working directory per attempt. A validated sequential round trip
//! is the input to D/G/H even if the *separate* random access probe fails.
use crate::{failure, io, new_file, Res};
use serde_json::{json, Value};
use std::{
    fs,
    path::Path,
    process::Command,
    time::{Duration, Instant},
};

pub fn worker(id: char, seek: bool, compat: bool) -> Res<()> {
    #[cfg(windows)]
    {
        use crate::{native, suite};
        native::init_trace(compat)?;
        let d = match native::Device::new() {
            Ok(d) => d,
            Err(e) => return write_result(&failure(id, &e)),
        };
        let result = if seek {
            suite::seek(&d, id, Path::new(".."))
        } else {
            suite::run(&d, id, Path::new("."), compat)
        };
        native::mark(c"result.commit", 0);
        let mut row = result.unwrap_or_else(|e| failure(id, &e));
        row["compat"] = json!(compat);
        write_result(&row)?;
        drop(d);
        native::mark(c"worker.exit", 0);
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (seek, compat);
        write_result(&failure(id, "SKIP: Windows required"))
    }
}
fn write_result(row: &Value) -> Res<()> {
    new_file(Path::new("pending.json"), row.to_string().as_bytes())?;
    fs::rename("pending.json", "result.json").map_err(io)
}
pub fn breadcrumb(dir: &Path) -> String {
    fs::read_to_string(dir.join("last-stage.txt"))
        .unwrap_or_default()
        .trim_matches('\0')
        .split_ascii_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}
fn result(dir: &Path, id: char) -> Res<Value> {
    let data = fs::read(dir.join("result.json")).map_err(io)?;
    let row: Value = serde_json::from_slice(&data).map_err(|e| e.to_string())?;
    if row["id"] != id.to_string() {
        return Err("试验组不一致".into());
    }
    Ok(row)
}
fn invoke(dir: &Path, id: char, seek: bool, compat: bool) -> Res<Value> {
    let start = Instant::now();
    let mut p = Command::new(std::env::current_exe().map_err(io)?)
        .arg(if seek { "--seek-worker" } else { "--worker" })
        .arg(id.to_string())
        .arg(if compat { "compat" } else { "default" })
        .current_dir(dir)
        .spawn()
        .map_err(io)?;
    let limit = if seek {
        90
    } else if matches!(id, 'G' | 'H') {
        420
    } else {
        160
    };
    loop {
        if let Some(status) = p.try_wait().map_err(io)? {
            if !status.success() {
                let code = match status.code() {
                    Some(v) => format!("0x{:08x}", v as u32),
                    None => status.to_string(),
                };
                return Err(format!("子进程退出 {code} · {}", breadcrumb(dir)));
            }
            return result(dir, id);
        }
        if start.elapsed().as_secs() >= limit {
            p.kill().map_err(io)?;
            p.wait().map_err(io)?;
            return Err(format!("超时 {limit} s · {}", breadcrumb(dir)));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn attach_seeks(row: &mut Value, trial: Res<Value>) {
    let out = trial.and_then(|v| {
        if v["status"] != "ok" {
            return Err(v["error"].as_str().unwrap_or("定位未完成").to_owned());
        }
        let times = &v["seeks"];
        if times.as_array().is_none_or(|a| {
            a.len() != 2
                || a.iter().any(|track| {
                    track.as_array().is_none_or(|a| {
                        a.len() != 10 || a.iter().any(|n| n.as_f64().is_none_or(|ms| ms <= 0.))
                    })
                })
        }) {
            return Err("定位样本缺失或无效".into());
        }
        for i in 0..2 {
            row["lanes"][i]["seeks"] = times[i].clone()
        }
        Ok(())
    });
    if let Err(e) = out {
        row["seekError"] = json!(e)
    }
}

fn attempt(
    root: &Path,
    id: char,
    inherit_compat: bool,
    mut run: impl FnMut(&Path, char, bool, bool) -> Res<Value>,
) -> Res<Value> {
    let mut prior = None;
    for compat in [false, true].into_iter().skip(inherit_compat as usize) {
        let dir = root.join(format!("{id}-{}", compat as u8));
        fs::create_dir(&dir).map_err(io)?;
        if matches!(id, 'D' | 'G' | 'H') {
            for name in ["A0.seg", "A1.seg"] {
                fs::copy(root.join(name), dir.join(name)).map_err(io)?;
            }
        }
        let mut row = match run(&dir, id, false, compat) {
            Ok(v) => v,
            Err(e) => {
                // A late COM/driver crash after both tracks and their hashes
                // have been committed cannot revoke the already saved data.
                // Preserve it with a blocking warning, never as a clean pass.
                let saved = result(&dir, id).ok().filter(|v| v["status"] == "ok");
                if let Some(mut v) = saved {
                    v["shutdownError"] = json!(e);
                    v
                } else if !compat
                    && matches!(id, 'A' | 'B' | 'C' | 'D' | 'F')
                    && e.contains("0xc0000005")
                {
                    eprintln!("访问冲突，隔离后重试一次 · {e}");
                    prior = Some(e);
                    continue;
                } else {
                    return Err(match prior {
                        Some(x) => format!("{x} · 兼容重试失败 · {e}"),
                        None => e,
                    });
                }
            }
        };
        if let Some(e) = prior {
            row["firstFailure"] = json!(e);
            row["compat"] = json!(true);
            if row["status"] != "ok" {
                row["status"] = json!("error");
            }
        }
        if row["status"] == "ok" && matches!(id, 'A' | 'B' | 'C' | 'D' | 'E' | 'F' | 'K') {
            if id == 'A' {
                for name in ["A0.seg", "A1.seg"] {
                    // No retry reuses or appends to a previous trial's bytes.
                    fs::copy(dir.join(name), root.join(name)).map_err(io)?;
                }
            }
            let seek_dir = dir.join("seek");
            let seeks = fs::create_dir(&seek_dir)
                .map_err(io)
                .and_then(|_| run(&seek_dir, id, true, compat));
            attach_seeks(&mut row, seeks);
        }
        return Ok(row);
    }
    Err("重试未完成".into())
}
pub fn execute(root: &Path, id: char, inherit_compat: bool) -> Res<Value> {
    attempt(root, id, inherit_compat, invoke)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn isolated_retry_then_seek_fault_keeps_valid_hevc() {
        let root = crate::Temp::new().unwrap();
        let mut calls = 0;
        let a = attempt(&root.0, 'A', false, |dir, id, seek, compat| {
            calls += 1;
            if seek {
                return Err("子进程退出 0xc0000005 · decode.close".into());
            }
            fs::write(dir.join("A0.seg"), if compat { b"good" } else { b"half" }).unwrap();
            if !compat {
                return Err("子进程退出 exit code: 0xc0000005 · mft.open".into());
            }
            fs::write(dir.join("A1.seg"), b"more").unwrap();
            Ok(json!({"id":id,"status":"ok","lanes":[{},{}]}))
        })
        .unwrap();
        assert_eq!(calls, 3);
        assert_eq!(a["status"], "ok");
        assert!(a["firstFailure"].as_str().unwrap().contains("mft.open"));
        assert!(a["seekError"].as_str().unwrap().contains("decode.close"));
        for id in ['D', 'G', 'H'] {
            attempt(&root.0, id, true, |dir, id, _, compat| {
                assert!(compat);
                assert_eq!(fs::read(dir.join("A0.seg")).unwrap(), b"good");
                assert_eq!(fs::read(dir.join("A1.seg")).unwrap(), b"more");
                Ok(failure(id, "SKIP: fixture"))
            })
            .unwrap();
        }
    }
    #[test]
    fn never_publish_failed_or_mixed_attempts() {
        let root = crate::Temp::new().unwrap();
        assert!(attempt(&root.0, 'A', false, |dir, _, _, compat| {
            fs::write(dir.join(if compat { "A1.seg" } else { "A0.seg" }), b"bad").unwrap();
            Err("exit code: 0xc0000005".into())
        })
        .is_err());
        assert!(!root.0.join("A0.seg").exists() && !root.0.join("A1.seg").exists());
    }
    #[test]
    fn partial_seeks_not_averaged() {
        let mut row = json!({"lanes":[{},{}]});
        attach_seeks(
            &mut row,
            Ok(json!({"status":"ok","seeks":[vec![2.;10],vec![1.;9]]})),
        );
        assert!(row["seekError"].is_string() && row["lanes"][0]["seeks"].is_null());
    }
    #[test]
    fn shutdown_error_kept_distinct() {
        let root = crate::Temp::new().unwrap();
        let row = attempt(&root.0, 'F', false, |dir, _, seek, _| {
            if seek {
                return Ok(json!({"status":"ok","seeks":[vec![2.;10],vec![1.;10]]}));
            }
            fs::write(
                dir.join("result.json"),
                br#"{"id":"F","status":"ok","lanes":[{},{}]}"#,
            )
            .unwrap();
            Err("worker.exit 0xc0000005".into())
        })
        .unwrap();
        assert!(row["shutdownError"].is_string());
        assert_eq!(row["lanes"][1]["seeks"][9], 1.);
    }
}
