//! Model profile and explicit connectivity probes. No history access here.
//! Keep credentials out of view state, error bodies and redirect requests.
use crate::db::Db;
#[cfg(windows)]
use lifeos::crypt;
use lifeos::Res;
use serde_json::{json, Value};
use std::{
    path::Path,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

// As in archive.rs, only the non-shipping test harness has no Windows vault.
#[cfg(all(test, not(windows)))]
fn crypt(b: &[u8], _: bool) -> Res<Vec<u8>> {
    Ok(b.to_vec())
}

#[derive(PartialEq)]
pub struct Config {
    pub base: String,
    pub model: String,
    pub key: String,
    pub soul: String,
    pub tools: bool,
    pub vision: bool,
    /// Independent of text confirmation and the user's manual attachment.
    pub visual: String,
    pub quality: String,
    pub thinking: bool,
    pub effort: String,
    pub context: u32,
    pub output: u32,
    pub enabled: bool,
    pub confirm_text: bool,
    pub memories: bool,
    pub auto_preferences: bool,
    pub summarize: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            base: String::new(),
            model: String::new(),
            key: String::new(),
            soul: String::new(),
            tools: true,
            vision: false,
            visual: "ask".into(),
            quality: "auto".into(),
            thinking: false,
            effort: "auto".into(),
            context: 32768,
            output: 2048,
            enabled: false,
            confirm_text: true,
            memories: false,
            auto_preferences: false,
            summarize: false,
        }
    }
}

pub fn validate_base(base: &str) -> Res<String> {
    let invalid =
        "仅支持 HTTPS，或使用 HTTP 的本机和私有 IPv4 地址。请移除地址中的凭据、查询参数与锚点。";
    if !base.contains("://")
        || base.len() > 2048
        || base.contains('\\')
        || base.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(invalid.into());
    }
    let url = reqwest::Url::parse(base).map_err(|_| invalid)?;
    let host = url.host_str().ok_or(invalid)?;
    let local = host == "localhost"
        || host == "[::1]"
        || host
            .parse::<std::net::Ipv4Addr>()
            .is_ok_and(|ip| ip.is_loopback() || ip.is_private());
    if !(url.scheme() == "https" || url.scheme() == "http" && local)
        || url.query().is_some()
        || url.fragment().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || host.len() > 125
    {
        return Err(invalid.into());
    }
    Ok(url.as_str().trim_end_matches('/').to_owned())
}

fn valid_model(model: &str) -> bool {
    !model.trim().is_empty() && model.len() <= 128 && !model.chars().any(char::is_control)
}

impl Config {
    fn fields(&self) -> Value {
        json!({"base":self.base,"model":self.model,"soul":self.soul,"tools":self.tools,"vision":self.vision,
            "visual":self.visual,"quality":self.quality,
            "thinking":self.thinking,"effort":self.effort,"context":self.context,
            "output":self.output,"enabled":self.enabled,"confirmText":self.confirm_text,"memories":self.memories,"autoPreferences":self.auto_preferences,"summarize":self.summarize})
    }
    fn view(&self, kind: &str, env: bool) -> Value {
        let mut v = self.fields();
        v["type"] = json!(kind);
        v["hasKey"] = json!(!self.key.is_empty());
        v["env"] = json!(env);
        v
    }
    fn parse(v: &Value, mut prior: Self, probe: bool, list: bool) -> Res<Self> {
        let field = |k: &str| -> Res<&str> {
            match v.get(k) {
                None => Ok(""),
                Some(val) => val.as_str().ok_or_else(|| "模型设置格式无效".into()),
            }
        };
        let flag = |k: &str, default| -> Res<bool> {
            match v.get(k) {
                None => Ok(default),
                Some(val) => val.as_bool().ok_or_else(|| "模型设置格式无效".into()),
            }
        };
        let size = |k: &str, default| -> Res<u32> {
            match v.get(k) {
                None => Ok(default),
                Some(val) => val
                    .as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .ok_or_else(|| "令牌数应为正整数".into()),
            }
        };
        let enabled = flag("enabled", prior.enabled)?;
        let raw = field("base")?.trim();
        let base = if raw.is_empty() && !enabled && !probe {
            String::new()
        } else {
            validate_base(raw)?
        };
        let model = field("model")?.trim().to_owned();
        if !valid_model(&model) && !(model.is_empty() && (list || !(enabled || probe))) {
            return Err("请输入有效的模型名称，最多 128 字节。".into());
        }
        let effort = if v.get("effort").is_some() {
            field("effort")?.to_owned()
        } else {
            prior.effort
        };
        if !matches!(
            effort.as_str(),
            "auto" | "none" | "low" | "medium" | "high" | "xhigh"
        ) {
            return Err("请选择有效的推理强度。".into());
        }
        // Older sealed profiles may already have vision and direct text
        // enabled. Neither preference authorizes automatic image delivery.
        let visual = match v.get("visual") {
            None => "ask",
            Some(_) => match field("visual")? {
                s @ ("off" | "ask" | "always") => s,
                _ => return Err("请选择有效的历史画面权限。".into()),
            },
        };
        let quality = match v.get("quality") {
            None => "auto",
            Some(_) => match field("quality")? {
                s @ ("auto" | "preview" | "detail" | "native") => s,
                _ => return Err("请选择有效的画面清晰度。".into()),
            },
        };
        let context = size("context", prior.context)?;
        let output = size("output", prior.output)?;
        if !(4096..=2_000_000).contains(&context)
            || !(128..=131_072).contains(&output)
            || output > context
        {
            return Err(
                "上下文应为 4096 至 2000000，输出应为 128 至 131072，且不能超过上下文。".into(),
            );
        }
        let raw_key = field("key")?;
        if raw_key.chars().any(char::is_control) {
            return Err("密钥包含无效字符。".into());
        }
        let supplied = raw_key.trim();
        let clear = flag("clearKey", false)?;
        // Match the entire displayed base including port and path. Do not
        // inherit even an environment credential when editing the address.
        let key = if clear {
            String::new()
        } else if !supplied.is_empty() {
            supplied.to_owned()
        } else if !raw.is_empty() && raw == prior.base && base == prior.base {
            std::mem::take(&mut prior.key)
        } else {
            String::new()
        };
        if !key.is_empty()
            && (base.is_empty() || key.len() > 4096 || !key.bytes().all(|b| b.is_ascii_graphic()))
        {
            return Err("请检查服务地址与密钥格式。".into());
        }
        // Style preferences belong to the profile sealed by DPAPI. Never send
        // them to a test/list endpoint or copy old text to a different target.
        let same_target = base == prior.base && model == prior.model;
        let soul = if probe {
            String::new()
        } else if v.get("soul").is_none() && same_target {
            prior.soul
        } else {
            let raw = field("soul")?;
            if raw.encode_utf16().count() > 2000
                || raw
                    .chars()
                    .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\r' | '\t'))
            {
                return Err("灵魂设定最多 2000 个 UTF-16 字符，不能包含无效控制符。".into());
            }
            if raw.trim().is_empty()
                || (!same_target && !prior.soul.is_empty() && !flag("soulEdited", false)?)
            {
                String::new()
            } else {
                raw.to_owned()
            }
        };
        Ok(Self {
            base,
            model,
            key,
            soul,
            enabled,
            confirm_text: flag("confirmText", true)?,
            auto_preferences: !probe && flag("autoPreferences", false)?,
            memories: !probe && flag("memories", false)?,
            summarize: !probe && flag("summarize", false)?,
            effort,
            context,
            output,
            tools: flag("tools", prior.tools)?,
            vision: flag("vision", prior.vision)?,
            visual: visual.into(),
            quality: quality.into(),
            thinking: flag("thinking", prior.thinking)?,
        })
    }
}

