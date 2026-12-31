//! Ignored Windows-only A/B measurement. No video, profile, archive, network,
//! global input generation or other processes' names. The hook is scoped to
//! this test process. Only aggregate counters and known fixture counts leave it.
use super::*;
use std::time::{Duration, Instant};
use windows::{
    core::w,
    Win32::System::{
        ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX},
        Threading::{
            GetCurrentProcess, GetCurrentProcessId, GetProcessHandleCount, GetProcessIoCounters,
            GetSystemTimes, GetThreadTimes, IO_COUNTERS,
        },
        WindowsProgramming::{QueryProcessCycleTime, QueryThreadCycleTime},
    },
};

struct Sample {
    at: Instant,
    cpu: u64,
    cycles: u64,
    hook_cpu: u64,
    hook_cycles: u64,
    total: u64,
    idle: u64,
    writes: u64,
    ws: usize,
    private: usize,
    handles: u32,
}

fn raw(t: FILETIME) -> u64 {
    (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)
}

fn sample(observer: &Observer) -> Sample {
    unsafe {
        let h = GetCurrentProcess();
        let mut times = [FILETIME::default(); 4];
        let mut mem = PROCESS_MEMORY_COUNTERS_EX {
            cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
            ..Default::default()
        };
        let mut io = IO_COUNTERS::default();
        let (mut cycles, mut handles, mut hook_cycles, mut hook_cpu) = (0, 0, 0, 0);
        GetProcessMemoryInfo(h, std::ptr::from_mut(&mut mem).cast(), mem.cb).unwrap();
        GetProcessHandleCount(h, &mut handles).unwrap();
        GetProcessIoCounters(h, &mut io).unwrap();
        QueryProcessCycleTime(h, &mut cycles).unwrap();
        GetProcessTimes(
            h,
            &mut times[0],
            &mut times[1],
            &mut times[2],
            &mut times[3],
        )
        .unwrap();
        let cpu = raw(times[2]) + raw(times[3]);
        if let Some(worker) = &observer.worker {
            let t = HANDLE(worker.thread.as_raw_handle());
            GetThreadTimes(
                t,
                &mut times[0],
                &mut times[1],
                &mut times[2],
                &mut times[3],
            )
            .unwrap();
            hook_cpu = raw(times[2]) + raw(times[3]);
            QueryThreadCycleTime(t, &mut hook_cycles).unwrap();
        }
        GetSystemTimes(
            Some(&mut times[0]),
            Some(&mut times[1]),
            Some(&mut times[2]),
        )
        .unwrap();
        Sample {
            at: Instant::now(),
            cpu,
            cycles,
            hook_cpu,
            hook_cycles,
            total: raw(times[1]) + raw(times[2]),
            idle: raw(times[0]),
            writes: io.WriteTransferCount,
            ws: mem.WorkingSetSize / 1024,
            private: mem.PrivateUsage / 1024,
            handles,
        }
    }
}

fn report(before: Sample, after: Sample) -> String {
    let total = after.total.saturating_sub(before.total);
    let idle = after.idle.saturating_sub(before.idle);
    let busy = 100. * total.saturating_sub(idle) as f64 / total.max(1) as f64;
    format!(
        "ms={},cpu_ms={:.4},cycles={},thread_cpu_ms={:.4},thread_cycles={},ws_KiB={},private_KiB={},handles={},write_B={},system_busy_pct={busy:.3}",
        after.at.duration_since(before.at).as_millis(),
        after.cpu.saturating_sub(before.cpu) as f64 / 10000.,
        after.cycles.saturating_sub(before.cycles),
        after.hook_cpu.saturating_sub(before.hook_cpu) as f64 / 10000.,
        after.hook_cycles.saturating_sub(before.hook_cycles),
        after.ws,
        after.private,
        after.handles,
        after.writes.saturating_sub(before.writes)
    )
}

struct TestWindow(HWND);
impl Drop for TestWindow {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

// Keep the test windows responsive during both idle measurements.
fn wait(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        unsafe {
            let left = end.saturating_duration_since(Instant::now()).as_millis();
            let _ = MsgWaitForMultipleObjectsEx(
                None,
                left.max(1) as u32,
                QS_ALLINPUT,
                MWMO_INPUTAVAILABLE,
            );
            let mut message = MSG::default();
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&message);
            }
        }
    }
}

