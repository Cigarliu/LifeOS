//! Single-user Windows update lifecycle. Network work stays off the capture owner.
use super::*;
use serde_json::json;
use std::{
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt},
    process::Command,
    sync::{Arc, Mutex, MutexGuard},
    time::Instant,
};
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::ERROR_SUCCESS,
        System::Registry::*,
        UI::{
            Shell::ShellExecuteW,
            WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK, SW_SHOWNORMAL},
        },
    },
};

// An active installer can keep its temp file open past application exit.
// Only collect our own package names, after at least one day.
fn remove_stale(dir: &Path) {
    use std::os::windows::fs::MetadataExt;
    if !dir
        .symlink_metadata()
        .is_ok_and(|m| m.is_dir() && m.file_attributes() & 0x400 == 0)
    {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.take(256).flatten() {
        let path = entry.path();
        if !matches!(
            path.extension().and_then(|s| s.to_str()),
            Some("part" | "exe")
        ) {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let mut p = stem.split('-');
        if p.next() != Some("LifeOS")
            || version(p.next().unwrap_or("")).is_err()
            || p.next().and_then(|s| s.parse::<u32>().ok()).is_none()
            || p.next().and_then(|s| s.parse::<usize>().ok()).is_none()
            || p.next().is_some()
        {
            continue;
        }
        if entry.metadata().is_ok_and(|m| {
            m.is_file()
                && m.file_attributes() & 0x400 == 0
                && m.modified()
                    .ok()
                    .and_then(|d| d.elapsed().ok())
                    .is_some_and(|d| d.as_secs() > 86400)
        }) {
            let _ = fs::remove_file(path);
        }
    }
}
fn installed(exe: &Path) -> bool {
    let mut dir = [0u16; 1024];
    let mut len = std::mem::size_of_val(&dir) as u32;
    let state = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\LifeOS.Rewind_is1"),
            w!("InstallLocation"),
            RRF_RT_REG_SZ,
            None,
            Some(dir.as_mut_ptr().cast()),
            Some(&mut len),
        )
    };
    if state != ERROR_SUCCESS {
        return false;
    }
    let Ok(folder) = String::from_utf16(&dir[..dir.iter().position(|&c| c == 0).unwrap_or(0)])
    else {
        return false;
    };
    let path = Path::new(&folder);
    path.is_absolute()
        && path
            .join("LifeOS.exe")
            .to_string_lossy()
            .eq_ignore_ascii_case(&exe.to_string_lossy())
}
fn open(target: &std::ffi::OsStr) {
    let wide: Vec<_> = target.encode_wide().chain([0]).collect();
    unsafe {
        let _ = ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(wide.as_ptr()),
            None,
            None,
            SW_SHOWNORMAL,
        );
    }
}
struct Snapshot {
    prefs: Preferences,
    installed: bool,
    phase: &'static str,
    note: String,
    release: Option<Release>,
    file: Option<Temp>,
    progress: u8,
    source: String,
    later: String,
    retry: Option<Instant>,
    failures: usize,
}
impl Snapshot {
    fn busy(&self) -> bool {
        matches!(self.phase, "checking" | "downloading" | "installing")
    }
    fn deferred(&self) -> bool {
        self.release
            .as_ref()
            .is_some_and(|r| r.version == self.later)
    }
    fn view(&self) -> Value {
        let r = self.release.as_ref();
        json!({"type":"update","update":{"auto":self.prefs.auto,"installed":self.installed,"mirror":self.prefs.mirror,
        "route":self.prefs.route,"routes":MIRRORS,"source":label(&self.source),"bytes":r.map_or(0,|r|r.bytes),
        "autoDownload":self.prefs.auto_download,"idle":self.prefs.idle,"idleBlocked":self.deferred(),
        "status":self.phase,"message":self.note,"progress":self.progress,
        "version":r.map_or("",|r|r.version.as_str()),"notes":r.map_or("",|r|r.notes.as_str())}})
    }
    fn error(&mut self, e: String) {
        self.phase = "error";
        self.note = e;
    }
    fn install(&mut self) -> bool {
        if self.phase != "ready" {
            return false;
        }
        let (Some(file), Some(r)) = (self.file.take(), self.release.clone()) else {
            return false;
        };
        *PENDING.lock().unwrap_or_else(|e| e.into_inner()) = Some(Install {
            file,
            r,
            setup: self.installed,
        });
        self.phase = "installing";
        true
    }
}
type Shared = Arc<Mutex<Snapshot>>;
fn lock(s: &Shared) -> MutexGuard<'_, Snapshot> {
    s.lock().unwrap_or_else(|x| x.into_inner())
}
type Callback = fn(Value);
const PERIOD: Duration = Duration::from_secs(6 * 3600);
pub(crate) struct Updates {
    state: Shared,
    root: PathBuf,
    next: Instant,
    poll: Instant,
    quiet: Option<Instant>,
    was_safe: bool,
    notify: Callback,
    live: bool,
}
fn no_input() -> bool {
    use windows::Win32::{
        System::SystemInformation::GetTickCount,
        UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO},
    };
    let mut last = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    unsafe {
        GetLastInputInfo(&mut last).as_bool() && GetTickCount().wrapping_sub(last.dwTime) >= 300_000
    }
}
impl Updates {
    pub fn new(root: &Path, notify: Callback) -> Self {
        let live = !cfg!(any(test, feature = "acceptance")) && root.is_absolute();
        let prefs = if live {
            remove_stale(&root.join("Updates"));
            Preferences::load(root)
        } else {
            Preferences::default()
        };
        let now = Instant::now();
        Self {
            state: Arc::new(Mutex::new(Snapshot {
                prefs,
                installed: std::env::current_exe().is_ok_and(|p| installed(&p)),
                phase: "idle",
                note: String::new(),
                release: None,
                file: None,
                progress: 0,
                source: String::new(),
                later: String::new(),
                retry: None,
                failures: 0,
            })),
            root: root.into(),
            next: now + Duration::from_secs(15),
            poll: now,
            quiet: None,
            was_safe: false,
            notify,
            live,
        }
    }
    pub fn wait(&self, base: Duration) -> Duration {
        if self.live {
            base.min(self.poll.saturating_duration_since(Instant::now()))
        } else {
            base
        }
    }
    pub fn on_open(&mut self) {
        self.quiet = None;
        (self.notify)(lock(&self.state).view());
    }
    pub fn tick(&mut self, safe: bool, request: fn(Box<dyn FnOnce() -> bool + Send>)) {
        self.schedule(safe, request, no_input)
    }
    fn schedule(
        &mut self,
        safe: bool,
        request: impl FnOnce(Box<dyn FnOnce() -> bool + Send>),
        input_idle: fn() -> bool,
    ) {
        if !self.live {
            return;
        }
        if !safe {
            self.quiet = None
        }
        let now = Instant::now();
        if safe != self.was_safe {
            self.was_safe = safe;
            self.poll = now;
        }
        if now < self.poll {
            return;
        }
        let mut s = lock(&self.state);
        self.poll = now + PERIOD;
        if !s.prefs.auto {
            return;
        }
        if s.prefs.idle && safe {
            self.quiet.get_or_insert(now);
            self.poll = now + Duration::from_secs(5);
        }
        let idle = s.prefs.idle
            && safe
            && !s.deferred()
            && self
                .quiet
                .is_some_and(|t| t.elapsed() >= Duration::from_secs(300))
            && input_idle();
        if s.busy() {
            self.poll = now + Duration::from_secs(2);
            return;
        }
        // A withdrawn package must not keep an old download in the retry loop.
        if now >= self.next && s.release.is_some() {
            s.failures = 0;
            self.next = now + PERIOD;
            drop(s);
            self.start(false, true);
            return;
        }
        if let Some(at) = s.retry {
            if now < at {
                self.poll = self.poll.min(at);
                if s.release.is_some() {
                    self.poll = self.poll.min(self.next)
                }
                return;
            }
            if s.release.is_some() && !s.prefs.auto_download && !idle {
                self.poll = self.poll.min(self.next);
                return;
            }
            let fetch = s.release.is_some();
            drop(s);
            self.start(fetch, true);
            return;
        }
        if now >= self.next {
            self.next = now + PERIOD;
            drop(s);
            self.start(false, true);
            return;
        }
        self.poll = self.poll.min(self.next);
        if s.phase == "available" && (s.prefs.auto_download || idle) {
            drop(s);
            self.start(true, true)
        } else if idle && s.phase == "ready" {
            let state = self.state.clone();
            let target = s.release.as_ref().map(|r| r.sha.clone());
            drop(s);
            request(Box::new(move || {
                let Ok(mut s) = state.try_lock() else {
                    return false;
                };
                s.prefs.auto
                    && s.prefs.idle
                    && !s.deferred()
                    && s.release.as_ref().map(|r| &r.sha) == target.as_ref()
                    && input_idle()
                    && s.install()
            }))
        }
    }
    pub fn command(&mut self, v: &Value, quit: fn()) {
        let mut s = lock(&self.state);
        let action = v["action"].as_str().unwrap_or("");
        if !self.live && action != "list" {
            s.error("验收模式下不联网更新".into());
            (self.notify)(s.view());
            return;
        }
        let matches = s
            .release
            .as_ref()
            .is_some_and(|r| v["version"] == r.version);
        match action {
            "project" => open(std::ffi::OsStr::new(PROJECT)),
            "commit" => {
                if let Some(sha) = option_env!("LIFEOS_COMMIT") {
                    open(std::ffi::OsStr::new(&format!("{PROJECT}/commit/{sha}")))
                }
            }
            "release" => open(std::ffi::OsStr::new(&format!("{PROJECT}/releases/latest"))),
            "folder" => {
                if let Some(p) = s.file.as_ref().and_then(|p| p.0.parent()) {
                    open(p.as_os_str())
                }
            }
            "check" | "download" if !s.busy() => {
                s.failures = 0;
                drop(s);
                self.next = Instant::now() + PERIOD;
                self.start(action == "download", false);
                return;
            }
            "save" if !s.busy() => {
                let result = (|| -> Res<Preferences> {
                    let prefs = Preferences {
                        auto: v["auto"].as_bool().ok_or(INVALID)?,
                        auto_download: v["autoDownload"].as_bool().ok_or(INVALID)?,
                        idle: v["idle"].as_bool().ok_or(INVALID)?,
                        route: v["route"].as_str().ok_or(MIRROR)?.to_owned(),
                        mirror: v["mirror"].as_str().ok_or(MIRROR)?.to_owned(),
                    }
                    .validated()?;
                    prefs.save(&self.root)?;
                    Ok(prefs)
                })();
                match result {
                    Ok(p) => {
                        let enabling = p.auto && !s.prefs.auto;
                        let changed = p.route != s.prefs.route || p.mirror != s.prefs.mirror;
                        s.prefs = p;
                        s.note = "更新设置已保存".into();
                        s.retry = None;
                        s.failures = 0;
                        self.quiet = None;
                        self.poll = Instant::now();
                        if s.phase == "error" {
                            s.phase = if s.release.is_some() {
                                "available"
                            } else {
                                "idle"
                            }
                        }
                        if enabling || changed && s.phase != "ready" {
                            self.next = Instant::now()
                        }
                    }
                    Err(e) => {
                        s.note = e;
                        if s.file.is_none() {
                            s.phase = "error"
                        }
                    }
                }
            }
            "later" if matches => {
                s.later = s.release.as_ref().unwrap().version.clone();
                self.quiet = None;
                self.poll = Instant::now();
            }
            "install" if matches && s.install() => {
                drop(s);
                quit();
                return;
            }
            _ => {}
        }
        (self.notify)(s.view())
    }
    fn start(&mut self, fetch: bool, background: bool) {
        let mut s = lock(&self.state);
        if s.busy() {
            return;
        }
        if fetch && (s.release.is_none() || s.phase == "ready") {
            (self.notify)(s.view());
            return;
        }
        let prepared = if fetch { s.release.clone() } else { None };
        let setup = s.installed;
        let prefs = s.prefs.clone();
        if !fetch {
            s.release = None
        }
        s.file = None;
        s.note.clear();
        s.progress = 0;
        s.retry = None;
        s.phase = if fetch { "downloading" } else { "checking" };
        self.poll = Instant::now() + Duration::from_secs(1);
        (self.notify)(s.view());
        let state = self.state.clone();
        let notify = self.notify;
        let dir = self.root.join("Updates");
        if std::thread::Builder::new()
            .name("LifeOS release".into())
            .spawn(move || {
                let mut retry_after = 0;
                let work = || -> Res<()> {
                    fs::create_dir_all(&dir).map_err(|_| IO_ERROR)?;
                    let rt = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .map_err(|_| NETWORK)?;
                    let routes = lines(&prefs, &cache::last(&dir));
                    let report = |name: &str, n: u8| {
                        let mut s = lock(&state);
                        s.source = name.into();
                        s.progress = n;
                        notify(s.view());
                    };
                    if let Some(r) = prepared {
                        let (file, used) =
                            rt.block_on(download(&dir, &routes, &r, &mut retry_after, report))?;
                        let file = cache::keep(&dir, file)?;
                        cache::remember(&dir, &used);
                        let mut s = lock(&state);
                        s.file = Some(file);
                        s.progress = 100;
                        s.phase = "ready";
                    } else {
                        let (release, used) =
                            rt.block_on(check(&routes, setup, &mut retry_after, |name| {
                                report(name, 0)
                            }))?;
                        if cache::last(&dir).is_empty() || used != "direct" {
                            cache::remember(&dir, &used);
                        }
                        let file = release.as_ref().and_then(|r| cache::cached(&dir, r));
                        let mut s = lock(&state);
                        if file.is_some() {
                            s.progress = 100;
                            s.phase = "ready"
                        } else if release.is_some() {
                            s.phase = "available"
                        } else {
                            s.phase = "current";
                            let _ = fs::remove_file(dir.join("verified.exe"));
                        }
                        s.source = used;
                        s.file = file;
                        s.release = release;
                    }
                    Ok(())
                };
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work))
                    .unwrap_or_else(|_| Err(NETWORK.into()));
                let mut s = lock(&state);
                if let Err(e) = result {
                    if background && e == NETWORK {
                        let wait = retry_delay(s.failures, retry_after, fetch);
                        s.retry = Some(Instant::now() + Duration::from_secs(wait));
                        s.failures += 1;
                        s.error(format!(
                            "网络暂时不可用，{} 分钟后重试。",
                            wait.div_ceil(60)
                        ))
                    } else {
                        s.error(e)
                    }
                } else {
                    s.failures = 0
                }
                notify(s.view());
            })
            .is_err()
        {
            s.error("无法启动更新任务".into());
            (self.notify)(s.view())
        }
    }
}
struct Install {
    file: Temp,
    r: Release,
    setup: bool,
}
static PENDING: Mutex<Option<Install>> = Mutex::new(None);
impl Install {
    fn launch(&self, release: fn()) -> Res<()> {
        // Deny write/delete sharing across the final verification and CreateProcess.
        let mut f = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&self.file.0)
            .map_err(|_| CORRUPT)?;
        verify(&f, &self.r)?;
        let current = std::env::current_exe().map_err(|_| IO_ERROR)?;
        if installed(&current) != self.setup {
            return Err(IO_ERROR.into());
        }
        if self.setup {
            release();
            Command::new(&self.file.0)
                .current_dir(self.file.0.parent().ok_or(IO_ERROR)?)
                .args([
                    "/NORESTART",
                    "/SP-",
                    "/LIFEOSUPDATE=1",
                    "/VERYSILENT",
                    "/SUPPRESSMSGBOXES",
                ])
                .spawn()
                .map_err(|_| IO_ERROR)?;
        } else {
            use std::io::Seek;
            f.rewind().map_err(|_| IO_ERROR)?;
            let dir = current.parent().ok_or(IO_ERROR)?;
            let (stage, mut writer) = create(dir, "next", "tmp")?;
            let stage = Temp(stage);
            std::io::copy(&mut f, &mut writer)
                .and_then(|_| writer.sync_all())
                .map_err(|_| IO_ERROR)?;
            drop(writer);
            verify(fs::File::open(&stage.0).map_err(|_| IO_ERROR)?, &self.r)?;
            let backup = current.with_extension(format!(
                "{}.{}.bak",
                env!("CARGO_PKG_VERSION"),
                std::process::id()
            ));
            if backup.exists() {
                return Err(IO_ERROR.into());
            }
            let _bridges = crate::mcp::handoff()?;
            fs::rename(&current, &backup).map_err(|_| IO_ERROR)?;
            let result = (|| -> Res<()> {
                fs::rename(&stage.0, &current).map_err(|_| IO_ERROR)?;
                let guard = fs::OpenOptions::new()
                    .read(true)
                    .share_mode(1)
                    .open(&current)
                    .map_err(|_| IO_ERROR)?;
                verify(&guard, &self.r)?;
                release();
                Command::new(&current)
                    .current_dir(dir)
                    .spawn()
                    .map_err(|_| IO_ERROR)?;
                Ok(())
            })();
            if let Err(problem) = result {
                if fs::rename(&backup, &current).is_err() {
                    return Err(
                        "无法恢复旧版。请在原程序目录中找到 .bak 文件，改回原程序名后再打开。"
                            .into(),
                    );
                }
                return Err(problem);
            }
            let _ = fs::remove_file(&backup);
        }
        Ok(())
    }
}
// Consume a verified package only after the database and encoders have closed.
pub(crate) fn finish(release: fn()) -> i32 {
    let plan = PENDING.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(p) = plan {
        if let Err(problem) = p.launch(release) {
            let message = format!("更新未完成。{problem} 历史数据未删除。");
            let wide: Vec<u16> = message.encode_utf16().chain([0]).collect();
            unsafe {
                let _ = MessageBoxW(
                    None,
                    PCWSTR(wide.as_ptr()),
                    w!("LifeOS"),
                    MB_OK | MB_ICONERROR,
                );
            }
            return 1;
        }
    }
    0
}