fn environment() -> Res<(Config, bool)> {
    let var = |k| std::env::var(k).unwrap_or_default().trim().to_owned();
    let base = var("LIFEOS_BASE_URL");
    let model = var("LIFEOS_MODEL");
    if base.is_empty() && model.is_empty() {
        return Ok((Config::default(), false));
    }
    let enabled = !base.is_empty() && !model.is_empty();
    let key = if base.is_empty() {
        String::new()
    } else {
        var("LIFEOS_API_KEY")
    };
    let v = json!({"base":base,"model":model,"key":key,"enabled":enabled});
    Ok((Config::parse(&v, Config::default(), false, false)?, true))
}

// A text preference belongs to one configured service. An environment key
// must never be copied into the persistent model profile by an Ask response.
static PROFILE_WRITE: Mutex<()> = Mutex::new(());
fn env_scope(c: &Config) -> Value {
    // Keep only an account fingerprint inside the DPAPI-protected preference.
    // Rotation at the same URL/model must not inherit a prior direct grant.
    use sha2::{Digest, Sha256};
    let account = Sha256::digest(c.key.as_bytes())
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect::<String>();
    json!({"v":if c.tools {3}else{2},"base":c.base,"model":c.model,"tools":c.tools,"account":account})
}
fn env_direct(db: &Db, c: &Config) -> Res<bool> {
    if !c.enabled
        || db.one(
            "SELECT count(*) FROM sqlite_master WHERE type='table' AND name='env_text_grant'",
            &[],
        )? == 0
    {
        return Ok(false);
    }
    let mut matches = false;
    db.query("SELECT body FROM env_text_grant WHERE id=1", &[], |row| {
        let blob = row.bytes(0);
        if !blob.is_empty() && blob.len() <= 16384 {
            let data = crypt(blob, false)?;
            matches = serde_json::from_slice::<Value>(&data).ok().as_ref() == Some(&env_scope(c));
        }
        Ok(())
    })?;
    Ok(matches)
}
fn save_env_direct(root: &Path, c: &Config) -> Res<()> {
    let sealed = crypt(env_scope(c).to_string().as_bytes(), true)?;
    let db = Db::open(&root.join("location.db"))?;
    db.transaction(|| {
        db.exec(
            "CREATE TABLE IF NOT EXISTS location(id INTEGER PRIMARY KEY, path BLOB NOT NULL)",
            &[],
        )?;
        db.exec(
            "CREATE TABLE IF NOT EXISTS env_text_grant(id INTEGER PRIMARY KEY, body BLOB NOT NULL)",
            &[],
        )?;
        db.put(
            "INSERT OR REPLACE INTO env_text_grant VALUES(1,?)",
            &[],
            &sealed,
        )
    })
}
const PROFILE_ERROR: &str = "无法读取模型配置，请检查当前 Windows 用户和本地设置。";
fn load(root: &Path) -> Res<(Config, bool)> {
    let file = root.join("location.db");
    if !file.try_exists().map_err(|_| PROFILE_ERROR)? {
        return environment();
    }
    let db = Db::reader(&file).map_err(|_| PROFILE_ERROR)?;
    if db
        .one(
            "SELECT count(*) FROM sqlite_master WHERE type='table' AND name='model_profile'",
            &[],
        )
        .map_err(|_| PROFILE_ERROR)?
        == 0
    {
        let (mut c, env) = environment()?;
        c.confirm_text = !env_direct(&db, &c).unwrap_or(false);
        return Ok((c, env));
    }
    let mut config = None;
    db.query("SELECT body FROM model_profile WHERE id=1", &[], |row| {
        let blob = row.bytes(0);
        if blob.is_empty() || blob.len() > 65536 {
            return Err(PROFILE_ERROR.into());
        }
        let mut plain = crypt(blob, false)?;
        let parsed = serde_json::from_slice::<Value>(&plain);
        plain.fill(0);
        std::hint::black_box(&plain);
        let v = parsed.map_err(|_| PROFILE_ERROR)?;
        if v["v"] != 1 {
            return Err(PROFILE_ERROR.into());
        }
        let mut c = Config::parse(&v, Config::default(), false, false)?;
        if c.tools && v["cursorConsent"] != 2 {
            c.confirm_text = true;
        }
        config = Some(c);
        Ok(())
    })
    .map_err(|_| PROFILE_ERROR)?;
    config
        .map(|c| (c, false))
        .ok_or_else(|| PROFILE_ERROR.into())
}

