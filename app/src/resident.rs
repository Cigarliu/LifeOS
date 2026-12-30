use crate::ui::shell::{
    border_notice, copy_text, post_json, request_border, shell, unique_instance, update_tray,
};
use crate::{
    archive::Archive,
    border::{Border, ALLOWED, KEEP},
    capture::{Indexer, Recorder, Replay},
    lab, native,
    storage::{self, Retention},
};
use lifeos::Res;
use lifeos_win::{consent::has_identity, settings::startup_setting};
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender},
        OnceLock,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
static TX: OnceLock<Sender<Value>> = OnceLock::new();
// Only the serial history worker advances the active page. Native drops replies
// from previous windows, even when a slow seek finishes after Esc and reopen.
static PAGE: AtomicU64 = AtomicU64::new(0);
fn ask_epoch() -> &'static std::sync::Arc<AtomicU64> {
    static EPOCH: OnceLock<std::sync::Arc<AtomicU64>> = OnceLock::new();
    EPOCH.get_or_init(Default::default)
}
static WINDOW: AtomicU64 = AtomicU64::new(0);
static SEARCH: AtomicU64 = AtomicU64::new(0);
static VIEW_EPOCH: AtomicU64 = AtomicU64::new(0);
static DESIRED: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];
static INTERRUPT: AtomicBool = AtomicBool::new(false);
#[cfg(feature = "acceptance")]
pub fn cancel_coverage() {
    INTERRUPT.store(true, Ordering::Release);
}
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
    post_to(v, PAGE.load(Ordering::Acquire) as u32)
}
fn post_to(v: Value, page: u32) {
    post_json(v, page)
}
pub fn ocr_ready() {
    if let Some(tx) = TX.get() {
        let _ = tx.send(json!({"cmd":"_ocrReady"}));
    }
}
pub fn ocr_reply(id: i64, text: &str) {
    post(json!({"type":"text","id":id,"text":text}))
}
extern "C" fn report_consent(serial: u32, status: i32) {
    if let Some(tx) = TX.get() {
        let _ = tx.send(json!({"cmd":"_wgc","serial":serial,"status":status}));
    }
}
fn folder_selected(p: &[u16]) {
    if p.is_empty() || p.len() > 32767 {
        return;
    }
    if let (Some(tx), Ok(dir)) = (TX.get(), String::from_utf16(p)) {
        let _ = tx.send(json!({"cmd":"_folder","dir":dir}));
    }
}
fn message(mut v: Value) {
    if v["cmd"] == "askInput" {
        if !crate::ask::interrupt(&v, ask_epoch().load(Ordering::Acquire)) {
            post(json!({"type":"askRejected","id":v["id"],"q":v["q"],"inputId":v["inputId"]}));
        }
        return;
    }
    if v["cmd"] == "visualDecision" {
        crate::ask::visual_decision(ask_epoch().load(Ordering::Acquire), &v);
        return;
    }
    // View actions must never supply the trusted native grant result.
    if matches!(v["cmd"].as_str(), Some("_wgc" | "_folder" | "_ocrReady")) {
        return;
    }
    if matches!(
        v["cmd"].as_str(),
        Some(
            "ask"
                | "cancelAsk"
                | "lock"
                | "exit"
                | "erase"
                | "moveApproved"
                | "retention"
                | "privacy"
                | "modelSave"
        )
    ) || (v["cmd"] == "chatStore"
        && matches!(
            v["op"].as_str(),
            Some("delete" | "clear" | "forget" | "clearMemories")
        ))
    {
        let generation = ask_epoch().fetch_add(1, Ordering::AcqRel) + 1;
        if v["cmd"] != "ask" {
            crate::ask::reset();
        } else if v["consent"] != true {
            crate::ask::revoke();
        }
        if v["cmd"] == "cancelAsk" {
            return;
        }
        v["askRevision"] = json!(generation);
    }
    if matches!(
        v["cmd"].as_str(),
        Some("window" | "show" | "hide" | "lock" | "exit" | "erase" | "moveApproved" | "retention")
    ) {
        v["windowRevision"] = json!(WINDOW.fetch_add(1, Ordering::AcqRel) + 1);
    }
    if matches!(
        v["cmd"].as_str(),
        Some(
            "find"
                | "cancelFind"
                | "hide"
                | "lock"
                | "exit"
                | "erase"
                | "moveApproved"
                | "retention"
        )
    ) {
        let n = SEARCH.fetch_add(1, Ordering::AcqRel) + 1;
        if v["cmd"] == "cancelFind" {
            return;
        }
        v["revision"] = json!(n);
    }
    if matches!(
        v["cmd"].as_str(),
        Some("show" | "lock" | "pause" | "exit" | "displayChanged")
    ) {
        INTERRUPT.store(true, Ordering::Release);
        lab::wake();
    }
    if matches!(
        v["cmd"].as_str(),
        Some("show" | "hide" | "lock" | "exit" | "erase" | "moveApproved" | "retention")
    ) {
        VIEW_EPOCH.fetch_add(1, Ordering::AcqRel);
    }
    if v["cmd"] == "frame" {
        let Some(m) = v["m"].as_u64().filter(|&x| x < 2) else {
            return;
        };
        if v["thumb"] != true {
            DESIRED[m as usize].store(v["id"].as_u64().unwrap_or_default(), Ordering::Release);
        }
        v["epoch"] = json!(VIEW_EPOCH.load(Ordering::Acquire));
    }
    if let Some(tx) = TX.get() {
        let _ = tx.send(v);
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
    pending_dir: Option<PathBuf>,
    retention: Retention,
    shown: bool,
    opening: Option<Value>,
    paused: bool,
    locked: bool,
    started: bool,
    backend: i32,
    picking: bool,
    armed: bool,
    report: Option<PathBuf>,
    diag: Value,
    error: String,
    retry: Instant,
    prune: Instant,
    health: crate::health::Recovery,
}
impl State {
    fn new(path: PathBuf) -> Res<Self> {
        let root = path.parent().ok_or("无效路径")?.to_owned();
        let path = if path.to_str() == Some(":memory:") {
            path
        } else {
            crate::privacy::init(&root);
            storage::resolve(&root)?
        };
        let mut db = Archive::open(&path)?;
        let retention = Retention::read(&db)?;
        // Do not defer a user's retention policy indefinitely while paused.
        // A cleanup error is reported separately and retried during idle time.
        let gap = db.recover_gap(now());
        let cleanup = db.prune(now(), retention.days, retention.gib);
        let paused = db.db.one("SELECT v FROM options WHERE id=1", &[])? != 0;
        let enabled = db.db.one("SELECT v FROM options WHERE id=2", &[])? == 0;
        let package = unsafe { has_identity() } == 1;
        let pref = db
            .db
            .one("SELECT v FROM options WHERE id=?", &[Border::key(package)])?;
        let backend = db.db.one("SELECT v FROM options WHERE id=7", &[])?;
        let mut diag = json!({"系统":format!("Windows {} · x64",native::build()),"回放":"等待首次解码","版本":concat!(env!("CARGO_PKG_VERSION")," · ",env!("BUILD_ID"))});
        let prune = match cleanup {
            Ok(()) => Instant::now() + Duration::from_secs(120),
            Err(e) => {
                diag["历史维护异常"] = json!(e);
                Instant::now() + Duration::from_secs(30)
            }
        };
        if let Err(e) = gap {
            diag["上次采集中断标记异常"] = json!(e);
        }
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
            opening: None,
            locked: false,
            paused,
            started: false,
            backend: match backend {
                1..=3 => backend as i32,
                _ => 0,
            },
            picking: false,
            pending_dir: None,
            armed: false,
            report: None,
            diag,
            error: String::new(),
            retry: Instant::now(),
            prune,
            health: Default::default(),
        })
    }
    fn tray(&self) {
        {
            update_tray(
                self.paused as _,
                (!self.error.is_empty() && !self.paused) as _,
            )
        }
    }
    fn interrupt(&mut self, reason: i64) {
        if reason != 1 {
            self.idx.reset();
        }
        if reason != 4 {
            self.health.interrupted();
        }
        let at = now();
        let mut gap_at = at;
        let mut recorded = self.record.as_ref().is_some_and(Recorder::any_committed);
        if let Some(session) = self.record.as_ref() {
            gap_at = session.gap_start(at);
        }
        if reason == 8 {
            if let Some(session) = self.record.take() {
                // No drain, new picture or OCR commit on a blocked pair.
                if let Err(e) = session.privacy_cut(&self.db, gap_at) {
                    self.diag["隐私截断异常"] = json!(e);
                }
            }
        }
        if let Some(mut session) = self.record.take() {
            if let Err(e) = session.finish(&self.db, &mut self.diag) {
                // A partial round also fails the final count check. Preserve
                // the device or storage failure that interrupted that round.
                if reason == 4 && !self.error.is_empty() {
                    self.error.push_str(" · ");
                    self.error.push_str(&e);
                } else {
                    self.error = e;
                }
            }
            recorded |= session.any_committed();
        }
        if self.started {
            if let Err(e) = self.db.mark_stop(gap_at, reason, recorded) {
                self.error = e;
            }
        }
        self.tray()
    }
    fn waiting(&mut self) {
        if self.started && self.record.is_none() {
            let reason = if self.locked {
                3
            } else if self.paused {
                2
            } else if self.shown {
                1
            } else {
                7
            };
            if let Err(e) = self.db.mark_stop(now(), reason, false) {
                self.error = e;
            }
        }
    }
    fn switch(&mut self, path: i32) -> Res<()> {
        if !(1..=3).contains(&path) || self.border.awaiting() {
            return Err("请选择可用的采集方式".into());
        }
        self.db
            .db
            .exec("INSERT OR REPLACE INTO options VALUES(7,?)", &[path as i64])?;
        if path != 3 && (self.backend == 0 || self.border.saved() == 0) {
            self.border.keep();
            self.save_border()?;
        }
        self.border.screens = [0; 2];
        self.backend = path;
        self.error.clear();
        self.retry = Instant::now();
        for k in [
            "采集",
            "采集统计 1",
            "采集统计 2",
            "采集内存",
            "采集核对",
            "资源复用",
            "后台 CPU",
            "采集线程累计 CPU",
            "屏幕 1",
            "屏幕 2",
            "编码格式",
            "WGC 最小间隔",
            "本段平均 CPU",
            "采样提交 P95",
            "本段时长",
            "提交 / 复用",
            "本段视频净量",
            "工作集 / 显存峰值",
            "编码引擎采样峰值",
        ] {
            self.diag.as_object_mut().unwrap().remove(k);
        }
        Ok(())
    }
    fn save_border(&self) -> Res<()> {
        self.db.db.exec(
            "INSERT OR REPLACE INTO options VALUES(?,?)",
            &[Border::key(self.border.packaged), self.border.saved()],
        )
    }
    fn request(&mut self, manual: bool) {
        if self.backend == 0 {
            if !self.picking {
                self.picking = true;
                if request_border(0, 2) == 0 {
                    report_consent(0, 0)
                }
            }
            return;
        }
        if self.backend == 3 {
            return;
        }
        // A different package identity can have no saved decision. Keep the
        // system border until the user explicitly asks in this installation.
        if !manual && self.border.needs_choice() {
            self.border.keep();
            return;
        }
        if let Some((serial, ask)) = self.border.begin(manual) {
            self.announce_grant = ask;
            if request_border(serial, i32::from(ask)) == 0 {
                report_consent(serial, 0x80004005u32 as i32);
            }
        }
    }
    fn timeline(&mut self) -> Res<()> {
        self.opening = None;
        if self.shown && !self.locked {
            post(self.read_timeline()?);
        }
        Ok(())
    }
    fn read_timeline(&mut self) -> Res<Value> {
        self.read_window(None)
    }
    fn read_window(&mut self, center: Option<i64>) -> Res<Value> {
        let started = Instant::now();
        if let Err(e) = self.idx.collect(&self.db) {
            self.diag["上次文字索引异常"] = json!(e);
        }
        self.diag["采集自动恢复"] = json!(self.health.summary());
        if !self.health.last.is_empty() {
            self.diag["上次采集异常"] = json!(self.health.last);
        }
        self.diag["本地识别"] = json!(if self.idx.enabled {
            &self.idx.status
        } else {
            "已关闭"
        });
        let mut v = if let Some(t) = center {
            self.db.timeline_at(t)?
        } else {
            self.db.timeline()?
        };
        v["excluded"] = json!(crate::privacy::rules().unwrap_or_default());
        self.diag["记忆索引"] = json!(match self.db.memory_state() {
            Ok(m) if m["enabled"] == true && m["pending"] == true =>
                "增量构建中 · 未覆盖部分仍可查",
            Ok(m) if m["enabled"] == true => "本地密钥过滤 · 原文核对",
            _ => "候选加速不可用 · 原文检索",
        });
        let frames: usize = v["times"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_array)
            .map(Vec::len)
            .sum();
        self.diag["历史库"] = json!(format!(
            "{:.1} MiB · 当前窗口 {} 帧",
            self.db.bytes()? as f64 / 1048576.,
            frames
        ));
        self.diag["历史读取"] = json!(format!("{} ms", started.elapsed().as_millis()));
        self.diag["数据"] = json!(format!(
            "本地 DPAPI · {} 天 / {} GiB",
            self.retention.days, self.retention.gib
        ));
        let transparency = self.db.db.one(
            "SELECT COALESCE((SELECT v FROM options WHERE id=8),14)",
            &[],
        )?;
        v["prefs"] = json!({"transparency":transparency.clamp(0,35),"days":self.retention.days,"gib":self.retention.gib,
            "folder":self.path.parent().map(|p|p.to_string_lossy())});
        self.border.report(&mut self.diag);
        v["backend"] = json!(self.backend);
        v["report"] = json!(self.report.is_some());
        if self.backend == 3 {
            self.diag["无边框授权"] = json!("DDA · 不使用 WGC 会话")
        }
        v["border"] = self.border.ui();
        v["diag"] = self.diag.clone();
        v["paused"] = json!(self.paused);
        v["ocr"] = json!(self.idx.enabled);
        v["error"] = json!(self.error);
        Ok(v)
    }
    fn laboratory(&mut self) {
        self.interrupt(6);
        let result = lab::run(&self.root);
        if cancelled() {
            self.diag["采集对比"] = json!("已中止");
            lab::complete(-1)
        } else if let Ok(ref file) = result {
            self.report = Some(file.clone());
            self.diag["采集对比"] = json!(file.file_name().unwrap_or_default().to_string_lossy());
            lab::complete(if lab::view(file).is_ok() { 0 } else { -2 })
        } else if let Err(e) = result {
            self.diag["采集对比"] = json!(e);
            lab::complete(-2)
        }
    }
    fn control(&mut self, v: &Value) -> Res<()> {
        let cmd = v["cmd"].as_str().unwrap_or_default();
        let m = v["m"].as_i64().unwrap_or(-1);
        let t = v["t"].as_i64().unwrap_or_default();
        let id = v["id"].as_i64().unwrap_or_default();
        if matches!(cmd, "erase" | "moveApproved") {
            if let Some(page) = v["page"].as_u64().filter(|p| *p > 0) {
                PAGE.store(page, Ordering::Release);
            }
        }
        match cmd {
            "_ocrReady" if self.record.is_none() => self.idx.collect(&self.db)?,
            "start" => {
                self.started = true;
                self.waiting();
                if !self.paused && !self.locked && !self.shown {
                    self.request(false);
                }
                if !self.picking && !self.border.awaiting() {
                    border_notice(0);
                }
                self.tray()
            }
            "_wgc" => {
                let serial = v["serial"].as_u64().ok_or("授权序号无效")? as u32;
                let status = v["status"].as_i64().ok_or("授权状态无效")? as i32;
                if self.picking && serial == 0 {
                    self.picking = false;
                    border_notice(0);
                    self.paused = true;
                    if !self.locked && matches!(status, 2 | 3) {
                        self.switch(status)?;
                        self.paused = false;
                    }
                    self.db.db.exec(
                        "INSERT OR REPLACE INTO options VALUES(1,?)",
                        &[self.paused as _],
                    )?;
                    self.waiting();
                    self.tray();
                    return self.timeline();
                }
                if self.border.finish(serial, status) {
                    self.retry = Instant::now();
                    {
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
            "show" if !self.locked => {
                PAGE.store(v["page"].as_u64().unwrap_or_default(), Ordering::Relaxed);
                self.shown = true;
                if !self.paused {
                    self.interrupt(1)
                }
                // Overlap the indexed timeline read with composition startup.
                // Release the prepared data on hide, lock or any timeline mutation.
                self.opening = self.read_timeline().ok();
            }
            "displayChanged" if self.started && !self.paused && !self.locked && !self.shown => {
                // Windows broadcasts several events for one dock/undock.
                // Drop stale adapters once and wait for the final layout.
                if self.record.is_some() {
                    self.interrupt(10);
                }
                self.retry = Instant::now() + Duration::from_millis(350);
            }
            "lock" => {
                self.opening = None;
                self.pending_dir = None;
                self.armed = false;
                self.locked = true;
                self.interrupt(3);
                self.replay = None
            }
            "unlock" => {
                self.locked = false;
                self.waiting();
                self.retry = Instant::now()
            }
            "hide" => {
                self.opening = None;
                self.idx.reset();
                self.pending_dir = None;
                self.shown = false;
                self.replay = None;
                if std::mem::take(&mut self.armed)
                    && self.started
                    && !self.paused
                    && !self.locked
                    && !cancelled()
                {
                    self.laboratory();
                }
                self.waiting();
                self.retry = Instant::now()
            }
            "pause" => {
                self.armed = false;
                self.paused = !self.paused;
                if self.paused {
                    self.interrupt(2)
                } else {
                    self.waiting()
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
            "privacy"
                if !self.locked
                    && (!self.started || self.shown || self.picking)
                    && self.record.is_none()
                    && self.path.to_str() != Some(":memory:") =>
            {
                if crate::privacy::edit(&self.root)? {
                    self.idx.reset();
                    self.opening = None;
                    let page = v["page"]
                        .as_u64()
                        .unwrap_or_else(|| PAGE.load(Ordering::Acquire));
                    post_to(
                        json!({"type":"privacy","excluded":crate::privacy::rules()?}),
                        page as u32,
                    );
                }
            }
            "chatStore" if !self.locked && (self.shown || v["op"] == "draft") => {
                if self.path.to_str() != Some(":memory:") {
                    let page = PAGE.load(Ordering::Acquire) as u32;
                    crate::ask::store(
                        &self.path,
                        v.clone(),
                        ask_epoch().load(Ordering::Acquire),
                        move |r| post_to(r, page),
                    );
                }
            }
            _ if !self.shown || self.locked => {}
            "modelConfig" | "modelSave" | "modelList" | "modelTest" => {
                let page = PAGE.load(Ordering::Acquire) as u32;
                if self.path.to_str() == Some(":memory:") {
                    // Acceptance must never use a runner's real profile.
                    post(
                        json!({"type":"modelConfig","enabled":false,"model":"","base":"","tools":true,"vision":false,"thinking":false,"effort":"auto","context":32768,"output":2048,"hasKey":false}),
                    );
                } else {
                    crate::model_config::handle(&self.root, v, move |r| post_to(r, page));
                }
            }
            "ask" => {
                if self.path.to_str() == Some(":memory:") {
                    return Ok(());
                }
                if let Err(e) = crate::ask::launch(
                    self.root.clone(),
                    self.path.clone(),
                    v.clone(),
                    now(),
                    ask_epoch().clone(),
                    post,
                ) {
                    post(json!({"type":"ask","state":"error","id":id,"text":e}));
                }
            }
            "window" => {
                let valid = || v["windowRevision"].as_u64() == Some(WINDOW.load(Ordering::Acquire));
                if valid() {
                    let mut reply = self.read_window(Some(v["at"].as_i64().ok_or("时间无效")?))?;
                    reply["windowId"] = json!(id);
                    if valid() {
                        post(reply);
                    }
                }
            }
            "ready" if self.shown && !self.locked => {
                if let Some(v) = self.opening.take() {
                    post(v)
                } else {
                    self.timeline()?
                }
            }
            "labRun" => {
                if !self.started
                    || self.paused
                    || self.backend == 0
                    || self.picking
                    || self.border.awaiting()
                {
                    return Err("请先确认记录方式并恢复记录".into());
                }
                INTERRUPT.store(false, Ordering::Release);
                self.armed = true;
                post(json!({"type":"beginLab"}));
            }
            "labOpen" => {
                if let Some(path) = &self.report {
                    lab::view(path)?;
                    post(json!({"type":"beginLab"}))
                }
            }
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
            "transparency" if self.shown && !self.locked => {
                let level = v["value"]
                    .as_i64()
                    .filter(|v| (0..=35).contains(v))
                    .ok_or("无效的桌面透出比例")?;
                self.db
                    .db
                    .exec("INSERT OR REPLACE INTO options VALUES(8,?)", &[level])?;
                post(json!({"type":"transparency","value":level}));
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
            "_folder" if self.shown && !self.locked && self.path.to_str() != Some(":memory:") => {
                let dir = PathBuf::from(v["dir"].as_str().ok_or("无效目录")?);
                post(json!({"type":"target","path":dir.join("history.db").to_string_lossy()}));
                self.pending_dir = Some(dir);
            }
            "moveCancel" => self.pending_dir = None,
            "moveApproved" if self.shown && !self.locked => {
                // Only the native picker supplies a target. A UI action can confirm
                // that choice once, never provide its own filesystem path.
                let dir = self.pending_dir.take().ok_or("请重新选择存储目录")?;
                self.replay = None;
                self.idx.collect(&self.db)?;
                self.idx.reset();
                post(json!({"type":"move","busy":true}));
                let result = crate::ask::with_archive(|| {
                    storage::relocate(&self.root, &mut self.path, &mut self.db, &dir)
                });
                let note = match result {
                    Ok(true) => "已迁移并验证本地历史".to_owned(),
                    Ok(false) => "已切换至新库，原文件未能移除，请检查旧目录".to_owned(),
                    Err(e) => format!("迁移未完成，继续使用原库 · {e}"),
                };
                post(json!({"type":"move","busy":false,"message":note}));
                self.timeline()?;
            }
            "backend" if !self.picking => {
                let chosen = v["path"]
                    .as_i64()
                    .and_then(|x| i32::try_from(x).ok())
                    .unwrap_or(0);
                self.switch(chosen)?;
                self.timeline()?;
                post(json!({"message":"采集方式已保存，恢复记录时生效"}))
            }
            "requestBorder" if self.backend != 3 => self.request(true),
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
                self.idx.reset();
                self.idx.enabled = !self.idx.enabled;
                self.timeline()?;
                post(
                    json!({"message":if self.idx.enabled{"已开启离线增量识别"}else{"已关闭后台识别"}}),
                )
            }
            "erase" => {
                let all = v["all"].as_bool().ok_or("缺少删除范围")?;
                self.replay = None;
                self.idx.reset();
                crate::ask::with_archive(|| self.db.erase(if all { 0 } else { now() - 900000 }))?;
                self.timeline()?;
                post(json!({"message":"已删除指定范围内的历史"}))
            }
            "clip" => {
                if unsafe { copy_text(v["text"].as_str().unwrap_or("")) } != 1 {
                    return Err("剪贴板暂时不可用，请重试".into());
                }
                if v["return"] == true {
                    post(json!({"type":"copied","return":true}))
                } else {
                    post(json!({"message":"已复制到剪贴板"}))
                }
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
                let rows = self.db.find_page(
                    v["q"].as_str().unwrap_or(""),
                    v["filter"].as_str().unwrap_or(""),
                    &v["aliases"],
                    v["app"].as_str().unwrap_or(""),
                    v["from"].as_i64().unwrap_or(0),
                    v["until"].as_i64().unwrap_or(i64::MAX),
                    serde_json::from_value(v["before"].clone()).ok(),
                    cancelled,
                );
                if !cancelled() {
                    let mut reply = rows.unwrap_or_else(|err| json!({"rows":[],"error":err}));
                    reply["type"] = json!("hits");
                    reply["id"] = json!(id);
                    post(reply)
                }
            }
            "frame"
                if m < 0
                    || m > 1
                    || v["epoch"].as_u64() != Some(VIEW_EPOCH.load(Ordering::Acquire))
                    || (v["thumb"] != true
                        && id as u64 != DESIRED[m as usize].load(Ordering::Acquire)) => {}
            "frame" | "text" => {
                if self.replay.is_none() {
                    self.replay = Some(Replay::new()?)
                }
                let replay = self.replay.as_mut().unwrap();
                if cmd == "frame" {
                    post(replay.frame(&self.db, m, t, v["thumb"] == true, id, v["fast"] == true)?)
                } else {
                    if self.shown && !self.locked && (0..=1).contains(&m) {
                        replay.text(&self.db, m, t, id, &mut self.idx)?
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
    fn work(&mut self) -> Res<()> {
        if let Some(session) = &mut self.record {
            session.cycle(&mut self.db, &mut self.idx, &mut self.diag, false)?;
            if self.health.observe(Instant::now(), session.has_video()) && !self.error.is_empty() {
                self.error.clear();
                self.tray();
            }
            Ok(())
        } else {
            INTERRUPT.store(false, Ordering::Release);
            crate::privacy::check().map_err(|_| crate::privacy::BLOCKED.to_string())?;
            // On clock rollback refuse to write overlapping time ranges.
            if self.db.recording_floor()? > now() {
                return Err("系统时间早于已有记录，等待时钟恢复".into());
            }
            let granted = self.border.granted();
            let result = Recorder::open(&mut self.diag, &mut self.border, self.backend);
            if granted && !self.border.granted() {
                self.save_border()?;
                border_notice(3);
            }
            self.record = Some(result?);
            Ok(())
        }
    }
    fn maintain_history(&mut self) {
        if Instant::now() >= self.prune {
            let labels = self
                .record
                .as_ref()
                .map(Recorder::pending_labels)
                .unwrap_or_default();
            let wait = match self.db.prune_recording(
                now(),
                self.retention.days,
                self.retention.gib,
                &labels,
            ) {
                Ok(more) => {
                    self.diag.as_object_mut().unwrap().remove("历史维护异常");
                    if more {
                        2
                    } else {
                        120
                    }
                }
                Err(e) => {
                    self.diag["历史维护异常"] = json!(e);
                    30
                }
            };
            self.prune = Instant::now() + Duration::from_secs(wait);
        }
    }
    fn maintain(&mut self, next_index: &mut Instant) {
        if cancelled()
            || !self
                .record
                .as_ref()
                .is_some_and(Recorder::maintenance_ready)
        {
            return;
        }
        if Instant::now() >= self.prune {
            self.maintain_history();
        } else if self.idx.enabled && Instant::now() >= *next_index {
            let wait = match self.db.try_idle(|db| db.backfill(8)) {
                Ok(0) => 30000,
                Ok(_) => 500,
                Err(e) => {
                    self.diag["上次历史索引异常"] = json!(e);
                    60000
                }
            };
            *next_index = Instant::now() + Duration::from_millis(wait);
        }
    }
    fn serve(&mut self, rx: Receiver<Value>) {
        let mut next_index = Instant::now() + Duration::from_secs(3);
        loop {
            let ready = self.started && !self.shown && !self.paused && !self.locked;
            if ready && self.record.is_none() {
                self.request(false)
            }
            let active = ready && self.backend > 0 && !self.picking && !self.border.awaiting();
            let delay = if active {
                self.record.as_ref().map_or_else(
                    || self.retry.saturating_duration_since(Instant::now()),
                    Recorder::wait,
                )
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
                            post(json!({"type":"text","id":v["id"],"text":e}))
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
                        if e == crate::privacy::BLOCKED {
                            self.error = e;
                            self.interrupt(8);
                            self.retry = Instant::now() + Duration::from_secs(4);
                        } else if !cancelled() {
                            let delay = self.health.fail(Instant::now(), &e);
                            self.error = e;
                            // Signal the fault before potentially waiting for MFT drain.
                            self.tray();
                            self.interrupt(4);
                            self.retry = Instant::now() + delay;
                            if !cancelled() {
                                self.maintain_history();
                            }
                        }
                    } else {
                        self.maintain(&mut next_index);
                    }
                }
                _ => {}
            }
        }
        self.interrupt(5)
    }
}
fn fatal(e: &str) {
    post(
        json!({"type":"timeline","runs":[],"times":[[],[]],"icons":{},"stars":[],"paused":true,"ocr":false,"diag":{"历史库":"无法打开"},"error":e}),
    )
}
// A configured volume may not be mounted yet at logon. Wait for the user's
// original archive. Do not create a fallback archive, manufacture consent or
// replay stale commands. Until the saved state is known, pause is one-way.
#[derive(Default)]
struct Startup {
    started: bool,
    locked: bool,
    shown: bool,
    pause: bool,
}
impl Startup {
    fn receive(&mut self, command: &str) {
        match command {
            "start" => self.started = true,
            "lock" => self.locked = true,
            "unlock" => self.locked = false,
            "show" => self.shown = true,
            "hide" => self.shown = false,
            "pause" => self.pause = true,
            _ => (),
        }
    }
    fn restore(&self, state: &mut State) -> Res<()> {
        state.locked = self.locked;
        state.shown = self.shown;
        if self.pause {
            state.paused = true;
            state
                .db
                .db
                .exec("INSERT OR REPLACE INTO options VALUES(1,1)", &[])?;
        }
        if self.started {
            state.control(&json!({"cmd":"start"}))?;
        }
        Ok(())
    }
}
fn open_worker(path: PathBuf, rx: Receiver<Value>) {
    let mut boot = Startup::default();
    let mut retries = crate::health::Recovery::default();
    loop {
        let e = match State::new(path.clone()).and_then(|mut state| {
            boot.restore(&mut state)?;
            Ok(state)
        }) {
            Ok(mut state) => {
                if !retries.last.is_empty() {
                    state.diag["历史库重连"] = json!("原存储目录已恢复");
                    if boot.shown && !boot.locked {
                        if let Err(e) = state.timeline() {
                            fatal(&e)
                        }
                    }
                }
                state.serve(rx);
                return;
            }
            Err(e) => e,
        };
        let deadline = Instant::now() + retries.fail(Instant::now(), &e);
        while Instant::now() < deadline {
            match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(v) => {
                    let cmd = v["cmd"].as_str().unwrap_or("");
                    boot.receive(cmd);
                    match cmd {
                        "exit" => return,
                        "start" => {
                            border_notice(0);
                            update_tray(1, 1)
                        }
                        "ready" => fatal(&e),
                        "pause" => post(json!({"message":"历史库尚未就绪，恢复后保持暂停"})),
                        _ => (),
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
                Err(mpsc::RecvTimeoutError::Timeout) => break,
            }
        }
    }
}

#[test]
fn startup_recovery_preserves_lock_pause_and_explicit_choice() {
    let mut boot = Startup::default();
    for cmd in ["start", "show", "pause", "lock", "hide"] {
        boot.receive(cmd);
    }
    let mut s = State::new(":memory:".into()).unwrap();
    boot.restore(&mut s).unwrap();
    assert!(s.started && s.locked && s.paused && !s.picking && !s.shown);
    for cmd in ["displayChanged", "unlock", "displayChanged"] {
        s.control(&json!({"cmd":cmd})).unwrap();
        assert!(s.paused && s.record.is_none() && !s.picking);
    }
    assert_eq!(
        s.db.db
            .one("SELECT v FROM options WHERE id=1", &[])
            .unwrap(),
        1
    );
    assert_eq!(s.backend, 0);
}

#[test]
fn display_change_keeps_pause_reason_and_restarts_only_active_recorders() {
    let mut s = State::new(":memory:".into()).unwrap();
    s.started = true;
    s.backend = 3;
    let previous = s.retry;
    s.paused = true;
    s.control(&json!({"cmd":"displayChanged"})).unwrap();
    assert_eq!(s.retry, previous);
    s.paused = false;
    s.locked = true;
    s.control(&json!({"cmd":"displayChanged"})).unwrap();
    assert_eq!(s.retry, previous);
    s.locked = false;
    s.control(&json!({"cmd":"displayChanged"})).unwrap();
    assert!(s.retry > previous);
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
    let (tx, rx) = mpsc::channel();
    TX.set(tx.clone()).unwrap();
    let worker = std::thread::spawn(move || open_worker(root.join("history.db"), rx));
    let result = unsafe { shell("", message, Some(report_consent), Some(folder_selected)) };
    INTERRUPT.store(true, Ordering::Release);
    lab::wake();
    SEARCH.fetch_add(1, Ordering::AcqRel);
    ask_epoch().fetch_add(1, Ordering::AcqRel);
    let _ = tx.send(json!({"cmd":"exit"}));
    if worker.join().is_err() {
        return 1;
    }
    result
}

#[cfg(test)]
#[test]
#[ignore = "Requires a Windows desktop and system AV decoder"]
#[cfg(feature = "acceptance")]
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
        assert!(s.control(&json!({"cmd":"labRun"})).is_err());
        assert!(!s.armed);
        let approve = json!({"cmd":"moveApproved","dir":"C:/forged"});
        assert!(s.control(&approve).is_err());
        s.pending_dir = Some("pending".into());
        s.control(&json!({"cmd":"moveCancel"})).unwrap();
        assert!(s.control(&approve).is_err());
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
        let mut pixels = Vec::with_capacity(512 * 384 * 4);
        for &v in include_bytes!("../qa/samples/desk.gray") {
            pixels.extend_from_slice(&[v, v, v, 255]);
        }
        let output = crate::ocr::Scanner::default()
            .scan(0, (512, 384), &pixels, false)
            .unwrap();
        s.db.annotate_ocr(0, a, &output, false).unwrap();
        assert_eq!(s.read_timeline().unwrap()["prefs"]["transparency"], 14);
        assert!(s
            .control(&json!({"cmd":"transparency","value":36}))
            .is_err());
        s.db.db
            .exec("INSERT OR REPLACE INTO options VALUES(8,0)", &[])
            .unwrap();
        assert_eq!(s.read_timeline().unwrap()["prefs"]["transparency"], 0);
        s.serve(rx);
        assert!(!s.started && s.record.is_none());
        assert_eq!(
            s.db.db
                .one("SELECT v FROM options WHERE id=7", &[])
                .unwrap(),
            3
        );
        assert_eq!(s.db.db.one("SELECT COUNT(*) FROM frames", &[]).unwrap(), 0);
        assert_eq!(
            s.db.db
                .one("SELECT v FROM options WHERE id=1", &[])
                .unwrap(),
            1
        );
    });
    let mode = "bridge";
    fn exercise_loading(v: Value) {
        extern "C" {
            fn post_hotkey_burst() -> i32;
        }
        {
            if v["cmd"] == "ready" && unsafe { post_hotkey_burst() } == 0 {
                eprintln!("Unable to queue the initial key burst");
            }
        }
        message(v)
    }
    let code = unsafe { shell(mode, exercise_loading, None, None) };
    let _ = tx.send(json!({"cmd":"exit"}));
    worker.join().unwrap();
    assert_eq!(code, 0);
    println!("Production bridge verified: 64 queued hotkeys, rebind, restore, DPAPI, SQLite, MF pictures on two tracks, seek, OCR query, manual, star, pause, erase.");
}

#[cfg(test)]
#[test]
fn opt_in_startup_round_trip_in_volatile_non_startup_key() {
    extern "C" {
        fn test_startup_entry() -> i32;
    }
    assert_eq!(unsafe { test_startup_entry() }, 0);
}

#[cfg(test)]
#[test]
fn abc_report_offline() {
    let html = lab::html(&json!({"rows":[],"text":"</script>"}));
    assert!(!html.contains("__DATA__"));
    assert!(!html.contains("\"</script>\""));
}
#[cfg(test)]
#[test]
#[ignore = "Windows consent callbacks on the native desktop"]
#[cfg(feature = "acceptance")]
fn native_welcome() {
    use std::sync::atomic::AtomicI32;
    static ACTION: AtomicI32 = AtomicI32::new(-1);
    static LEAKED: AtomicBool = AtomicBool::new(false);
    fn unexpected(_: Value) {
        LEAKED.store(true, Ordering::SeqCst);
    }
    extern "C" fn result(serial: u32, action: i32) {
        if serial != 0 || ACTION.swap(action, Ordering::SeqCst) != -1 {
            LEAKED.store(true, Ordering::SeqCst);
        }
    }
    let mode = std::env::var("LIFEOS_TEST_WELCOME").unwrap_or_default();
    let expected = match mode.as_str() {
        "dda" => 3,
        "wgc" => 2,
        _ => 0,
    };
    let qa = "welcome";
    let code = unsafe { shell(qa, unexpected, Some(result), None) };
    assert_eq!(code, 0);
    assert!(!LEAKED.load(Ordering::SeqCst));
    assert_eq!(ACTION.load(Ordering::SeqCst), expected);
}

#[cfg(test)]
#[test]
fn closed_or_locked_welcome_cannot_resume() {
    for lock in [false, true] {
        let mut s = State::new(":memory:".into()).unwrap();
        s.picking = true;
        if lock {
            s.control(&json!({"cmd":"lock"})).unwrap();
        }
        s.control(&json!({"cmd":"_wgc","serial":0,"status":if lock {3} else {0}}))
            .unwrap();
        assert!(s.paused && !s.picking && s.backend == 0);
        assert_eq!(
            s.db.db
                .one("SELECT v FROM options WHERE id=1", &[])
                .unwrap(),
            1
        );
        s.control(&json!({"cmd":"_wgc","serial":0,"status":3}))
            .unwrap();
        assert!(s.paused && s.backend == 0);
    }
}

#[cfg(test)]
#[test]
fn prefetch_clears_on_cancel_and_lock() {
    let mut s = State::new(":memory:".into()).unwrap();
    for command in ["hide", "lock"] {
        s.control(&json!({"cmd":"show","page":3})).unwrap();
        assert!(s.opening.is_some());
        s.control(&json!({"cmd":command})).unwrap();
        assert!(s.opening.is_none());
    }
    s.control(&json!({"cmd":"show","page":5})).unwrap();
    assert!(s.opening.is_none());
}

#[cfg(test)]
#[test]
#[ignore = "Real Windows host. A page that never signals readiness must time out."]
#[cfg(feature = "acceptance")]
fn native_open_timeout() {
    fn ignore(_: Value) {}
    let mode = "timeout";
    let start = Instant::now();
    let code = unsafe { shell(mode, ignore, None, None) };
    assert_eq!(code, 12);
    assert!((7900..18000).contains(&start.elapsed().as_millis()));
    println!(
        "Non-ready page cancelled after {} ms",
        start.elapsed().as_millis()
    );
}

// The synthetic streams are linked only into tests and the QA binary. Each
// file contains exactly one closed AVC GOP with AUD boundaries.
#[cfg(any(test, feature = "acceptance"))]
pub(crate) fn stress_packets(lane: usize) -> Res<Vec<&'static [u8]>> {
    let (bytes, count): (&[u8], usize) = match lane {
        0 => (include_bytes!("../qa/samples/left.avc"), 13),
        1 => (include_bytes!("../qa/samples/right.avc"), 11),
        _ => return Err("无效测试屏幕".into()),
    };
    let mut offsets = bytes
        .windows(5)
        .enumerate()
        .filter_map(|(i, n)| (n == [0, 0, 0, 1, 9]).then_some(i))
        .collect::<Vec<_>>();
    if offsets.len() != count || offsets[0] != 0 {
        return Err("测试视频分帧失败".into());
    }
    offsets.push(bytes.len());
    let packets: Vec<_> = offsets.windows(2).map(|p| &bytes[p[0]..p[1]]).collect();
    if packets
        .iter()
        .enumerate()
        .any(|(i, p)| lifeos::is_idr(p, false) != (i == 0))
    {
        return Err("测试视频关键帧位置错误".into());
    }
    Ok(packets)
}

#[cfg(feature = "acceptance")]
struct StressHistory(PathBuf);

#[cfg(feature = "acceptance")]
impl StressHistory {
    fn create() -> Res<Self> {
        let dir = std::env::temp_dir().join(format!(
            "LifeOS-stress-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        // Fail closed on a collision. Only the directory we just created is
        // eligible for cleanup, including any SQLite sidecars on early errors.
        std::fs::create_dir(&dir).map_err(|e| e.to_string())?;
        let owned = Self(dir);
        owned.populate()?;
        Ok(owned)
    }
    fn populate(&self) -> Res<()> {
        let mut archive = Archive::open(&self.0.join("history.db"))?;
        for m in 0..2 {
            let packets = stress_packets(m as usize)?;
            let app = archive.label(format!("Synthetic {m}"), String::new)?;
            let mut key = 0;
            for n in 0..930 {
                let t = 1_710_000_000_000 + n as i64 * 2000;
                let index = n % packets.len();
                if index == 0 {
                    key = t;
                }
                archive.store(
                    &crate::archive::Sample {
                        m,
                        t,
                        until: t + 2000,
                        app,
                        size: (1920, 1080),
                        hevc: false,
                    },
                    key,
                    (n > 0).then_some(t - 2000),
                    packets[index],
                )?;
            }
        }
        archive.db.exec("PRAGMA wal_checkpoint(TRUNCATE)", &[])
    }
}
#[cfg(feature = "acceptance")]
impl Drop for StressHistory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(all(test, feature = "acceptance"))]
#[test]
fn stress_archive_roundtrip_and_cleanup() {
    let temp = StressHistory::create().unwrap();
    let root = temp.0.clone();
    let db = Archive::reader(&root.join("history.db")).unwrap();
    for lane in 0..2 {
        let packets = stress_packets(lane as usize).unwrap();
        assert_eq!(
            db.db
                .one("SELECT count(*) FROM frames WHERE m=?", &[lane])
                .unwrap(),
            930
        );
        for n in [0, packets.len() - 1, packets.len(), 929] {
            let t = 1_710_000_000_000 + n as i64 * 2000;
            let clip = db.clip(lane, t + 1999).unwrap();
            let offset = n % packets.len();
            assert_eq!(
                (clip.t, clip.key, clip.size, clip.hevc),
                (t, t - 2000 * offset as i64, (1920, 1080), false)
            );
            let mut i = 0;
            db.packets(lane, &clip, |data, last| {
                assert!(data == packets[i] && last == (i == offset));
                i += 1;
                Ok(())
            })
            .unwrap();
            assert_eq!(i, offset + 1);
        }
    }
    drop(db);
    drop(temp);
    assert!(!root.exists());
}

// The read-only and stress modes never start State::new, recorder,
// retention, OCR, registration, tray or autostart. No screenshot API here.
#[cfg(feature = "acceptance")]
pub fn measure(stress: bool) -> i32 {
    // Refuse concurrent recording so the benchmark cannot be archived.
    use crate::ui::shell::measurement_guard;
    use lifeos_win::measure::benchmark_stress;
    if unsafe { measurement_guard() } != 1 {
        return 4;
    }
    let history = if stress {
        let Ok(tmp) = StressHistory::create() else {
            return 5;
        };
        benchmark_stress();
        Some(tmp)
    } else {
        None
    };
    let root = if let Some(tmp) = history.as_ref() {
        tmp.0.clone()
    } else {
        let Some(local) = std::env::var_os("LOCALAPPDATA") else {
            return 1;
        };
        PathBuf::from(local).join("LifeOS").join("Rewind")
    };
    let (tx, rx) = mpsc::channel();
    if TX.set(tx.clone()).is_err() {
        return 2;
    }
    let worker = std::thread::spawn(move || {
        let mut archive: Option<Archive> = None;
        let mut render: Option<Replay> = None;
        while let Ok(v) = rx.recv() {
            match v["cmd"].as_str() {
                Some("show") => {
                    PAGE.store(v["page"].as_u64().unwrap_or(0), Ordering::Release);
                    archive = None;
                    render = None;
                }
                Some("ready") => {
                    let res = (|| -> Res<Value> {
                        let path = if stress {
                            root.join("history.db")
                        } else {
                            storage::locate_readonly(&root)?
                        };
                        let db = Archive::reader(&path)?;
                        let timeline = db.timeline()?;
                        archive = Some(db);
                        Ok(timeline)
                    })();
                    match res {
                        Ok(v) => post(v),
                        Err(_) if stress => fatal("无法打开双屏合成测试库。"),
                        Err(_) => fatal("无法只读打开历史库，请先运行便携版并记录双屏。"),
                    }
                }
                Some("frame") if archive.is_some() => {
                    if v["epoch"].as_u64() != Some(VIEW_EPOCH.load(Ordering::Acquire)) {
                        continue;
                    }
                    let result = (|| -> Res<Value> {
                        if render.is_none() {
                            render = Some(Replay::new()?)
                        }
                        render.as_mut().unwrap().frame(
                            archive.as_ref().unwrap(),
                            v["m"].as_i64().unwrap_or(-1),
                            v["t"].as_i64().unwrap_or(0),
                            false,
                            v["id"].as_i64().unwrap_or(0),
                            v["fast"] == true,
                        )
                    })();
                    post(result.unwrap_or_else(
                        |_| json!({"type":"frame","id":v["id"],"error":"读取失败"}),
                    ));
                }
                Some("hide" | "lock") => {
                    render = None;
                    archive = None;
                }
                Some("exit") => break,
                _ => {}
            }
        }
    });
    let mode = "measure";
    let code = unsafe { shell(mode, message, None, None) };
    let _ = tx.send(json!({"cmd":"exit"}));
    if worker.join().is_err() {
        return 1;
    }
    code
}

#[cfg(all(test, feature = "acceptance", windows))]
#[test]
#[ignore = "Synthetic encrypted history for the isolated Windows QA executable"]
fn measurement_fixture() {
    use crate::{archive::Sample, native::integration::idr};
    use std::fs;

    const START: i64 = 1_710_000_000_000;
    const STEP: i64 = 2_000;
    const COUNT: i64 = 31 * 60 / 2;
    let root = std::env::current_dir()
        .unwrap()
        .join("target/fixture/LifeOS/Rewind");
    fs::create_dir_all(&root).unwrap();
    let path = root.join("history.db");
    // Never follow a pre-existing location override or reuse an old fixture.
    assert!(!root.join("location.db").exists());
    drop(fs::File::create_new(&path).unwrap());
    let packet = |m: i64, n: i64| idr((30 + 100 * m + n % 90) as u8);
    {
        let mut archive = Archive::open(&path).unwrap();
        for m in 0..2 {
            let app = archive
                .label(format!("SecretFixtureApp_{m}"), String::new)
                .unwrap();
            for n in 0..COUNT {
                let t = START + n * STEP;
                let frame = Sample {
                    m,
                    t,
                    until: t + STEP,
                    app,
                    size: (128, 96),
                    hevc: false,
                };
                let prev = (n > 0).then_some(t - STEP);
                archive.store(&frame, t, prev, &packet(m, n)).unwrap();
            }
            archive.annotate(m, START, "SecretFixtureOCR").unwrap();
        }
        archive
            .db
            .exec("PRAGMA wal_checkpoint(TRUNCATE)", &[])
            .unwrap();
    }
    assert_eq!(storage::locate_readonly(&root).unwrap(), path);
    let db = Archive::reader(&path).unwrap();
    let timeline = db.timeline().unwrap();
    assert_eq!(timeline["runs"].as_array().unwrap().len(), 2);
    for m in 0..2 {
        let times = timeline["times"][m as usize].as_array().unwrap();
        assert_eq!(times.len(), COUNT as usize);
        for (n, t) in times.iter().enumerate() {
            assert_eq!(t.as_i64(), Some(START + n as i64 * STEP));
        }
        for n in [0, COUNT / 2, COUNT - 1] {
            let t = START + n * STEP;
            let c = db.clip(m, t + STEP - 1).unwrap();
            assert_eq!((c.t, c.key, c.size, c.hevc), (t, t, (128, 96), false));
            db.packets(m, &c, |data, last| {
                assert!(last && lifeos::is_idr(data, false));
                assert_eq!(data, packet(m, n));
                Ok(())
            })
            .unwrap();
            db.db
                .query(
                    "SELECT payload FROM frames WHERE m=? AND t=?",
                    &[m, t],
                    |r| {
                        assert_ne!(r.bytes(0), packet(m, n));
                        assert_eq!(lifeos::crypt(r.bytes(0), false).unwrap(), packet(m, n));
                        Ok(())
                    },
                )
                .unwrap();
        }
        assert!(db.clip(m, START + COUNT * STEP).is_err());
    }
    println!("Verified two 31-minute AVC tracks, 930 DPAPI-encrypted IDR samples each");
}