// Exercise the same rename and CreateProcess operations from a running copy.
// The replacement is a tiny marker program, never a running desktop recorder.
#[cfg(test)]
#[test]
#[ignore = "Windows sandbox upgrade with a disposable Rust fixture"]
fn portable_handoff() {
    const NAME: &str = "LifeOS-portable-test.exe";
    let current = std::env::current_exe().unwrap();
    let tmp = std::env::temp_dir();
    if current.file_name().unwrap() == NAME {
        let parent = current.parent().unwrap();
        assert_eq!(
            parent.parent().unwrap().canonicalize().unwrap(),
            tmp.canonicalize().unwrap()
        );
        assert!(parent
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("lifeos-transfer-"));
        let file = Temp(parent.join("candidate.exe"));
        let bytes = fs::read(&file.0).unwrap();
        let mut p = Install {
            file,
            setup: false,
            r: Release {
                version: "99.0.0".into(),
                notes: String::new(),
                url: String::new(),
                bytes: bytes.len() as u64,
                sha: "0".repeat(64),
            },
        };
        assert!(p
            .launch(|| panic!("must not release the singleton on failed verification"))
            .is_err());
        p.r.sha = Sha256::digest(bytes)
            .iter()
            .map(|n| format!("{n:02x}"))
            .collect();
        p.launch(|| {}).unwrap();
        return;
    }
    let dir = tmp.join(format!("lifeos-transfer-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let test = dir.join(NAME);
    fs::copy(current, &test).unwrap();
    let code = dir.join("marker.rs");
    fs::write(
        &code,
        r#"fn main(){std::fs::write("started", b"ok").unwrap();}"#,
    )
    .unwrap();
    let fixture = dir.join("candidate.exe");
    assert!(Command::new("rustc")
        .arg(code)
        .arg("-o")
        .arg(&fixture)
        .current_dir(&dir)
        .status()
        .unwrap()
        .success());
    let expected = fs::read(&fixture).unwrap();
    let status = Command::new(&test)
        .args([
            "--ignored",
            "--exact",
            "updater::host::portable_handoff",
            "--nocapture",
        ])
        .current_dir(&dir)
        .status()
        .unwrap();
    assert!(status.success());
    for _ in 0..200 {
        if fs::read(dir.join("started")).unwrap_or_default() == b"ok" {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(fs::read(dir.join("started")).unwrap(), b"ok");
    assert_eq!(fs::read(test).unwrap(), expected);
    for _ in 0..80 {
        if fs::remove_dir_all(&dir).is_ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("upgrade scratch directory still in use");
}

#[cfg(test)]
#[test]
fn idle_upgrade_requires_uninterrupted_quiet_and_rechecks_on_the_window_thread() {
    let mut u = Updates::new(Path::new(":memory:"), |_| {});
    u.live = true;
    u.next = Instant::now() + PERIOD;
    let mut s = lock(&u.state);
    s.prefs.idle = true;
    s.phase = "ready";
    s.release = Some(Release {
        version: "99.1.0".into(),
        notes: String::new(),
        url: String::new(),
        bytes: 3,
        sha: "a".repeat(64),
    });
    drop(s);
    let unexpected = |_: Box<dyn FnOnce() -> bool + Send>| panic!("premature installation");
    u.schedule(true, unexpected, || true);
    assert!(u.quiet.is_some());
    u.quiet = Some(Instant::now() - Duration::from_secs(305));
    u.schedule(false, unexpected, || true);
    assert!(u.quiet.is_none());
    u.schedule(true, unexpected, || true);
    u.quiet = Some(Instant::now() - Duration::from_secs(305));
    u.poll = Instant::now();
    u.schedule(true, unexpected, || false);
    lock(&u.state).later = "99.1.0".into();
    u.poll = Instant::now();
    u.schedule(true, unexpected, || true);
    lock(&u.state).later.clear();
    u.poll = Instant::now();
    let mut requested = false;
    u.schedule(
        true,
        |commit| {
            requested = true;
            // The package was removed between the background decision and commit.
            assert!(!commit());
        },
        || true,
    );
    assert!(requested);
    assert_eq!(lock(&u.state).phase, "ready");
}
