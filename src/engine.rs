//! Windows session actor. Commands and capture are serialized. Navigation may
//! skip stale decodes, but mutations keep their original, explicit frame IDs.
use crate::{
    capture::Grabber,
    host,
    model::now,
    ocr,
    store::{Entry, Store},
};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc::*,
        Arc,
    },
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::HWND,
    System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED},
    UI::WindowsAndMessaging::GetWindowThreadProcessId,
};
pub type Target = (isize, String, String);
pub enum Cmd {
    Windows,
    Start(Target, bool, u64),
    Pause,
    Read(u64),
    Thumb(u64, u64),
    Star(u64),
    Remove(Vec<u64>),
}
pub enum Event {
    Windows(Vec<Target>),
    List(Vec<Entry>, u64),
    Saved(Entry, u64),
    Preview(u64, u32, u32, Vec<u8>),
    Frame(u64, u32, u32, Vec<u8>),
    Status(String),
    Gpu(String),
    Ocr(String),
    Error(String),
    Stopped,
}
pub struct Link {
    tx: Sender<Cmd>,
    pub rx: Receiver<Event>,
    generation: Arc<AtomicU64>,
    wanted: Arc<AtomicU64>,
}
impl Link {
    pub fn send(&self, cmd: Cmd) {
        if crate::probe::enabled() && matches!(cmd, Cmd::Windows | Cmd::Start(..)) {
            return;
        }
        match &cmd {
            Cmd::Pause => {
                self.generation.fetch_add(1, Ordering::SeqCst);
            }
            Cmd::Read(id) => {
                self.wanted.store(*id, Ordering::Relaxed);
            }
            _ => {}
        }
        let _ = self.tx.send(cmd);
    }
    pub fn start(&self, t: Target, ocr: bool) {
        let epoch = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        self.send(Cmd::Start(t, ocr, epoch))
    }
    pub fn open(test_home: Option<PathBuf>) -> Self {
        let (tx, commands) = channel();
        let (events, rx) = channel();
        let generation = Arc::new(AtomicU64::new(0));
        let wanted = Arc::new(AtomicU64::new(0));
        let epoch = generation.clone();
        let desired = wanted.clone();
        std::thread::spawn(move || {
            let outcome = mta(|| {
                let home = match test_home {
                    Some(p) => p,
                    None => PathBuf::from(
                        std::env::var_os("LOCALAPPDATA").ok_or("找不到 LOCALAPPDATA")?,
                    )
                    .join("LifeOS"),
                };
                let mut store = Store::open(home)?;
                if let Err(e) = store.prune(7, 2048) {
                    let _ = events.send(Event::Error(e));
                }
                worker(&mut store, commands, &events, epoch, desired);
                Ok(())
            });
            if let Err(e) = outcome {
                let _ = events.send(Event::Error(e));
                let _ = events.send(Event::Stopped);
            }
        });
        Self {
            tx,
            rx,
            generation,
            wanted,
        }
    }
}
pub fn mta<T>(f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.map_err(|e| e.to_string())?;
    let result = f();
    unsafe { RoUninitialize() };
    result
}
fn pid(id: isize) -> u32 {
    let mut p = 0;
    unsafe {
        GetWindowThreadProcessId(HWND(id as _), Some(&mut p));
    }
    p
}
struct Active {
    handle: isize,
    process: u32,
    app: String,
    ocr: bool,
    epoch: u64,
    grabber: Option<Grabber>,
    last: Instant,
}
fn worker(
    store: &mut Store,
    rx: Receiver<Cmd>,
    tx: &Sender<Event>,
    generation: Arc<AtomicU64>,
    wanted: Arc<AtomicU64>,
) {
    let send = |e| {
        let _ = tx.send(e);
    };
    let list = |s: &Store| send(Event::List(s.list(), s.bytes()));
    let mut active: Option<Active> = None;
    let mut status = String::new();
    let mut set = |s: String| {
        if status != s {
            status = s.clone();
            send(Event::Status(s));
        }
    };
    let mut last_id = now().saturating_sub(1);
    let mut recorded = 0u64;
    let mut reported = Instant::now();
    list(store);
    loop {
        let wait = if active.is_some() {
            Duration::from_millis(180)
        } else {
            Duration::from_secs(3600)
        };
        match rx.recv_timeout(wait) {
            Err(RecvTimeoutError::Disconnected) => break,
            Ok(Cmd::Pause) => {
                if let Some(g) = active.take().and_then(|a| a.grabber) {
                    send(Event::Gpu(format!(
                        "{} · 写入 {recorded} 帧（本次运行）",
                        g.status()
                    )));
                }
                set("已暂停".into());
                send(Event::Stopped);
            }
            Ok(Cmd::Start((handle, app, _), ocr, epoch)) => {
                active = Some(Active {
                    handle,
                    process: pid(handle),
                    app,
                    ocr,
                    epoch,
                    grabber: None,
                    last: Instant::now() - Duration::from_secs(5),
                });
                send(Event::Ocr(if ocr { "等待首帧" } else { "关闭" }.into()));
                set("等待选定窗口进入前台".into());
            }
            Ok(Cmd::Windows) => send(Event::Windows(host::windows())),

            Ok(Cmd::Thumb(key, id)) => {
                if key != wanted.load(Ordering::Relaxed) {
                    continue;
                }
                if let Ok((w, h, b)) = store.image(id, true) {
                    send(Event::Preview(id, w, h, b));
                }
            }
            Ok(Cmd::Read(id)) => {
                if id != wanted.load(Ordering::Relaxed) || id == 0 {
                    continue;
                }
                match store.load(id) {
                    Ok((w, h, b)) => {
                        if wanted.load(Ordering::Relaxed) == id {
                            send(Event::Frame(id, w, h, b));
                        }
                    }
                    Err(e) => send(Event::Error(e)),
                }
            }
            Ok(Cmd::Star(id)) => {
                if let Err(e) = store.star(id) {
                    send(Event::Error(e))
                }
                list(store);
            }
            Ok(Cmd::Remove(ids)) => {
                for id in ids {
                    if let Err(e) = store.delete(id) {
                        send(Event::Error(e));
                        break;
                    }
                }
                list(store);
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
        let Some(a) = active.as_mut() else { continue };
        if a.epoch != generation.load(Ordering::SeqCst) {
            active = None;
            continue;
        }
        if a.process == 0 || pid(a.handle) != a.process {
            active = None;
            send(Event::Stopped);
            set("目标已关闭，请重新选择".into());
            continue;
        }
        if !host::valid(a.handle, &a.app) {
            if let Some(g) = a.grabber.take() {
                send(Event::Gpu(format!(
                    "{} · 写入 {recorded} 帧（本次运行）",
                    g.status()
                )));
            }
            set(format!("等待前台  ·  {}", a.app));
            continue;
        }
        if a.grabber.is_none() {
            match Grabber::new(a.handle) {
                Ok(g) => {
                    send(Event::Gpu(g.status()));
                    a.grabber = Some(g);
                    set(format!("记录中  ·  {}", a.app));
                }
                Err(e) => {
                    if !host::valid(a.handle, &a.app) {
                        continue;
                    }
                    send(Event::Error(e));
                    active = None;
                    send(Event::Stopped);
                    set("采集初始化失败".into());
                    continue;
                }
            }
        }
        if a.last.elapsed() < Duration::from_millis(900) {
            continue;
        }
        let Ok((target, app, title)) = host::eligible() else {
            continue;
        };
        if target != a.handle || app != a.app {
            continue;
        }
        let g = a.grabber.as_mut().unwrap();
        let prev_mode = g.uses_compute();
        let frame = g.poll();
        if prev_mode != g.uses_compute() || reported.elapsed() >= Duration::from_secs(3) {
            send(Event::Gpu(format!(
                "{} · 写入 {recorded} 帧（本次运行）",
                g.status()
            )));
            reported = Instant::now();
        }
        let (w, h, b) = match frame {
            Ok(Some(v)) => v,
            Ok(None) => continue,
            Err(e) => {
                a.grabber = None;
                if host::valid(target, &app) {
                    active = None;
                    send(Event::Stopped);
                    send(Event::Error(e));
                    set("采集中断".into());
                }
                continue;
            }
        };
        a.last = Instant::now();
        let id = now().max(last_id + 1);
        last_id = id;
        let text = if a.ocr {
            match ocr::recognize(w, h, &b) {
                Ok(t) => {
                    send(Event::Ocr(format!(
                        "Windows OCR · 最近识别 {} 字",
                        t.chars().count()
                    )));
                    t
                }
                Err(e) => {
                    send(Event::Ocr(e));
                    a.ocr = false;
                    String::new()
                }
            }
        } else {
            String::new()
        };
        if generation.load(Ordering::SeqCst) != a.epoch
            || pid(target) != a.process
            || host::eligible().ok() != Some((target, app.clone(), title.clone()))
        {
            a.grabber = None;
            continue;
        }
        let e = Entry {
            id,
            app,
            title,
            w,
            h,
            star: false,
            text,
        };
        let before = store.len();
        if let Err(err) = store.save(e.clone(), &b).and_then(|_| store.prune(7, 2048)) {
            active = None;
            send(Event::Stopped);
            send(Event::Error(err));
            set("写入已停止".into());
            list(store);
            continue;
        }
        recorded += 1;
        reported = Instant::now();
        send(Event::Gpu(format!(
            "{} · 本次运行写入 {recorded} 帧",
            g.status()
        )));
        if store.len() != before + 1 {
            list(store)
        } else {
            send(Event::Saved(e, store.bytes()));
        }
    }
}
