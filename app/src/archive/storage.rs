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
            "INSERT OR REPLACE INTO options(id,v) VALUES(5,?),(6,?),(9,0)",
            &[self.days, self.gib],
        )
    }
}

// A restored copy opens paused for review. An ordinary pause continues
// to enforce retention. Resuming or changing limits ends review permanently.
pub(crate) fn preview(a: &Archive) -> Res<bool> {
    Ok(a.option(9, 0)? == 1 && a.option(1, 0)? == 1)
}
fn freeze(a: &Archive) -> Res<()> {
    a.db.exec("PRAGMA secure_delete=ON", &[])?;
    a.db.exec(
        "INSERT OR REPLACE INTO options(id,v) VALUES(1,1),(9,1)",
        &[],
    )?;
    crate::watch::pause_restored(a)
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
    let mut created_seal = false;
    let result = (|| -> Res<()> {
        // Remove active grants from the copy, never from the live archive.
        freeze(&snapshot)?;
        if snapshot.db.one("PRAGMA wal_checkpoint(TRUNCATE)", &[])? != 0 {
            return Err("备份正在使用中，无法封存".into());
        }
        drop(snapshot);
        let digest = file_digest(&dir.join("history.db"))?;
        let protected = super::crypt(&digest, true)?;
        use std::io::Write;
        let mut out = fs::File::create_new(&seal).map_err(io)?;
        created_seal = true;
        out.write_all(&protected).map_err(io)?;
        out.sync_all().map_err(io)
    })();
    if result.is_err() {
        if created_seal {
            let _ = fs::remove_file(seal);
        }
        let _ = fs::remove_file(dir.join("history.db"));
    }
    result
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
    let sample = (now - first).clamp(0, 7 * DAY);
    if sample < DAY {
        return Ok(format!(
            "视频 {:.1} MiB · 记录不足一天，暂不预测",
            size * 1024.
        ));
    }
    let days = sample as f64 / DAY as f64;
    let daily = size / days;
    let available = (Retention::read(db)?.gib as f64 - db.bytes()? as f64 / 1073741824.).max(0.);
    let margin = if available <= 0. {
        "已达容量目标".to_string()
    } else if available / daily > 365. {
        "距容量目标超过一年".to_string()
    } else {
        format!("约 {:.1} 天达到容量目标", available / daily)
    };
    Ok(format!("近 {days:.1} 天视频日均 {:.1} MiB · 30 天约 {:.2} GiB\n{margin}（未扣自动清理，仅估视频增量）",daily*1024.,daily*30.))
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
        freeze(&copy)?;
        copy.db.exec("PRAGMA wal_checkpoint(TRUNCATE)", &[])?;
        drop(copy);
        let prior = resolve(root).ok().filter(|p| p.is_file());
        let db = config(root)?;
        db.exec("PRAGMA secure_delete=ON", &[])?;
        db.transaction(|| {
            crate::model_config::revoke_on_restore(root, &db)?;
            db.exec("DELETE FROM location WHERE id=2", &[])?;
            if let Some(previous) = prior
                .as_ref()
                .and_then(|path| path.parent())
                .and_then(|dir| dir.to_str())
            {
                db.put(
                    "INSERT INTO location(id,path) VALUES(2,?)",
                    &[],
                    &super::crypt(previous.as_bytes(), true)?,
                )?;
            }
            db.put(
                "INSERT OR REPLACE INTO location(id,path) VALUES(1,?)",
                &[],
                target.to_str().ok_or("无效的恢复目录")?.as_bytes(),
            )
        })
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

pub fn previous_location(root: &Path) -> Res<Option<PathBuf>> {
    if !root.join("location.db").is_file() {
        return Ok(None);
    }
    let db = config(root)?;
    let mut previous = None;
    db.query("SELECT path FROM location WHERE id=2", &[], |row| {
        let value = super::crypt(row.bytes(0), false)?;
        let dir = PathBuf::from(std::str::from_utf8(&value).map_err(|_| "备份位置无效")?);
        if dir.is_absolute() {
            previous = Some(dir);
        }
        Ok(())
    })?;
    Ok(previous)
}

/// Reopen only the previous location recorded by this offline tool.
/// Fresh copies and the archive under review are both retained.
pub fn return_to_previous(root: &Path, expected: &Path) -> Res<()> {
    if previous_location(root)?.as_deref() != Some(expected) {
        return Err("原位置已改变".into());
    }
    local(expected)?;
    let path = expected.join("history.db");
    if !path.is_file() {
        return Err("找不到原历史库".into());
    }
    let old = Archive::open(&path)?;
    let mut valid = false;
    old.db.query("PRAGMA quick_check", &[], |row| {
        if row.bytes(0) != b"ok" {
            return Err("原历史库损坏".into());
        }
        valid = true;
        Ok(())
    })?;
    if !valid {
        return Err("无法验证原库".into());
    }
    freeze(&old)?;
    let db = config(root)?;
    db.transaction(|| {
        crate::model_config::revoke_on_restore(root, &db)?;
        db.put(
            "INSERT OR REPLACE INTO location(id,path) VALUES(1,?)",
            &[],
            expected.to_str().ok_or("原目录无效")?.as_bytes(),
        )?;
        db.exec("DELETE FROM location WHERE id=2", &[])
    })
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
        let mut a = a;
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
        backup(&a, &from).unwrap();
        assert!(!preview(&a).unwrap());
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
        let mut active = Archive::open(&resolve(&root).unwrap()).unwrap();
        let future = 40 * 86400000;
        active.prune(future, 30, 2).unwrap();
        assert!(!active.prune_recording(future, 30, 2, &[]).unwrap());
        assert!(active.clip(0, 500).is_ok());
        active.set_option(1, 0).unwrap();
        active.set_option(1, 1).unwrap();
        assert!(!preview(&active).unwrap());
        active.prune(future, 30, 2).unwrap();
        assert!(active.clip(0, 500).is_err());
        drop(active);
        assert_eq!(previous_location(&root).unwrap().as_ref(), Some(&root));
        assert!(return_to_previous(&root, &target).is_err());
        return_to_previous(&root, &root).unwrap();
        assert_eq!(resolve(&root).unwrap(), orig);
        assert!(previous_location(&root).unwrap().is_none());
        assert!(target.join("history.db").is_file());
        assert!(preview(&Archive::open(&orig).unwrap()).unwrap());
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
