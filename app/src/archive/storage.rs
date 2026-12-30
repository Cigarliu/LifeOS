//! Only the archive owner touches SQLite. The UI can ask for a picker, never
//! supply a path. The original database stays live up to the location commit.
use crate::{archive::Archive, db::Db};
use lifeos::Res;
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Retention {
    pub days: i64,
    pub gib: i64,
}
impl Retention {
    pub fn new(days: i64, gib: i64) -> Res<Self> {
        if ![1, 3, 7, 14, 30, 90, 365, 1095].contains(&days)
            || ![1, 2, 4, 8, 16, 32, 64, 128, 256, 512].contains(&gib)
        {
            return Err("无效的保留范围".into());
        }
        Ok(Self { days, gib })
    }
    pub fn read(a: &Archive) -> Res<Self> {
        Self::new(
            a.db.one("SELECT COALESCE((SELECT v FROM options WHERE id=5),7)", &[])?,
            a.db.one("SELECT COALESCE((SELECT v FROM options WHERE id=6),2)", &[])?,
        )
    }
    pub fn save(self, a: &Archive) -> Res<()> {
        a.db.exec(
            "INSERT OR REPLACE INTO options(id,v) VALUES(5,?),(6,?)",
            &[self.days, self.gib],
        )
    }
}

fn io(e: std::io::Error) -> String {
    e.to_string()
}
fn config(root: &Path) -> Res<Db> {
    let db = Db::open(&root.join("location.db"))?;
    db.exec("PRAGMA synchronous=FULL", &[])?;
    db.exec(
        "CREATE TABLE IF NOT EXISTS location(id INTEGER PRIMARY KEY, path BLOB NOT NULL)",
        &[],
    )?;
    Ok(db)
}
#[cfg(windows)]
fn local(dir: &Path) -> Res<()> {
    use std::path::{Component, Prefix};
    extern "system" {
        fn GetDriveTypeW(root: *const u16) -> u32;
    }
    let absolute = fs::canonicalize(dir).map_err(io)?;
    if let Some(Component::Prefix(p)) = absolute.components().next() {
        if let Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) = p.kind() {
            let root = [letter as u16, 58, 92, 0];
            if unsafe { GetDriveTypeW(root.as_ptr()) } == 3 {
                return Ok(());
            }
        }
    }
    Err("请选择本地固定磁盘上的个人目录".into())
}
#[cfg(not(windows))]
fn local(dir: &Path) -> Res<()> {
    fs::canonicalize(dir).map(|_| ()).map_err(io)
}

#[cfg(all(windows, feature = "acceptance"))]
pub fn locate_readonly(root: &Path) -> Res<PathBuf> {
    locate(root, |dir| Db::reader(&dir.join("location.db")))
}
pub fn resolve(root: &Path) -> Res<PathBuf> {
    locate(root, config)
}
fn locate(root: &Path, read: impl Fn(&Path) -> Res<Db>) -> Res<PathBuf> {
    let mut active = None;
    if root.join("location.db").try_exists().map_err(io)? {
        read(root)?.query("SELECT path FROM location WHERE id=1", &[], |r| {
            let dir = std::str::from_utf8(r.bytes(0)).map_err(|e| e.to_string())?;
            let path = Path::new(dir).join("history.db");
            if !path.is_absolute() || !path.is_file() {
                return Err(format!("历史库不可用，请恢复原目录 · {dir}"));
            }
            local(Path::new(dir))?;
            active = Some(path);
            Ok(())
        })?;
    }
    Ok(active.unwrap_or_else(|| root.join("history.db")))
}

/// Copy only the archive. Do not redirect the profile or delete the live DB.
/// The current Windows user must keep access to the same DPAPI keys.
pub fn backup(db: &Archive, dir: &Path) -> Res<()> {
    let seal = dir.join("LifeOS.snapshot");
    if seal.try_exists().map_err(io)? {
        return Err("目录中已有历史备份".into());
    }
    let snapshot = checked_copy(db, dir)?;
    // A receipt belongs to the closed file, not to its transient WAL.
    snapshot.db.exec("PRAGMA wal_checkpoint(TRUNCATE)", &[])?;
    drop(snapshot);
    let digest = file_digest(&dir.join("history.db"))?;
    let protected = super::crypt(&digest, true)?;
    use std::io::Write;
    let mut out = fs::File::create_new(seal).map_err(io)?;
    out.write_all(&protected).map_err(io)?;
    out.sync_all().map_err(io)
}