pub fn read(root: &Path) -> Res<Config> {
    load(root).map(|x| x.0)
}

// Only called after the one-shot grant and its payload have been checked.
// Serialize read-modify-write with settings changes, including key rotation.
pub fn remember_text(root: &Path, expected: &Config, current: impl Fn() -> bool) -> Res<()> {
    let _lock = PROFILE_WRITE.lock().map_err(|_| PROFILE_ERROR)?;
    let (mut c, env) = load(root)?;
    if !current() || !c.enabled || !c.confirm_text || &c != expected {
        return Err("请求过期或配置已改变，请重新发送。".into());
    }
    c.confirm_text = false;
    if env {
        save_env_direct(root, &c)
    } else {
        save(root, &c)
    }
    .map_err(|_| "未能保存发送偏好，本次未发送。请检查本地设置。".into())
}
fn seal_config(c: &Config) -> Res<Vec<u8>> {
    let mut data = c.fields();
    data["v"] = json!(1);
    data["cursorConsent"] = json!(2);
    data["key"] = json!(c.key);
    let mut plain = serde_json::to_vec(&data).map_err(|_| "无法保存模型配置。")?;
    let sealed = crypt(&plain, true);
    plain.fill(0);
    std::hint::black_box(&plain);
    sealed
}

// Called only by the offline restore tool under the same instance lock as
// the app. The caller keeps revocation and switching paths in one transaction.
pub(crate) fn revoke_on_restore(root: &Path, db: &Db) -> Res<()> {
    if db.one(
        "SELECT count(*) FROM sqlite_master WHERE type='table' AND name='model_profile'",
        &[],
    )? != 0
    {
        let mut c = read(root)?;
        c.confirm_text = true;
        c.memories = false;
        c.auto_preferences = false;
        c.summarize = false;
        if c.visual == "always" {
            c.visual = "ask".into();
        }
        db.put(
            "INSERT OR REPLACE INTO model_profile VALUES(1,?)",
            &[],
            &seal_config(&c)?,
        )?;
    }
    db.exec("DROP TABLE IF EXISTS env_text_grant", &[])
}

fn save(root: &Path, c: &Config) -> Res<()> {
    let sealed = seal_config(c)?;
    let db = Db::open(&root.join("location.db"))?;
    db.exec("PRAGMA synchronous=FULL", &[])?;
    db.exec("PRAGMA secure_delete=ON", &[])?;
    db.transaction(|| {
        // storage::locate_readonly can run before the first folder change.
        db.exec(
            "CREATE TABLE IF NOT EXISTS location(id INTEGER PRIMARY KEY, path BLOB NOT NULL)",
            &[],
        )?;
        db.exec(
            "CREATE TABLE IF NOT EXISTS model_profile(id INTEGER PRIMARY KEY, body BLOB NOT NULL)",
            &[],
        )?;
        db.exec("DROP TABLE IF EXISTS env_text_grant", &[])?;
        db.put(
            "INSERT OR REPLACE INTO model_profile VALUES(1,?)",
            &[],
            &sealed,
        )
    })
}

