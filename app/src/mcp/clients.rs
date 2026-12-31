//! All edits are local to an explicitly requested client. No client is launched.
//! Never log config, command lines with credentials, or private profile paths.
use lifeos::Res;
use serde_json::{json, Value};
use std::{
    fs,
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
};
mod edit;
#[cfg(test)]
mod tests;
const IO: &str = "无法安全更新客户端配置，请检查文件权限和路径。";
const CHANGED: &str = "客户端配置刚被改动，请重试。";
const BAD: &str = "无法识别现有配置，请先在客户端检查。";
const CONFLICT: &str = "已有同名服务或自定义设置，未覆盖。请先在客户端核对 lifeos。";
const LIMIT: u64 = 8 * 1024 * 1024;

fn valid(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit())
}

fn command(path: &Path) -> Res<&str> {
    path.to_str()
        .filter(|s| path.is_absolute() && !s.chars().any(char::is_control) && !s.contains("${"))
        .ok_or_else(|| "请使用本机程序的完整路径。".into())
}

fn entry(exe: &Path, id: &str, grant: &str) -> Res<Value> {
    if !matches!(id, "codex" | "workbuddy" | "claude" | "cursor" | "other") || !valid(grant) {
        return Err("请重新连接客户端。".into());
    }
    let mut v = json!({"command":command(exe)?,"args":["--mcp","--client",id],"env":{"LIFEOS_MCP_GRANT":grant}});
    if id == "claude" {
        v["type"] = json!("stdio");
    }
    Ok(v)
}

/// Private local configuration, for pasting into a settings editor only.
pub fn instruction(exe: &Path, id: &str, grant: &str) -> Res<String> {
    let v = entry(exe, id, grant)?;
    if id == "codex" {
        return Ok(edit::block(&v));
    }
    Ok(json!({"mcpServers":{"lifeos":v}}).to_string())
}

/// Text safe to give to an agent. No grant goes through the model.
pub fn setup_prompt(exe: &Path, _id: &str) -> Res<String> {
    let command = json!(command(exe)?);
    Ok(format!("请在当前用户的本机 MCP 设置中添加名为 lifeos 的 stdio 服务。程序路径为 JSON 字符串 {command}，参数数组为 [\"--mcp\",\"--client\",\"other\"]。不设置任何环境变量，不索取密钥。保留其他服务，同名冲突时停止。重新加载服务并只检查连接状态，访问历史前由我在 LifeOS 中批准。"))
}

// Honor custom homes only for the running user's own profile. Tests and
// portable setup must never accidentally change the caller's real settings.
fn target(home: &Path, id: &str) -> Res<PathBuf> {
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    let current = std::env::var_os(var).map(PathBuf::from);
    let custom = |key: &str| {
        std::env::var_os(key)
            .filter(|x| !x.is_empty() && current.as_deref() == Some(home))
            .map(PathBuf::from)
    };
    let p = match id {
        "codex" => custom("CODEX_HOME")
            .unwrap_or_else(|| home.join(".codex"))
            .join("config.toml"),
        "workbuddy" => custom("WORKBUDDY_CONFIG_DIR")
            .unwrap_or_else(|| home.join(".workbuddy"))
            .join("mcp.json"),
        "claude" => custom("CLAUDE_CONFIG_DIR")
            .unwrap_or_else(|| home.to_owned())
            .join(".claude.json"),
        "cursor" => home.join(".cursor/mcp.json"),
        _ => return Err(BAD.into()),
    };
    if !p.is_absolute()
        || p.components()
            .any(|v| matches!(v, std::path::Component::ParentDir))
    {
        return Err(IO.into());
    }
    #[cfg(windows)]
    if !matches!(p.components().next(),Some(std::path::Component::Prefix(x)) if matches!(x.kind(),std::path::Prefix::Disk(_)))
    {
        return Err(IO.into());
    }
    Ok(p)
}