/// Only invoked from the history panel. Limit the scan to a week of
/// packet sizes. No frame decoding or OCR reads, no background timer.
pub fn estimate(db: &Archive, now: i64) -> Res<String> {
    const DAY: i64 = 86400000;
    let from = now.saturating_sub(7 * DAY);
    let mut bytes = 0i64;
    let mut first = 0i64;
    db.db.query("SELECT COALESCE(SUM(n),0), COALESCE(MIN(g),0) FROM frames INDEXED BY groups_idx WHERE m IN (0,1) AND g>=? AND g<=?", &[from,now],|r|{
        bytes=r.n(0);
        first=r.n(1);
        Ok(())
    })?;
    if bytes <= 0 {
        return Ok("近 7 天暂无视频记录".into());
    }
    let size = bytes as f64 / 1073741824.;
    if first > from + DAY {
        return Ok(format!(
            "近 7 天视频 {:.1} MiB，记录不足一周。",
            size * 1024.
        ));
    }
    Ok(format!(
        "近 7 天视频 {size:.1} GiB，按此估算 30 天约 {:.1} GiB。",
        size * 30. / 7.
    ))
}

fn file_digest(path: &Path) -> Res<Vec<u8>> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut file = fs::File::open(path).map_err(io)?;
    let mut buf = vec![0; 256 * 1024];
    let mut digest = Sha256::new();
    loop {
        let n = file.read(&mut buf).map_err(io)?;
        if n == 0 {
            break;
        }
        digest.update(&buf[..n]);
    }
    Ok(digest.finalize().to_vec())
}

/// A restore always uses a fresh directory. Never execute an input database
/// or change location.db before checking the local account seal and SQLite.
#[cfg(any(test, feature = "acceptance"))]
pub fn restore(root: &Path, from: &Path, target: &Path) -> Res<()> {
    if !root.is_absolute() || !from.is_absolute() || !target.is_absolute() {
        return Err("恢复路径无效".into());
    }
    local(from)?;
    local(target.parent().ok_or("缺少恢复目录")?)?;
    let seal = from.join("LifeOS.snapshot");
    if fs::metadata(&seal).map_err(io)?.len() > 4096 {
        return Err("备份凭据错误".into());
    }
    let digest = super::crypt(&fs::read(seal).map_err(io)?, false)?;
    if digest.len() != 32 {
        return Err("无法验证备份".into());
    }
    fs::create_dir(target).map_err(io)?;
    let dest = target.join("history.db");
    let result = (|| -> Res<()> {
        let mut input = fs::File::open(from.join("history.db")).map_err(io)?;
        let mut out = fs::File::create_new(&dest).map_err(io)?;
        std::io::copy(&mut input, &mut out).map_err(io)?;
        out.sync_all().map_err(io)?;
        drop(out);
        if file_digest(&dest)? != digest {
            return Err("备份内容不一致".into());
        }
        let copy = Archive::open(&dest)?;
        let mut ok = false;
        copy.db.query("PRAGMA integrity_check", &[], |r| {
            if r.bytes(0) != b"ok" {
                return Err("历史库损坏".into());
            }
            ok = true;
            Ok(())
        })?;
        if !ok {
            return Err("未能验证恢复结果".into());
        }
        // Do not reactivate recording, an old endpoint or its grants.
        copy.set_option(1, 1)?;
        crate::watch::pause_restored(&copy)?;
        copy.db.exec("PRAGMA wal_checkpoint(TRUNCATE)", &[])?;
        drop(copy);
        config(root)?.put(
            "INSERT OR REPLACE INTO location(id,path) VALUES(1,?)",
            &[],
            target.to_str().ok_or("无效的恢复目录")?.as_bytes(),
        )
    })();
    if result.is_err() {
        // Only the files this invocation created, never an existing folder.
        for name in [
            "history.db",
            "history.db-wal",
            "history.db-shm",
            "history.db-journal",
        ] {
            let _ = fs::remove_file(target.join(name));
        }
        let _ = fs::remove_dir(target);
    }
    result
}

