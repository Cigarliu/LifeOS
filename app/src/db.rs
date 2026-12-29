//! Single-owner, parameterized interface to Windows' built-in SQLite.
use lifeos::Res;
use std::{
    ffi::{c_char, c_void, CStr, CString},
    path::Path,
    ptr::null_mut,
};
type P = *mut c_void;
#[cfg_attr(windows, link(name = "winsqlite3"))]
#[cfg_attr(not(windows), link(name = "sqlite3"))]
extern "C" {
    fn sqlite3_open(path: *const c_char, db: *mut P) -> i32;
    #[cfg(any(test, feature = "acceptance"))]
    fn sqlite3_open_v2(path: *const c_char, db: *mut P, flags: i32, vfs: *const c_char) -> i32;
    fn sqlite3_close(db: P) -> i32;
    fn sqlite3_errmsg(db: P) -> *const c_char;
    fn sqlite3_prepare_v2(
        db: P,
        sql: *const c_char,
        n: i32,
        s: *mut P,
        end: *mut *const c_char,
    ) -> i32;
    fn sqlite3_step(s: P) -> i32;
    fn sqlite3_finalize(s: P) -> i32;
    fn sqlite3_bind_int64(s: P, i: i32, v: i64) -> i32;
    fn sqlite3_bind_blob(s: P, i: i32, p: *const u8, len: i32, dtor: P) -> i32;
    fn sqlite3_column_int64(s: P, i: i32) -> i64;
    fn sqlite3_column_blob(s: P, i: i32) -> *const u8;
    fn sqlite3_column_bytes(s: P, i: i32) -> i32;
}
pub struct Db(P);
pub struct Row(P);
impl Drop for Db {
    fn drop(&mut self) {
        unsafe {
            sqlite3_close(self.0);
        }
    }
}
impl Drop for Row {
    fn drop(&mut self) {
        unsafe {
            sqlite3_finalize(self.0);
        }
    }
}
impl Row {
    pub fn n(&self, i: i32) -> i64 {
        unsafe { sqlite3_column_int64(self.0, i) }
    }
    pub fn bytes(&self, i: i32) -> &[u8] {
        let p = unsafe { sqlite3_column_blob(self.0, i) };
        if p.is_null() {
            return &[];
        }
        unsafe { std::slice::from_raw_parts(p, sqlite3_column_bytes(self.0, i) as usize) }
    }
}
impl Db {
    #[cfg(any(test, feature = "acceptance"))]
    pub fn reader(path: &Path) -> Res<Self> {
        let name = CString::new(path.to_str().ok_or("无效路径")?).map_err(|e| e.to_string())?;
        let mut ptr = null_mut();
        // SQLITE_OPEN_READONLY. Never create a database or run migrations.
        let rc = unsafe { sqlite3_open_v2(name.as_ptr(), &mut ptr, 1, std::ptr::null()) };
        if ptr.is_null() {
            return Err("无法只读打开历史库".to_owned());
        }
        let db = Self(ptr);
        db.check(rc)?;
        db.exec("PRAGMA query_only=ON", &[])?;
        db.exec("PRAGMA busy_timeout=1200", &[])?;
        Ok(db)
    }
    pub fn open(path: &Path) -> Res<Self> {
        let name =
            CString::new(path.to_str().ok_or("无效的历史目录")?).map_err(|e| e.to_string())?;
        let mut p = null_mut();
        let r = unsafe { sqlite3_open(name.as_ptr(), &mut p) };
        if p.is_null() {
            return Err("无法打开本机数据库".into());
        }
        let db = Self(p);
        db.check(r)?;
        Ok(db)
    }
    fn check(&self, status: i32) -> Res<()> {
        if status == 0 {
            return Ok(());
        }
        Err(unsafe { CStr::from_ptr(sqlite3_errmsg(self.0)) }
            .to_string_lossy()
            .into_owned())
    }
    fn run(
        &self,
        sql: &str,
        args: &[i64],
        blob: Option<&[u8]>,
        mut cb: impl FnMut(&Row) -> Res<()>,
    ) -> Res<()> {
        let mut p = null_mut();
        unsafe {
            self.check(sqlite3_prepare_v2(
                self.0,
                sql.as_ptr().cast(),
                sql.len() as i32,
                &mut p,
                null_mut(),
            ))?;
            if p.is_null() {
                return Err("无效的索引请求".into());
            }
            let row = Row(p);
            for (i, v) in args.iter().enumerate() {
                self.check(sqlite3_bind_int64(p, i as i32 + 1, *v))?
            }
            // SQLITE_STATIC. Row is finalized before the borrowed payload leaves scope.
            if let Some(b) = blob {
                self.check(sqlite3_bind_blob(
                    p,
                    args.len() as i32 + 1,
                    b.as_ptr(),
                    b.len() as i32,
                    null_mut(),
                ))?
            }
            loop {
                match sqlite3_step(p) {
                    100 => cb(&row)?,
                    101 => return Ok(()),
                    s => return self.check(s),
                }
            }
        }
    }
    pub fn query(&self, sql: &str, args: &[i64], cb: impl FnMut(&Row) -> Res<()>) -> Res<()> {
        self.run(sql, args, None, cb)
    }
    pub fn exec(&self, sql: &str, args: &[i64]) -> Res<()> {
        self.query(sql, args, |_| Ok(()))
    }
    pub fn put(&self, sql: &str, args: &[i64], data: &[u8]) -> Res<()> {
        self.run(sql, args, Some(data), |_| Ok(()))
    }
    pub fn one(&self, sql: &str, args: &[i64]) -> Res<i64> {
        let mut v = 0;
        self.query(sql, args, |r| {
            v = r.n(0);
            Ok(())
        })?;
        Ok(v)
    }
    pub fn transaction(&self, f: impl FnOnce() -> Res<()>) -> Res<()> {
        self.exec("BEGIN IMMEDIATE", &[])?;
        let result = f().and_then(|_| self.exec("COMMIT", &[]));
        if result.is_err() {
            let _ = self.exec("ROLLBACK", &[]);
        }
        result
    }
}