fn regular(p: &Path, dir: bool) -> Res<bool> {
    match p.symlink_metadata() {
        Ok(m) => {
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if m.file_attributes() & 0x400 != 0 {
                    return Err(IO.into());
                }
            }
            if if dir {
                m.is_dir()
            } else {
                m.is_file() && m.len() <= LIMIT
            } {
                Ok(true)
            } else {
                Err(IO.into())
            }
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(_) => Err(IO.into()),
    }
}
fn read(path: &Path) -> Res<Option<String>> {
    if !regular(path, false)? {
        return Ok(None);
    }
    let mut data = String::new();
    let n = fs::File::open(path)
        .map_err(|_| IO)?
        .take(LIMIT + 1)
        .read_to_string(&mut data)
        .map_err(|_| BAD)?;
    if n as u64 > LIMIT {
        return Err(BAD.into());
    }
    Ok(Some(data))
}

#[cfg(windows)]
fn replace(path: &Path, temp: &Path, exists: bool) -> Res<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows::{
        core::PCWSTR,
        Win32::Storage::FileSystem::{MoveFileW, ReplaceFileW, REPLACE_FILE_FLAGS},
    };
    let wide = |p: &Path| {
        p.as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect::<Vec<_>>()
    };
    let a = wide(path);
    let b = wide(temp);
    // Preserve the original Windows DACL. For a new config never clobber
    // a concurrently created file.
    unsafe {
        if exists {
            ReplaceFileW(
                PCWSTR(a.as_ptr()),
                PCWSTR(b.as_ptr()),
                PCWSTR::null(),
                REPLACE_FILE_FLAGS(0),
                None,
                None,
            )
        } else {
            MoveFileW(PCWSTR(b.as_ptr()), PCWSTR(a.as_ptr()))
        }
    }
    .map_err(|_| IO.to_string())
}

#[cfg(not(windows))]
fn replace(path: &Path, temp: &Path, exists: bool) -> Res<()> {
    if exists {
        fs::rename(temp, path)
    } else {
        fs::hard_link(temp, path).and_then(|_| fs::remove_file(temp))
    }
    .map_err(|_| IO.to_string())
}

fn change(path: &Path, exe: &Path, id: &str, new: Option<Value>) -> Res<()> {
    let parent = path.parent().ok_or(IO)?;
    for d in parent.ancestors() {
        regular(d, true)?;
    }
    let old = read(path)?;
    if old.is_none() && new.is_none() {
        return Ok(());
    }
    let original = old.as_deref().unwrap_or("");
    let input = original.trim_start_matches('\u{feff}');
    let mut result = if id == "codex" {
        edit::toml(input, exe, new.as_ref())?
    } else {
        edit::json(input, exe, id, new.as_ref())?
    };
    if input.len() != original.len() {
        result.insert(0, '\u{feff}')
    }
    if result == original {
        return Ok(());
    }
    if result.len() as u64 > LIMIT {
        return Err(BAD.into());
    }
    fs::create_dir_all(parent).map_err(|_| IO)?;
    if !regular(parent, true)? {
        return Err(IO.into());
    }
    let temp = parent.join(format!(".lifeos-mcp-{}.tmp", std::process::id()));
    let mut opts = fs::OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts
        .write(true)
        .create_new(true)
        .open(&temp)
        .map_err(|_| IO)?;
    let write = (|| {
        file.write_all(result.as_bytes())
            .and_then(|_| file.sync_all())
            .map_err(|_| IO)?;
        drop(file);
        if read(path)? != old {
            return Err(CHANGED.into());
        }
        replace(path, &temp, old.is_some())
    })();
    if write.is_err() {
        let _ = fs::remove_file(temp);
    }
    write
}

pub fn install(home: &Path, exe: &Path, id: &str, grant: &str) -> Res<()> {
    let new = entry(exe, id, grant)?;
    change(&target(home, id)?, exe, id, Some(new))
}
pub fn remove(home: &Path, exe: &Path, id: &str) -> Res<()> {
    if id == "other" {
        return Ok(());
    }
    change(&target(home, id)?, exe, id, None)
}
