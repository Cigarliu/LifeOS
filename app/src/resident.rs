use crate::{
    archive::Archive,
    border::{Border, ALLOWED, KEEP},
    capture::{Indexer, Recorder, Replay},
    native,
    storage::{self, Retention},
};
use lifeos::Res;
use serde_json::{json, Value};
use std::{
    ffi::{CStr, CString},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender},
        OnceLock,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
extern "C" {
    fn shell(
        page: *const i8,
        folder: *const u16,
        qa: *const u16,
        cb: extern "C" fn(*const i8),
        report: Option<extern "C" fn(u32, i32)>,
        select: Option<extern "C" fn(*const u16, usize)>,
    ) -> i32;
    fn startup_setting(op: i32) -> i32;
    fn has_identity() -> i32;
    fn request_border(serial: u32, ask: i32) -> i32;
    fn border_notice(code: i32);
    fn unique_instance() -> i32;
    fn post_json(text: *const i8);
    fn update_tray(paused: i32, failure: i32);
    fn copy_text(text: *const i8);
}
static TX: OnceLock<Sender<Value>> = OnceLock::new();
static SEARCH: AtomicU64 = AtomicU64::new(0);
static INTERRUPT: AtomicBool = AtomicBool::new(false);
pub fn cancelled() -> bool {
    INTERRUPT.load(Ordering::Acquire)
}
pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}
fn post(v: Value) {
    if let Ok(s) = CString::new(v.to_string()) {
        unsafe { post_json(s.as_ptr()) }
    }
}
extern "C" fn report_consent(serial: u32, status: i32) {
    if let Some(tx) = TX.get() {
        let _ = tx.send(json!({"cmd":"_wgc","serial":serial,"status":status}));
    }
}
extern "C" fn folder_selected(p: *const u16, n: usize) {
    if p.is_null() || n == 0 || n > 32767 {
        return;
    }
    if let (Some(tx), Ok(dir)) = (
        TX.get(),
        String::from_utf16(unsafe { std::slice::from_raw_parts(p, n) }),
    ) {
        let _ = tx.send(json!({"cmd":"_folder","dir":dir}));
    }
}
extern "C" fn message(ptr: *const i8) {
    if ptr.is_null() {
        return;
    }
    if let Ok(mut v) = serde_json::from_slice::<Value>(unsafe { CStr::from_ptr(ptr) }.to_bytes()) {
        // Web content must never supply the trusted native grant result.
        if matches!(v["cmd"].as_str(), Some("_wgc" | "_folder")) {
            return;
        }
        if matches!(
            v["cmd"].as_str(),
            Some("find" | "cancelFind" | "hide" | "lock" | "exit" | "erase")
        ) {
            let n = SEARCH.fetch_add(1, Ordering::AcqRel) + 1;
            if v["cmd"] == "cancelFind" {
                return;
            }
            v["revision"] = json!(n);
        }
        if matches!(v["cmd"].as_str(), Some("show" | "lock" | "pause" | "exit")) {
            INTERRUPT.store(true, Ordering::Release)
        }
        if let Some(tx) = TX.get() {
            let _ = tx.send(v);
        }
    }
}
struct State {
    border: Border,
    announce_grant: bool,
    record: Option<Recorder>,
    replay: Option<Replay>,
    idx: Indexer,
    db: Archive,
    root: PathBuf,
    path: PathBuf,
    retention: Retention,
    shown: bool,
    paused: bool,
    locked: bool,
    started: bool,
    diag: Value,
    error: String,
    retry: Instant,
    prune: Instant,
}
impl State {
    fn new(path: PathBuf) -> Res<Self> {
        let root = path.parent().ok_or("无效路径")?.to_owned();
        let path = if path.to_str() == Some(":memory:") {
            path
        } else {
            storage::resolve(&root)?
        };
        let mut db = Archive::open(&path)?;
        let retention = Retention::read(&db)?;
        db.prune(now(), retention.days, retention.gib)?;
        let paused = db.db.one("SELECT v FROM options WHERE id=1", &[])? != 0;
        let enabled = db.db.one("SELECT v FROM options WHERE id=2", &[])? == 0;
        let package = unsafe { has_identity() } == 1;
        let pref = db
            .db
            .one("SELECT v FROM options WHERE id=?", &[Border::key(package)])?;
        let diag = json!({"系统":format!("Windows {} · x64",native::build()),"回放":"等待首次解码","版本":concat!(env!("CARGO_PKG_VERSION")," · ",env!("BUILD_ID"))});
        Ok(Self {
            border: Border::new(package, pref),
            announce_grant: false,
            record: None,
            replay: None,
            idx: Indexer::new(enabled),
            db,
            root,
            path,
            retention,
            shown: false,
            locked: false,
            paused,
            started: false,
            diag,
            error: String::new(),
            retry: Instant::now(),
            prune: Instant::now(),
        })
    }
    fn tray(&self) {
        unsafe {
            update_tray(
                self.paused as _,
                (!self.error.is_empty() && !self.paused) as _,
            )
        }
    }
    fn stop(&mut self) {
        if let Some(session) = self.record.take() {
            if let Err(e) = session.finish(&self.db, &mut self.diag) {
                self.error = e;
            }
        }
        self.tray()
    }
    fn save_border(&self) -> Res<()> {
        self.db.db.exec(
            "INSERT OR REPLACE INTO options VALUES(?,?)",
            &[Border::key(self.border.packaged), self.border.saved()],
        )
    }
    fn request(&mut self, manual: bool) {
        if let Some((serial, ask)) = self.border.begin(manual) {
            self.announce_grant = ask;
            if unsafe { request_border(serial, i32::from(ask)) } == 0 {
                report_consent(serial, 0x80004005u32 as i32);
            }
        }
    }
    fn timeline(&mut self) -> Res<()> {
        if !self.shown {
            return Ok(());
        }
        self.idx.collect(&self.db)?;
        self.diag["本地识别"] = json!(if self.idx.enabled {
            &self.idx.status
        } else {
            "已关闭"
        });
        self.diag["历史库"] = json!(format!(
            "{:.1} MiB · {} 帧",
            self.db.bytes()? as f64 / 1048576.,
            self.db.db.one("SELECT COUNT(*) FROM frames", &[])?
        ));
        let mut v = self.db.timeline()?;
        self.diag["数据"] = json!(format!(
            "本地 DPAPI · {} 天 / {} GiB",
            self.retention.days, self.retention.gib
        ));
        v["prefs"] = json!({"days":self.retention.days,"gib":self.retention.gib,
            "folder":self.path.parent().map(|p|p.to_string_lossy())});
        self.border.report(&mut self.diag);
        v["border"] = self.border.ui();
        v["diag"] = self.diag.clone();
        v["paused"] = json!(self.paused);
        v["ocr"] = json!(self.idx.enabled);
        v["error"] = json!(self.error);
        post(v);
        Ok(())
    }
    fn control(&mut self, v: &Value) -> Res<()> {
        let cmd = v["cmd"].as_str().unwrap_or_default();
        let m = v["m"].as_i64().unwrap_or(-1);
        let t = v["t"].as_i64().unwrap_or_default();
        let id = v["id"].as_i64().unwrap_or_default();
        match cmd {
            "start" => {
                self.started = true;
                if !self.paused && !self.locked {
                    self.request(false);
                }
                if !self.border.awaiting() {
                    unsafe { border_notice(0) }
                }
                self.tray()
            }
            "_wgc" => {
                let serial = v["serial"].as_u64().ok_or("授权序号无效")? as u32;
                let status = v["status"].as_i64().ok_or("授权状态无效")? as i32;
                if self.border.finish(serial, status) {
                    self.retry = Instant::now();
                    unsafe {
                        border_notice(match status {
                            ALLOWED if self.announce_grant => 1,
                            ALLOWED => 0,
                            KEEP => 2,
                            _ => 3,
                        })
                    }
                    self.save_border()?;
                    self.timeline()?;
                }
            }
            "show" => {
                self.shown = true;
                self.stop()
            }
            "lock" => {
                self.locked = true;
                self.stop();
                self.replay = None
            }
            "unlock" => {
                self.locked = false;
                self.retry = Instant::now()
            }
            "hide" => {
                self.shown = false;
                self.replay = None;
                self.retry = Instant::now()
            }
            "pause" => {
                self.paused = !self.paused;
                if self.paused {
                    self.stop()
                }
                self.tray();
                self.retry = Instant::now();
                self.db.db.exec(
                    "INSERT OR REPLACE INTO options VALUES(1,?)",
                    &[self.paused as _],
                )?;
                self.timeline()?;
                if self.shown {
                    post(json!({"message":if self.paused{"已暂停记录"}else{"返回桌面后继续记录"}}))
                }
            }
            _ if !self.shown || self.locked => {}
            "ready" => self.timeline()?,
            "startup" => {
                let op = match v.get("enable") {
                    Some(Value::Bool(on)) => i32::from(*on),
                    None => -1,
                    _ => return Err("无效的启动选项".into()),
                };
                let code = if self.path.to_str() == Some(":memory:") {
                    0
                } else {
                    unsafe { startup_setting(op) }
                };
                post(json!({"type":"startup","code":code}))
            }
            "retention" => {
                let r = Retention::new(
                    v["days"].as_i64().unwrap_or(0),
                    v["gib"].as_i64().unwrap_or(0),
                )?;
                if (r.days < self.retention.days || r.gib < self.retention.gib)
                    && v["confirm"] != true
                {
                    return Err("请确认缩小历史保留范围".into());
                }
                r.save(&self.db)?;
                self.retention = r;
                self.replay = None;
                self.db.prune(now(), r.days, r.gib)?;
                self.timeline()?;
                post(json!({"message":"已更新历史保留范围"}))
            }
            "_folder" if self.path.to_str() != Some(":memory:") => {
                let dir = PathBuf::from(v["dir"].as_str().ok_or("无效目录")?);
                self.replay = None;
                self.idx.collect(&self.db)?;
                post(json!({"type":"move","busy":true}));
                let result = storage::relocate(&self.root, &mut self.path, &mut self.db, &dir);
                let note = match result {
                    Ok(true) => "已迁移并验证本地历史".to_owned(),
                    Ok(false) => "已切换至新库，原文件未能移除，请检查旧目录".to_owned(),
                    Err(e) => format!("迁移未完成，继续使用原库 · {e}"),
                };
                post(json!({"type":"move","busy":false,"message":note}));
                self.timeline()?;
            }
            "requestBorder" => self.request(true),
            "keepBorder" if !self.border.awaiting() => {
                self.border.keep();
                self.save_border()?;
                self.timeline()?;
                post(json!({"message":"下次采集将保留系统黄边"}))
            }
            "ocr" => {
                self.db.db.exec(
                    "INSERT OR REPLACE INTO options VALUES(2,?)",
                    &[self.idx.enabled as _],
                )?;
                self.idx.enabled = !self.idx.enabled;
                self.timeline()?;
                post(
                    json!({"message":if self.idx.enabled{"已开启低频本地识别"}else{"已关闭后台识别"}}),
                )
            }
            "erase" => {
                let all = v["all"].as_bool().ok_or("缺少删除范围")?;
                self.replay = None;
                self.db.erase(if all { 0 } else { now() - 900000 })?;
                self.timeline()?;
                post(json!({"message":"已删除指定范围内的历史"}))
            }
            "clip" => {
                let c =
                    CString::new(v["text"].as_str().unwrap_or("")).map_err(|e| e.to_string())?;
                unsafe { copy_text(c.as_ptr()) };
                post(json!({"message":"已复制到剪贴板"}))
            }
            "star" => {
                self.db.star(m, t, v["add"].as_bool().unwrap_or(false))?;
                post(json!({"type":"stars","stars":self.db.stars()?}))
            }
            "find" => {
                let cancelled = || v["revision"].as_u64() != Some(SEARCH.load(Ordering::Acquire));
                if cancelled() {
                    return Ok(());
                }
                let rows = self.db.find(
                    v["q"].as_str().unwrap_or(""),
                    v["filter"].as_str().unwrap_or(""),
                    &v["aliases"],
                    v["app"].as_str().unwrap_or(""),
                    cancelled,
                )?;
                if !cancelled() {
                    post(json!({"type":"hits","rows":rows,"id":id}))
                }
            }
            "frame" | "text" => {
                if self.replay.is_none() {
                    self.replay = Some(Replay::new()?)
                }
                let replay = self.replay.as_mut().unwrap();
                if cmd == "frame" {
                    post(replay.frame(&self.db, m, t, v["thumb"] == true, id)?)
                } else {
                    post(json!({"type":"text","text":replay.text(&self.db,m,t)?}))
                }
            }
            _ => {}
        }
        Ok(())
    }
    fn work(&mut self) -> Res<()> {
        if self.prune.elapsed() > Duration::from_secs(120) {
            self.db
                .prune(now(), self.retention.days, self.retention.gib)?;
            self.prune = Instant::now()
        }
        if let Some(session) = &mut self.record {
            session.cycle(&mut self.db, &mut self.idx, &mut self.diag)
        } else {
            INTERRUPT.store(false, Ordering::Release);
            let granted = self.border.granted();
            let result = Recorder::open(&mut self.diag, &mut self.border);
            if granted && !self.border.granted() {
                self.save_border()?;
                unsafe { border_notice(3) }
            }
            self.record = Some(result?);
            self.error.clear();
            self.tray();
            Ok(())
        }
    }
    fn serve(&mut self, rx: Receiver<Value>) {
        loop {
            let ready = self.started && !self.shown && !self.paused && !self.locked;
            if ready && self.record.is_none() {
                self.request(false)
            }
            let active = ready && !self.border.awaiting();
            let delay = if active {
                self.retry.saturating_duration_since(Instant::now())
            } else {
                Duration::from_secs(3600)
            };
            match rx.recv_timeout(delay) {
                Ok(v) => {
                    if v["cmd"] == "exit" {
                        break;
                    }
                    if let Err(e) = self.control(&v) {
                        if v["cmd"] == "frame" {
                            post(json!({"type":"frame","id":v["id"],"error":e}))
                        } else if v["cmd"] == "text" {
                            post(json!({"type":"text","text":e}))
                        } else if v["cmd"] == "ready" {
                            fatal(&e)
                        } else {
                            post(json!({"message":e}))
                        }
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(_) if active => {
                    if let Err(e) = self.work() {
                        if !cancelled() {
                            self.error = e
                        }
                        self.stop();
                        self.retry = Instant::now() + Duration::from_secs(12);
                    }
                }
                _ => {}
            }
        }
        self.stop()
    }
}
fn fatal(e: &str) {
    post(
        json!({"type":"timeline","runs":[],"times":[[],[]],"icons":{},"stars":[],"paused":true,"ocr":false,"diag":{"历史库":"无法打开"},"error":e}),
    )
}
pub fn run() -> i32 {
    if unsafe { unique_instance() } != 1 {
        return 0;
    }
    let Some(local) = std::env::var_os("LOCALAPPDATA") else {
        return 1;
    };
    let root = PathBuf::from(local).join("LifeOS").join("Rewind");
    if std::fs::create_dir_all(&root).is_err() {
        return 1;
    }
    let folder = root
        .join("Interface")
        .to_string_lossy()
        .encode_utf16()
        .chain([0])
        .collect::<Vec<_>>();
    let (tx, rx) = mpsc::channel();
    TX.set(tx.clone()).unwrap();
    let worker = std::thread::spawn(move || match State::new(root.join("history.db")) {
        Ok(mut s) => s.serve(rx),
        Err(e) => {
            while let Ok(v) = rx.recv() {
                match v["cmd"].as_str() {
                    Some("start") => unsafe {
                        border_notice(0);
                        update_tray(1, 1)
                    },
                    Some("ready") => fatal(&e),
                    Some("exit") => break,
                    _ => {}
                }
            }
        }
    });
    let page = CString::new(include_str!("../ui/index.html")).unwrap();
    let result = unsafe {
        shell(
            page.as_ptr(),
            folder.as_ptr(),
            [0u16].as_ptr(),
            message,
            Some(report_consent),
            Some(folder_selected),
        )
    };
    INTERRUPT.store(true, Ordering::Release);
    SEARCH.fetch_add(1, Ordering::AcqRel);
    let _ = tx.send(json!({"cmd":"exit"}));
    if worker.join().is_err() {
        return 1;
    }
    result
}

#[cfg(test)]
#[test]
#[ignore = "Requires a Windows desktop, WebView2 and system AV decoder"]
fn native_ui_roundtrip() {
    use crate::{
        archive::Sample,
        native::integration::{idr, patch},
    };
    // The host receives an isolated in-memory archive. The engine never receives
    // a start command. Capture cannot become active even if the test hides the UI.
    let (tx, rx) = mpsc::channel();
    TX.set(tx.clone()).unwrap();
    let worker = std::thread::spawn(move || {
        let mut s = State::new(":memory:".into()).unwrap();
        s.shown = true;
        s.replay = Some(Replay::new().unwrap());
        let a = now() - 4500;
        for (m, t, key, code) in [
            (0, a, a, idr(36)),
            (0, a + 2000, a, patch(195)),
            (1, a, a, idr(115)),
        ] {
            let app = s.db.label(format!("demo{m}"), String::new).unwrap();
            let row = Sample {
                m,
                t,
                until: if m == 1 { a + 4000 } else { t + 2000 },
                app,
                size: (128, 96),
                hevc: false,
            };
            s.db.store(&row, key, None, &code).unwrap();
        }
        s.db.annotate(0, a + 2000, "needle").unwrap();
        s.serve(rx);
        assert!(!s.started && s.record.is_none());
        assert_eq!(s.db.db.one("SELECT COUNT(*) FROM frames", &[]).unwrap(), 0);
        assert_eq!(
            s.db.db
                .one("SELECT v FROM options WHERE id=1", &[])
                .unwrap(),
            1
        );
    });
    let html = include_str!("../ui/index.html").replace(
        "</script>",
        &(include_str!("../qa/roundtrip.js").to_owned() + "\n</script>"),
    );
    let page = CString::new(html).unwrap();
    let folder = std::env::current_dir()
        .unwrap()
        .join("target/qa-bridge")
        .to_string_lossy()
        .encode_utf16()
        .chain([0])
        .collect::<Vec<_>>();
    let mode = "bridge".encode_utf16().chain([0]).collect::<Vec<_>>();
    let code = unsafe {
        shell(
            page.as_ptr(),
            folder.as_ptr(),
            mode.as_ptr(),
            message,
            None,
            None,
        )
    };
    let _ = tx.send(json!({"cmd":"exit"}));
    worker.join().unwrap();
    assert_eq!(code, 0);
    println!("Production bridge verified: DPAPI, SQLite, real MF pictures on two tracks, seek, OCR query, star, pause, erase.");
}

#[cfg(test)]
#[test]
fn opt_in_startup_round_trip_in_volatile_non_startup_key() {
    extern "C" {
        fn test_startup_entry() -> i32;
    }
    assert_eq!(unsafe { test_startup_entry() }, 0);
}
