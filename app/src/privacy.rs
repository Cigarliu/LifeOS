//! User-level policy, deliberately independent of the current archive path.
//! If an existing rule cannot be read, capture stays off until the user fixes it.
#[cfg(windows)]
use crate::db::Db;
use lifeos::Res;
#[cfg(windows)]
use std::path::Path;
use std::sync::RwLock;
pub const BLOCKED: &str = "隐私保护已暂停双屏记录 · 请关闭排除应用及其后台进程，或检查排除设置";
static POLICY: RwLock<Option<Vec<String>>> = RwLock::new(Some(Vec::new()));

fn normalized(names: Vec<String>) -> Res<Vec<String>> {
    let mut out = Vec::new();
    for name in names {
        let n = name.trim().to_lowercase();
        if n.len() <= 4
            || !n.ends_with(".exe")
            || n.encode_utf16().count() >= 260
            || n.contains(['/', '\\', ':', ';'])
            || n.chars().any(char::is_control)
        {
            return Err("排除列表中存在无效的程序名".into());
        }
        if !out.contains(&n) {
            out.push(n)
        }
    }
    if out.len() > 64 {
        return Err("最多可以排除 64 个应用".into());
    }
    Ok(out)
}
#[cfg(windows)]
extern "C" {
    fn protected_processes(list: *const u16) -> i32;
    fn edit_protection(list: *mut u16, len: usize) -> i32;
}
pub fn rules() -> Res<Vec<String>> {
    POLICY
        .read()
        .map_err(|_| BLOCKED)?
        .clone()
        .ok_or_else(|| "排除配置不可读，已暂停双屏记录".into())
}
pub fn check() -> Res<u64> {
    let guard = POLICY.read().map_err(|_| BLOCKED)?;
    let names = guard.as_ref().ok_or(BLOCKED)?;
    if names.is_empty() {
        return Ok(0);
    }
    #[cfg(windows)]
    {
        let arg = terminated(names);
        if unsafe { protected_processes(arg.as_ptr()) } == 1 {
            return Ok(1);
        }
    }
    Err(BLOCKED.into())
}
#[cfg(windows)]
fn terminated(names: &[String]) -> Vec<u16> {
    names.join(";").encode_utf16().chain([0]).collect()
}
#[cfg(windows)]
fn config(root: &Path) -> Res<Db> {
    let db = Db::open(&root.join("location.db"))?;
    db.exec(
        "CREATE TABLE IF NOT EXISTS exclusions(id INTEGER PRIMARY KEY, rules BLOB NOT NULL)",
        &[],
    )?;
    Ok(db)
}
#[cfg(all(windows, feature = "acceptance"))]
pub fn init_measurement(root: &Path) -> Res<()> {
    let path = root.join("location.db");
    let mut p = POLICY.write().map_err(|_| BLOCKED)?;
    *p = None;
    let list = if path.try_exists().map_err(|_| BLOCKED)? {
        let db = Db::reader(&path).map_err(|_| BLOCKED)?;
        if db
            .one(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='exclusions'",
                &[],
            )
            .map_err(|_| BLOCKED)?
            == 0
        {
            vec![]
        } else {
            read_rules(db).map_err(|_| BLOCKED)?
        }
    } else {
        vec![]
    };
    *p = Some(list);
    Ok(())
}
#[cfg(windows)]
fn read_rules(db: Db) -> Res<Vec<String>> {
    let mut list = vec![];
    db.query("SELECT rules FROM exclusions WHERE id=1", &[], |r| {
        list = serde_json::from_slice(&lifeos::crypt(r.bytes(0), false)?).map_err(|_| BLOCKED)?;
        Ok(())
    })?;
    normalized(list)
}
#[cfg(windows)]
pub fn init(root: &Path) {
    if let Ok(mut p) = POLICY.write() {
        *p = config(root).and_then(read_rules).ok();
    }
}
#[cfg(windows)]
pub fn edit(root: &Path) -> Res<bool> {
    let mut buf = terminated(&rules()?);
    buf.resize(64 * 261 + 1, 0);
    let (result, buf) = std::thread::Builder::new()
        .name("lifeos-rules".into())
        .spawn(move || (unsafe { edit_protection(buf.as_mut_ptr(), buf.len()) }, buf))
        .map_err(|_| BLOCKED)?
        .join()
        .map_err(|_| BLOCKED)?;
    match result {
        0 => Ok(false),
        1 => {
            let len = buf.iter().position(|&c| c == 0).ok_or(BLOCKED)?;
            let raw = String::from_utf16(&buf[..len]).map_err(|_| BLOCKED)?;
            let new = normalized(
                raw.split(';')
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect(),
            )?;
            let blob = lifeos::crypt(
                serde_json::to_string(&new).map_err(|_| BLOCKED)?.as_bytes(),
                true,
            )?;
            let mut active = POLICY.write().map_err(|_| BLOCKED)?;
            *active = None;
            config(root)?.put("INSERT OR REPLACE INTO exclusions VALUES(1,?)", &[], &blob)?;
            *active = Some(new);
            Ok(true)
        }
        _ => Err("无法打开排除设置".into()),
    }
}
#[test]
fn process_names_are_bounded_and_case_insensitive() {
    assert_eq!(
        normalized(vec!["A.EXE".into(), "a.exe".into()]).unwrap(),
        ["a.exe"]
    );
    for bad in ["c:/a.exe", "foo.exe;bar.exe", "one", "\0.exe"] {
        assert!(normalized(vec![bad.into()]).is_err());
    }
}
#[cfg(all(windows, test))]
#[test]
fn process_policy_blocks_the_running_process() {
    let exe = std::env::current_exe().unwrap();
    let list = terminated(&[exe.file_name().unwrap().to_string_lossy().to_uppercase()]);
    assert_eq!(unsafe { protected_processes(list.as_ptr()) }, 0);
    let list = terminated(&["test-lifeos-absent-6321949.exe".into()]);
    assert_eq!(unsafe { protected_processes(list.as_ptr()) }, 1);
}
