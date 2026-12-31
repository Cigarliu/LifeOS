//! Own the window, tray and render loop on one STA. Messages contain opaque
//! sequence numbers, never pointers supplied by other processes.
use super::*;
use crate::notice::Alert;
use lifeos_win::{consent, protection, settings, tray_menu};
use std::{
    mem::size_of,
    panic::{catch_unwind, AssertUnwindSafe},
    sync::Mutex,
};
use windows::Win32::{
    Graphics::{Dwm::*, Gdi::*},
    System::{
        DataExchange::*, LibraryLoader::GetModuleHandleW, Memory::*, Registry::*, RemoteDesktop::*,
        SystemInformation::GetTickCount64, Threading::CreateMutexW, WinRT::*,
    },
    UI::{
        HiDpi::*,
        Input::KeyboardAndMouse::{GetCapture, ReleaseCapture, SetFocus},
        Shell::*,
    },
};
const CLASS: PCWSTR = w!("LifeOS.Rewind.4");
const AUTHORIZE: u32 = WM_APP + 7;
const NOTICE: u32 = WM_APP + 8;
const LAB: u32 = WM_APP + 10;
#[derive(Default)]
struct Delivery {
    host: usize,
    regular: bool,
    canRequest: bool,
    next: usize,
    pending: HashMap<usize, (u32, AppEvent)>,
}
fn delivery() -> std::sync::MutexGuard<'static, Delivery> {
    static QUEUE: OnceLock<Mutex<Delivery>> = OnceLock::new();
    QUEUE
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|p| p.into_inner())
}
impl Delivery {
    fn post(&self, id: u32, a: usize, b: isize) -> bool {
        self.host != 0
            && unsafe { PostMessageW(Some(HWND(self.host as _)), id, WPARAM(a), LPARAM(b)).is_ok() }
    }
}
pub(crate) fn post_json(value: Value, page: u32) {
    post_event(AppEvent::Update(value), page)
}
pub(crate) fn post_event(value: AppEvent, page: u32) {
    queue_event(value, page);
}
// Admission is not proof that a frame has been displayed. The STA can still
// refuse a queued navigation if the desktop, grant or user activity changes.
pub(crate) fn mcp_seek(lane: i64, at: i64, start: i64, ticket: u64) -> bool {
    (0..=1).contains(&lane)
        && (1..32_503_680_000_000).contains(&at)
        && (1..=at).contains(&start)
        && crate::mcp::current(ticket)
        && queue_event(
            AppEvent::McpSeek {
                lane,
                at,
                start,
                ticket,
            },
            0,
        )
}
fn queue_event(value: AppEvent, page: u32) -> bool {
    let mut d = delivery();
    if matches!(&value, AppEvent::McpSeek { .. }) && !d.regular {
        return false;
    }
    d.next = d.next.wrapping_add(1);
    let id = d.next;
    if d.post(SEND, page as usize, id as isize) {
        d.pending.insert(id, (page, value));
        true
    } else {
        false
    }
}
#[derive(Default, Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum RecordingIssue {
    #[default]
    None,
    Fault,
    Privacy,
}
impl RecordingIssue {
    fn from_error(error: &str) -> Self {
        match error {
            "" => Self::None,
            crate::privacy::BLOCKED => Self::Privacy,
            _ => Self::Fault,
        }
    }
    fn from_status(code: isize) -> Self {
        match code {
            x if x == Self::Privacy as isize => Self::Privacy,
            x if x == Self::None as isize => Self::None,
            _ => Self::Fault,
        }
    }
}
#[test]
fn tray_privacy_is_neither_normal_capture_nor_a_device_fault() {
    for (detail, expected) in [
        ("", RecordingIssue::None),
        (crate::privacy::BLOCKED, RecordingIssue::Privacy),
        ("encoder unavailable", RecordingIssue::Fault),
    ] {
        let code = RecordingIssue::from_error(detail) as isize;
        assert_eq!(RecordingIssue::from_status(code), expected);
    }
}

pub(crate) fn update_tray(paused: bool, error: &str) {
    delivery().post(STATUS, paused as _, RecordingIssue::from_error(error) as _);
}
pub(crate) fn lab_stage(code: i32) {
    let d = delivery();
    if d.regular {
        d.post(LAB, code as _, 0);
    }
}
pub(crate) fn request_border(serial: u32, ask: i32) -> i32 {
    let d = delivery();
    (d.regular && d.canRequest && d.post(AUTHORIZE, serial as _, ask as _)) as i32
}
pub(crate) fn border_notice(code: i32) {
    let d = delivery();
    if d.regular {
        d.post(NOTICE, code as _, 0);
    }
}
pub(crate) unsafe fn view_report(path: *const u16) -> i32 {
    if path.is_null() || !delivery().regular {
        return 0;
    }
    let p = PCWSTR(path);
    let Ok(s) = p.to_string() else { return 0 };
    let file = std::path::Path::new(&s);
    if !file.is_absolute()
        || !file
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("html"))
    {
        return 0;
    }
    ((ShellExecuteW(None, w!("open"), p, None, None, SW_SHOWNORMAL).0 as isize) > 32) as i32
}
pub(crate) unsafe fn copy_text(text: &str) -> i32 {
    if text.contains('\0') {
        return 0;
    }
    let s = wide(text);
    let Ok(h) = GlobalAlloc(GMEM_MOVEABLE, s.len() * 2) else {
        return 0;
    };
    let dst = GlobalLock(h);
    if !dst.is_null() {
        std::ptr::copy_nonoverlapping(s.as_ptr(), dst.cast(), s.len());
        let _ = GlobalUnlock(h);
        let w = HWND(delivery().host as _);
        if !w.is_invalid() && OpenClipboard(Some(w)).is_ok() {
            let ok = EmptyClipboard().is_ok() && SetClipboardData(13, Some(HANDLE(h.0))).is_ok();
            let _ = CloseClipboard();
            if ok {
                return 1;
            }
        }
    }
    let _ = GlobalFree(Some(h));
    0
}
// Only a confirmed update explicitly transfers single-instance ownership.
static INSTANCE: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
pub(crate) fn release_for_upgrade() {
    let id = INSTANCE.swap(0, std::sync::atomic::Ordering::AcqRel);
    if id != 0 {
        unsafe {
            let _ = CloseHandle(windows::Win32::Foundation::HANDLE(id as _));
        }
    }
}
unsafe fn claim() -> bool {
    let Ok(h) = CreateMutexW(None, false, w!("Local\\LifeOS.Rewind.4")) else {
        return false;
    };
    if GetLastError() != ERROR_ALREADY_EXISTS {
        INSTANCE.store(h.0 as isize, std::sync::atomic::Ordering::Release);
        return true;
    }
    let _ = CloseHandle(h);
    false
}
pub(crate) unsafe fn unique_instance() -> i32 {
    if claim() {
        return 1;
    }
    if let Ok(w) = FindWindowW(CLASS, None) {
        let _ = PostMessageW(Some(w), SHOW, WPARAM(0), LPARAM(0));
    }
    0
}
pub(crate) unsafe fn measurement_guard() -> i32 {
    claim() as i32
}
fn ticks() -> u64 {
    unsafe { GetTickCount64() }
}

// Explorer can start later than Run entries. Borrow the existing message
// pump's wait deadline, with no permanent polling or extra Windows timer.
#[derive(Default)]
pub(super) struct TrayRegistration {
    present: bool,
    attempt: u8,
    retryAt: u64,
}
impl TrayRegistration {
    fn publish(
        &mut self,
        now: impl FnOnce() -> u64,
        mut notify: impl FnMut(NOTIFY_ICON_MESSAGE) -> bool,
    ) {
        // A missed TaskbarCreated can leave the entry absent. Conversely, a
        // timed-out ADD might already have created this exact (HWND, uID).
        let verbs = if self.present {
            [NIM_MODIFY, NIM_ADD]
        } else {
            [NIM_ADD, NIM_MODIFY]
        };
        self.present = verbs.into_iter().any(&mut notify);
        self.retryAt = 0;
        if self.present {
            self.attempt = 0;
        } else if let Some(delay) =
            [1000, 2000, 4000, 8000, 15000, 30000].get(self.attempt as usize)
        {
            self.retryAt = now().saturating_add(*delay);
            self.attempt += 1;
        }
    }
}

