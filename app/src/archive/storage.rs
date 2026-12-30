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

pub fn relocate(root: &Path, current: &mut PathBuf, db: &mut Archive, dir: &Path) -> Res<bool> {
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
        // One synchronous transaction selects the new archive on next startup.
        config(root)?.put(
            "INSERT OR REPLACE INTO location(id,path) VALUES(1,?)",
            &[],
            dir.to_str().ok_or("无效的目录")?.as_bytes(),
        )?;
        Ok(copy)
    })();
    match staged {
        Ok(copy) => {
            *db = copy;
            let previous = std::mem::replace(current, dest);
            Ok(fs::remove_file(previous).is_ok())
        }
        Err(e) => {
            let _ = fs::remove_file(&dest);
            Err(e)
        }
    }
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
