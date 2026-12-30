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
    fn sqlite3_reset(s: P) -> i32;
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
    fn prepare(&self, sql: &str) -> Res<Row> {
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
            Ok(Row(p))
        }
    }
    /// Retain a prepared lookup for this search only, never on the connection.
    /// Both integer parameters are overwritten on every call. Blob bindings
    /// with borrowed lifetimes remain exclusive to the one-shot path.
    pub fn lookup_pair(&self, sql: &str) -> Res<PairLookup<'_>> {
        Ok(PairLookup {
            db: self,
            row: self.prepare(sql)?,
        })
    }
    fn run(
        &self,
        sql: &str,
        args: &[i64],
        blob: Option<&[u8]>,
        cb: impl FnMut(&Row) -> Res<()>,
    ) -> Res<()> {
        let row = self.prepare(sql)?;
        let p = row.0;
        unsafe {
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
        }
        self.step(&row, cb)
    }
    fn step(&self, row: &Row, mut cb: impl FnMut(&Row) -> Res<()>) -> Res<()> {
        loop {
            match unsafe { sqlite3_step(row.0) } {
                100 => cb(row)?,
                101 => return Ok(()),
                s => return self.check(s),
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

pub struct PairLookup<'db> {
    db: &'db Db,
    row: Row,
}

impl PairLookup<'_> {
    pub fn query(&mut self, lane: i64, at: i64, cb: impl FnMut(&Row) -> Res<()>) -> Res<()> {
        let p = self.row.0;
        unsafe {
            self.db.check(sqlite3_bind_int64(p, 1, lane))?;
            self.db.check(sqlite3_bind_int64(p, 2, at))?;
            let result = self.db.step(&self.row, cb);
            // Release the SQLite cursor even if the consumer rejected a row.
            let reset = sqlite3_reset(p);
            result.and_then(|_| self.db.check(reset))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_lookup_resets_after_rejected_row_and_rebinds_both_slots() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        db.exec("CREATE TABLE x(m,t)", &[]).unwrap();
        db.exec("INSERT INTO x VALUES (0,1),(1,2)", &[]).unwrap();
        let mut find = db.lookup_pair("SELECT t FROM x WHERE m=? AND t=?").unwrap();
        assert_eq!(
            find.query(0, 1, |_| Err("stop".into())).unwrap_err(),
            "stop"
        );
        find.query(1, 1, |_| panic!("stale bindings")).unwrap();
        let mut out = 0;
        find.query(1, 2, |r| {
            out = r.n(0);
            Ok(())
        })
        .unwrap();
        assert_eq!(out, 2);
        db.exec("DELETE FROM x", &[]).unwrap();
        find.query(1, 2, |_| panic!("stale result")).unwrap();
    }
}