#[test]
fn late_explorer_recovers_without_background_polling() {
    let mut entry = TrayRegistration::default();
    let mut calls = Vec::new();
    entry.publish(
        || 100,
        |verb| {
            calls.push(verb);
            false
        },
    );
    assert_eq!(calls, [NIM_ADD, NIM_MODIFY]);
    assert_eq!(entry.retryAt, 1100);
    entry.publish(
        || 1100,
        |verb| {
            assert_eq!(verb, NIM_ADD);
            true
        },
    );
    assert!(entry.present && entry.retryAt == 0 && entry.attempt == 0);
    calls.clear();
    entry.publish(
        || 1200,
        |verb| {
            calls.push(verb);
            verb == NIM_ADD
        },
    );
    assert_eq!(calls, [NIM_MODIFY, NIM_ADD]);
    assert!(entry.present && entry.retryAt == 0);
}

#[test]
fn missing_explorer_exhausts_retries_and_can_later_recover() {
    let mut entry = TrayRegistration::default();
    for deadline in [1000, 3000, 7000, 15000, 30000, 60000, 0] {
        let now = entry.retryAt;
        entry.publish(|| now, |_| false);
        assert_eq!(entry.retryAt, deadline);
    }
    entry.publish(|| 90000, |verb| verb == NIM_MODIFY);
    assert!(entry.present && entry.attempt == 0 && entry.retryAt == 0);
}

