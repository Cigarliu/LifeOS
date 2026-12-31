//! Composition root for the serial worker. State never leaves this thread.
use inbox::message;
use lifeos_core::lifecycle::Lifecycle;
#[cfg(any(test, feature = "acceptance"))]
mod acceptance;
mod assistant;
mod history;
mod inbox;
mod memory;
mod notices;
mod recording;
mod session;
mod settings;
mod timeline;
use crate::protocol::{Action, AppCommand, AppEvent};
use crate::ui::shell::post_event;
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
static TX: OnceLock<Sender<AppCommand>> = OnceLock::new();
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
fn update_event(value: Value) {
    use crate::events::background::UpdateFeed;
    static FEED: UpdateFeed = UpdateFeed::new();
    let page = PAGE.load(Ordering::Acquire) as u32;
    if let Some(reply) = FEED.publish(page, value) {
        post_event(AppEvent::Background(reply), page);
    }
}
pub fn ocr_ready() {
    if let Some(tx) = TX.get() {
        let _ = tx.send(AppCommand::Control(Action::OcrReady, Value::Null));
    }
}
pub fn ocr_reply(id: i64, text: &str) {
    post(json!({"type":"text","id":id,"text":text}))
}
fn report_consent(serial: u32, status: i32) {
    if let Some(tx) = TX.get() {
        let _ = tx.send(AppCommand::Control(
            Action::Consent,
            json!({"serial":serial,"status":status}),
        ));
    }
}
fn folder_selected(p: &[u16], backup: bool) {
    if p.is_empty() || p.len() > 32767 {
        return;
    }
    if let (Some(tx), Ok(dir)) = (TX.get(), String::from_utf16(p)) {
        let _ = tx.send(AppCommand::Control(
            Action::Folder,
            json!({"dir":dir,"backup":backup}),
        ));
    }
}
struct State {
    notices: crate::notice::Status,
    low_disk: bool,
    memory: memory::Idle,
    updates: crate::updater::Updates,
    watch: crate::watch::Watch,
    border: Border,
    announce_grant: bool,
    record: Option<Recorder>,
    replay: Option<Replay>,
    idx: Indexer,
    db: Archive,
    root: PathBuf,
    path: PathBuf,
    history_tools: history::Tools,
    pending_dir: Option<(PathBuf, bool)>,
    retention: Retention,
    life: Lifecycle,
    opening: Option<Value>,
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
        let pause = crate::notice::Pause(db.option(1, 0)?);
        let paused = pause.0 != 0;
        let notices = crate::notice::Status {
            pause,
            alerts: db.option(crate::notice::HIT_ALERTS, 0)? == 1,
            quiet: db.option(crate::notice::QUIET, 0)? != 0,
            ..Default::default()
        };
        let enabled = db.option(2, 0)? == 0;
        let package = unsafe { has_identity() } == 1;
        let pref = db.option(Border::key(package), 0)?;
        let backend = db.option(7, 0)?;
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
            notices,
            low_disk: false,
            memory: memory::Idle::default(),
            watch: crate::watch::Watch::open(&db, now()),
            updates: crate::updater::Updates::new(&root, update_event),
            border: Border::new(package, pref),
            announce_grant: false,
            record: None,
            replay: None,
            idx: Indexer::with_events(enabled, ocr_ready, ocr_reply),
            db,
            root,
            path,
            retention,
            life: Lifecycle {
                paused,
                ..Default::default()
            },
            opening: None,
            backend: match backend {
                1..=3 => backend as i32,
                _ => 0,
            },
            picking: false,
            pending_dir: None,
            history_tools: Default::default(),
            armed: false,
            report: None,
            diag,
            error: String::new(),
            retry: Instant::now(),
            prune,
            health: Default::default(),
        })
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
    #[cfg(test)]
    fn control(&mut self, v: &Value) -> Res<()> {
        let key = v["cmd"].as_str().unwrap_or_default();
        let action = if key == "_wgc" {
            Action::Consent
        } else {
            Action::from_ui(key).ok_or("invalid")?
        };
        self.handle(action, v)
    }
    fn handle(&mut self, cmd: Action, v: &Value) -> Res<()> {
        if matches!(
            cmd,
            Action::Hide
                | Action::Lock
                | Action::Show
                | Action::MoveApproved
                | Action::Ocr
                | Action::Privacy
                | Action::Retention
                | Action::Text
                | Action::Pause
                | Action::Erase
        ) {
            self.stop_backfill();
            if cmd != Action::Erase {
                self.history_tools.preview = None;
            }
        }
        if matches!(cmd, Action::Erase | Action::MoveApproved) {
            if let Some(page) = v["page"].as_u64().filter(|p| *p > 0) {
                PAGE.store(page, Ordering::Release);
            }
        }
        match cmd {
            Action::Notice if !self.life.locked => return self.notice_settings(v),
            Action::OcrReady
            | Action::Start
            | Action::Consent
            | Action::Show
            | Action::DisplayChanged
            | Action::Lock
            | Action::Unlock
            | Action::Hide
            | Action::Pause
            | Action::Privacy
            | Action::ChatStore => return self.session_action(cmd, v),
            _ if !self.life.shown || self.life.locked => return Ok(()),
            Action::Mcp => post(crate::mcp::command(v)),
            Action::Update => self
                .updates
                .command(v, || post_event(AppEvent::FinishUpgrade, 0)),
            Action::Watch if v["action"] == "probe" => self.test_decision(v),
            Action::Watch => {
                let mut response = self.watch.command(&self.db, v, now());
                self.refresh_notices(None);
                if v["action"] != "read" || response["error"] == true {
                    if response["watch"].is_object() {
                        response["watch"]["alerts"] = json!(self.notices.alerts);
                        response["watch"]["quiet"] = json!(self.notices.quiet);
                    }
                    post(response)
                }
            }
            Action::ModelConfig
            | Action::ModelSave
            | Action::ModelList
            | Action::ModelTest
            | Action::Ask => return self.assistant_action(cmd, v),
            Action::HistoryTools => self.history_tools_action(v)?,
            Action::Window | Action::Ready | Action::Clip | Action::Star | Action::Text => {
                return self.history_action(cmd, v)
            }
            Action::LabRun
            | Action::LabOpen
            | Action::Startup
            | Action::Transparency
            | Action::Retention
            | Action::StorageEstimate
            | Action::Folder
            | Action::MoveCancel
            | Action::MoveApproved
            | Action::Backend
            | Action::RequestBorder
            | Action::KeepBorder
            | Action::Ocr
            | Action::Continuity
            | Action::Erase => return self.settings_action(cmd, v),
            _ => {}
        }
        Ok(())
    }
    fn dispatch(&mut self, command: AppCommand) {
        match command {
            // Hide and Lock are ordered on this queue. An open overlay owns
            // its pending text. Never resurrect it after a visible lock.
            AppCommand::LockDraft(draft)
                if self.life.locked
                    && !self.life.shown
                    && self.path.to_str() != Some(":memory:") =>
            {
                let result = crate::ask::with_archive(|| {
                    crate::chat_store::return_interrupted(
                        &self.path,
                        &draft.thread,
                        &draft.current,
                        &draft.pending,
                    )
                });
                if result.is_err() {
                    self.diag["追问草稿"] = json!("锁屏时未能保存未完成的追问");
                }
            }
            AppCommand::Propose(proposal) => {
                let ticket = ask_epoch().load(Ordering::Acquire);
                if let Some(draft) = proposal.resolve(ticket, self.life.locked) {
                    if let Err(e) = self.watch.propose(&self.db, draft) {
                        if self.life.shown {
                            post(json!({"message":e}));
                        }
                    }
                }
            }
            AppCommand::Find(query, revision) if self.life.shown && !self.life.locked => {
                let cancelled = || revision != SEARCH.load(Ordering::Acquire);
                if cancelled() {
                    return;
                }
                let rows = self.db.search_page(&query, cancelled);
                if !cancelled() {
                    post_event(
                        AppEvent::Hits(query.id, rows),
                        PAGE.load(Ordering::Acquire) as u32,
                    )
                }
            }
            AppCommand::Frame(f, epoch)
                if self.life.shown
                    && !self.life.locked
                    && epoch == VIEW_EPOCH.load(Ordering::Acquire)
                    && (0..=1).contains(&f.lane)
                    && (f.small
                        || f.id as u64 == DESIRED[f.lane as usize].load(Ordering::Acquire)) =>
            {
                let result = (|| {
                    if self.replay.is_none() {
                        self.replay = Some(Replay::new()?)
                    }
                    self.replay
                        .as_mut()
                        .unwrap()
                        .frame(&self.db, f.lane, f.at, f.small, f.id, f.fast)
                })();
                post(result.unwrap_or_else(|e| json!({"type":"frame","id":f.id,"error":e})));
            }
            AppCommand::Control(action, v) => {
                let result = self.handle(action, &v);
                if self.life.shown
                    && matches!(
                        action,
                        Action::Privacy | Action::MoveApproved | Action::ModelSave
                    )
                {
                    post(json!({"type":"continuity","enabled":crate::continuity::enabled()}));
                }
                if let Some(ticket) = v["mcpEpoch"].as_u64() {
                    self.mcp_state(ticket);
                    crate::mcp::handled();
                } else if action == Action::Consent {
                    self.mcp_state(crate::mcp::revoke());
                }
                if action == Action::Erase {
                    self.refresh_notices(None);
                }
                if let Err(e) = result {
                    match action {
                        Action::Text => post(json!({"type":"text","id":v["id"],"text":e})),
                        Action::Ready => fatal(&e),
                        Action::Erase | Action::MoveApproved | Action::Retention => {
                            self.finish_archive(&e, post)
                        }
                        _ => post(json!({"message":e})),
                    }
                }
            }
            _ => (),
        }
    }
    fn mcp_state(&self, ticket: u64) {
        crate::mcp::sync_state(
            ticket,
            &self.path,
            self.life.started
                && self.backend != 0
                && !self.picking
                && !self.life.paused
                && !self.life.locked,
        );
    }
    fn serve(&mut self, rx: Receiver<AppCommand>) {
        crate::mcp::initialize(&self.root, &self.path);
        self.mcp_state(crate::mcp::revoke());
        let mut next_index = Instant::now() + Duration::from_secs(3);
        loop {
            if self.notices.pause.deadline().is_some() {
                let paused = self.life.paused;
                self.expire_pause(now());
                if paused != self.life.paused {
                    self.mcp_state(crate::mcp::revoke());
                }
            }
            // Regular recording is never interrupted by an idle upgrade. Session
            // lock and manual pause drain encoders on this same owner thread.
            let safe = self.life.started
                && (self.life.locked || self.life.paused)
                && !self.life.shown
                && !self.picking
                && !self.armed
                && !self.border.awaiting()
                && self.record.is_none()
                && self.pending_dir.is_none()
                && self.idx.inactive()
                && self.watch.inactive()
                && self.memory.inactive()
                && crate::ask::inactive()
                && self.error.is_empty();
            self.updates.tick(safe, |confirm| {
                post_event(AppEvent::IdleUpgrade(confirm), 0)
            });
            let ready = self.life.ready();
            if ready && self.record.is_none() {
                self.request(false)
            }
            let active = self
                .life
                .active(self.backend > 0, self.picking || self.border.awaiting());
            let delay = if active {
                self.record.as_ref().map_or_else(
                    || self.retry.saturating_duration_since(Instant::now()),
                    Recorder::wait,
                )
            } else {
                Duration::from_secs(3600)
            };
            let delay = if self.notices.pause.deadline().is_some() {
                self.notices.pause.wait(now(), delay)
            } else {
                delay
            };
            let delay = if !active && crate::continuity::enabled() {
                crate::continuity::expire_wait(now(), delay)
            } else {
                delay
            };
            match rx.recv_timeout(self.updates.wait(delay)) {
                Ok(AppCommand::Control(Action::Exit, _)) => break,
                Ok(v) => self.dispatch(v),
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
    fatal_to(e, PAGE.load(Ordering::Acquire) as u32)
}
fn fatal_to(e: &str, page: u32) {
    post_to(
        json!({"type":"timeline","runs":[],"times":[[],[]],"icons":{},"stars":[],"paused":true,"ocr":false,"diag":{"历史库":"无法打开"},"error":e}),
        page,
    )
}
// A configured volume may not be mounted yet at logon. Wait for the user's
// original archive. Do not create a fallback archive, manufacture consent or
// replay stale commands. Until the saved state is known, pause is one-way.
#[derive(Default)]
struct Startup {
    started: bool,
    locked: bool,
    page: Option<u32>,
    pause: bool,
}
impl Startup {
    fn receive(&mut self, command: Action, payload: &Value) {
        match command {
            Action::Start => self.started = true,
            Action::Lock => {
                self.locked = true;
                self.page = None;
            }
            Action::Unlock => self.locked = false,
            // Page zero is a broadcast. Never send a delayed storage error
            // or recovered timeline to a different instance of the overlay.
            Action::Show if !self.locked => {
                self.page = payload["page"]
                    .as_u64()
                    .and_then(|page| u32::try_from(page).ok())
                    .filter(|&page| page != 0);
            }
            Action::Hide => self.page = None,
            Action::Pause => self.pause = true,
            _ => (),
        }
    }
    fn restore(&self, state: &mut State, active_page: &AtomicU64) -> Res<()> {
        state.life.locked = self.locked;
        state.life.shown = self.page.is_some();
        if let Some(page) = self.page {
            active_page.store(u64::from(page), Ordering::Release);
        }
        if self.pause {
            state.life.paused = true;
            state.notices.pause = crate::notice::Pause(1);
            state.db.set_option(1, 1)?;
        }
        if self.started {
            state.handle(Action::Start, &Value::Null)?;
        }
        Ok(())
    }
}
fn open_worker(path: PathBuf, rx: Receiver<AppCommand>) {
    let mut boot = Startup::default();
    let mut retries = crate::health::Recovery::default();
    loop {
        let e = match State::new(path.clone()).and_then(|mut state| {
            boot.restore(&mut state, &PAGE)?;
            Ok(state)
        }) {
            Ok(mut state) => {
                if !retries.last.is_empty() {
                    state.diag["历史库重连"] = json!("原存储目录已恢复");
                    if boot.page.is_some() {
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
                Ok(AppCommand::Control(action, payload)) => {
                    boot.receive(action, &payload);
                    if payload["mcpEpoch"].is_u64() {
                        crate::mcp::handled();
                    }
                    match action {
                        Action::Exit => return,
                        Action::Start => {
                            border_notice(0);
                            update_tray(true, &e)
                        }
                        Action::Ready => {
                            if let Some(page) = boot.page {
                                fatal_to(&e, page);
                            }
                        }
                        Action::Pause => {
                            if let Some(page) = boot.page {
                                post_to(json!({"message":"历史库尚未就绪，恢复后保持暂停"}), page);
                            }
                        }
                        _ => (),
                    }
                }
                Ok(_) => (),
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
        boot.receive(Action::from_ui(cmd).unwrap(), &json!({"page":1}));
    }
    let mut s = State::new(":memory:".into()).unwrap();
    boot.restore(&mut s, &AtomicU64::new(0)).unwrap();
    assert!(s.life.started && s.life.locked && s.life.paused && !s.picking && !s.life.shown);
    for cmd in ["displayChanged", "unlock", "displayChanged"] {
        s.control(&json!({"cmd":cmd})).unwrap();
        assert!(s.life.paused && s.record.is_none() && !s.picking);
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
fn storage_retry_replies_only_to_the_latest_open_page() {
    let mut boot = Startup::default();
    boot.receive(Action::Start, &Value::Null);
    for invalid in [Value::Null, json!({"page":0}), json!({"page":1u64<<32})] {
        boot.receive(Action::Show, &invalid);
        assert_eq!(boot.page, None);
    }
    boot.receive(Action::Show, &json!({"page":1}));
    assert_eq!(boot.page, Some(1));
    boot.receive(Action::Hide, &Value::Null);
    assert_eq!(boot.page, None);
    boot.receive(Action::Show, &json!({"page":3}));
    boot.receive(Action::Ready, &Value::Null);
    assert_eq!(boot.page, Some(3));
    let mut s = State::new(":memory:".into()).unwrap();
    let page = AtomicU64::new(0);
    boot.restore(&mut s, &page).unwrap();
    assert_eq!(page.load(Ordering::Acquire), 3);
    assert!(s.life.started && s.life.shown && !s.life.ready() && !s.picking);
    boot.receive(Action::Lock, &Value::Null);
    boot.receive(Action::Show, &json!({"page":5}));
    boot.receive(Action::Unlock, &Value::Null);
    assert_eq!(boot.page, None);
}

#[test]
fn display_change_keeps_pause_reason_and_restarts_only_active_recorders() {
    let mut s = State::new(":memory:".into()).unwrap();
    s.life.started = true;
    s.backend = 3;
    let previous = s.retry;
    s.life.paused = true;
    s.control(&json!({"cmd":"displayChanged"})).unwrap();
    assert_eq!(s.retry, previous);
    s.life.paused = false;
    s.life.locked = true;
    s.control(&json!({"cmd":"displayChanged"})).unwrap();
    assert_eq!(s.retry, previous);
    s.life.locked = false;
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
    crate::watch::revoke();
    lab::wake();
    SEARCH.fetch_add(1, Ordering::AcqRel);
    ask_epoch().fetch_add(1, Ordering::AcqRel);
    crate::mcp::revoke();
    let _ = tx.send(AppCommand::Control(Action::Exit, Value::Null));
    if worker.join().is_err() {
        return 1;
    }
    if result == 0 {
        crate::updater::finish(crate::ui::shell::release_for_upgrade)
    } else {
        result
    }
}

#[cfg(feature = "acceptance")]
pub use acceptance::measure;