fn checked_copy(db: &Archive, dir: &Path) -> Res<Archive> {
    if !dir.is_absolute() || !dir.is_dir() {
        return Err("无效的本地目录".into());
    }
    local(dir)?;
    let dest = dir.join("history.db");
    let path = dest.to_str().ok_or("无效的路径编码")?;
    for name in ["history.db-wal", "history.db-shm", "history.db-journal"] {
        if dir.join(name).try_exists().map_err(io)? {
            return Err("目标存在数据库文件，请选空目录".into());
        }
    }
    // Reserve exclusively. VACUUM INTO accepts a new zero-length file and
    // includes committed WAL pages without blocking on a filesystem copy.
    let _ = fs::File::create_new(&dest)
        .map_err(|e| format!("无法新建历史库，已有文件不会被覆盖 · {e}"))?;
    let staged = (|| -> Res<Archive> {
        db.db
            .put("VACUUM INTO CAST(? AS TEXT)", &[], path.as_bytes())?;
        fs::OpenOptions::new()
            .write(true)
            .open(&dest)
            .map_err(io)?
            .sync_all()
            .map_err(io)?;
        let copy = Archive::open(&dest)?;
        let mut ok = false;
        copy.db.query("PRAGMA quick_check", &[], |row| {
            if row.bytes(0) != b"ok" {
                return Err("新库完整性检查失败".into());
            }
            ok = true;
            Ok(())
        })?;
        if !ok {
            return Err("未能验证新库".into());
        }
        for table in [
            "frames",
            "words",
            "stars",
            "apps",
            "app_titles",
            "options",
            "breaks",
        ] {
            let count = format!("SELECT COUNT(*) FROM {table}");
            if db.db.one(&count, &[])? != copy.db.one(&count, &[])? {
                return Err("历史记录数量不一致".into());
            }
        }
        if db.watch_read()? != copy.watch_read()? {
            return Err("关注设置迁移验证失败".into());
        }
        crate::chat_store::verify_copy(&db.db, &copy.db)?;
        Ok(copy)
    })();
    if staged.is_err() {
        let _ = fs::remove_file(&dest);
    }
    staged
}
pub fn relocate(root: &Path, current: &mut PathBuf, db: &mut Archive, dir: &Path) -> Res<bool> {
    let copy = checked_copy(db, dir)?;
    let dest = dir.join("history.db");
    // Only relocation commits a new pointer. Backup never enters this path.
    let switch = config(root).and_then(|cfg| {
        cfg.put(
            "INSERT OR REPLACE INTO location(id,path) VALUES(1,?)",
            &[],
            dir.to_str().ok_or("无效的目录")?.as_bytes(),
        )
    });
    if let Err(e) = switch {
        drop(copy);
        let _ = fs::remove_file(&dest);
        return Err(e);
    }
    *db = copy;
    let previous = std::mem::replace(current, dest);
    Ok(fs::remove_file(previous).is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::Sample;
    #[test]
    fn settings_validate_roundtrip_and_prune() {
        let mut a = Archive::open(Path::new(":memory:")).unwrap();
        assert_eq!(Retention::read(&a).unwrap(), Retention { days: 7, gib: 2 });
        assert!(Retention::new(0, 2).is_err());
        assert!(Retention::new(3, 100).is_err());
        let r = Retention::new(3, 8).unwrap();
        r.save(&a).unwrap();
        assert_eq!(Retention::read(&a).unwrap(), r);
        let app = a.label("Test".into(), String::new).unwrap();
        a.store(
            &Sample {
                app,
                m: 0,
                t: 100,
                until: 2000,
                size: (120, 80),
                hevc: false,
            },
            100,
            None,
            b"abc",
        )
        .unwrap();
        a.prune(2 * 86400000, 3, 8).unwrap();
        assert!(a.clip(0, 200).is_ok());
        a.prune(4 * 86400000, 3, 8).unwrap();
        assert!(a.clip(0, 200).is_err());
    }
    #[test]
    fn sealed_restore_never_overwrites_the_old_profile() {
        let root = std::env::temp_dir().join(format!("lifeos-sealed-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let orig = root.join("history.db");
        let from = root.join("备份");
        let target = root.join("恢复");
        fs::create_dir(&from).unwrap();
        let a = Archive::open(&orig).unwrap();
        a.set_option(1, 0).unwrap();
        a.set_option(5, 30).unwrap();
        backup(&a, &from).unwrap();
        drop(a);
        assert!(restore(&root, &from, &root).is_err());
        let source = from.join("history.db");
        let bytes = fs::read(&source).unwrap();
        fs::write(&source, b"truncated").unwrap();
        assert!(restore(&root, &from, &target).is_err());
        assert!(!target.exists());
        assert_eq!(resolve(&root).unwrap(), orig);
        fs::write(&source, &bytes).unwrap();
        restore(&root, &from, &target).unwrap();
        assert_eq!(resolve(&root).unwrap(), target.join("history.db"));
        assert!(orig.is_file());
        let copy = Archive::reader(&target.join("history.db")).unwrap();
        assert_eq!(copy.option(1, 0).unwrap(), 1);
        assert_eq!(copy.option(5, 0).unwrap(), 30);
        assert_eq!(fs::read(source).unwrap(), bytes);
        drop(copy);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn migrate_wal_unicode_nonoverwrite_rollback_and_restart() {
        use crate::chat_store;
        use serde_json::json;
        let root = std::env::temp_dir().join(format!("LifeOS-test-{}", std::process::id()));
        let out = root.join("历史 1 'backup'");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&out).unwrap();
        let mut path = resolve(&root).unwrap();
        let mut a = Archive::open(&path).unwrap();
        let app = a.label("Test".into(), String::new).unwrap();
        a.store(
            &Sample {
                app,
                m: 0,
                t: 100,
                until: 2000,
                size: (120, 80),
                hevc: false,
            },
            100,
            None,
            b"abc",
        )
        .unwrap();
        a.annotate(0, 100, "search me").unwrap();
        a.star(0, 140, true).unwrap();
        chat_store::append(
            &path,
            &json!({"cid":5,"mid":6,"q":"检索","issued":6}),
            &json!({"state":"done","text":"找到","refs":[{"lane":0,"start":100,"at":140,"app":"Test"}]}),
        ).unwrap();
        chat_store::handle(&path, &json!({"op":"draft","cid":5,"draft":"继续"})).unwrap();
        chat_store::handle(&path, &json!({"op":"remember","text":"偏好"})).unwrap();
        Retention::new(14, 8).unwrap().save(&a).unwrap();
        let target = out.join("history.db");
        fs::write(&target, b"existing").unwrap();
        assert!(relocate(&root, &mut path, &mut a, &out).is_err());
        assert_eq!(fs::read(&target).unwrap(), b"existing");
        fs::remove_file(&target).unwrap();
        assert!(estimate(&a, 2000).unwrap().contains("不足"));
        assert!(estimate(&a, 7 * 86400000).unwrap().contains("30 天"));
        assert!(estimate(&a, 9 * 86400000).unwrap().contains("暂无"));
        backup(&a, &out).unwrap();
        assert!(backup(&a, &out).is_err());
        assert_eq!(resolve(&root).unwrap(), path);
        assert!(a.clip(0, 500).is_ok());
        let restored = Archive::open(&target).unwrap();
        assert_eq!(restored.stars().unwrap(), vec![(0, 140)]);
        assert!(restored.clip(0, 500).is_ok());
        assert_eq!(chat_store::recall(&target, "").unwrap(), ["偏好"]);
        drop(restored);
        fs::remove_file(&target).unwrap();
        let invalid = root.join("missing");
        assert!(relocate(&invalid, &mut path, &mut a, &out).is_err());
        assert!(!target.exists() && a.clip(0, 500).is_ok() && path.is_file());
        assert!(relocate(&root, &mut path, &mut a, &out).unwrap());
        assert_eq!(path, target);
        assert!(!root.join("history.db").exists());
        drop(a);
        let mut reopened = Archive::open(&resolve(&root).unwrap()).unwrap();
        let restored = chat_store::handle(&path, &json!({"op":"load"})).unwrap();
        assert_eq!(restored["draft"], "继续");
        assert_eq!(restored["turns"][0]["refs"][0]["at"], 140);
        assert_eq!(chat_store::recall(&path, "").unwrap(), ["偏好"]);
        assert_eq!(reopened.stars().unwrap(), vec![(0, 140)]);
        assert_eq!(Retention::read(&reopened).unwrap().days, 14);
        assert_eq!(
            reopened
                .find("search", "all", &serde_json::Value::Null, "test", || false)
                .unwrap()[0][1],
            100
        );
        assert!(relocate(&root, &mut path, &mut reopened, &root).unwrap());
        drop(reopened);
        fs::remove_file(&path).unwrap();
        assert!(resolve(&root).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