fn label<const N: usize>(dst: &mut [u16; N], s: &str) {
    dst.fill(0);
    for (d, c) in dst.iter_mut().take(N - 1).zip(s.encode_utf16()) {
        *d = c;
    }
}
impl Ui {
    fn notify(&self, text: &str) {
        if let Ok(value) = serde_json::from_str(text) {
            self.submit(value)
        }
    }
    fn submit(&self, value: Value) {
        if let (Some(cb), Some(request)) = (self.receive, AppCommand::ui(value)) {
            cb(request)
        }
    }
    fn post(&self, msg: u32, b: isize) {
        unsafe {
            let _ = PostMessageW(
                Some(self.host),
                msg,
                WPARAM(self.generation as usize),
                LPARAM(b),
            );
        }
    }
    fn labTip(&self) -> String {
        if self.bindings.id[0] != 0 {
            format!("按 {} 可中止。", self.bindings.text(0))
        } else {
            "打开托盘菜单可中止。".into()
        }
    }
    fn dismissAlert(&mut self) {
        if self.notices.balloon.take().is_some()
            && !self.host.is_invalid()
            && self.testDir.is_empty()
        {
            let mut cancel = NOTIFYICONDATAW::default();
            cancel.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
            cancel.hWnd = self.host;
            cancel.uID = 1;
            cancel.uFlags = NIF_INFO;
            unsafe {
                let _ = Shell_NotifyIconW(NIM_MODIFY, &cancel);
            }
        }
    }
    fn receiveAlert(&mut self, alert: Option<Alert>) {
        // Never queue a replay for unlock or for the end of do-not-disturb.
        let approved = alert.filter(|a| {
            let permitted = !self.open
                && !self.locked
                && !self.dialogOpen
                && !self.authorizing
                && self.lab == 0
                && self.testDir.is_empty()
                && self.sessionReady
                && self.recordingIssue != RecordingIssue::Privacy
                && unsafe { SHQueryUserNotificationState() }
                    .is_ok_and(|v| v == QUNS_ACCEPTS_NOTIFICATIONS)
                && crate::privacy::check().is_ok();
            self.notices.offer(*a, ticks(), permitted)
        });
        self.tray(false, approved.map(Alert::text));
    }
    fn openAlert(&mut self, target: Alert) {
        if self.locked || self.welcoming || self.dialogOpen || self.changingArchive {
            return;
        }
        if self.open && self.entered {
            self.model.navigateNotice(target);
        } else {
            self.notices.opening = Some(target);
            if !self.open {
                self.launch()
            }
        }
    }
    fn tray(&mut self, add: bool, balloon: Option<&str>) {
        if cfg!(test) || !self.testDir.is_empty() || self.host.is_invalid() {
            return;
        }
        if add {
            self.trayRegistration = TrayRegistration::default();
        } else if self.trayRegistration.retryAt != 0 && self.trayRegistration.retryAt > ticks() {
            return;
        }
        if add || balloon.is_some_and(|b| self.notices.balloon.map(Alert::text) != Some(b)) {
            self.notices.balloon = None;
        }
        let mut tip = if self.lab != 0 {
            format!("LifeOS · 双屏对比中 · {}", self.labTip())
        } else if self.authorizing {
            "LifeOS · 等待记录方式确认，采集暂停".into()
        } else if self.recordingIssue == RecordingIssue::Privacy {
            format!("LifeOS · {}", crate::privacy::BLOCKED)
        } else if self.recordingIssue == RecordingIssue::Fault {
            "LifeOS · 采集异常，请打开硬件诊断".into()
        } else if self.paused {
            self.notices.status.pause.deadline().map_or_else(
                || "LifeOS · 已暂停".into(),
                |at| format!("LifeOS · 暂停至 {}", clockLabel(at, true)),
            )
        } else if self.open || self.locked {
            "LifeOS · 暂停采集".into()
        } else {
            format!(
                "LifeOS · 自动记录中 · {}",
                if self.bindings.id[0] != 0 {
                    self.bindings.text(0)
                } else {
                    "单击打开回溯".into()
                }
            )
        };
        let unread = self.notices.status.unread;
        let badge = unread > 0 && !self.locked && self.recordingIssue != RecordingIssue::Privacy;
        if badge {
            tip.push_str(&format!(" · {unread} 条未读"));
        }
        if self.notices.status.quiet {
            tip.push_str(" · 免打扰");
        }
        unsafe {
            let i = &mut self.icon;
            if !i.hIcon.is_invalid() {
                let _ = DestroyIcon(i.hIcon);
            }
            i.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
            i.hWnd = self.host;
            i.uID = 1;
            i.uCallbackMessage = TRAY;
            i.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
            i.hIcon = icon::tray(
                self.paused
                    || self.open
                    || self.locked
                    || self.authorizing
                    || self.recordingIssue == RecordingIssue::Privacy,
                self.recordingIssue == RecordingIssue::Fault,
                badge,
            );
            label(&mut i.szTip, &tip);
            if let Some(b) = balloon {
                i.uFlags |= NIF_INFO;
                label(&mut i.szInfoTitle, "LifeOS · 时光回溯");
                label(&mut i.szInfo, b);
                i.dwInfoFlags = NIIF_INFO | NIIF_RESPECT_QUIET_TIME;
                if self.notices.balloon.is_some() {
                    i.uFlags |= NIF_REALTIME;
                    i.dwInfoFlags |= NIIF_NOSOUND;
                }
            }
            self.trayRegistration.publish(ticks, |verb| {
                !i.hIcon.is_invalid() && Shell_NotifyIconW(verb, i).as_bool()
            });
        }
    }
    fn startSession(&mut self) {
        if self.sessionReady {
            return;
        }
        unsafe {
            if WTSRegisterSessionNotification(self.host, NOTIFY_FOR_THIS_SESSION).is_ok() {
                let _ = KillTimer(Some(self.host), RETRY_SESSION);
                self.sessionReady = true;
                self.notify(r#"{"cmd":"start"}"#);
            } else {
                assert_ne!(
                    SetTimer(Some(self.host), RETRY_SESSION, 3000, None),
                    0,
                    "session retry"
                )
            }
        }
    }
    pub fn endListen(&mut self) {
        self.listening = -1;
        unsafe {
            let _ = KillTimer(Some(self.host), KEYWAIT);
        }
    }
    pub fn keyState(&mut self, result: i32) {
        if !self.open || (self.welcoming && !self.testDir.is_empty()) {
            return;
        }
        self.model.update(&json!({"type":"keys","values":self.bindings.key,"active":self.bindings.id.map(|id|i32::from(id!=0)),"result":result,"ignored":self.gate.ignored}));
    }
    pub fn changeKey(&mut self, slot: i32, n: u32) {
        self.endListen();
        let code = unsafe { self.bindings.change(slot, n, self.testDir == "bridge") };
        let now = ticks();
        self.gate.hold(0, now);
        self.gate.hold(1, now);
        self.keyState(code);
        if code == 0 {
            self.tray(false, None)
        }
    }
    pub fn keyCommand(&mut self, cmd: &str) -> bool {
        if !self.open
            || !self.entered
            || self.locked
            || self.dialogOpen
            || self.welcoming
            || (!self.testDir.is_empty() && self.testDir != "bridge")
        {
            return false;
        }
        match cmd {
            "keyCancel" => self.endListen(),
            "keyWatch0" | "keyWatch1" => {
                self.listening = (cmd.as_bytes()[8] - b'0') as i32;
                if unsafe { SetTimer(Some(self.host), KEYWAIT, 12000, None) } == 0 {
                    self.endListen();
                    self.keyState(5)
                }
            }
            _ if cmd.starts_with("keySet0:") || cmd.starts_with("keySet1:") => self.changeKey(
                (cmd.as_bytes()[6] - b'0') as i32,
                cmd[8..].parse().unwrap_or(0),
            ),
            _ => return false,
        }
        true
    }
    pub fn drain(&mut self) {
        while let Some(effect) = COMMANDS.with_borrow_mut(|q| q.pop_front()) {
            match effect {
                Effect::Export(job) => self.beginExport(job),
                Effect::Send(cmd) => self.command(&cmd),
                Effect::Request(cmd) => {
                    if self.isolated || !self.open || self.locked || self.welcoming {
                        continue;
                    }
                    if let AppCommand::Frame(f, _) = &cmd {
                        if !self.entered && self.opening.requested < 0. && !f.small {
                            self.opening.requested = intro::elapsed()
                        }
                    }
                    if let Some(cb) = self.receive {
                        cb(cmd)
                    }
                }
                Effect::Forget => self.forgetFrames(),
            }
        }
    }
    fn chooseWelcome(&mut self, choice: i32) {
        if self.welcomeChoice.is_none() {
            self.welcomeChoice = Some((self.generation, choice));
            self.post(FIRST, 0);
        }
    }
    // Invalidate a queued document or PNG before its source is destroyed.
    // A completed, user-owned file is never deleted by archive operations.
    fn checkExportSource(&mut self, req: &Value) {
        if !self.exportPending() {
            return;
        }
        let invalidates = match req["cmd"].as_str() {
            Some("erase" | "retention") => true,
            Some("moveApproved") => req["backup"] != true,
            Some("chatStore") => matches!(req["op"].as_str(), Some("clear" | "delete")),
            Some("update") => req["action"] == "install",
            _ => false,
        };
        if invalidates {
            self.revokeExport();
        }
    }
    fn command(&mut self, cmd: &str) {
        if self.isolated || !self.open || self.locked {
            return;
        }
        if self.welcoming {
            match cmd {
                r#"{"cmd":"privacy"}"# => {
                    self.submit(json!({"cmd":"privacy","page":self.generation}))
                }
                "close" => self.chooseWelcome(0),
                "startDDA" | "startWGC" if self.entered => {
                    self.chooseWelcome(if cmd == "startDDA" { 3 } else { 2 })
                }
                _ => (),
            }
            return;
        }
        match cmd {
            "close" => self.post(CLOSEPAGE, 0),
            "quit" => unsafe { PostQuitMessage(0) },
            "openStartupSettings" => {
                if self.testDir.is_empty() && self.entered && self.model.sheet == "settings" {
                    let ok = unsafe {
                        ShellExecuteW(
                            None,
                            w!("open"),
                            w!("ms-settings:startupapps"),
                            None,
                            None,
                            SW_SHOWNORMAL,
                        )
                        .0 as isize
                            > 32
                    };
                    if !ok {
                        self.model
                            .tell("请在 Windows 设置 → 应用 → 启动中检查 LifeOS");
                    }
                }
            }
            "chooseFolder" => {
                if self.selected.is_some() && self.testDir.is_empty() && self.entered {
                    self.post(PICK, (self.model.sheet == "privacy") as isize)
                }
            }
            s if s.starts_with("key") => {
                self.keyCommand(s);
            }
            s if s.starts_with('{') => {
                // JSON object order is not a contract. Parse once and transfer
                // ownership directly to the serial worker.
                let Ok(mut req) = serde_json::from_str::<Value>(s) else {
                    return;
                };
                self.checkExportSource(&req);
                let moving = req["cmd"] == "moveApproved";
                if moving || req["cmd"] == "erase" {
                    self.model.forgetAsk();
                    self.changingArchive = true;
                    let mut r = RECT::default();
                    unsafe {
                        let _ = GetWindowRect(self.host, &mut r);
                    }
                    intro::finish();
                    intro::trigger();
                    intro::begin(
                        self.host,
                        r,
                        ticks(),
                        Some(if req["backup"] == true {
                            "正在校验历史备份…"
                        } else if moving {
                            "正在迁移本地历史…"
                        } else {
                            "正在更新本地历史…"
                        }),
                    );
                    self.releaseGraphics(false);
                    self.resetMonitor();
                    self.model = Model {
                        textId: self.model.textId + 1,
                        sheet: if moving && req["backup"] != true {
                            "settings"
                        } else {
                            "privacy"
                        }
                        .into(),
                        prefs: PreferencesState {
                            startup: self.model.prefs.startup,
                            login: self.model.prefs.login,
                            ..Default::default()
                        },
                        resultsView: ResultsState {
                            findId: self.model.resultsView.findId + 1,
                            ..Default::default()
                        },
                        ..Default::default()
                    };
                    self.keyState(-1);
                    self.generation += 1;

                    req["page"] = self.generation.into();
                    self.submit(req);
                    self.beginDevice();
                    return;
                }
                if req["cmd"] == "retention" {
                    self.model.forgetAsk();
                    self.model.resultsView.saved = SavedSearch::default();
                    self.forgetFrames();
                    self.surface.layouts.borrow_mut().clear();
                    self.clearAskMarkdown();
                    self.surface.badges.clear();
                    self.model.timeline.timelineReady = false;
                }
                self.submit(req);
            }
            _ => (),
        }
    }
    pub fn dismiss(&mut self, choice: i32, reuse: bool) {
        if !self.open {
            if !reuse {
                self.releaseGraphics(false)
            }
            return;
        }
        let initial = self.welcoming;
        self.assistantOpening = None;
        if initial {
            self.firstDestination = if !self.locked && matches!(choice, 2 | 3) {
                self.model.cfg.links.welcome
            } else {
                Default::default()
            };
        }
        if self.locked {
            self.model.forgetAsk()
        } else {
            self.model.suspendAsk()
        }
        self.drain();
        let retain = reuse
            && self.entered
            && !initial
            && !self.locked
            && self.rebuilds == 0
            && self.model.timeline.timelineReady
            && !self.changingArchive;
        self.welcoming = false;
        self.welcomeChoice = None;
        self.open = false;
        self.notices.opening = None;
        self.entered = false;
        self.changingArchive = false;
        self.generation += 1;
        self.endListen();
        self.gate.settle(ticks());
        unsafe {
            let _ = KillTimer(Some(self.host), WATCHDOG);
            if GetCapture() == self.host {
                let _ = ReleaseCapture();
            }
            intro::finish();
            self.wantSettings = false;
            let _ = ShowWindow(self.host, SW_HIDE);
        }
        self.releaseGraphics(retain);
        self.resetMonitor();
        self.model = Model::default();
        DIRTY.set(false);
        self.panel.clear();
        if initial {
            if let Some(cb) = self.consent {
                cb(0, if self.locked { 0 } else { choice });
            }
            if self.testDir == "welcome" {
                unsafe { PostQuitMessage(0) }
            }
        } else if self.testDir.is_empty() || self.testDir == "measure" {
            self.notify(r#"{"cmd":"hide"}"#)
        }
        self.tray(false, None)
    }
    fn fault(&mut self) {
        COMMANDS.with_borrow_mut(VecDeque::clear);
        self.dismiss(0, false);
        if self.testDir.is_empty() {
            self.tray(
                false,
                Some("回溯界面已安全收回。请再次呼出，或检查图形设备。"),
            )
        } else {
            unsafe { PostQuitMessage(2) }
        }
    }
    fn present(&mut self) {
        self.entered = true;
        unsafe {
            let _ = KillTimer(Some(self.host), WATCHDOG);
        }
        self.gate.settle(ticks());
        self.keyState(-1);
        intro::enter();
        unsafe {
            let _ = SetFocus(Some(self.host));
        }
        if !self.welcoming {
            if !self.wantSettings
                && self.notices.opening.is_none()
                && self.assistantOpening.is_none()
            {
                self.model
                    .firstSettings(std::mem::take(&mut self.firstDestination));
            }
            self.model.update(&json!({"type":"enter","feedback":intro::feedback(),"ready":intro::ready(),"settings":self.wantSettings as i32}));
        }
        self.wantSettings = false;
        if let Some(target) = self.notices.opening.take() {
            self.assistantOpening = None;
            self.model.navigateNotice(target);
        } else if let Some((lane, at, start, ticket)) = self.assistantOpening.take() {
            self.assistantSeek(lane, at, start, ticket);
        }
        if !self.testDir.is_empty() {
            eprintln!(
                "Entry {} ms, ready {} ms",
                intro::feedback(),
                intro::ready()
            )
        }
    }
    pub fn launch(&mut self) {
        if self.locked || self.open || self.dialogOpen {
            return;
        }
        intro::trigger();
        self.opening = OpenTiming::default();
        let at = ticks();
        self.entered = false;
        self.open = true;
        self.gate.start();
        self.generation += 1;
        self.rebuilds = 0;
        self.reveal = -1000.;
        self.model = Model::default();
        if !self.welcoming {
            self.notify(&format!(r#"{{"cmd":"show","page":{}}}"#, self.generation));
            self.notify(r#"{"cmd":"ready"}"#)
        } else {
            self.model.sheet = "welcome".into();
            // Only a profile without a recording choice asks for this screen.
            // Reopening settings from the tray should go straight to consent.
            if !self.tourShown {
                self.model.act("tour", 0);
                self.tourShown = true;
            }
            self.keyState(-1);
        }
        self.beginDevice();
        unsafe {
            let mut p = POINT::default();
            let _ = GetCursorPos(&mut p);
            let mut mi = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let _ = GetMonitorInfoW(MonitorFromPoint(p, MONITOR_DEFAULTTOPRIMARY), &mut mi);
            let r = if !self.testDir.is_empty() && self.testDir != "measure" {
                RECT {
                    left: 0,
                    top: 0,
                    right: W as i32,
                    bottom: H as i32,
                }
            } else {
                mi.rcMonitor
            };
            intro::begin(self.host, r, at, None);
            let _ = SetWindowPos(
                self.host,
                Some(HWND_TOPMOST),
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOACTIVATE,
            );
            if self.testDir.is_empty() {
                self.tray(false, None)
            }
            assert_ne!(
                SetTimer(Some(self.host), WATCHDOG, 8000, None),
                0,
                "open watchdog"
            );
        }
        repaint()
    }
    fn resetMonitor(&mut self) {
        if self.instrument {
            telemetry::telemetry_stop();
        }
        self.instrument = false;
        self.baseDiagnostics.clear()
    }
    fn diagnostics(&mut self) {
        if self.model.sheet != "diag" {
            if self.instrument {
                telemetry::telemetry_stop();
                self.instrument = false;
                self.model.prefs.diagnostics = std::mem::take(&mut self.baseDiagnostics)
            }
            return;
        }
        if !self.instrument {
            telemetry::telemetry_start();
            self.instrument = true;
            self.lastStats = -10000.;
            self.baseDiagnostics = self.model.prefs.diagnostics.clone();
        }
        if ms() - self.lastStats < 1000. {
            return;
        }
        self.lastStats = ms();
        let v = telemetry::poll();
        let mut stats = playback::Stats::default();
        unsafe {
            playback::pb_stats(&mut stats);
        }
        let val = |x: f64| {
            if x < 0. {
                "缺测".to_owned()
            } else {
                ((x + 0.5) as i32).to_string()
            }
        };
        let path = if stats.warps > 0 {
            "软件 WARP"
        } else {
            "硬件 D3D11"
        };
        self.model.prefs.diagnostics=format!("{}\n原生回溯    {path} · Direct2D / DirectWrite / DComp\n{}\n独立 / 共享显存 (MiB)    {} / {}\n解码 / 视频处理 / 3D / 拷贝 (%)    {} / {} / {} / {}\nPDH 状态    {} · 取消过期请求 {}",self.baseDiagnostics,self.presenter.decoder,val(v.dedicated),val(v.shared),val(v.decode),val(v.processing),val(v.gpu3d),val(v.copy),v.status,stats.cancelled);
        repaint();
    }
    fn animate(&self) -> bool {
        self.open
            && self.entered
            && !self.dialogOpen
            && self.model.timeline.timelineReady
            && (self.model.player.playing
                || self.model.player.gliding
                || self.model.scrolling()
                || self.model.askAnimating()
                || ms() - self.reveal < 145.)
    }
    fn recoverDevice(&mut self) {
        self.rebuilds += 1;
        assert!(self.rebuilds <= 1, "composition device unavailable");
        self.releaseGraphics(false);
        self.resetMonitor();
        self.opening.reused = false;
        self.beginDevice();
        repaint()
    }
    fn draw(&mut self) -> bool {
        if self.surface.chain.is_none() {
            self.openSurface();
            if !self.entered {
                self.opening.canvas = intro::elapsed();
                if !self.opening.reused && !self.complete() && !self.welcoming {
                    self.prepareHeader();
                }
            }
            if !self.entered || self.changingArchive {
                intro::behind()
            }
        }
        self.coalesceUntil = -1.;
        if !self.complete() {
            if !self.entered || self.changingArchive {
                return false;
            }
            let since = self.presenter.pendingSince;
            if self.model.sheet == "-"
                && !self.model.player.playing
                && !self.model.player.gliding
                && since >= 0.
                && ms() < since + 7.
            {
                self.coalesceUntil = since + 7.;
                return false;
            }
        }
        if self.panel != self.model.panel() {
            self.panel = self.model.panel().to_string();
            self.surface.hover.clear();
            self.reveal = if self.entered && intro::motion() && self.panel != "-" {
                ms()
            } else {
                -1000.
            };
        }
        let t = (((ms() - self.reveal) / 145.) as f32).clamp(0., 1.);
        self.native(1. - (1. - t) * (1. - t) * (1. - t));
        true
    }
    fn render(&mut self) {
        if !self.open
            || self.gpu.is_none()
            || self.dialogOpen
            || (!self.welcoming && !self.model.timeline.timelineReady)
        {
            return;
        }
        self.diagnostics();
        self.model.advanceFollow();
        if self.model.scrolling()
            || self.model.askAnimating()
            || (self.model.askPulsing() && ms() - self.lastDraw >= 50.)
            || self.model.askRetryWake(self.lastDraw, ms()) == Some(0)
        {
            repaint()
        }
        if self.model.moving() && self.model.tick() {
            repaint()
        }
        self.model.checkWindow();
        if self.coalesceUntil >= 0. && ms() >= self.coalesceUntil {
            repaint()
        }
        if !DIRTY.replace(false) && ms() - self.reveal >= 145. {
            return;
        }
        if self.model.onSearch() {
            self.model.resultsView.clipBottom = (self.viewport().bottom - 18.)
                .clamp(Model::clipTop + 320., Model::clipTop + Model::rowPitch * 3.);
            self.model.advanceScroll();
            self.model.moreResults()
        }
        self.scheduleFrames();
        self.drain();
        let before_draw = ms();
        match catch_unwind(AssertUnwindSafe(|| self.draw())) {
            Ok(true) => (),
            Ok(false) => return,
            Err(_) => {
                self.recoverDevice();
                return;
            }
        }
        self.lastDraw = ms();
        // A cooldown can expire between painting its label and presenting it.
        if self.model.askRetryWake(before_draw, self.lastDraw) == Some(0) {
            repaint();
        }
        self.queueAhead();
        if !self.entered {
            self.opening.presented = intro::elapsed();
            self.present()
        } else if self.changingArchive {
            self.changingArchive = false;
            intro::enter();
            unsafe {
                let _ = SetFocus(Some(self.host));
            }
        }
    }
    unsafe fn dispatchHotkey(&mut self, action: i32, tray: bool, now: u64, stamp: u32) {
        if !(0..=1).contains(&action) || self.locked || (self.dialogOpen && !tray) {
            return;
        }
        if !tray && self.listening >= 0 && self.open && self.entered {
            self.changeKey(self.listening, self.bindings.key[action as usize]);
            return;
        }
        if !self.gate.accept(action as u32, now, stamp) {
            return;
        }
        if tray {
            let _ = EndMenu();
        }
        if action == 1 && !self.welcoming {
            if self.paused && self.notices.status.pause.deadline().is_some() {
                self.submit(json!({"cmd":"pause","paused":false}));
            } else {
                self.notify(r#"{"cmd":"pause"}"#)
            }
        } else if self.open {
            self.dismiss(0, true)
        } else if tray {
            let _ = PostMessageW(Some(self.host), SHOW, WPARAM(0), LPARAM(0));
        } else {
            self.launch()
        }
    }
    fn menu(&mut self) {
        let status = if self.lab != 0 {
            "双屏对比中"
        } else if self.authorizing {
            "等待确认"
        } else if self.recordingIssue == RecordingIssue::Privacy {
            "隐私保护 · 双屏已暂停"
        } else if self.recordingIssue == RecordingIssue::Fault {
            "采集异常"
        } else if self.paused {
            "已暂停"
        } else if self.locked || self.open {
            "暂停采集"
        } else {
            "正在记录"
        };
        if self.dialogOpen || self.locked {
            return;
        }
        // The tray runs a nested modal loop with rendering suspended.
        // Mask the key before entering it, not on the next animation tick.
        if self.open && (self.model.sheet == "model" || self.model.cfg.provider.showKey) {
            self.model.cfg.provider.showKey = false;
            repaint();
            self.render();
        }
        self.dialogOpen = true;
        let n = self.notices.status;
        let deadline = n.pause.deadline().filter(|_| self.paused);
        let status = deadline.map_or_else(
            || status.to_owned(),
            |at| format!("暂停至 {}", clockLabel(at, true)),
        );
        let unread = if self.recordingIssue != RecordingIssue::Privacy && n.unread > 0 {
            format!("{} 条未读", n.unread)
        } else {
            String::new()
        };
        self.modal = Some(Modal::Menu(
            self.paused,
            self.welcoming,
            status,
            [self.bindings.text(0), self.bindings.text(1)],
            tray_menu::Notices {
                unread,
                quiet: n.quiet,
                alerts: n.alerts,
                timed: deadline.is_some(),
            },
        ));
    }
    fn menuChoice(&mut self, choice: i32, wasPaused: bool) {
        match choice {
            3 => unsafe { PostQuitMessage(0) },
            2 if self.welcoming => self.dismiss(0, true),
            _ if self.welcoming => (),
            4 if self.open && self.entered => self.model.update(&json!({"type":"settings"})),
            4 => {
                self.wantSettings = true;
                self.launch()
            }
            1 => self.launch(),
            2 => self.submit(json!({"cmd":"pause","paused":!wasPaused})),
            15 | 25 | 40 | 70 => self.submit(json!({"cmd":"pause","minutes":choice-10})),
            7 => self.openAlert(Alert::Hit(0)),
            8 => self
                .submit(json!({"cmd":"notice","setting":"hits","on":!self.notices.status.alerts})),
            9 => self
                .submit(json!({"cmd":"notice","setting":"quiet","on":!self.notices.status.quiet})),
            _ => (),
        }
    }
    fn message(&mut self, page: u32, j: &Value) {
        if !self.open || self.locked || (page != 0 && page != self.generation as u32) {
            return;
        }
        if self.welcoming && j["type"] != "privacy" {
            return;
        }
        if j["type"] == "frame" {
            if !self.model.measured(j) {
                self.acceptFrame(j)
            }
        } else {
            if j["type"] == "timeline" && self.instrument {
                self.resetMonitor()
            }
            self.model.update(j);
            self.model.finishWatchQuestion();
            if !self.entered && self.opening.timeline < 0. && self.model.timeline.timelineReady {
                self.opening.timeline = intro::elapsed()
            }
            if self.entered && !self.model.timeline.timelineReady && !j["message"].str().is_empty()
            {
                send(r#"{"cmd":"ready"}"#)
            }
        }
    }
    unsafe fn timer(&mut self, id: usize) {
        match id {
            RETRY_SESSION if self.testDir.is_empty() => self.startSession(),
            EXPIRE_DEVICE => self.expireWarm(ticks()),
            intro::TICK => intro::update(),
            KEYWAIT if self.listening >= 0 => {
                self.endListen();
                self.keyState(5)
            }
            WATCHDOG
                if self.open
                    && !self.entered
                    && ticks().saturating_sub(intro::started()) >= 7950 =>
            {
                self.dismiss(0, true);
                self.tray(false, Some("回溯加载超时，已取消本次打开。请重新呼出。"));
                if !self.testDir.is_empty() {
                    PostQuitMessage(12)
                }
            }
            1 if !self.testDir.is_empty() => PostQuitMessage(9),
            _ => (),
        }
    }
    fn session(&mut self, event: u32) {
        match event {
            WTS_SESSION_LOCK => self.sessionLocked = true,
            WTS_SESSION_UNLOCK => self.sessionLocked = false,
            WTS_CONSOLE_DISCONNECT | WTS_REMOTE_DISCONNECT => self.disconnected = true,
            WTS_CONSOLE_CONNECT | WTS_REMOTE_CONNECT => self.disconnected = false,
            _ => return,
        }
        self.syncSession()
    }
    fn syncSession(&mut self) {
        let next = self.sessionLocked || self.disconnected || self.suspended;
        if self.locked == next {
            return;
        }
        self.locked = next;
        if next {
            self.revokeExport();
            self.dismissAlert();
            self.notices.opening = None;
            if self.dialogOpen {
                unsafe {
                    let _ = EndMenu();
                }
                settings::cancel_history_picker();
                export::cancelPicker();
            }
            self.notify(r#"{"cmd":"lock"}"#);
            self.dismiss(0, false)
        } else {
            self.notify(r#"{"cmd":"unlock"}"#)
        }
        self.tray(false, None);
    }
    pub unsafe fn handle(&mut self, w: HWND, msg: u32, a: WPARAM, b: LPARAM) -> LRESULT {
        if msg == WM_SETFOCUS
            && self.open
            && self.entered
            && !self.locked
            && self.model.sheet == "settings"
            && self.testDir.is_empty()
        {
            self.command(r#"{"cmd":"startup"}"#);
        }
        if matches!(
            msg,
            WM_SIZE | WM_DPICHANGED | WM_CANCELMODE | WM_KILLFOCUS | WM_CAPTURECHANGED
        ) {
            self.cancelAskDrag(w, msg != WM_CAPTURECHANGED);
        }
        if msg == WM_KILLFOCUS
            && self.open
            && (self.dialogOpen
                || !self.entered
                || self.changingArchive
                || self.surface.chain.is_none())
        {
            self.model.cfg.provider.showKey = false;
            self.model.composition.clear();
            self.model.pendingHigh = 0;
            self.model.pointer.dragging = false;
            self.model.resultsView.slidingBar = false;
            self.model.pointer.pressed.clear();
            repaint();
        }
        if self.testDir != "measure"
            && self.open
            && self.entered
            && self.surface.chain.is_some()
            && !self.locked
            && !self.dialogOpen
            && !self.changingArchive
            && self.input(w, msg, a, b)
        {
            return LRESULT(0);
        }
        if self.taskbar != 0 && msg == self.taskbar {
            self.tray(true, None);
            return LRESULT(0);
        }
        let current = a.0 as i32 == self.generation;
        match msg {
            WM_SIZE => {
                let width = (b.0 & 0xffff) as i32;
                let height = ((b.0 >> 16) & 0xffff) as i32;
                if self.open
                    && self.gpu.is_some()
                    && self.surface.chain.is_some()
                    && a.0 != SIZE_MINIMIZED as usize
                    && width > 0
                    && height > 0
                    && (self.surface.width != width || self.surface.height != height)
                {
                    self.openSurface();
                    repaint()
                }
            }
            WM_DPICHANGED => {
                self.windowIcons.apply(w, (a.0 & 0xffff) as u32);
                if self.testDir.is_empty() {
                    self.tray(false, None);
                }
                if self.open && self.entered {
                    let mut mi = MONITORINFO {
                        cbSize: size_of::<MONITORINFO>() as u32,
                        ..Default::default()
                    };
                    if GetMonitorInfoW(MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST), &mut mi)
                        .as_bool()
                    {
                        let r = mi.rcMonitor;
                        let _ = SetWindowPos(
                            w,
                            None,
                            r.left,
                            r.top,
                            r.right - r.left,
                            r.bottom - r.top,
                            SWP_NOZORDER | SWP_NOACTIVATE,
                        );
                    }
                }
            }
            FIRST => {
                if self.welcoming && self.open && current {
                    if let Some((page, choice)) = self.welcomeChoice.take() {
                        if page == self.generation {
                            self.dismiss(choice, true)
                        }
                    }
                }
            }
            PICK => {
                if !self.dialogOpen && !self.welcoming && self.open && !self.locked && current {
                    if self.selected.is_some() {
                        self.dialogOpen = true;
                        self.modal = Some(Modal::Folder(b.0 == 1));
                    }
                }
            }
            AUTHORIZE => {
                if let Some(cb) = self.consent.filter(|_| self.testDir.is_empty()) {
                    if self.locked || self.dialogOpen || self.welcoming {
                        cb(a.0 as _, E_ABORT.0);
                        return LRESULT(0);
                    }
                    if self.open {
                        self.dismiss(0, true)
                    }
                    self.authorizing = true;
                    self.tray(false, None);
                    if b.0 == 2 {
                        self.welcoming = true;
                        self.launch()
                    } else {
                        self.dialogOpen = true;
                        self.modal = Some(Modal::Border(a.0 as u32, cb));
                    }
                }
            }
            LAB => {
                let code = a.0 as i32;
                self.lab = code.max(0);
                let msg = format!("双屏对比即将开始，个人历史已暂停。{}", self.labTip());
                self.tray(
                    false,
                    Some(match code {
                        4 => &msg,
                        1 => "A · WGC 基线，约 60 秒。请正常使用两块屏幕。",
                        2 => "B · WGC 限频，约 60 秒。请重复相同操作。",
                        3 => "C · DXGI 桌面复制，约 60 秒。请重复相同操作。",
                        -1 => "已中止双屏采集对比。",
                        -2 => "请在硬件诊断中查看对比结果或错误。",
                        _ => "对比结束，已生成本地 HTML 报告。",
                    }),
                )
            }
            NOTICE => {
                self.authorizing = false;
                self.tray(
                    false,
                    match a.0 {
                        1 => Some("Windows 已允许。新建采集会话时将为每屏请求无黄边。"),
                        2 => Some("已保留采集边框，可在硬件诊断中修改。"),
                        3 => Some("未取得无黄边权限，将保留黄边。请查看硬件诊断。"),
                        _ => None,
                    },
                )
            }
            WM_CLOSE => self.dismiss(0, true),
            WM_KEYDOWN => {
                if a.0 == 27 {
                    self.dismiss(0, true)
                }
            }
            CLOSEPAGE => {
                if self.open && current {
                    self.dismiss(0, true)
                }
            }
            WM_HOTKEY | TOGGLE => {
                let action = if msg == TOGGLE {
                    0
                } else {
                    self.bindings.lookup(a, b)
                };
                self.dispatchHotkey(
                    action,
                    tray_menu::is_active(),
                    ticks(),
                    GetMessageTime() as u32,
                );
            }
            SHOW => self.launch(),
            WM_DISPLAYCHANGE => {
                if !self.isolated {
                    self.notify(r#"{"cmd":"displayChanged"}"#);
                }
                self.discardWarm();
                if self.open && (self.testDir.is_empty() || self.testDir == "measure") {
                    self.dismiss(0, false)
                }
            }
            WM_DEVICECHANGE => {
                self.discardWarm();
                return DefWindowProcW(w, msg, a, b);
            }
            WM_POWERBROADCAST => {
                match a.0 as u32 {
                    PBT_APMSUSPEND => self.suspended = true,
                    PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND => self.suspended = false,
                    _ => return LRESULT(1),
                }
                self.syncSession();
                return LRESULT(1);
            }
            WM_ENDSESSION => {
                if a.0 != 0 {
                    self.dismiss(0, false);
                    PostQuitMessage(0)
                }
            }
            WM_WTSSESSION_CHANGE => self.session(a.0 as _),
            TRAY => match b.0 as u32 {
                WM_LBUTTONUP => self.launch(),
                WM_RBUTTONUP => self.menu(),
                NIN_BALLOONUSERCLICK => {
                    if let Some(target) = self.notices.click(ticks()) {
                        if !self.locked
                            && self.recordingIssue != RecordingIssue::Privacy
                            && crate::privacy::check().is_ok()
                        {
                            self.openAlert(target);
                        }
                    }
                }
                NIN_BALLOONHIDE | NIN_BALLOONTIMEOUT => self.notices.balloon = None,
                _ => (),
            },
            STATUS => {
                let issue = RecordingIssue::from_status(b.0);
                let notify = issue == RecordingIssue::Fault && issue != self.recordingIssue;
                self.paused = a.0 != 0;
                if self.open && !self.welcoming && self.model.prefs.paused != self.paused {
                    self.model.prefs.paused = self.paused;
                    repaint();
                }
                self.recordingIssue = issue;
                if issue == RecordingIssue::Privacy
                    || (self.paused && matches!(self.notices.balloon, Some(Alert::Hit(_))))
                {
                    self.dismissAlert()
                }
                self.receiveAlert(notify.then_some(Alert::Health(crate::notice::Fault::Capture)))
            }
            SEND => {
                let entry = delivery().pending.remove(&(b.0 as usize));
                if let Some((page, j)) = entry {
                    match j {
                        AppEvent::Notice(status, alert) => {
                            let changed = self.notices.status != status;
                            self.notices.status = status;
                            if status.quiet
                                || (matches!(self.notices.balloon, Some(Alert::Hit(_)))
                                    && (!status.alerts || status.unread == 0))
                            {
                                self.dismissAlert();
                            }
                            if changed || alert.is_some() {
                                self.receiveAlert(alert);
                                if self.open && self.model.sheet == "watch" {
                                    repaint();
                                }
                            }
                        }
                        AppEvent::AskSignals(subscription)
                            if self.open
                                && !self.locked
                                && !self.welcoming
                                && (page == 0 || page == self.generation as u32) =>
                        {
                            self.model.consumeSignals(subscription)
                        }
                        AppEvent::Restore {
                            epoch,
                            ticket,
                            mut value,
                        } => {
                            if epoch.load(std::sync::atomic::Ordering::Acquire) != ticket {
                                if let Some(fields) = value.as_object_mut() {
                                    fields.remove("active");
                                }
                            }
                            self.message(page, &value)
                        }
                        AppEvent::McpSeek {
                            lane,
                            at,
                            start,
                            ticket,
                        } => self.assistantSeek(lane, at, start, ticket),
                        AppEvent::Update(value) => self.message(page, &value),
                        AppEvent::FinishUpgrade => unsafe { PostQuitMessage(0) },
                        AppEvent::Background(reply) => {
                            if let Some(value) = reply.take() {
                                self.message(page, &value);
                            }
                        }
                        AppEvent::IdleUpgrade(commit) => {
                            // The worker may have posted this just before a hotkey,
                            // unlock, or tray action. Commit on the window owner.
                            if !self.open
                                && !self.welcoming
                                && !self.authorizing
                                && !self.dialogOpen
                                && !self.suspended
                                && (self.paused || self.locked)
                                && !self.exportPending()
                                && commit()
                            {
                                PostQuitMessage(0)
                            }
                        }
                        AppEvent::Hits(id, page_data)
                            if self.open
                                && !self.locked
                                && !self.welcoming
                                && (page == 0 || page == self.generation as u32) =>
                        {
                            self.model.readHits(id, page_data)
                        }
                        _ => (),
                    }
                }
            }
            WM_TIMER => self.timer(a.0),
            _ => return DefWindowProcW(w, msg, a, b),
        }
        LRESULT(0)
    }
    unsafe fn start(&mut self) {
        if self.testDir.is_empty() {
            self.taskbar = RegisterWindowMessageW(w!("TaskbarCreated"));
            let mut key = HKEY::default();
            let _ = RegCreateKeyExW(
                HKEY_CURRENT_USER,
                w!("Software\\LifeOS\\Rewind"),
                None,
                None,
                REG_OPTION_NON_VOLATILE,
                KEY_QUERY_VALUE | KEY_SET_VALUE,
                None,
                &mut key,
                None,
            );
            self.bindings.init(self.host, key);
            self.authorizing = true;
            self.tray(
                true,
                self.bindings
                    .id
                    .contains(&0)
                    .then_some("快捷键被占用。请从托盘打开设置，更换快捷键。"),
            );
            self.startSession();
            if !self.sessionReady {
                self.tray(false, Some("正在等待 Windows 会话服务，未开始记录。"))
            }
        } else {
            if self.testDir == "bridge" {
                self.bindings.init(self.host, HKEY::default());
                #[cfg(feature = "acceptance")]
                self.exerciseStandby();
            }
            if self.testDir == "measure" {
                WTSRegisterSessionNotification(self.host, NOTIFY_FOR_THIS_SESSION)
                    .expect("Session lock notification failed");
                assert!(
                    !FindWindowW(CLASS, None).is_ok_and(|w| w != self.host),
                    "LifeOS is running"
                )
            }
            self.welcoming = self.testDir == "welcome";
            SetTimer(
                Some(self.host),
                1,
                if self.testDir == "measure" || self.testDir == "bridge" {
                    180000
                } else {
                    60000
                },
                None,
            );
            self.launch();
        }
    }
    unsafe fn step(&mut self) {
        if self.trayRegistration.retryAt != 0 && ticks() >= self.trayRegistration.retryAt {
            self.tray(false, None);
        }
        if self.animate() && self.waitForPlay() {
            return;
        }
        if self.animate() && !self.surface.pace.is_invalid() && !self.surface.clocked {
            let wait = MsgWaitForMultipleObjectsEx(
                Some(&[self.surface.pace]),
                90,
                QS_ALLINPUT,
                MWMO_INPUTAVAILABLE,
            );
            if wait.0 == WAIT_OBJECT_0.0 + 1 && ms() - self.lastDraw < 14. {
                return;
            }
        }
        self.expireWarm(ticks());
        if self.graphics.removal.lost() {
            if self.open {
                self.recoverDevice()
            } else {
                self.discardWarm()
            }
        }
        self.finishDevice(false);
        self.render();
        self.drain();
        #[cfg(feature = "acceptance")]
        if self.testDir == "measure" {
            self.measureStep()
        } else if !self.testDir.is_empty() {
            self.exerciseTransparency();
            self.qaStep()
        }
        self.drain();
        if self.open
            && self.gpu.is_some()
            && !self.dialogOpen
            && DIRTY.get()
            && (self.welcoming || self.model.timeline.timelineReady)
            && (self.entered || self.complete())
        {
            return;
        }
        if self.animate() && !self.surface.pace.is_invalid() {
            return;
        }
        let mut delay = if self.animate() {
            (16. - (ms() - self.lastDraw)).max(1.) as u32
        } else if self.open && self.model.moving() {
            45
        } else if self.open && self.instrument {
            1000
        } else {
            u32::MAX
        };
        if self.open
            && self.entered
            && !self.dialogOpen
            && self.model.timeline.timelineReady
            && self.model.askPulsing()
        {
            delay = delay.min((50. - (ms() - self.lastDraw)).ceil().max(1.) as u32)
        }
        if self.open && !self.dialogOpen && self.coalesceUntil >= 0. {
            delay = delay.min((self.coalesceUntil - ms()).ceil() as u32)
        }
        if self.open && self.entered && !self.dialogOpen && self.model.timeline.timelineReady {
            if let Some(tick) = self.model.assistantDelay() {
                delay = delay.min(tick.max(1));
            }
            if let Some(tick) = self.model.followDelay() {
                delay = delay.min(tick.max(1));
            }
            if let Some(tick) = self.model.askRetryWake(self.lastDraw, ms()) {
                delay = delay.min(tick.max(1));
            }
        }
        if self.graphics.standby.expiry != 0 {
            delay = delay.min(self.graphics.standby.expiry.saturating_sub(ticks()) as u32)
        }
        if self.trayRegistration.retryAt != 0 {
            delay = delay.min(self.trayRegistration.retryAt.saturating_sub(ticks()) as u32);
        }
        if !self.testDir.is_empty() {
            delay = delay.min(12)
        }
        if !DEFERRED.with_borrow(VecDeque::is_empty) {
            return;
        }
        let mut wake = self.graphics.thread();
        if wake.is_invalid() {
            wake = self.graphics.removal.event
        }
        let handles = [wake];
        let _ = MsgWaitForMultipleObjectsEx(
            (!wake.is_invalid()).then_some(&handles[..]),
            delay,
            QS_ALLINPUT,
            MWMO_INPUTAVAILABLE,
        );
    }
    unsafe fn stop(&mut self) {
        self.revokeExport();
        self.dismiss(0, false);
        self.finishDevice(true);
        if self.testDir.is_empty() && !self.icon.hWnd.is_invalid() {
            let _ = Shell_NotifyIconW(NIM_DELETE, &self.icon);
            if !self.icon.hIcon.is_invalid() {
                let _ = DestroyIcon(self.icon.hIcon);
            }
        }
        if self.testDir.is_empty() || self.testDir == "measure" {
            let _ = WTSUnRegisterSessionNotification(self.host);
        }
        self.bindings.stop();
        if !self.bindings.root.is_invalid() {
            let _ = RegCloseKey(self.bindings.root);
        }
    }
}
// A nested modal loop may dispatch messages while Ui is borrowed. Defer
// value-only events. Never retain WM_DPICHANGED's suggested RECT pointer.
thread_local! {
static CURRENT:RefCell<Option<Box<Ui>>> =const{RefCell::new(None)};
static DEFERRED:RefCell<VecDeque<(u32,WPARAM,LPARAM)>>=const{RefCell::new(VecDeque::new())};
}
// Windows runs its own message pump during these calls. Drop the Ui
// borrow before entering it so lock/disconnect is processed immediately.
pub(super) enum Modal {
    Menu(bool, bool, String, [String; 2], tray_menu::Notices),
    Folder(bool),
    Export(export::Job),
    Border(u32, Complete),
}
impl Modal {
    fn run(self, w: HWND, generation: i32) {
        let mut choice = None;
        let mut folder = None;
        let mut export = None;
        unsafe {
            match self {
                Modal::Menu(paused, welcome, status, keys, notices) => {
                    choice = Some((
                        tray_menu::show(w, paused, welcome, &status, &keys[0], &keys[1], &notices),
                        paused,
                    ))
                }
                Modal::Export(job) => export = Some((job, export::choosePath(w, job))),
                Modal::Folder(backup) => {
                    folder = Some((backup, settings::choose_history(w, backup)))
                }
                Modal::Border(request, cb) => consent::border_dialog(request, cb),
            }
        }
        access(|ui| {
            ui.dialogOpen = false;
            if ui.locked || ui.generation != generation {
                return;
            }
            if let Some((choice, was_paused)) = choice {
                ui.menuChoice(choice, was_paused)
            }
            if ui.open {
                if let Some((job, selection)) = export {
                    ui.saveExport(job, selection);
                }
                match folder {
                    Some((backup, Ok(Some(path)))) if backup == (ui.model.sheet == "privacy") => {
                        if let Some(selection) = ui.selected {
                            selection(&path, backup)
                        }
                    }
                    Some((_, Err(_))) => ui
                        .model
                        .update(&json!({"message":"无法打开系统目录选择器，请重试。"})),
                    _ => (),
                }
            }
        });
    }
}
fn access<T>(f: impl FnOnce(&mut Ui) -> T) -> Option<T> {
    let (result, modal, w, generation) = CURRENT.with(|cell| {
        let mut slot = cell.try_borrow_mut().ok()?;
        let ui = slot.as_mut()?;
        let result = catch_unwind(AssertUnwindSafe(|| {
            let out = f(ui);
            ui.drain();
            // The host can change panels or replace the transcript without
            // sending a mouse event. Do not leave a vanished bar captured.
            if (ui.model.ask.chatGrab.is_some() || ui.model.pointer.pressed == ASK_SCROLLBAR)
                && (ui.dialogOpen
                    || !ui.open
                    || ui.model.ask.chatGrab.is_none()
                    || ui.askScrollbar().is_none())
            {
                ui.cancelAskDrag(ui.host, true);
            }
            out
        }));
        match result {
            Ok(result) => Some((result, ui.modal.take(), ui.host, ui.generation)),
            Err(_) => {
                ui.modal = None;
                ui.dialogOpen = false;
                ui.fault();
                None
            }
        }
    })?;
    if let Some(job) = modal {
        job.run(w, generation)
    }
    Some(result)
}
unsafe extern "system" fn proc(w: HWND, msg: u32, a: WPARAM, b: LPARAM) -> LRESULT {
    catch_unwind(AssertUnwindSafe(|| {
        match msg {
            WM_ERASEBKGND => return LRESULT(1),
            WM_MEASUREITEM if tray_menu::tray_measure(b.0 as _) => return LRESULT(1),
            WM_DRAWITEM if tray_menu::tray_draw(b.0 as _) => return LRESULT(1),
            _ => (),
        }
        let mut dispatched = false;
        if let Some(out) = access(|ui| {
            dispatched = true;
            ui.handle(w, msg, a, b)
        }) {
            return out;
        }
        if dispatched {
            // A failed dispatch has already run fault recovery. Never replay a
            // partially executed action as though it were a reentrant event.
            return LRESULT(0);
        }
        if matches!(
            msg,
            WM_SIZE
                | WM_KILLFOCUS
                | WM_DPICHANGED
                | WM_HOTKEY
                | WM_POWERBROADCAST
                | WM_DISPLAYCHANGE
                | WM_WTSSESSION_CHANGE
                | WM_ENDSESSION
                | WM_CLOSE
                | WM_TIMER
                | TRAY
                | STATUS
                | SHOW
                | SEND
                | PICK
                | FIRST
                | CLOSEPAGE
                | AUTHORIZE
                | NOTICE
                | LAB
                | TOGGLE
        ) {
            DEFERRED.with_borrow_mut(|q| {
                q.push_back((msg, a, if msg == WM_DPICHANGED { LPARAM(0) } else { b }))
            });
            return LRESULT(0);
        }
        DefWindowProcW(w, msg, a, b)
    }))
    .unwrap_or_else(|_| {
        PostQuitMessage(2);
        LRESULT(0)
    })
}
unsafe fn pump(w: HWND) -> i32 {
    if access(|ui| ui.start()).is_none() {
        return 2;
    }
    loop {
        for _ in 0..48 {
            if let Some((m, a, b)) = DEFERRED.with_borrow_mut(|q| q.pop_front()) {
                access(|ui| ui.handle(w, m, a, b));
                continue;
            }
            let mut msg = MSG::default();
            if !PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                break;
            }
            if msg.message == WM_QUIT {
                return msg.wParam.0 as i32;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        access(|ui| ui.step());
    }
}
pub(crate) unsafe fn shell(
    qa: &str,
    cb: Callback,
    report: Option<Complete>,
    pick: Option<Picked>,
) -> i32 {
    let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    if RoInitialize(RO_INIT_SINGLETHREADED).is_err() {
        return 1;
    }
    let wc = WNDCLASSW {
        style: CS_DBLCLKS,
        hInstance: GetModuleHandleW(None).unwrap_or_default().into(),
        lpfnWndProc: Some(proc),
        lpszClassName: CLASS,
        hIcon: lifeos_win::class_icon(),
        hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
        ..Default::default()
    };
    RegisterClassW(&wc);
    let Ok(host) = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP,
        CLASS,
        w!("LifeOS"),
        WS_POPUP,
        0,
        0,
        10,
        10,
        None,
        None,
        Some(wc.hInstance),
        None,
    ) else {
        RoUninitialize();
        return 1;
    };
    let dir = qa.to_owned();
    let regular = dir.is_empty();
    let mut ui = Box::new(Ui::default());
    ui.host = host;
    ui.windowIcons.apply(host, GetDpiForWindow(host));
    ui.testDir = dir;
    ui.receive = Some(cb);
    ui.consent = report;
    ui.selected = pick;
    ui.listening = -1;
    ui.lastPairReady = -1.;
    ui.coalesceUntil = -1.;
    ui.reveal = -1000.;
    ui.lastDraw = -1000.;
    ui.lastStats = -10000.;
    CURRENT.with_borrow_mut(|slot| *slot = Some(ui));
    DEFERRED.with_borrow_mut(VecDeque::clear);
    COMMANDS.with_borrow_mut(VecDeque::clear);
    setComplete(true);
    DIRTY.set(false);
    protection::privacy_set_owner(host);
    *delivery() = Delivery {
        host: host.0 as _,
        regular,
        canRequest: report.is_some(),
        ..Default::default()
    };
    let _ = DwmSetWindowAttribute(
        host,
        DWMWA_TRANSITIONS_FORCEDISABLED,
        (&1i32 as *const i32).cast(),
        4,
    );
    let result = catch_unwind(AssertUnwindSafe(|| pump(host))).unwrap_or(2);
    let clean = catch_unwind(AssertUnwindSafe(|| access(|ui| ui.stop())))
        .ok()
        .flatten()
        .is_some();
    *delivery() = Delivery::default();
    let retired = CURRENT.with_borrow_mut(Option::take);
    protection::privacy_set_owner(HWND::default());
    let _ = DestroyWindow(host);
    drop(retired);
    RoUninitialize();
    if clean {
        result
    } else {
        2
    }
}

#[test]
fn pause_hotkey_respects_modal_owner_lock_and_repeat_guard() {
    thread_local! {static CALLS: Cell<u32> = const {Cell::new(0)};}
    let mut ui = Ui::default();
    ui.dialogOpen = true;
    ui.receive = Some(|payload| {
        assert!(matches!(
            payload,
            AppCommand::Control(crate::protocol::Action::Pause, _)
        ));
        CALLS.set(CALLS.get() + 1);
    });
    unsafe {
        ui.dispatchHotkey(1, false, 500, 500);
        ui.locked = true;
        ui.dispatchHotkey(1, true, 1000, 1000);
        assert_eq!(CALLS.get(), 0);
        ui.locked = false;
        ui.dispatchHotkey(1, true, 1500, 1500);
        ui.dispatchHotkey(1, true, 1560, 1560);
        assert_eq!(CALLS.get(), 1);
    }
}

#[test]
fn pending_exports_are_revoked_only_for_source_changes_or_install() {
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };
    let mut ui = Ui::default();
    for req in [
        json!({"cmd":"erase"}),
        json!({"cmd":"retention"}),
        json!({"cmd":"moveApproved"}),
        json!({"cmd":"chatStore","op":"delete"}),
        json!({"cmd":"chatStore","op":"clear"}),
        json!({"cmd":"update","action":"install"}),
    ] {
        let tok = Arc::new(AtomicBool::new(false));
        ui.exporting = Some(tok.clone());
        for safe in [
            json!({"cmd":"moveApproved","backup":true}),
            json!({"cmd":"chatStore","op":"load"}),
            json!({"cmd":"update","action":"check"}),
        ] {
            ui.checkExportSource(&safe);
            assert!(ui.exportPending());
        }
        ui.checkExportSource(&req);
        assert!(!ui.exportPending() && tok.load(Ordering::Acquire));
    }
}
