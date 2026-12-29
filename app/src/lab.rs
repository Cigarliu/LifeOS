//! Opt-in local A/B/C run. No handle to the user's history or its OCR worker.
use crate::{
    archive::Archive,
    border::Border,
    cancelled,
    capture::{Indexer, Recorder},
    native, now,
};
use lifeos::Res;
use serde_json::{json, Value};
use std::{
    io::Write,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::{Condvar, Mutex},
    time::{Duration, Instant},
};
extern "C" {
    fn lab_stage(stage: i32);
    fn view_report(path: *const u16) -> i32;
}
static EVENT: (Mutex<()>, Condvar) = (Mutex::new(()), Condvar::new());
pub fn wake() {
    let _guard = EVENT.0.lock().unwrap();
    EVENT.1.notify_all();
}
fn check() -> Res<()> {
    if cancelled() {
        Err("测试已中止".into())
    } else {
        Ok(())
    }
}
fn wait(duration: Duration) -> Res<()> {
    if !duration.is_zero() {
        let _guard = EVENT
            .1
            .wait_timeout_while(EVENT.0.lock().unwrap(), duration, |_| !cancelled())
            .unwrap();
    }
    check()
}
pub fn view(path: &Path) -> Res<()> {
    let file = path
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect::<Vec<_>>();
    if unsafe { view_report(file.as_ptr()) } == 1 {
        Ok(())
    } else {
        Err("无法打开报告，请在 LifeOS 本地目录查看".into())
    }
}
pub fn complete(stage: i32) {
    unsafe { lab_stage(stage) }
}
fn trial(path: i32, full: bool) -> Res<Value> {
    // An empty SQLite filename creates a private temporary database deleted
    // on close. This keeps the normal DPAPI and SQL path, with bounded cache.
    let mut db = Archive::open(Path::new(""))?;
    let mut idx = Indexer::new(false);
    let mut border = Border::new(false, 0);
    border.keep();
    let mut diag = json!({});
    check()?;
    let start = Instant::now();
    let mut rec = Recorder::open(&mut diag, &mut border, path)?;
    if rec.displays() != 2 {
        return Err("需要两块处于扩展模式的显示器".into());
    }
    let init = start.elapsed().as_secs_f64() * 1000.;
    let target = if full { 30 } else { 1 };
    let mut ticks = 0;
    // Include the last 2 s of real capture work, with no extra sample.
    while rec.samples < target || (full && !rec.due()) {
        let duration = rec.wait();
        wait(duration)?;
        if !duration.is_zero() {
            ticks += 1;
        }
        rec.cycle(&mut db, &mut idx, &mut diag, true)?;
    }
    check()?;
    rec.finish(&db, &mut diag)?;
    let ready = start.elapsed().as_secs_f64() * 1000.;
    let mut stats = rec.metrics();
    if path == 3 {
        stats["timers"] = json!(ticks);
    }
    let rows = db.db.one("SELECT COUNT(*) FROM frames", &[])?;
    if rows!=stats["sent"].as_i64().unwrap_or(-1)
        || rows+stats["reuse"].as_i64().unwrap_or(-1)!=i64::from(target)*2
        || db.db.one("SELECT COUNT(DISTINCT m) FROM frames",&[])?!=2
        || db.db.one("SELECT COUNT(*) FROM frames f JOIN frames p ON p.m=f.m AND p.t=(SELECT MAX(t) FROM frames WHERE m=f.m AND t<f.t) WHERE p.stop<>f.t",&[])?!=0 {
        return Err("两屏入库帧数或相邻区间校验失败".into())
    }
    stats["init"] = json!(init);
    stats["ready"] = json!(ready);
    stats["gpu"] = json!([diag["图形设备"], diag["第二显卡"]]);
    stats["rows"] = json!(rows);
    Ok(stats)
}
pub(crate) fn html(data: &Value) -> String {
    include_str!("../ui/abc.html").replace("__DATA__", &data.to_string().replace('<', "\\u003c"))
}
pub fn run(root: &Path) -> Res<PathBuf> {
    complete(4);
    wait(Duration::from_secs(5))?;
    let mut rows = Vec::new();
    for method in 1..=3 {
        check()?;
        complete(method);
        // Let notifications and the previous encoder settle before counting.
        wait(Duration::from_secs(3))?;
        let mut row = trial(method, true).unwrap_or_else(|e| json!({"path":method,"error":e}));
        check()?;
        if row["error"].is_null() {
            match trial(method, false) {
                Ok(rebuilt)
                    if ["size", "hevc", "gpu", "encoders"]
                        .iter()
                        .all(|key| rebuilt[*key] == row[*key]) =>
                {
                    row["rebuild"] = rebuilt["ready"].clone()
                }
                Ok(_) => row["rebuildError"] = json!("重建后显示或编码配置变化"),
                Err(e) => row["rebuildError"] = json!(e),
            }
        }
        rows.push(row);
    }
    check()?;
    let stamp = now();
    let name = root.join(format!("LifeOS-ABC-{stamp}.html"));
    let data = json!({"when":stamp,"version":concat!(env!("CARGO_PKG_VERSION")," · ",env!("BUILD_ID")),"os":native::build(),"rows":rows});
    let mut out = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&name)
        .map_err(|e| e.to_string())?;
    out.write_all(html(&data).as_bytes())
        .map_err(|e| e.to_string())?;
    Ok(name)
}
#[test]
fn report_escapes_script_terminators() {
    let html = html(&json!({"error":"</script><script>alert(1)"}));
    assert_eq!(html.matches("</script>").count(), 1);
    assert!(!html.contains("__DATA__"));
    assert!(html.contains("\\u003c/script>"));
}
