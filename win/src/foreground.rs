//! Optional foreground observations only. The worker sleeps on the hook's
//! message queue and a stop event. Nothing here captures pixels or input.
use std::{
    cell::Cell,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};
use windows::{
    core::PWSTR,
    Win32::{
        Foundation::{CloseHandle, FILETIME, HANDLE, HWND, WAIT_OBJECT_0},
        Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONULL},
        System::{
            SystemInformation::GetTickCount64,
            Threading::{
                CreateEventW, GetProcessTimes, OpenProcess, QueryFullProcessImageNameW, SetEvent,
                PROCESS_QUERY_LIMITED_INFORMATION,
            },
        },
        UI::{
            Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK},
            WindowsAndMessaging::*,
        },
    },
};

pub type Switch = (i64, usize, String);
const CAP: usize = 64;
const MAX_AGE_MS: u32 = 250;

fn wall() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

#[derive(Default)]
struct Window {
    start: i64,
    tick: u64,
    entries: Vec<Switch>,
    lost: bool,
}

impl Window {
    fn stage(&mut self, event: Option<Switch>) {
        if let Some(item) = event {
            if !self.lost
                && self.entries.len() < CAP
                && item.0 >= self.start
                && self.entries.last().is_none_or(|last| item.0 > last.0)
            {
                self.entries.push(item);
                return;
            }
        }
        // Ambiguous ordering, missed identity or overload. Never splice
        // the surviving ends into an apparently complete sequence.
        self.lost = true;
        self.entries.clear();
    }

    fn drain(&mut self, from: i64, until: i64, tick: u64) -> (Vec<Switch>, bool) {
        let duration = until.saturating_sub(from);
        let valid = !self.lost
            && self.start == from
            && from > 0
            && (1..=4000).contains(&duration)
            && tick >= self.tick
            && (tick - self.tick).abs_diff(duration as u64) <= 80
            && self
                .entries
                .iter()
                .all(|item| (from..until).contains(&item.0));
        self.tick = tick;
        self.start = until;
        self.lost = false;
        if valid {
            (std::mem::take(&mut self.entries), true)
        } else {
            self.entries.clear();
            (vec![], false)
        }
    }
}

#[derive(Clone, Copy)]
struct Raw {
    hwnd: HWND,
    thread: u32,
    tick: u32,
}

thread_local! {
    static PENDING: Cell<Option<Raw>> = const { Cell::new(None) };
    static MISSED: Cell<bool> = const { Cell::new(false) };
}

// OUTOFCONTEXT callbacks are on the installing thread. One unstable or
// superseded HWND invalidates the interval. No locks, IPC or app inspection
// on this (potentially reentrant) callback.
unsafe extern "system" fn notice(
    _: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    object: i32,
    child: i32,
    thread: u32,
    tick: u32,
) {
    if event != EVENT_SYSTEM_FOREGROUND {
        return;
    }
    if object != 0
        || child != 0
        || thread == 0
        || hwnd.is_invalid()
        || PENDING.replace(Some(Raw { hwnd, thread, tick })).is_some()
    {
        MISSED.set(true);
    }
}

fn name(path: &[u16]) -> Option<String> {
    let index = path.iter().rposition(|&ch| ch == b'\\' as u16)?;
    let leaf = String::from_utf16(&path[index + 1..]).ok()?;
    (leaf.len() > 4
        && leaf.len() <= 96
        && leaf.get(leaf.len() - 4..)?.eq_ignore_ascii_case(".exe")
        && !leaf.contains(['/', ':', ';', '@', '<', '>'])
        && !leaf.chars().any(|c| c.is_control()
            || matches!(c,'\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{200b}'..='\u{200f}' | '\u{feff}')))
    .then_some(leaf)
}

fn moment(now: i64, tick: u32, raw: u32) -> Option<i64> {
    let age = tick.wrapping_sub(raw);
    (age <= MAX_AGE_MS && now > age as i64).then(|| now - age as i64)
}

