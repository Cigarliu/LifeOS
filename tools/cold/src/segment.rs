//! Scratch namespace only. No production history, retention or migration API.
//! Each bounded segment is authenticated by DPAPI as a unit, including its
//! codec, screen, nominal timestamps and packet boundaries. Fail closed.
use crate::{Res, N};
use std::io::Write;
use std::path::Path;

fn pack(lane: usize, codec: u8, frames: &[Vec<u8>]) -> Res<Vec<u8>> {
    if frames.len() != N || lane > 1 || codec > 1 {
        return Err("bad segment".into());
    }
    let mut a = b"LC01".to_vec();
    a.extend([lane as u8, codec, N as u8]);
    for (i, f) in frames.iter().enumerate() {
        if f.is_empty() || f.len() > 16 << 20 {
            return Err("bad packet".into());
        }
        a.extend(((i * 2000) as u32).to_le_bytes());
        a.extend((f.len() as u32).to_le_bytes());
        a.extend(f);
    }
    Ok(a)
}
fn unpack(lane: usize, codec: u8, mut a: &[u8]) -> Res<Vec<Vec<u8>>> {
    if a.len() < 7 || &a[..4] != b"LC01" || a[4..7] != [lane as u8, codec, N as u8] {
        return Err("segment identity mismatch".into());
    }
    a = &a[7..];
    let mut out = vec![];
    for i in 0..N {
        if a.len() < 8 || a[..4] != ((i * 2000) as u32).to_le_bytes() {
            return Err("invalid time".into());
        }
        let n = u32::from_le_bytes(a[4..8].try_into().unwrap()) as usize;
        if n == 0 || n > 16 << 20 || a.len() - 8 < n {
            return Err("truncated packet".into());
        }
        out.push(a[8..8 + n].to_vec());
        a = &a[8 + n..];
    }
    if !a.is_empty() {
        return Err("trailing data".into());
    }
    Ok(out)
}
#[cfg(windows)]
fn protect(a: &[u8], seal: bool) -> Res<Vec<u8>> {
    extern "C" {
        fn protect_blob(seal: i32, p: *const u8, len: u32, dst: *mut *mut u8) -> i32;
        fn release_blob(p: *mut u8);
    }
    let mut p = std::ptr::null_mut();
    let n = unsafe {
        protect_blob(
            seal as i32,
            a.as_ptr(),
            a.len().try_into().map_err(|_| "size")?,
            &mut p,
        )
    };
    if n < 0 || p.is_null() {
        return Err("DPAPI 保护或完整性检查失败".into());
    }
    let data = unsafe { std::slice::from_raw_parts(p, n as usize) }.to_vec();
    unsafe { release_blob(p) }
    Ok(data)
}
fn persist(path: &Path, bytes: &[u8], check: impl FnOnce(&[u8]) -> Res<()>) -> Res<()> {
    let tmp = path.with_extension("part");
    let io = |e: std::io::Error| e.to_string();
    let mut f = std::fs::File::create_new(&tmp).map_err(io)?;
    f.write_all(bytes).map_err(io)?;
    f.sync_all().map_err(io)?;
    drop(f);
    check(&std::fs::read(&tmp).map_err(io)?)?;
    // A hard link commits without replacing any existing name. The lab
    // parent owns the temporary NTFS directory and removes it on exit.
    std::fs::hard_link(&tmp, path).map_err(io)?;
    std::fs::remove_file(tmp).map_err(io)
}
#[cfg(windows)]
pub fn save(path: &Path, lane: usize, codec: u8, v: &[Vec<u8>]) -> Res<usize> {
    let raw = pack(lane, codec, v)?;
    let sealed = protect(&raw, true)?;
    persist(path, &sealed, |buf| {
        if protect(buf, false)? == raw {
            Ok(())
        } else {
            Err("回读不一致".into())
        }
    })?;
    Ok(sealed.len())
}
#[cfg(windows)]
pub fn load(path: &Path, lane: usize, codec: u8) -> Res<Vec<Vec<u8>>> {
    let sealed = std::fs::read(path).map_err(|e| e.to_string())?;
    unpack(lane, codec, &protect(&sealed, false)?)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn segment_counts_and_times() {
        let frames = vec![vec![1, 2, 3]; N];
        let mut a = pack(1, 0, &frames).unwrap();
        assert_eq!(unpack(1, 0, &a).unwrap(), frames);
        for n in 0..a.len() {
            assert!(unpack(1, 0, &a[..n]).is_err())
        }
        assert!(unpack(1, 1, &a).is_err());
        assert!(unpack(0, 0, &a).is_err());
        a[7] ^= 1;
        assert!(unpack(1, 0, &a).is_err());
    }
    #[test]
    fn failure_cannot_replace_source() {
        let work = crate::Temp::new().unwrap();
        let p = work.0.join("source");
        std::fs::write(&p, b"original").unwrap();
        let next = work.0.join("candidate.data");
        assert!(persist(&next, b"broken", |_| Err("validation failed".into())).is_err());
        assert!(!next.exists());
        assert!(persist(&p, b"candidate", |_| Ok(())).is_err());
        assert_eq!(std::fs::read(p).unwrap(), b"original");
    }
    #[cfg(windows)]
    #[test]
    fn authenticated_roundtrip() {
        let work = crate::Temp::new().unwrap();
        let p = work.0.join("segment");
        let frames = vec![vec![7; 444]; N];
        save(&p, 1, 0, &frames).unwrap();
        assert_eq!(load(&p, 1, 0).unwrap(), frames);
        let mut a = std::fs::read(&p).unwrap();
        let i = a.len() - 5;
        a[i] ^= 31;
        std::fs::write(&p, a).unwrap();
        assert!(load(&p, 1, 0).is_err());
    }
}