fn create(x: i32) -> TestWindow {
    unsafe {
        let hwnd = CreateWindowExW(
            Default::default(),
            w!("STATIC"),
            w!("LifeOS QA"),
            WS_OVERLAPPEDWINDOW,
            x,
            60,
            156,
            104,
            None,
            None,
            None,
            None,
        )
        .unwrap();
        let _ = ShowWindow(hwnd, if x == 60 { SW_SHOW } else { SW_SHOWNOACTIVATE });
        TestWindow(hwnd)
    }
}

const ROUNDS: usize = 3;
const PER_ROUND: usize = 12;

pub(super) fn run() {
    if crate::desktop::active_desktop().is_err() {
        println!("LIFEOS_FOREGROUND_RESULT unavailable desktop");
        return;
    }
    let (a, b) = (create(60), create(240));
    let expected = std::env::current_exe().unwrap();
    let file = expected.file_name().unwrap().to_str().unwrap();
    let mut observer = Observer::default();
    wait(180);
    let mut interactive = unsafe { GetForegroundWindow() == a.0 };
    let mut results = String::new();
    let (mut pairs, mut received) = (0, 0);
    for enabled in [false, true] {
        if enabled {
            let worker =
                Worker::start(unsafe { GetCurrentProcessId() }).expect("worker unavailable");
            let start = Instant::now();
            while !worker.shared.lock().unwrap().installed {
                assert!(
                    start.elapsed() < Duration::from_secs(3),
                    "WinEvent subscription failed"
                );
                wait(10);
            }
            observer = Observer {
                enabled: true,
                worker: Some(worker),
            };
        }
        let before = sample(&observer);
        wait(15_000);
        let idle = report(before, sample(&observer));
        let before = sample(&observer);
        let mut from = wall();
        let _ = observer.drain(0, from);
        wait(40);
        'series: for _ in 0..ROUNDS {
            for i in 0..PER_ROUND {
                let (here, to) = if i % 2 == 0 { (&a, &b) } else { (&b, &a) };
                // Never try to reclaim the foreground from another application.
                if !interactive || unsafe { GetForegroundWindow() != here.0 } {
                    interactive = false;
                    break 'series;
                }
                unsafe {
                    let _ = SetForegroundWindow(to.0);
                }
                wait(160);
                if unsafe { GetForegroundWindow() != to.0 } {
                    interactive = false;
                    break 'series;
                }
            }
            let until = wall();
            let (events, complete) = observer.drain(from, until);
            if enabled {
                assert!(events
                    .iter()
                    .all(|e| e.1 == 0 && e.2.eq_ignore_ascii_case(file)));
                assert!(events.windows(2).all(|p| p[0].0 < p[1].0));
                received += events.len();
                pairs += usize::from(complete && events.len() == PER_ROUND);
            } else {
                assert_eq!((events, complete), (vec![], false));
            }
            from = until;
        }
        let active = report(before, sample(&observer));
        let arm = if enabled { "on" } else { "off" };
        results.push_str(&format!(" {arm}_idle[{idle}] {arm}_switch[{active}]"));
    }
    let shared = observer.worker.as_ref().unwrap().shared.clone();
    observer.set(false);
    let stop = Instant::now();
    while shared.lock().unwrap().installed {
        assert!(
            stop.elapsed() < Duration::from_secs(3),
            "hook failed to stop"
        );
        wait(10);
    }
    assert_eq!(observer.drain(1000, 3000), (vec![], false));
    let status = if interactive {
        "interactive"
    } else {
        "unavailable activation"
    };
    println!(
        "LIFEOS_FOREGROUND_RESULT {status} rounds={pairs}/{ROUNDS} observed={received}/{}{results}",
        ROUNDS * PER_ROUND
    );
    if interactive {
        // A delayed notification should invalidate that interval. Report all
        // losses, but require at least one complete A→B→A sequence.
        assert!(pairs > 0, "no complete synthetic foreground interval");
    }
}