unsafe fn identity(raw: Raw) -> Option<(u32, usize)> {
    let mut pid = 0;
    if GetForegroundWindow() != raw.hwnd
        || GetWindowThreadProcessId(raw.hwnd, Some(&mut pid)) != raw.thread
        || pid == 0
        || !IsWindowVisible(raw.hwnd).as_bool()
        || IsIconic(raw.hwnd).as_bool()
        || !(1..=2).contains(&GetSystemMetrics(SM_CMONITORS))
    {
        return None;
    }
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let monitor = MonitorFromWindow(raw.hwnd, MONITOR_DEFAULTTONULL);
    if !GetMonitorInfoW(monitor, &mut info).as_bool() {
        return None;
    }
    Some((pid, usize::from(info.dwFlags & MONITORINFOF_PRIMARY == 0)))
}

// Never read a title, text or icon. Verify the owner and monitor both
// before and after taking the process snapshot. A dead or replaced HWND
// cannot be used to infer a switch from its numeric handle alone.
unsafe fn resolve(raw: Raw) -> Option<Switch> {
    let at = moment(wall(), GetTickCount64() as u32, raw.tick)?;
    crate::desktop::active_desktop().ok()?;
    let (pid, lane) = identity(raw)?;
    let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
    let mut path = [0u16; 1024];
    let mut len = path.len() as u32;
    let mut times = [FILETIME::default(); 4];
    let ok = GetProcessTimes(
        process,
        &mut times[0],
        &mut times[1],
        &mut times[2],
        &mut times[3],
    )
    .is_ok()
        && QueryFullProcessImageNameW(
            process,
            Default::default(),
            PWSTR(path.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
    let _ = CloseHandle(process);
    let created = (u64::from(times[0].dwHighDateTime) << 32) | u64::from(times[0].dwLowDateTime);
    let since_epoch = (created / 10_000).checked_sub(11_644_473_600_000)?;
    if !ok
        || len as usize >= path.len()
        || since_epoch >= at as u64
        || identity(raw)? != (pid, lane)
        || (GetTickCount64() as u32).wrapping_sub(raw.tick) > MAX_AGE_MS
    {
        return None;
    }
    Some((at, lane, name(&path[..len as usize])?))
}

#[derive(Default)]
struct Shared {
    window: Window,
    installed: bool,
}

unsafe fn pump(stop: HANDLE, state: &Mutex<Shared>, pid: u32) {
    let mut message = MSG::default();
    let _ = PeekMessageW(&mut message, None, 0, 0, PM_NOREMOVE);
    let hook = SetWinEventHook(
        EVENT_SYSTEM_FOREGROUND,
        EVENT_SYSTEM_FOREGROUND,
        None,
        Some(notice),
        pid,
        0,
        WINEVENT_OUTOFCONTEXT,
    );
    if hook.0.is_null() {
        return;
    }
    if let Ok(mut state) = state.lock() {
        state.installed = true;
    }
    loop {
        let wait =
            MsgWaitForMultipleObjectsEx(Some(&[stop]), u32::MAX, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
        if wait.0 != WAIT_OBJECT_0.0 + 1 {
            break;
        }
        // No windows on this private thread. Let Windows deliver queued
        // out-of-context notifications before touching any referenced HWND.
        if PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() && message.message == WM_QUIT
        {
            break;
        }
        let missed = MISSED.replace(false);
        let candidate = PENDING.take();
        if !missed && candidate.is_none() {
            continue;
        }
        let Ok(state_guard) = state.lock() else { break };
        if state_guard.window.lost {
            continue;
        }
        drop(state_guard);
        let item = if missed {
            None
        } else {
            candidate.and_then(|raw| resolve(raw))
        };
        let Ok(mut state) = state.lock() else { break };
        state.window.stage(item);
    }
    let _ = UnhookWinEvent(hook);
    if let Ok(mut state) = state.lock() {
        *state = Shared::default();
    }
}

struct Worker {
    #[cfg(test)]
    thread: std::thread::JoinHandle<()>,
    shared: Arc<Mutex<Shared>>,
    stop: Arc<OwnedHandle>,
}

impl Worker {
    fn start(pid: u32) -> Option<Self> {
        // SAFETY: CreateEventW returns an owned kernel handle on success.
        // The Arc keeps it live until the private pump exits.
        let stop = Arc::new(unsafe {
            OwnedHandle::from_raw_handle(CreateEventW(None, true, false, None).ok()?.0)
        });
        let shared = Arc::new(Mutex::new(Shared::default()));
        let (state, event) = (shared.clone(), stop.clone());
        let _thread = std::thread::Builder::new()
            .name("lifeos-foreground".into())
            .spawn(move || unsafe { pump(HANDLE(event.as_raw_handle()), &state, pid) })
            .ok()?;
        Some(Self {
            shared,
            stop,
            #[cfg(test)]
            thread: _thread,
        })
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        // Non-blocking teardown. The old queue is unreachable from the next
        // recording, even if a process query is still finishing on shutdown.
        unsafe {
            let _ = SetEvent(HANDLE(self.stop.as_raw_handle()));
        }
    }
}

#[derive(Default)]
pub struct Observer {
    enabled: bool,
    worker: Option<Worker>,
}

impl Observer {
    pub fn set(&mut self, enabled: bool) {
        if enabled != self.enabled {
            self.enabled = enabled;
            self.worker = if enabled { Worker::start(0) } else { None };
        }
    }
    pub fn drain(&self, from: i64, until: i64) -> (Vec<Switch>, bool) {
        if let Some(worker) = &self.worker {
            if let Ok(mut state) = worker.shared.try_lock() {
                if state.installed {
                    return state.window.drain(from, until, unsafe { GetTickCount64() });
                }
            }
        }
        (vec![], false)
    }
}

#[cfg(test)]
mod trial;

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(at: i64) -> Switch {
        (at, 0, "Editor.exe".into())
    }

    #[test]
    fn expiry_wrap_and_leaf_only() {
        assert_eq!(moment(10_001, 5, u32::MAX - 2), Some(9993));
        assert_eq!(moment(10_001, 0, 1), None);
        assert_eq!(moment(10_001, 800, 500), None);
        let parse = |s: &str| name(&s.encode_utf16().collect::<Vec<_>>());
        assert_eq!(parse(r"C:\test\编辑器.EXE").as_deref(), Some("编辑器.EXE"));
        assert!(parse("app.exe").is_none());
        assert!(parse(r"C:\s\a@b.exe").is_none());
        assert!(parse("C:\\s\\a\u{202e}b.exe").is_none());
        assert!(parse("C:\\s\\a.exe\n.exe").is_none());
        assert!(parse(r"C:\s\name.wav").is_none());
        assert!(parse(r"C:\s\中文中文中文").is_none());
    }

    #[test]
    fn observer_is_optional_and_rearms_after_a_gap() {
        let mut observer = Observer::default();
        observer.set(false);
        assert!(observer.worker.is_none());
        assert_eq!(observer.drain(1000, 3000), (vec![], false));
        let mut w = Window::default();
        assert_eq!(w.drain(0, 1000, 10), (vec![], false));
        w.stage(Some(sample(1250)));
        w.stage(Some(sample(1900)));
        assert_eq!(
            w.drain(1000, 3000, 2010),
            (vec![sample(1250), sample(1900)], true)
        );
        w.stage(Some(sample(3200)));
        assert_eq!(w.drain(5000, 7000, 6010), (vec![], false));
        assert_eq!(w.drain(7000, 9000, 8010), (vec![], true));
        w.stage(Some(sample(9500)));
        assert_eq!(w.drain(9000, 11000, 12010), (vec![], false));
    }

    #[test]
    fn untrusted_or_delayed_events_do_not_bridge() {
        for rejected in [
            None,
            Some(sample(999)),
            Some(sample(1001)),
            Some(sample(1000)),
            Some(sample(3000)),
        ] {
            let mut w = Window::default();
            let _ = w.drain(0, 1000, 10);
            w.stage(Some(sample(1001)));
            w.stage(rejected);
            assert_eq!(w.drain(1000, 3000, 2010), (vec![], false));
        }
    }

    #[test]
    fn flood_has_no_residual_prefix() {
        let mut w = Window::default();
        let _ = w.drain(0, 1000, 10);
        for n in 0..100_000 {
            w.stage(Some(sample(1000 + n)));
            assert!(w.entries.len() <= CAP);
        }
        assert_eq!(w.drain(1000, 3000, 2010), (vec![], false));
        assert!(w.entries.capacity() <= CAP);
    }

    #[test]
    #[ignore = "interactive Windows session, creates two synthetic windows"]
    fn windows_foreground_roundtrip() {
        super::trial::run();
    }
}
