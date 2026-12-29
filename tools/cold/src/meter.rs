//! GPU performance counters are optional. Only the side process loads their
//! providers; it watches one worker PID for one track, never its own PID.
use crate::{io, native, new_file, runner::breadcrumb, Res};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Child, Command},
    time::{Duration, Instant},
};

extern "C" {
    fn meter_open(pid: u32) -> i32;
    fn meter_tick(peaks: *mut f64) -> i32;
    fn meter_close();
}
#[link(name = "kernel32")]
extern "system" {
    fn OpenProcess(rights: u32, inherit: i32, pid: u32) -> isize;
    fn WaitForSingleObject(handle: isize, ms: u32) -> u32;
    fn CloseHandle(handle: isize) -> i32;
}
struct Parent(isize);
impl Drop for Parent {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
pub fn worker(pid: u32) -> Res<()> {
    native::init_trace(false)?;
    let owner = Parent(unsafe { OpenProcess(0x100000, 0, pid) }); // SYNCHRONIZE only
    if owner.0 == 0 {
        return Err("无法等待测量进程".into());
    }
    let mut peak = [-1.0f64; 3];
    let mut ticks = 0;
    let mut valid = 0;
    native::mark(c"pdh.open", 0);
    let enabled = unsafe { meter_open(pid) } == 1;
    new_file(Path::new("ready"), b"")?;
    let start = Instant::now();
    if enabled {
        loop {
            // The process handle, not a PID lookup, prevents sampling a
            // recycled PID after the worker exits or is killed.
            if unsafe { WaitForSingleObject(owner.0, 100) } != 258
                || start.elapsed() > Duration::from_secs(165)
            {
                break;
            }
            native::mark(c"pdh.tick", ticks + 1);
            ticks += 1;
            let mut reading = [-1.; 3];
            if unsafe { meter_tick(reading.as_mut_ptr()) } == 1 {
                valid += 1;
                for (p, v) in peak.iter_mut().zip(reading) {
                    *p = p.max(v);
                }
            }
            if Path::new("stop").exists() {
                break;
            }
        }
    }
    native::mark(c"pdh.close", 0);
    unsafe { meter_close() };
    let v = json!({"enabled":enabled,"ticks":ticks,"valid":valid,"peaks":peak});
    new_file(Path::new("meter.json"), v.to_string().as_bytes())
}

struct Running {
    dir: PathBuf,
    child: Child,
}
impl Drop for Running {
    fn drop(&mut self) {
        if !matches!(self.child.try_wait(), Ok(Some(_))) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}
impl Running {
    fn start(lane: usize, dx12: bool) -> Res<Self> {
        let dir = PathBuf::from(format!("meter-{lane}-{}", dx12 as u8));
        fs::create_dir(&dir).map_err(io)?;
        let child = Command::new(std::env::current_exe().map_err(io)?)
            .arg("--meter")
            .arg(std::process::id().to_string())
            .current_dir(&dir)
            .spawn()
            .map_err(io)?;
        let mut task = Self { dir, child };
        task.wait(true)?;
        Ok(task)
    }
    fn wait(&mut self, startup: bool) -> Res<()> {
        let start = Instant::now();
        loop {
            if let Some(status) = self.child.try_wait().map_err(io)? {
                if status.success() {
                    return Ok(());
                }
                return Err(format!(
                    "GPU 计数器退出 {status} · {}",
                    breadcrumb(&self.dir)
                ));
            }
            if startup && self.dir.join("ready").exists() {
                return Ok(());
            }
            if start.elapsed() >= Duration::from_millis(1800) {
                return Err(format!("GPU 计数器超时 · {}", breadcrumb(&self.dir)));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    fn finish(mut self, peak: &mut [f64; 6]) -> Res<Value> {
        new_file(&self.dir.join("stop"), b"")?;
        self.wait(false)?;
        let result = fs::read(self.dir.join("meter.json")).map_err(io)?;
        let v: Value = serde_json::from_slice(&result).map_err(|e| e.to_string())?;
        merge(peak, &v)?;
        Ok(v)
    }
}
fn merge(peak: &mut [f64; 6], v: &Value) -> Res<()> {
    let p: [f64; 3] = serde_json::from_value(v["peaks"].clone()).map_err(|e| e.to_string())?;
    if p.iter().any(|&x| x < 0. && x != -1.)
        || v["valid"].as_u64().is_none()
        || v["ticks"].as_u64().is_none()
        || v["valid"].as_u64() > v["ticks"].as_u64()
    {
        return Err("不完整的 GPU 计数器数据".into());
    }
    if v["enabled"] == true && v["valid"].as_u64().unwrap() > 0 {
        peak[3..].copy_from_slice(&p);
    }
    Ok(())
}
pub struct Probe(Option<Res<Running>>);
impl Probe {
    pub fn start(lane: usize, dx12: bool, compat: bool) -> Self {
        native::mark(c"observer.start", 0);
        Self((!compat).then(|| Running::start(lane, dx12)))
    }
    pub fn finish(self, peak: &mut [f64; 6]) -> Value {
        native::mark(c"observer.finish", 0);
        match self.0 {
            None => json!({"disabled":true}),
            Some(task) => task
                .and_then(|m| m.finish(peak))
                .unwrap_or_else(|error| json!({"error":error})),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_counter_arrays() {
        extern "C" {
            fn meter_selftest() -> i32;
        }
        assert_eq!(unsafe { meter_selftest() }, 1);
    }
    #[test]
    fn missing_does_not_mean_idle() {
        let mut p = [50., 21., -1., -1., -1., -1.];
        let mut v = json!({"enabled":true,"ticks":2,"valid":0,"peaks":[0.,0.,0.]});
        merge(&mut p, &v).unwrap();
        assert_eq!(p[3..], [-1.; 3]);
        v["valid"] = json!(1);
        v["peaks"] = json!([15., 8., 0.]);
        merge(&mut p, &v).unwrap();
        assert_eq!(p, [50., 21., -1., 15., 8., 0.]);
        v["peaks"] = json!([15., 8.]);
        assert!(merge(&mut p, &v).is_err());
    }
}
