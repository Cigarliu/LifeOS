//! Access grants belong to the Windows profile, outside movable history. Only
//! a digest of the per-client capability is kept in the encrypted policy.
use super::{clients, evidence, output, pipe, CLIENTS, DENIED, UNSAFE};
use crate::{db::Db, resident::now};
use lifeos::Res;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, VecDeque},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Mutex, OnceLock,
    },
    time::{Duration, Instant},
};

mod access;
pub(super) use access::Session;
const STORE: &str = "无法保存本机授权，AI 访问已关闭。";
const BLOCK: &str = "mcp-disabled";
const BAD: &str = "请核对助手、时间范围和读取权限。";
#[derive(Clone, Serialize, Deserialize)]
struct Grant {
    digest: String,
    minutes: i64,
    screen: i64,
    app: String,
    ocr: bool,
    bookmarks: bool,
}
fn hash(token: &str) -> String {
    Sha256::digest(token.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
impl Grant {
    fn parse(v: &Value, digest: String) -> Res<Self> {
        let minutes = v["minutes"].as_i64().ok_or(BAD)?;
        let screen = v["screen"].as_i64().ok_or(BAD)?;
        let app = v["app"].as_str().ok_or(BAD)?.trim();
        if !matches!(minutes, 15 | 60 | 120 | 480 | 1440 | 10080 | 43200)
            || !(0..=2).contains(&screen)
            || app.chars().count() > 96
            || app.chars().any(char::is_control)
            || app.contains(['/', '\\', ':', '*', '?'])
            || app.eq_ignore_ascii_case(".exe")
            || app
                .chars()
                .any(|c| matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        {
            return Err(BAD.into());
        }
        Ok(Self {
            digest,
            minutes,
            screen,
            app: app.to_string(),
            ocr: v["ocr"].as_bool().ok_or(BAD)?,
            bookmarks: v["bookmarks"].as_bool().ok_or(BAD)?,
        })
    }
    fn scope(&self) -> evidence::Scope {
        let t = now();
        evidence::Scope {
            from: t - self.minutes * 60_000,
            until: t + 1,
            lane: self.screen - 1,
            app: self.app.clone(),
            text: self.ocr,
            bookmarks: self.bookmarks,
        }
    }
}
#[derive(Default, Clone, Serialize, Deserialize)]
struct Profile {
    enabled: bool,
    grants: BTreeMap<String, Grant>,
}
impl Profile {
    fn load(root: &Path) -> Res<Self> {
        if root.join(BLOCK).try_exists().map_err(|_| STORE)? {
            return Err(STORE.into());
        }
        let db = Db::open(&root.join("location.db"))?;
        db.exec(
            "CREATE TABLE IF NOT EXISTS mcp_policy(id INTEGER PRIMARY KEY,data BLOB NOT NULL)",
            &[],
        )?;
        let mut config = Self::default();
        db.query("SELECT data FROM mcp_policy WHERE id=1", &[], |r| {
            let bytes = lifeos::crypt(r.bytes(0), false)?;
            config = serde_json::from_slice(&bytes).map_err(|_| STORE)?;
            Ok(())
        })?;
        Ok(config)
    }
    fn save(&self, root: &Path) -> Res<()> {
        let bytes = lifeos::crypt(&serde_json::to_vec(self).map_err(|_| STORE)?, true)?;
        Db::open(&root.join("location.db"))?.put(
            "INSERT OR REPLACE INTO mcp_policy VALUES(1,?)",
            &[],
            &bytes,
        )
    }
}
#[derive(Default)]
struct History {
    last: BTreeMap<String, i64>,
    events: VecDeque<Value>,
    calls: BTreeMap<String, VecDeque<Instant>>,
}
#[derive(Default)]
struct Host {
    root: PathBuf,
    path: PathBuf,
    profile: Profile,
    audit: History,
    failure: String,
}
fn host() -> std::sync::MutexGuard<'static, Host> {
    static GLOBAL: OnceLock<Mutex<Host>> = OnceLock::new();
    GLOBAL
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}
static LISTENER: Mutex<Option<pipe::Listener>> = Mutex::new(None);
static EPOCH: AtomicU64 = AtomicU64::new(1);
static QUEUED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static READY: AtomicU64 = AtomicU64::new(0);
static ON: AtomicBool = AtomicBool::new(false);
pub(super) fn epoch() -> u64 {
    EPOCH.load(Ordering::Acquire)
}
pub(crate) fn current(ticket: u64) -> bool {
    ON.load(Ordering::Acquire)
        && queue_clear()
        && READY.load(Ordering::Acquire) == ticket
        && epoch() == ticket
}
fn queue_clear() -> bool {
    QUEUED.load(Ordering::Acquire) == 0
}
pub(crate) fn pending() -> u64 {
    QUEUED.fetch_add(1, Ordering::AcqRel);
    revoke()
}
pub(crate) fn handled() {
    QUEUED.fetch_sub(1, Ordering::AcqRel);
}
// Called synchronously from the UI inbox, before slow operations like erase.
pub(crate) fn revoke() -> u64 {
    EPOCH.fetch_add(1, Ordering::AcqRel) + 1
}
pub(crate) fn sync_state(ticket: u64, path: &Path, allow: bool) {
    let ticket = ticket.max(epoch());
    if !path.as_os_str().is_empty() {
        host().path = path.to_owned();
    }
    READY.store(if allow { ticket } else { 0 }, Ordering::Release);
}
fn listen(enabled: bool) -> Res<()> {
    let mut slot = LISTENER.lock().map_err(|_| STORE)?;
    if !enabled {
        ON.store(false, Ordering::Release);
        slot.take();
    } else if !slot.as_ref().is_some_and(pipe::Listener::live) {
        ON.store(false, Ordering::Release);
        *slot = Some(pipe::Listener::start()?);
        ON.store(true, Ordering::Release);
    }
    Ok(())
}
pub(crate) fn initialize(root: &Path, path: &Path) {
    let ticket = revoke();
    let mut next = Host {
        root: root.into(),
        path: path.into(),
        ..Host::default()
    };
    if let Ok(profile) = Profile::load(root) {
        next.profile = profile;
    } else {
        next.failure = "授权信息无法读取，访问已关闭。".into();
    }
    if let Err(e) = listen(next.profile.enabled) {
        next.failure = e;
        next.profile.enabled = false;
    }
    *host() = next;
    sync_state(ticket, path, false);
}
fn config(action: &str, id: &str, v: &Value, home: &Path, exe: &Path) -> Res<String> {
    let mut profile = host().profile.clone();
    let mut remove = Vec::new();
    let message = match action {
        "enable" => {
            profile.enabled = true;
            "已开启，只有完成授权的助手可以查询。"
        }
        "disable" => {
            profile.enabled = false;
            "已暂停全部访问，保留助手配置。"
        }
        "disconnect_all" => {
            remove.extend(profile.grants.keys().cloned());
            profile.grants.clear();
            profile.enabled = false;
            "已撤销全部助手的访问权限。"
        }
        "disconnect" if CLIENTS.contains(&id) => {
            profile.grants.remove(id);
            remove.push(id.to_string());
            "已断开并撤销权限。"
        }
        "connect" | "grant" | "copy" if profile.enabled && CLIENTS.contains(&id) => {
            let token = pipe::random()?;
            let digest = match action {
                "grant" => profile.grants.get(id).ok_or(DENIED)?.digest.clone(),
                "copy" if id == "other" => String::new(),
                "connect" if id != "other" => hash(&token),
                _ => return Err(BAD.into()),
            };
            let grant = Grant::parse(v, digest)?;
            if action == "connect" {
                clients::install(home, exe, id, &token)?;
            }
            if action == "copy" {
                let prompt = clients::setup_prompt(exe, id)?;
                if unsafe { crate::ui::shell::copy_text(&prompt) } != 1 {
                    return Err("复制失败，请稍后重试。".into());
                }
            }
            profile.grants.insert(id.to_string(), grant);
            match action {
                "copy" => "已复制指令。请发给本机 AI，每次新会话需确认。",
                "connect" => "配置已写入，请在助手中重新加载 MCP 或重启助手。",
                _ => "权限已更新，原会话的引用已失效。",
            }
        }
        _ => return Err(BAD.into()),
    };
    let root = host().root.clone();
    listen(profile.enabled)?;
    let marker = root.join(BLOCK);
    if profile.save(&root).is_err()
        || marker.try_exists().unwrap_or(true) && std::fs::remove_file(&marker).is_err()
    {
        let _ = listen(false);
        // If a database error prevented revocation, never reload stale grants
        // after a restart. The marker holds no secrets.
        let failure = if std::fs::write(marker, []).is_ok() {
            STORE
        } else {
            "授权无法保存。本次访问已关闭，重启可能恢复旧权限，请检查存储后重试。"
        };
        let mut h = host();
        h.profile = Profile::default();
        h.audit.last.clear();
        h.failure = failure.into();
        return Err(failure.into());
    }
    {
        let mut h = host();
        h.profile = profile;
        match action {
            "connect" | "copy" | "disconnect" => {
                h.audit.last.remove(id);
            }
            "disconnect_all" => h.audit.last.clear(),
            _ => {}
        }
        h.failure.clear();
    }
    // Always revoke on the server first, even if a client changed its file.
    let mut residual = false;
    for id in remove {
        if id != "other" && clients::remove(home, exe, &id).is_err() {
            residual = true;
        }
    }
    if residual {
        return Ok("已撤销访问。客户端配置已改变，未覆盖，请在助手内移除旧条目。".into());
    }
    Ok(message.to_string())
}
fn snapshot(ticket: &Value, result: Res<String>) -> Value {
    let live = LISTENER
        .lock()
        .is_ok_and(|l| l.as_ref().is_some_and(pipe::Listener::live));
    let h = host();
    let rows:Vec<_>=CLIENTS.iter().map(|id|{
        let mut row=json!({"id":id,"configured":false,"last":h.audit.last.get(*id).copied().unwrap_or_default()});
        if let Some(g)=h.profile.grants.get(*id){
            row["configured"]=true.into();
            row["minutes"]=g.minutes.into();
            row["screen"]=g.screen.into();
            row["ocr"]=g.ocr.into();
            row["bookmarks"]=g.bookmarks.into();
            row["app"]=g.app.clone().into();
        }
        row
    }).collect();
    let enabled = h.profile.enabled && live;
    let mut message = result.clone().unwrap_or_else(|e| e);
    if message.is_empty() {
        message = h.failure.clone()
    }
    if h.profile.enabled && !live {
        message = "连接已中断，请重新开启。".into();
    }
    json!({"type":"mcp","ok":result.is_ok(),"enabled":enabled,"ticket":ticket,"clients":rows,"recent":h.audit.events,"message":message})
}
pub(crate) fn command(v: &Value) -> Value {
    let action = v["action"].as_str().unwrap_or_default();
    let id = v["client"].as_str().unwrap_or_default();
    let result = (|| {
        if action == "status" {
            return Ok(String::new());
        }
        let home = PathBuf::from(std::env::var_os("USERPROFILE").ok_or(BAD)?);
        let exe = std::env::current_exe().map_err(|_| BAD)?;
        config(action, id, v, &home, &exe)
    })();
    snapshot(&v["ticket"], result)
}
#[cfg(test)]
mod tests;
