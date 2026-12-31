//! Signatures authenticate release metadata. A transport never supplies trust.
//! No capture, model settings or user data enter the public update requests.
mod cache;
mod transport;
fn retry_delay(attempt: usize, retry_after: u64, download: bool) -> u64 {
    let delays: &[u64] = if download {
        &[60, 300, 900, 1800, 21600]
    } else {
        &[300, 1800, 3600]
    };
    delays[attempt.min(delays.len() - 1)].max(retry_after)
}
use lifeos::Res;
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};
use transport::*;

#[cfg(windows)]
mod host;
#[cfg(windows)]
pub(crate) use host::{finish, Updates};
#[cfg(test)]
mod tests;
const PROJECT: &str = "https://github.com/Cigarliu/LifeOS";
const LATEST: &str = "https://api.github.com/repos/Cigarliu/LifeOS/releases/latest";
const MAX_BYTES: u64 = 24 * 1024 * 1024;
const INVALID: &str = "发布信息不完整，请在 GitHub 核对版本。";
const NETWORK: &str = "更新线路暂时不可用，请稍后重试或切换线路。";
const CORRUPT: &str = "大小或 SHA-256 校验失败，已拒绝更新。";
const IO_ERROR: &str = "无法写入，请检查目录权限或手动下载。";
const MIRROR: &str = "请填写 HTTPS 镜像前缀，不能包含凭据、查询或片段。";
#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Preferences {
    auto: bool,
    mirror: String,
    #[serde(default = "yes")]
    auto_download: bool,
    #[serde(default)]
    idle: bool,
    #[serde(default)]
    route: String,
}
fn yes() -> bool {
    true
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            auto: true,
            mirror: String::new(),
            route: "auto".into(),
            auto_download: true,
            idle: false,
        }
    }
}
pub(crate) fn prefix(raw: &str) -> Res<String> {
    let s = raw.trim();
    if s.is_empty() {
        return Ok(String::new());
    }
    if s.len() > 256
        || !s.starts_with("https://")
        || s.contains(['@', '?', '#', '\\', '%'])
        || !s.is_ascii()
        || s.chars().any(|c| c.is_control() || c.is_whitespace())
        || s[8..].starts_with('/')
        || s.split('/').any(|c| matches!(c, "." | ".."))
    {
        return Err(MIRROR.into());
    }
    let mut url = Url::parse(s).map_err(|_| MIRROR)?;
    if url.scheme() != "https"
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(MIRROR.into());
    }
    if !url.path().ends_with('/') {
        url.set_path(&format!("{}/", url.path()));
    }
    if url.as_str().len() > 256 || url.as_str().contains('%') {
        return Err(MIRROR.into());
    }
    Ok(url.to_string())
}
impl Preferences {
    fn validated(mut self) -> Res<Self> {
        self.mirror = prefix(&self.mirror)?;
        // An older file had just auto and mirror. Never switch an explicit proxy to another service.
        if self.route.is_empty() {
            self.route = if self.mirror.is_empty() {
                "auto"
            } else {
                "custom"
            }
            .into();
        }
        if !(matches!(self.route.as_str(), "direct" | "auto")
            || (self.route == "custom" && !self.mirror.is_empty())
            || MIRRORS.contains(&self.route.as_str()))
        {
            return Err(MIRROR.into());
        }
        self.auto_download &= self.auto;
        self.idle &= self.auto;
        Ok(self)
    }
    fn load(root: &Path) -> Self {
        let closed = || Self {
            auto: false,
            auto_download: false,
            ..Self::default()
        };
        let file = match fs::File::open(root.join("updates.json")) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Self::default(),
            Err(_) => return closed(),
        };
        serde_json::from_reader::<_, Self>(file.take(4096))
            .ok()
            .and_then(|p| p.validated().ok())
            .unwrap_or_else(closed)
    }
    fn save(&self, root: &Path) -> Res<()> {
        let (tmp, mut file) = create(root, "pref", "tmp")?;
        let result = file
            .write_all(&serde_json::to_vec(self).map_err(|_| IO_ERROR)?)
            .and_then(|_| file.sync_all());
        drop(file);
        if result
            .and_then(|_| fs::rename(&tmp, root.join("updates.json")))
            .is_err()
        {
            let _ = fs::remove_file(tmp);
            return Err(IO_ERROR.into());
        }
        Ok(())
    }
}
fn create(dir: &Path, stem: &str, ext: &str) -> Res<(PathBuf, fs::File)> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    for _ in 0..8 {
        let p = dir.join(format!(
            "LifeOS-{stem}-{}-{}.{ext}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        match fs::OpenOptions::new().create_new(true).write(true).open(&p) {
            Ok(f) => return Ok((p, f)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => break,
        }
    }
    Err(IO_ERROR.into())
}
fn version(s: &str) -> Res<[u32; 3]> {
    let mut parts = s.split('.');
    let mut result = [0; 3];
    for n in &mut result {
        let x = parts.next().ok_or(INVALID)?;
        if !x.bytes().all(|b| b.is_ascii_digit()) || (x.len() > 1 && x.starts_with('0')) {
            return Err(INVALID.into());
        }
        *n = x.parse().map_err(|_| INVALID)?;
    }
    if parts.next().is_some() {
        return Err(INVALID.into());
    }
    Ok(result)
}
#[derive(Clone, Debug)]
struct Release {
    version: String,
    notes: String,
    url: String,
    bytes: u64,
    sha: String,
}
fn release(data: &Value, installed: bool) -> Res<Option<Release>> {
    release_after(data, installed, env!("CARGO_PKG_VERSION"))
}
fn release_after(data: &Value, installed: bool, current: &str) -> Res<Option<Release>> {
    if data["prerelease"] != false || data["draft"] != false {
        return Err(INVALID.into());
    }
    let tag = data["tag_name"].as_str().ok_or(INVALID)?;
    let v = tag.strip_prefix('v').unwrap_or(tag);
    // Only the locally installed build may be an RC. Keep the remote
    // parser stable-only, and allow 1.0.0 to supersede 1.0.0-rc.N.
    let (base, candidate) = match current.split_once("-rc.") {
        Some((base, n)) if n.parse::<u32>().is_ok_and(|n| n > 0) => (base, true),
        _ => (current, false),
    };
    let next = version(v)?;
    let local = version(base)?;
    if next < local || (next == local && !candidate) {
        return Ok(None);
    }
    let package = if installed { "Setup" } else { "Portable" };
    let file = format!("LifeOS-{v}-{package}-x64.exe");
    let mut matches = data["assets"]
        .as_array()
        .ok_or(INVALID)?
        .iter()
        .filter(|a| a["name"] == file);
    let a = matches
        .next()
        .ok_or("此版本未提供匹配的安装方式，请到 GitHub 下载。")?;
    let url = format!("{PROJECT}/releases/download/{tag}/{file}");
    if matches.next().is_some() || a["state"] != "uploaded" || a["browser_download_url"] != url {
        return Err(INVALID.into());
    }
    let bytes = a["size"]
        .as_u64()
        .filter(|n| (1..=MAX_BYTES).contains(n))
        .ok_or(INVALID)?;
    let sha = a["digest"]
        .as_str()
        .and_then(|s| s.strip_prefix("sha256:"))
        .filter(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit()))
        .ok_or("GitHub 未提供可信 SHA-256，无法自动安装。")?;
    let notes = data["body"]
        .as_str()
        .unwrap_or("")
        .lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect::<Vec<_>>()
        .join("\n")
        .chars()
        .filter(|c| {
            *c == '\n'
                || (!c.is_control()
                    && !matches!(*c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        })
        .take(600)
        .collect();
    Ok(Some(Release {
        version: v.into(),
        notes,
        url,
        bytes,
        sha: sha.to_ascii_lowercase(),
    }))
}
fn verify(mut src: impl Read, r: &Release) -> Res<()> {
    let mut h = Sha256::new();
    let mut n = 0u64;
    let mut buf = [0u8; 32768];
    loop {
        let count = src.read(&mut buf).map_err(|_| CORRUPT)?;
        if count == 0 {
            break;
        }
        n += count as u64;
        if n > r.bytes {
            return Err(CORRUPT.into());
        }
        h.update(&buf[..count]);
    }
    let hex = h
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    if n != r.bytes || hex != r.sha {
        return Err(CORRUPT.into());
    }
    Ok(())
}
struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        if self.0.file_name() != Some(std::ffi::OsStr::new("verified.exe")) {
            let _ = fs::remove_file(&self.0);
        }
    }
}
async fn persist_verified(
    mut response: reqwest::Response,
    dir: &Path,
    r: &Release,
    mut progress: impl FnMut(u8),
) -> Res<Temp> {
    let fail = NETWORK;
    if response.status() != reqwest::StatusCode::OK {
        return Err(fail.into());
    }
    if response.content_length().is_some_and(|n| n != r.bytes) {
        return Err(CORRUPT.into());
    }
    fs::create_dir_all(dir).map_err(|_| IO_ERROR)?;
    let (p, file) = create(dir, &r.version, "part")?;
    let partial = Temp(p);
    let mut writer = file;
    let mut count = 0u64;
    let mut last = 0;
    while let Some(b) = response.chunk().await.map_err(|_| fail)? {
        count += b.len() as u64;
        if count > r.bytes {
            return Err(CORRUPT.into());
        }
        writer.write_all(&b).map_err(|_| IO_ERROR)?;
        let n = (count * 100 / r.bytes).min(99) as u8;
        if n >= last + 3 {
            progress(n);
            last = n;
        }
    }
    writer.sync_all().map_err(|_| IO_ERROR)?;
    drop(writer);
    verify(fs::File::open(&partial.0).map_err(|_| IO_ERROR)?, r)?;
    let dest = partial.0.with_extension("exe");
    if dest.exists() {
        return Err(IO_ERROR.into());
    }
    fs::rename(&partial.0, &dest).map_err(|_| IO_ERROR)?;
    Ok(Temp(dest))
}