const INVALID_RESPONSE: &str = "服务未返回兼容的响应，请检查接口地址和模型。";
const NETWORK_ERROR: &str = "无法连接模型服务，请检查地址、证书和网络。";
async fn probe(c: &Config, list: bool) -> Res<Vec<String>> {
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .connect_timeout(Duration::from_secs(4))
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|_| NETWORK_ERROR)?;
    let mut request = if list {
        client.get(format!("{}/models", c.base))
    } else {
        client.post(format!("{}/chat/completions",c.base))
            .json(&json!({"model":c.model,"messages":[{"role":"user","content":"Reply OK."}],"stream":false,"max_tokens":16}))
    };
    if !c.key.is_empty() {
        request = request.bearer_auth(&c.key);
    }
    let network = |e: reqwest::Error| {
        if e.is_timeout() {
            "连接超时，请稍后重试。"
        } else {
            NETWORK_ERROR
        }
    };
    let mut response = request.send().await.map_err(network)?;
    let status = response.status();
    if !status.is_success() {
        return Err(match status.as_u16() {
            301..=399 => "为保护密钥已拒绝重定向，请直接填写最终接口地址。".into(),
            401 | 403 => "认证失败，请检查密钥和模型权限。".into(),
            404 => "没有找到接口或模型，请检查地址是否包含正确的 API 路径。".into(),
            429 => "请求过于频繁或额度不足。".into(),
            other => format!("模型服务返回 HTTP {other}。"),
        });
    }
    let limit = if list { 512 * 1024 } else { 64 * 1024 };
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(network)? {
        if chunk.len() > limit - bytes.len() {
            return Err("响应过大，请检查接口地址。".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    let body: Value = serde_json::from_slice(&bytes).map_err(|_| INVALID_RESPONSE)?;
    if !list {
        let msg = &body["choices"][0]["message"];
        if !msg["content"].is_string() && !msg["reasoning_content"].is_string() {
            return Err(INVALID_RESPONSE.into());
        }
        return Ok(vec![]);
    }
    let rows = body["data"].as_array().ok_or(INVALID_RESPONSE)?;
    let mut ids = rows
        .iter()
        .filter_map(|row| row["id"].as_str())
        .filter(|id| valid_model(id) && (c.key.is_empty() || !id.contains(&c.key)))
        .map(|id| id.trim().to_owned())
        .collect::<Vec<_>>();
    ids.sort_unstable();
    ids.dedup();
    if ids.is_empty() {
        return Err("服务未列出可用模型，请手动填写模型名称。".into());
    }
    ids.truncate(256);
    Ok(ids)
}

fn run_probe(c: Config, list: bool) -> Res<Vec<String>> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| NETWORK_ERROR)?;
    let result = rt.block_on(probe(&c, list));
    rt.shutdown_timeout(Duration::from_millis(100));
    result
}

fn result(id: u64, list: bool, r: Res<Vec<String>>) -> Value {
    let (ok, models, message) = match r {
        Ok(models) => {
            let message = if list {
                format!("已获取 {} 个模型", models.len())
            } else {
                "连接成功，模型已响应".into()
            };
            (true, models, message)
        }
        Err(message) => (false, vec![], message),
    };
    json!({"type":"modelResult","id":id,"models":models,"message":message,"ok":ok})
}

static ACTIVE: AtomicUsize = AtomicUsize::new(0);
struct Permit;
impl Drop for Permit {
    fn drop(&mut self) {
        ACTIVE.fetch_sub(1, Ordering::Release);
    }
}

fn update_profile(root: &Path, v: &Value) -> Res<Config> {
    let _lock = PROFILE_WRITE.lock().map_err(|_| PROFILE_ERROR)?;
    // A complete replacement can recover a bad profile without borrowing
    // credentials or a previous grant when decryption fails.
    let prior = read(root).unwrap_or_default();
    let unchanged_target = v["base"] == prior.base
        && v["model"] == prior.model
        && v["tools"] == prior.tools
        && v["vision"] == prior.vision
        && v["clearKey"] != true
        && v["key"].as_str().unwrap_or("").is_empty();
    let unchanged_grant = !prior.confirm_text && unchanged_target;
    let trusted_auto = prior.auto_preferences;
    let trusted_memory = prior.memories && unchanged_target;
    let trusted_summary = prior.summarize && unchanged_target;
    let trusted_visual = prior.visual == "always" && unchanged_target;
    let mut c = Config::parse(v, prior, false, false)?;
    c.memories &= c.tools && (trusted_memory || v["memoryChosen"] == true);
    c.auto_preferences &=
        c.memories && ((trusted_memory && trusted_auto) || v["autoChosen"] == true);
    c.summarize &= trusted_summary || v["summaryChosen"] == true;
    if !unchanged_grant && v["directTextChosen"] != true {
        c.confirm_text = true;
    }
    // A saved permission may survive unrelated edits, never a change of
    // credentials, endpoint, model or capabilities. The editor only emits
    // alwaysChosen on an explicit selection after the last such change.
    if c.visual == "always"
        && (!c.tools
            || !c.vision
            || c.base.is_empty()
            || c.model.is_empty()
            || (!trusted_visual && v["alwaysChosen"] != true))
    {
        c.visual = "ask".into();
    }
    save(root, &c).map_err(|_| "无法加密保存模型配置，请检查本地设置。")?;
    Ok(c)
}

