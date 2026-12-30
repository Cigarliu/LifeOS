//! A public GitHub release is the only source of update identity. Mirrors
//! transport bytes only. No local history, model settings or keys enter here.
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
const NETWORK: &str = "无法读取 GitHub 稳定版，请稍后重试。";
const CORRUPT: &str = "大小或 SHA-256 校验失败，已拒绝更新。";
const IO_ERROR: &str = "无法写入，请检查目录权限或手动下载。";
const MIRROR: &str = "请填写 HTTPS 镜像前缀，不能包含凭据、查询或片段。";
#[derive(Default, Clone, Serialize, Deserialize, PartialEq, Debug)]
#[serde(deny_unknown_fields)]
struct Preferences {
    auto: bool,
    mirror: String,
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
    fn load(root: &Path) -> Self {
        let load = || -> Option<Self> {
            let file = fs::File::open(root.join("updates.json")).ok()?;
            let mut p: Self = serde_json::from_reader(file.take(1024)).ok()?;
            p.mirror = prefix(&p.mirror).ok()?;
            Some(p)
        };
        load().unwrap_or_default()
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
    if data["prerelease"] != false || data["draft"] != false {
        return Err(INVALID.into());
    }
    let tag = data["tag_name"].as_str().ok_or(INVALID)?;
    let v = tag.strip_prefix('v').unwrap_or(tag);
    if version(v)? <= version(env!("CARGO_PKG_VERSION"))? {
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
        .split_whitespace()
        .take(120)
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|c| {
            !c.is_control() && !matches!(*c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        })
        .take(140)
        .collect();
    Ok(Some(Release {
        version: v.into(),
        notes,
        url,
        bytes,
        sha: sha.to_ascii_lowercase(),
    }))
}
fn client(download: bool) -> Res<reqwest::Client> {
    use reqwest::redirect::Policy;
    reqwest::Client::builder()
        .no_proxy()
        .https_only(true)
        .user_agent(concat!("LifeOS/", env!("CARGO_PKG_VERSION")))
        .redirect(if download {
            Policy::custom(|a| {
                let u = a.url();
                if a.previous().len() >= 5
                    || u.scheme() != "https"
                    || !u.username().is_empty()
                    || u.password().is_some()
                {
                    a.stop()
                } else {
                    a.follow()
                }
            })
        } else {
            Policy::none()
        })
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(if download { 150 } else { 18 }))
        .build()
        .map_err(|_| NETWORK.into())
}
async fn check(installed: bool) -> Res<Option<Release>> {
    let mut resp = client(false)?
        .get(LATEST)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|_| NETWORK)?;
    if resp.status() == reqwest::StatusCode::FORBIDDEN
        || resp.status() == reqwest::StatusCode::TOO_MANY_REQUESTS
    {
        return Err("GitHub 暂时限制了检查频率，请稍后再试。".into());
    }
    if resp.status() != reqwest::StatusCode::OK {
        return Err(NETWORK.into());
    }
    let mut data = vec![];
    while let Some(b) = resp.chunk().await.map_err(|_| NETWORK)? {
        if data.len() + b.len() > 512 * 1024 {
            return Err(INVALID.into());
        }
        data.extend_from_slice(&b);
    }
    release(
        &serde_json::from_slice(&data).map_err(|_| INVALID)?,
        installed,
    )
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
        let _ = fs::remove_file(&self.0);
    }
}
async fn download(dir: &Path, mirror: &str, r: &Release, progress: impl FnMut(u8)) -> Res<Temp> {
    let fail = "文件下载中断，请检查网络或镜像前缀。";
    let response = client(true)?
        .get(format!("{}{}", prefix(mirror)?, r.url))
        .send()
        .await
        .map_err(|_| fail)?;
    persist_verified(response, dir, r, progress).await
}
async fn persist_verified(
    mut response: reqwest::Response,
    dir: &Path,
    r: &Release,
    mut progress: impl FnMut(u8),
) -> Res<Temp> {
    let fail = "文件下载中断，请检查网络或镜像前缀。";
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
        let n = (count * 100 / r.bytes) as u8;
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
