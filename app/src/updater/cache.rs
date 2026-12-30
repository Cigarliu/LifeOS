//! Cache a single verified package across restarts. The cache is never
//! authoritative. Match it against a fresh signed manifest before reuse.
use super::*;
pub(super) fn cached(dir: &Path, r: &Release) -> Option<Temp> {
    let path = dir.join("verified.exe");
    let f = fs::File::open(&path).ok()?;
    if verify(f, r).is_err() {
        let _ = fs::remove_file(path);
        return None;
    }
    Some(Temp(path))
}
pub(super) fn keep(dir: &Path, file: Temp) -> Res<Temp> {
    let path = dir.join("verified.exe");
    fs::rename(&file.0, &path).map_err(|_| IO_ERROR)?;
    Ok(Temp(path))
}
pub(super) fn remember(dir: &Path, name: &str) {
    if name != "direct" && !MIRRORS.contains(&name) {
        return;
    }
    if let Ok((path, mut f)) = create(dir, "route", "tmp") {
        let wrote = f.write_all(name.as_bytes()).is_ok();
        drop(f);
        if !wrote || fs::rename(&path, dir.join("route")).is_err() {
            let _ = fs::remove_file(path);
        }
    }
}
pub(super) fn last(dir: &Path) -> String {
    let mut s = String::new();
    if let Ok(f) = fs::File::open(dir.join("route")) {
        let _ = f.take(128).read_to_string(&mut s);
    }
    s
}