pub fn handle(root: &Path, v: &Value, post: impl Fn(Value) + Send + 'static) {
    let cmd = v["cmd"].as_str().unwrap_or_default();
    let list = cmd == "modelList";
    let id = v["id"].as_u64().unwrap_or(0);
    let error = |message: String| json!({"type":"modelError","error":message});
    if cmd == "modelConfig" {
        post(match load(root) {
            Ok((c, env)) => c.view("modelConfig", env),
            Err(e) => error(e),
        });
        return;
    }
    let probe = list || cmd == "modelTest";
    if !probe {
        if cmd != "modelSave" {
            post(error("无效的模型设置操作。".into()));
            return;
        }
        post(match update_profile(root, v) {
            Ok(c) => c.view("modelSaved", false),
            Err(e) => error(e),
        });
        return;
    }
    let config = Config::parse(v, read(root).unwrap_or_default(), true, list);
    let fail = |message: &str| result(id, list, Err(message.into()));
    let c = match config {
        Ok(c) => c,
        Err(e) => {
            post(fail(&e));
            return;
        }
    };
    if ACTIVE.fetch_add(1, Ordering::AcqRel) >= 2 {
        ACTIVE.fetch_sub(1, Ordering::Release);
        post(fail("已有连接请求进行中，请稍后重试。"));
        return;
    }
    let permit = Permit;
    let post = Arc::new(Mutex::new(post));
    let worker = Arc::clone(&post);
    if std::thread::Builder::new()
        .name("lifeos-profile".into())
        .spawn(move || {
            let reply = result(id, list, run_probe(c, list));
            drop(permit);
            if let Ok(send) = worker.lock() {
                send(reply);
            }
        })
        .is_err()
    {
        if let Ok(send) = post.lock() {
            send(fail("暂时无法启动连接测试。"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::TcpListener,
        path::PathBuf,
        sync::mpsc,
        time::{SystemTime, UNIX_EPOCH},
    };

    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!(
                "lifeos-model-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            std::fs::create_dir(&root).unwrap();
            Self(root)
        }
        fn dispatch(&self, v: Value) -> Value {
            let (tx, rx) = mpsc::channel();
            handle(&self.0, &v, move |reply| {
                let _ = tx.send(reply);
            });
            rx.recv_timeout(Duration::from_secs(14)).unwrap()
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn restored_history_needs_new_grants_and_rollback_is_atomic() {
        let temp = Temp::new();
        let c = Config {
            base: "https://example.invalid/v1".into(),
            model: "demo".into(),
            key: "test".into(),
            enabled: true,
            confirm_text: false,
            vision: true,
            visual: "always".into(),
            memories: true,
            summarize: true,
            ..Config::default()
        };
        save(&temp.0, &c).unwrap();
        let db = Db::open(&temp.0.join("location.db")).unwrap();
        db.exec(
            "CREATE TABLE env_text_grant(id INTEGER PRIMARY KEY, body BLOB NOT NULL)",
            &[],
        )
        .unwrap();
        assert!(db
            .transaction(|| {
                revoke_on_restore(&temp.0, &db)?;
                Err("simulated switch failure".into())
            })
            .is_err());
        assert!(!read(&temp.0).unwrap().confirm_text);
        db.transaction(|| revoke_on_restore(&temp.0, &db)).unwrap();
        let restored = read(&temp.0).unwrap();
        assert!(restored.confirm_text && !restored.memories && !restored.summarize);
        assert_eq!(restored.visual, "ask");
        assert_eq!(restored.key, c.key);
        assert_eq!(
            db.one(
                "SELECT count(*) FROM sqlite_master WHERE name='env_text_grant'",
                &[]
            )
            .unwrap(),
            0
        );
    }
    #[test]
    fn text_preference_is_independent_and_limited_to_the_saved_service() {
        let temp = Temp::new();
        let mut v = json!({"cmd":"modelSave","base":"https://example.invalid/v1","model":"demo",
            "enabled":true, "tools":true, "vision":true,"key":"old-key"});
        // A v1 profile and the old editor both lack the new field.
        let cfg = Config::parse(&v, Config::default(), false, false).unwrap();
        assert!(cfg.confirm_text);
        assert_eq!(temp.dispatch(v.clone())["confirmText"], true);
        v["key"] = json!("");
        v["confirmText"] = json!(false);
        v["directTextChosen"] = json!(true);
        assert_eq!(temp.dispatch(v.clone())["confirmText"], false);
        let reopened = temp.dispatch(json!({"cmd":"modelConfig"}));
        assert_eq!(reopened["enabled"], true);
        assert_eq!(reopened["confirmText"], false);
        assert_eq!(read(&temp.0).unwrap().key, "old-key");
        v["directTextChosen"] = json!(false);
        v["enabled"] = json!(false);
        assert_eq!(temp.dispatch(v.clone())["enabled"], false);
        let off = read(&temp.0).unwrap();
        assert!(!off.enabled && !off.confirm_text);
        v["enabled"] = json!(true);
        assert_eq!(temp.dispatch(v.clone())["confirmText"], false);
        let saved = read(&temp.0).unwrap();
        for (k, x) in [
            ("base", json!("https://example.invalid/other")),
            ("model", json!("other")),
            ("tools", json!(false)),
            ("vision", json!(false)),
            ("key", json!("rotated-key")),
            ("clearKey", json!(true)),
        ] {
            save(&temp.0, &saved).unwrap();
            let mut changed = v.clone();
            changed[k] = x;
            assert_eq!(temp.dispatch(changed)["confirmText"], true, "{k}");
        }
        save(&temp.0, &saved).unwrap();
        v["confirmText"] = json!(true);
        assert_eq!(temp.dispatch(v.clone())["confirmText"], true);
        assert!(read(&temp.0).unwrap().enabled);
        v["confirmText"] = json!("false");
        assert_eq!(temp.dispatch(v)["type"], "modelError");
    }

    #[test]
    fn preferences_and_summary_need_distinct_grants_and_expire_on_key_rotation() {
        let t = Temp::new();
        let mut request = json!({"cmd":"modelSave","enabled":true,"base":"https://example.invalid/v1","model":"sample",
        "key":"temporary","tools":true,"vision":false,"memories":true,"summarize":true});
        let first = t.dispatch(request.clone());
        assert_eq!(first["memories"], false);
        assert_eq!(first["summarize"], false);
        request["memoryChosen"] = json!(true);
        request["summaryChosen"] = json!(true);
        let accepted = t.dispatch(request.clone());
        assert_eq!(accepted["memories"], true);
        assert_eq!(accepted["summarize"], true);
        request["memoryChosen"] = json!(false);
        request["summaryChosen"] = json!(false);
        request["key"] = json!("");
        let retained = t.dispatch(request.clone());
        assert_eq!(retained["memories"], true);
        assert_eq!(retained["summarize"], true);
        request["key"] = json!("new");
        let rotated = t.dispatch(request);
        assert_eq!(rotated["memories"], false);
        assert_eq!(rotated["summarize"], false);
    }
    #[test]
    fn previous_tool_grant_needs_consent_for_cursor_metadata() {
        let temp = Temp::new();
        let mut legacy = json!({"cmd":"modelSave","base":"https://example.invalid/v1","model":"demo",
            "enabled":true,"key":"test-key","tools":true,"confirmText":false,"directTextChosen":true});
        assert_eq!(temp.dispatch(legacy.clone())["confirmText"], false);
        legacy["v"] = json!(1);
        legacy["cursorConsent"] = json!(1);
        let db = Db::open(&temp.0.join("location.db")).unwrap();
        db.put(
            "INSERT OR REPLACE INTO model_profile VALUES(1,?)",
            &[],
            &crypt(legacy.to_string().as_bytes(), true).unwrap(),
        )
        .unwrap();
        drop(db);
        let old = read(&temp.0).unwrap();
        assert!(old.confirm_text && old.tools);
        assert!(remember_text(&temp.0, &old, || true).is_ok());
        assert!(!read(&temp.0).unwrap().confirm_text);
    }
    #[test]
    fn visual_grants_need_explicit_consent_and_follow_the_target() {
        let temp = Temp::new();
        let mut v = json!({"cmd":"modelSave","base":"https://example.invalid/v1","model":"demo",
            "enabled":true,"key":"test-key","tools":true,"vision":true,"confirmText":false,
            "directTextChosen":true});
        // A legacy profile must not turn a text grant into a visual grant.
        let old = Config::parse(&v, Config::default(), false, false).unwrap();
        assert!(!old.confirm_text && old.vision && old.tools);
        assert_eq!((old.visual.as_str(), old.quality.as_str()), ("ask", "auto"));
        assert_eq!(temp.dispatch(v.clone())["visual"], "ask");
        v["directTextChosen"] = json!(false);
        v["key"] = json!("");
        v["visual"] = json!("always");
        assert_eq!(temp.dispatch(v.clone())["visual"], "ask");
        v["alwaysChosen"] = json!(true);
        v["quality"] = json!("native");
        let reply = temp.dispatch(v.clone());
        assert_eq!(reply["visual"], "always");
        assert_eq!(reply["confirmText"], false);
        assert!(reply.get("alwaysChosen").is_none());
        v["alwaysChosen"] = json!(false);
        let saved = read(&temp.0).unwrap();
        assert_eq!(saved.visual, "always");
        assert_eq!(saved.quality, "native");
        for quality in ["preview", "detail", "native", "auto"] {
            v["quality"] = json!(quality);
            let reply = temp.dispatch(v.clone());
            assert_eq!(reply["visual"], "always");
            assert_eq!(read(&temp.0).unwrap().quality, quality);
        }
        for (field, changed) in [
            ("model", json!("different")),
            ("base", json!("https://example.invalid/v2")),
            ("base", json!("https://example.invalid:8443/v1")),
            ("key", json!("rotated")),
            ("clearKey", json!(true)),
            ("tools", json!(false)),
            ("vision", json!(false)),
        ] {
            save(&temp.0, &saved).unwrap();
            let mut edit = v.clone();
            edit[field] = changed;
            assert_eq!(temp.dispatch(edit)["visual"], "ask", "{field}");
        }
        // No escalation with a string flag or without both capabilities.
        v["alwaysChosen"] = json!("true");
        assert_eq!(temp.dispatch(v.clone())["visual"], "ask");
        v["alwaysChosen"] = json!(true);
        v["vision"] = json!(false);
        assert_eq!(temp.dispatch(v.clone())["visual"], "ask");
        v["vision"] = json!(true);
        v["tools"] = json!(false);
        assert_eq!(temp.dispatch(v.clone())["visual"], "ask");
        v["tools"] = json!(true);
        v["visual"] = json!("off");
        assert_eq!(temp.dispatch(v.clone())["visual"], "off");
        assert_eq!(temp.dispatch(json!({"cmd":"modelConfig"}))["visual"], "off");
        for (key, bad) in [
            ("visual", json!(true)),
            ("visual", json!("all")),
            ("quality", json!(null)),
            ("quality", json!("original")),
        ] {
            let mut edit = v.clone();
            edit[key] = bad;
            assert_eq!(temp.dispatch(edit)["type"], "modelError");
            assert_eq!(read(&temp.0).unwrap().visual, "off");
        }
    }

    #[test]
    fn stale_or_cancelled_requests_cannot_change_the_profile() {
        let temp = Temp::new();
        let mut c = Config {
            enabled: true,
            base: "https://example.invalid/v1".into(),
            model: "first".into(),
            ..Default::default()
        };
        save(&temp.0, &c).unwrap();
        assert!(remember_text(&temp.0, &c, || false).is_err());
        c.model = "other".into();
        assert!(remember_text(&temp.0, &c, || true).is_err());
        let latest = read(&temp.0).unwrap();
        assert_eq!(latest.model, "first");
        assert!(latest.confirm_text);
    }

    #[test]
    fn env_text_preference_never_materializes_env_credentials() {
        let temp = Temp::new();
        let mut c = Config {
            enabled: true,
            base: "https://example.invalid/v1".into(),
            key: "env-fixture-only".into(),
            model: "demo".into(),
            ..Default::default()
        };
        save_env_direct(&temp.0, &c).unwrap();
        let path = temp.0.join("location.db");
        let db = Db::reader(&path).unwrap();
        assert!(env_direct(&db, &c).unwrap());
        assert_eq!(
            db.one(
                "SELECT count(*) FROM sqlite_master WHERE name='model_profile'",
                &[]
            )
            .unwrap(),
            0
        );
        db.query("SELECT body FROM env_text_grant", &[], |row| {
            let plain = crypt(row.bytes(0), false)?;
            assert!(!String::from_utf8(plain).unwrap().contains(&c.key));
            Ok(())
        })
        .unwrap();
        let original = std::mem::replace(&mut c.key, "rotated".into());
        assert!(!env_direct(&db, &c).unwrap());
        c.key = original;
        assert!(env_direct(&db, &c).unwrap());
        c.model = "other".into();
        assert!(!env_direct(&db, &c).unwrap());
        drop(db);
        save(&temp.0, &c).unwrap();
        c.model = "demo".into();
        assert!(!env_direct(&Db::reader(&path).unwrap(), &c).unwrap());
    }
    #[test]
    fn address_and_fields_are_validated_before_use() {
        for bad in [
            "http://example.invalid/v1",
            "https://user:pass@example.invalid",
            "https://example.invalid/?key=bad",
            "http://localhost/v1#part",
            "file:///tmp/path",
            "https://abc.invalid\n.invalid",
        ] {
            assert!(validate_base(bad).is_err());
        }
        for valid in [
            "http://127.0.0.1/v1",
            "http://[::1]/v1",
            "http://192.168.1.2/v1",
            "https://example.invalid/v1",
        ] {
            assert_eq!(validate_base(valid).unwrap(), valid);
        }
        for mut v in [
            json!({"context":4095}),
            json!({"context":2000001}),
            json!({"context":4096,"output":4097}),
            json!({"output":127}),
            json!({"effort":"bad"}),
            json!({"output":131073}),
            json!({"key":"bad\nheader"}),
        ] {
            v["base"] = json!("http://localhost/v1");
            assert!(Config::parse(&v, Config::default(), true, true).is_err());
        }
    }

    #[test]
    fn soul_is_optional_bounded_multiline_and_scoped_to_the_saved_model() {
        let temp = Temp::new();
        let mut v = json!({"cmd":"modelSave","base":"https://example.invalid/v1","model":"demo","enabled":true});
        assert_eq!(temp.dispatch(v.clone())["soul"], "");
        let text = "先给结论。\r\n\t短句，保留原始名称。🌿";
        v["soul"] = json!(text);
        assert_eq!(temp.dispatch(v.clone())["soul"], text);
        assert_eq!(read(&temp.0).unwrap().soul, text);
        assert_eq!(temp.dispatch(json!({"cmd":"modelConfig"}))["soul"], text);
        #[cfg(windows)]
        {
            let file = std::fs::read(temp.0.join("location.db")).unwrap();
            assert!(!file.windows(text.len()).any(|w| w == text.as_bytes()));
            assert!(!file
                .windows("先给结论".len())
                .any(|w| w == "先给结论".as_bytes()));
        }
        v["soul"] = json!("🌿".repeat(1000));
        assert_eq!(temp.dispatch(v.clone())["type"], "modelSaved");
        for bad in [json!("🌿".repeat(1001)), json!("bad\0format"), json!(false)] {
            let mut invalid = v.clone();
            invalid["soul"] = bad;
            assert_eq!(temp.dispatch(invalid)["type"], "modelError");
            assert_eq!(read(&temp.0).unwrap().soul.encode_utf16().count(), 2000);
        }
        v["base"] = json!("https://example.invalid/other");
        assert_eq!(temp.dispatch(v.clone())["soul"], "");
        v["soul"] = json!(text);
        v["soulEdited"] = json!(true);
        assert_eq!(temp.dispatch(v.clone())["soul"], text);
        v["soulEdited"] = json!(false);
        v["model"] = json!("other");
        assert_eq!(temp.dispatch(v.clone())["soul"], "");
        v["model"] = json!("demo");
        v["soulEdited"] = json!(true);
        assert_eq!(temp.dispatch(v.clone())["soul"], text);
        v["soul"] = json!("");
        assert_eq!(temp.dispatch(v)["soul"], "");
        assert!(read(&temp.0).unwrap().soul.is_empty());
    }
    #[test]
    fn sealed_roundtrip_never_returns_or_retargets_a_key() {
        let tmp = Temp::new();
        let orig = Config {
            base: "http://localhost/v1".into(),
            model: "demo".into(),
            key: "fixture-credential".into(),
            soul: String::new(),
            enabled: true,
            confirm_text: true,
            memories: false,
            auto_preferences: false,
            summarize: false,
            tools: false,
            vision: true,
            visual: "off".into(),
            quality: "detail".into(),
            thinking: true,
            effort: "high".into(),
            context: 8192,
            output: 512,
        };
        save(&tmp.0, &orig).unwrap();
        let profile = read(&tmp.0).unwrap();
        assert_eq!(profile.fields(), orig.fields());
        assert_eq!(profile.key, orig.key);
        #[cfg(windows)]
        {
            let file = std::fs::read(tmp.0.join("location.db")).unwrap();
            assert!(!file
                .windows(orig.key.len())
                .any(|bytes| bytes == orig.key.as_bytes()));
            assert!(!file
                .windows(orig.base.len())
                .any(|bytes| bytes == orig.base.as_bytes()));
        }
        let mut view = tmp.dispatch(json!({"cmd":"modelConfig"}));
        assert_eq!(view["env"], false);
        assert_eq!(view["hasKey"], true);
        assert!(!view.to_string().contains(&orig.key));
        view["cmd"] = json!("modelSave");
        view["key"] = json!("");
        assert_eq!(tmp.dispatch(view.clone())["type"], "modelSaved");
        assert_eq!(read(&tmp.0).unwrap().key, orig.key);
        view["base"] = json!("http://localhost/other");
        assert_eq!(tmp.dispatch(view.clone())["hasKey"], false);
        assert!(read(&tmp.0).unwrap().key.is_empty());
        view["key"] = json!("another-fixture");
        assert_eq!(tmp.dispatch(view.clone())["hasKey"], true);
        view["key"] = json!("");
        view["clearKey"] = json!(true);
        assert_eq!(tmp.dispatch(view.clone())["hasKey"], false);
        view["context"] = json!(10);
        assert_eq!(tmp.dispatch(view)["type"], "modelError");
        assert_eq!(read(&tmp.0).unwrap().context, 8192);
        let db = Db::open(&tmp.0.join("location.db")).unwrap();
        db.exec("UPDATE model_profile SET body=X'00'", &[]).unwrap();
        assert!(read(&tmp.0).is_err());
    }

    fn fixture(
        status: &'static str,
        body: &'static str,
    ) -> (String, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let base = format!("http://{}/v1", listener.local_addr().unwrap());
        let worker = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(4)))
                .unwrap();
            let mut bytes = Vec::new();
            loop {
                let mut buf = [0u8; 2048];
                let n = socket.read(&mut buf).unwrap();
                if n == 0 {
                    break;
                }
                bytes.extend_from_slice(&buf[..n]);
                if let Some(end) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
                    let headers = String::from_utf8_lossy(&bytes[..end]).to_lowercase();
                    let len = headers
                        .lines()
                        .find_map(|s| {
                            s.strip_prefix("content-length:")?
                                .trim()
                                .parse::<usize>()
                                .ok()
                        })
                        .unwrap_or(0);
                    if bytes.len() >= end + 4 + len {
                        break;
                    }
                }
            }
            write!(socket,"HTTP/1.1 {status}\r\nLocation: /elsewhere\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",body.len()).unwrap();
            String::from_utf8(bytes).unwrap()
        });
        (base, worker)
    }

    #[test]
    fn loopback_list_test_and_errors_keep_secrets_out_of_view() {
        let tmp = Temp::new();
        let (base, worker) = fixture(
            "200 OK",
            r#"{"data":[{"id":"zzz"},{"id":"demo"},{"id":"demo"},{"id":"fixture-credential"}]}"#,
        );
        let cfg = Config {
            base: base.clone(),
            key: "fixture-credential".into(),
            ..Config::default()
        };
        save(&tmp.0, &cfg).unwrap();
        let list = tmp
            .dispatch(json!({"cmd":"modelList","base":base,"id":99,"soul":"soul-private-marker"}));
        assert_eq!(list["models"], json!(["demo", "zzz"]));
        assert_eq!(list["id"], 99);
        assert_eq!(list["ok"], true);
        let sent = worker.join().unwrap().to_lowercase();
        assert!(sent.starts_with("get /v1/models "));
        assert!(!sent.contains("soul-private-marker"));
        assert!(sent.contains("authorization: bearer fixture-credential"));
        let (base, worker) = fixture("200 OK", r#"{"choices":[{"message":{"content":"OK"}}]}"#);
        let test=tmp.dispatch(json!({"cmd":"modelTest","base":base,"model":"demo","id":100,"question":"private-marker","soul":"soul-private-marker"}));
        assert_eq!(test["ok"], true);
        let sent = worker.join().unwrap().to_lowercase();
        assert!(sent.starts_with("post /v1/chat/completions "));
        assert!(!sent.contains("authorization:"));
        assert!(!sent.contains("private-marker"));
        assert!(sent.contains("reply ok."));
        for (status, msg) in [("401 Unauthorized", "认证失败"), ("302 Found", "重定向")] {
            let (base, worker) = fixture(status, "fixture-credential");
            let reply = tmp.dispatch(
                json!({"cmd":"modelList","base":base,"key":"fixture-credential","id":101}),
            );
            assert_eq!(reply["ok"], false);
            assert!(reply["message"].as_str().unwrap().contains(msg));
            assert!(!reply.to_string().contains("fixture-credential"));
            assert!(worker.join().unwrap().contains("fixture-credential"));
        }
        assert_eq!(read(&tmp.0).unwrap().base, cfg.base);
    }
}
