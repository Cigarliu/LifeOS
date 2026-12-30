use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use ed25519_dalek::{Signature, VerifyingKey};
use reqwest::{redirect::Policy, Client, Response, StatusCode};

pub(super) const MIRRORS: &[&str] = &["fastgit.cc", "gh.gh-proxy.cn", "wget.la"];
pub(super) const SIGNATURE: &str = "更新清单签名无效，已停止更新。";
const MANIFEST: &str = "https://github.com/Cigarliu/LifeOS/releases/latest/download/latest.json";
const KEY: &str = "https://github.com/Cigarliu/LifeOS/releases/latest/download/update-key.txt";
const LIMIT: usize = 65536;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    payload: String,
    signature: String,
}

fn decode<const N: usize>(s: &str) -> Res<[u8; N]> {
    STANDARD
        .decode(s)
        .map_err(|_| SIGNATURE)?
        .try_into()
        .map_err(|_| SIGNATURE.into())
}
pub(super) fn signed(data: &[u8], key: &str, installed: bool) -> Res<Option<Release>> {
    release(&authenticated(data, key)?, installed)
}
pub(super) fn authenticated(data: &[u8], key: &str) -> Res<Value> {
    if data.len() > LIMIT {
        return Err(INVALID.into());
    }
    let e: Envelope = serde_json::from_slice(data).map_err(|_| SIGNATURE)?;
    let public = VerifyingKey::from_bytes(&decode(key)?).map_err(|_| SIGNATURE)?;
    public
        .verify_strict(
            e.payload.as_bytes(),
            &Signature::from_bytes(&decode(&e.signature)?),
        )
        .map_err(|_| SIGNATURE)?;
    let v: Value = serde_json::from_str(&e.payload).map_err(|_| INVALID)?;
    if v["schema"] != 1
        || v["repository"] != "Cigarliu/LifeOS"
        || !v["tag_name"].as_str().is_some_and(|x| x.starts_with('v'))
    {
        return Err(INVALID.into());
    }
    Ok(v)
}
fn github(host: &str) -> bool {
    matches!(
        host,
        "github.com"
            | "release-assets.githubusercontent.com"
            | "objects.githubusercontent.com"
            | "github-releases.githubusercontent.com"
    )
}
fn client(package: bool) -> Res<Client> {
    Client::builder()
        .https_only(true)
        .referer(false)
        .redirect(Policy::custom(|a| {
            let u = a.url();
            let first = a.previous().first();
            if a.previous().len() > 5
                || u.scheme() != "https"
                || !u.username().is_empty()
                || u.password().is_some()
                || !(first.is_some_and(|f| f.origin() == u.origin())
                    || (u.port().is_none() && u.host_str().is_some_and(github)))
            {
                a.stop()
            } else {
                a.follow()
            }
        }))
        .user_agent(concat!("LifeOS/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(12))
        .read_timeout(Duration::from_secs(30))
        .timeout(Duration::from_secs(if package { 900 } else { 25 }))
        .build()
        .map_err(|_| NETWORK.into())
}

#[derive(Clone, Debug)]
pub(super) struct Line {
    pub name: String,
    prefix: String,
}
impl Line {
    pub(super) fn url(&self, url: &str) -> String {
        format!("{}{url}", self.prefix)
    }
}
pub(super) fn lines(p: &Preferences, last: &str) -> Vec<Line> {
    let mut names = vec![p.route.as_str()];
    if p.route == "auto" {
        names = vec!["direct"];
        names.extend_from_slice(MIRRORS);
        if let Some(n) = names.iter().position(|name| *name == last) {
            names.remove(n);
            names.insert(0, last);
        }
    }
    names
        .into_iter()
        .map(|name| Line {
            name: name.into(),
            prefix: match name {
                "direct" => String::new(),
                "custom" => p.mirror.clone(),
                "gh.gh-proxy.cn" => "https://gh.gh-proxy.cn/github/".into(),
                domain => format!("https://{domain}/"),
            },
        })
        .collect()
}
pub(super) fn label(name: &str) -> &str {
    match name {
        "direct" => "GitHub 直连",
        "custom" => "自定义镜像",
        s => s,
    }
}

async fn get(c: &Client, url: String, delay: &mut u64) -> Res<Response> {
    let resp = c.get(url).send().await.map_err(|e| {
        #[cfg(test)]
        eprintln!(
            "Transport failure: timeout={} connect={}",
            e.is_timeout(),
            e.is_connect()
        );
        let _ = e;
        NETWORK
    })?;
    #[cfg(test)]
    eprintln!(
        "{} {}",
        resp.url().host_str().unwrap_or("local"),
        resp.status()
    );
    if let Some(sec) = resp
        .headers()
        .get("retry-after")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok())
    {
        *delay = (*delay).max(sec.min(86400));
    }
    if resp.status() == StatusCode::OK
        && !resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|s| s.to_ascii_lowercase().starts_with("text/html"))
    {
        Ok(resp)
    } else {
        Err(NETWORK.into())
    }
}
async fn small(c: &Client, url: String, limit: usize, delay: &mut u64) -> Res<Vec<u8>> {
    let mut resp = get(c, url, delay).await?;
    let mut data = Vec::new();
    while let Some(b) = resp.chunk().await.map_err(|_| NETWORK)? {
        if data.len() + b.len() > limit {
            return Err(INVALID.into());
        }
        data.extend_from_slice(&b);
    }
    Ok(data)
}
// Untagged previews may predate configuration of the signing key. Only direct,
// authenticated GitHub can bootstrap those builds. Release builds pin it.
async fn public_key(c: &Client, delay: &mut u64) -> Res<String> {
    if let Some(key) = option_env!("LIFEOS_UPDATE_PUBLIC_KEY").filter(|k| !k.is_empty()) {
        return Ok(key.into());
    }
    let bytes = small(c, KEY.into(), 128, delay).await?;
    let key = std::str::from_utf8(&bytes).map_err(|_| SIGNATURE)?.trim();
    decode::<32>(key)?;
    Ok(key.to_owned())
}
pub(super) async fn check(
    routes: &[Line],
    setup: bool,
    delay: &mut u64,
    mut show: impl FnMut(&str),
) -> Res<(Option<Release>, String)> {
    // Check origin first, even when a mirror won the last package transfer.
    // A valid but cached old manifest must not permanently pin the client.
    let mut ordered = routes.to_vec();
    ordered.sort_by_key(|line| line.name != "direct");
    lookup(client(false)?, &ordered, setup, delay, &mut show, None).await
}
pub(super) async fn lookup(
    c: Client,
    routes: &[Line],
    setup: bool,
    delay: &mut u64,
    mut show: impl FnMut(&str),
    mut key: Option<String>,
) -> Res<(Option<Release>, String)> {
    let mut fault = None;
    let mut current = None;
    for line in routes {
        show(&line.name);
        let data = match small(&c, line.url(MANIFEST), LIMIT, delay).await {
            Ok(data) => data,
            Err(e) if e == NETWORK => continue,
            Err(e) => {
                fault = Some(e);
                continue;
            }
        };
        if key.is_none() {
            key = Some(public_key(&c, delay).await?)
        }
        match signed(&data, key.as_deref().unwrap(), setup) {
            Ok(None) if line.name != "direct" && routes.len() > 1 => {
                current = Some(line.name.clone());
            }
            Ok(r) => return Ok((r, line.name.clone())),
            Err(e) => fault = Some(e),
        }
    }
    if let Some(name) = current {
        return Ok((None, name));
    }
    if let Some(e) = fault {
        return Err(e);
    }
    // Pre-manifest stable releases can only establish that nothing newer is
    // available. Never accept an unsigned upgrade or use API through a mirror.
    if routes.iter().any(|line| line.name == "direct") {
        show("direct");
        let bytes = small(&c, LATEST.into(), 512 * 1024, delay).await?;
        let data: Value = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
        if release(&data, setup)?.is_none() {
            return Ok((None, "direct".into()));
        }
        return Err("新版本尚未提供可验证的清单，已停止自动更新。".into());
    }
    Err(NETWORK.into())
}
pub(super) async fn download(
    dir: &Path,
    routes: &[Line],
    r: &Release,
    delay: &mut u64,
    mut report: impl FnMut(&str, u8),
) -> Res<(Temp, String)> {
    transfer(client(true)?, dir, routes, r, delay, &mut report).await
}
pub(super) async fn transfer(
    c: Client,
    dir: &Path,
    routes: &[Line],
    r: &Release,
    delay: &mut u64,
    mut report: impl FnMut(&str, u8),
) -> Res<(Temp, String)> {
    let mut fault = None;
    for line in routes {
        report(&line.name, 0);
        let Ok(response) = get(&c, line.url(&r.url), delay).await else {
            continue;
        };
        match persist_verified(response, dir, r, |n| report(&line.name, n)).await {
            Ok(file) => return Ok((file, line.name.clone())),
            Err(e) if e == IO_ERROR => return Err(e),
            Err(e) if e == CORRUPT => fault = Some(e),
            Err(_) => {}
        }
    }
    Err(fault.unwrap_or_else(|| NETWORK.into()))
}

#[cfg(test)]
pub(super) async fn probe_latest(line: &Line, delay: &mut u64) -> Res<String> {
    let text = small(
        &client(false)?,
        line.url(&format!("{PROJECT}/releases/latest/download/SHA256SUMS")),
        LIMIT,
        delay,
    )
    .await?;
    String::from_utf8(text).map_err(|_| INVALID.into())
}
