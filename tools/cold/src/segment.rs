//! Scratch namespace only. No production history, retention or migration API.
//! Each bounded segment is authenticated by DPAPI as a unit, including its
//! codec, screen, nominal timestamps and packet boundaries. Fail closed.
use crate::{Res, N};
use std::io::Write;
use std::path::Path;

#[cfg(windows)]
use crate::native::mark;
#[cfg(not(windows))]
fn mark(_: &'static std::ffi::CStr, _: usize) {}

const MAX_PACKET: usize = 16 << 20;
const HEADERS: usize = 7 + N * 8;
const MAX_RAW: usize = HEADERS + MAX_PACKET * N;
// Bound all reads before allocating memory, allowing ample DPAPI overhead.
const MAX_SEALED: usize = MAX_RAW + (1 << 20);

fn pack(lane: usize, codec: u8, frames: &[Vec<u8>]) -> Res<Vec<u8>> {
    if frames.len() != N || lane > 1 || codec > 1 {
        return Err("bad segment".into());
    }
    let mut len = HEADERS;
    for f in frames {
        if !(1..=MAX_PACKET).contains(&f.len()) {
            return Err("bad packet".into());
        }
        len = len.checked_add(f.len()).ok_or("segment length overflow")?;
    }
    mark(c"segment.pack.alloc", 0);
    let mut a = Vec::new();
    a.try_reserve_exact(len)
        .map_err(|_| "cannot allocate segment")?;
    mark(c"segment.pack.copy", 0);
    a.extend_from_slice(b"LC01");
    a.extend([lane as u8, codec, N as u8]);
    for (i, f) in frames.iter().enumerate() {
        a.extend(((i * 2000) as u32).to_le_bytes());
        a.extend((f.len() as u32).to_le_bytes());
        a.extend_from_slice(f);
    }
    Ok(a)
}
fn unpack(lane: usize, codec: u8, mut a: &[u8]) -> Res<Vec<Vec<u8>>> {
    if lane > 1
        || codec > 1
        || !(HEADERS..=MAX_RAW).contains(&a.len())
        || &a[..4] != b"LC01"
        || a[4..7] != [lane as u8, codec, N as u8]
    {
        return Err("segment identity mismatch".into());
    }
    a = &a[7..];
    let mut out = Vec::with_capacity(N);
    for i in 0..N {
        if a.len() < 8 || a[..4] != ((i * 2000) as u32).to_le_bytes() {
            return Err("invalid time".into());
        }
        let n = u32::from_le_bytes(a[4..8].try_into().unwrap()) as usize;
        if n == 0 || n > MAX_PACKET || a.len() - 8 < n {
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
enum Operation {
    Seal,
    Verify,
    Reopen,
}

#[cfg(windows)]
fn protect(a: &[u8], op: Operation) -> Res<Vec<u8>> {
    extern "C" {
        fn protect_blob(seal: i32, p: *const u8, len: u32, dst: *mut *mut u8) -> i32;
        fn release_blob(p: *mut u8);
    }
    let seal = matches!(op, Operation::Seal);
    let (input_limit, output_limit) = if seal {
        (MAX_RAW, MAX_SEALED)
    } else {
        (MAX_SEALED, MAX_RAW)
    };
    if !(1..=input_limit).contains(&a.len()) {
        return Err("invalid DPAPI input length".into());
    }
    let (call, copy, release) = match op {
        Operation::Seal => (
            c"segment.seal.dpapi",
            c"segment.seal.copy",
            c"segment.seal.free",
        ),
        Operation::Verify => (
            c"segment.verify.dpapi",
            c"segment.verify.copy",
            c"segment.verify.free",
        ),
        Operation::Reopen => (
            c"segment.reopen.dpapi",
            c"segment.reopen.copy",
            c"segment.reopen.free",
        ),
    };
    let mut p = std::ptr::null_mut();
    mark(call, 0);
    let n = unsafe { protect_blob(seal as i32, a.as_ptr(), a.len() as u32, &mut p) };
    if p.is_null() {
        return Err("DPAPI 保护或完整性检查失败".into());
    }
    mark(copy, 0);
    let mut data = Vec::new();
    let valid = n > 0 && n as usize <= output_limit && data.try_reserve_exact(n as usize).is_ok();
    if valid {
        // DPAPI owns p until LocalFree. Never give it to Rust's allocator.
        data.extend_from_slice(unsafe { std::slice::from_raw_parts(p, n as usize) });
    }
    mark(release, 0);
    unsafe { release_blob(p) }
    if !valid {
        return Err("invalid DPAPI output length or allocation failed".into());
    }
    Ok(data)
}

fn read_bounded(path: &Path, limit: usize) -> Res<Vec<u8>> {
    use std::io::Read;
    let mut f = std::fs::File::open(path).map_err(crate::io)?;
    let len = f.metadata().map_err(crate::io)?.len();
    if !(1..=limit as u64).contains(&len) {
        return Err("invalid stored length".into());
    }
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(len as usize)
        .map_err(|_| "cannot allocate stored segment")?;
    bytes.resize(len as usize, 0);
    f.read_exact(&mut bytes).map_err(crate::io)?;
    if f.read(&mut [0]).map_err(crate::io)? != 0 {
        return Err("stored length changed".into());
    }
    Ok(bytes)
}

fn persist(path: &Path, bytes: &[u8], check: impl FnOnce(&[u8]) -> Res<()>) -> Res<()> {
    mark(c"segment.persist.create", 0);
    let tmp = path.with_extension("part");
    let mut f = std::fs::File::create_new(&tmp).map_err(crate::io)?;
    mark(c"segment.persist.write", 0);
    f.write_all(bytes).map_err(crate::io)?;
    mark(c"segment.persist.sync", 0);
    f.sync_all().map_err(crate::io)?;
    mark(c"segment.persist.close", 0);
    drop(f);
    mark(c"segment.verify.read", 0);
    let saved = read_bounded(&tmp, bytes.len().min(MAX_SEALED))?;
    if saved != bytes {
        return Err("stored bytes differ".into());
    }
    let verified = check(&saved);
    mark(c"segment.verify.drop-sealed", 0);
    drop(saved);
    verified?;
    // A hard link commits without replacing any existing name. The lab
    // parent owns the temporary NTFS directory and removes it on exit.
    mark(c"segment.persist.publish", 0);
    std::fs::hard_link(&tmp, path).map_err(crate::io)?;
    mark(c"segment.persist.unlink", 0);
    std::fs::remove_file(tmp).map_err(crate::io)
}
#[cfg(windows)]
pub fn save(path: &Path, lane: usize, codec: u8, v: &[Vec<u8>]) -> Res<usize> {
    mark(c"segment.pack.validate", 0);
    let raw = pack(lane, codec, v)?;
    let sealed = protect(&raw, Operation::Seal)?;
    let result = persist(path, &sealed, |buf| {
        let decoded = protect(buf, Operation::Verify)?;
        mark(c"segment.verify.compare", 0);
        let equal = decoded == raw;
        mark(c"segment.verify.drop-raw", 0);
        drop(decoded);
        if equal {
            Ok(())
        } else {
            Err("回读不一致".into())
        }
    });
    let len = sealed.len();
    mark(c"segment.save.drop-sealed", 0);
    drop(sealed);
    mark(c"segment.save.drop-raw", 0);
    drop(raw);
    result.map(|_| len)
}
#[cfg(windows)]
pub fn load(path: &Path, lane: usize, codec: u8) -> Res<Vec<Vec<u8>>> {
    mark(c"segment.reopen.read", 0);
    let sealed = read_bounded(path, MAX_SEALED)?;
    let raw = protect(&sealed, Operation::Reopen)?;
    mark(c"segment.reopen.drop-sealed", 0);
    drop(sealed);
    mark(c"segment.reopen.unpack", 0);
    let frames = unpack(lane, codec, &raw);
    mark(c"segment.reopen.drop-raw", 0);
    drop(raw);
    frames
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
    fn malformed_packets_rejected() {
        let mut frames = vec![vec![4]; N];
        let mut a = pack(0, 0, &frames).unwrap();
        assert_eq!(a.len(), HEADERS + N);
        assert!(unpack(256, 0, &a).is_err());
        a.push(0);
        assert!(unpack(0, 0, &a).is_err());
        a.pop();
        for n in [0u32, (MAX_PACKET + 1) as u32, u32::MAX] {
            a[11..15].copy_from_slice(&n.to_le_bytes());
            assert!(unpack(0, 0, &a).is_err());
        }
        frames[N - 1].clear();
        assert!(pack(0, 0, &frames).is_err());
        assert!(pack(0, 0, &frames[..N - 1]).is_err());
    }
    #[test]
    fn failure_cannot_replace_source() {
        let work = crate::Temp::new().unwrap();
        let p = work.0.join("source");
        std::fs::write(&p, b"original").unwrap();
        assert!(read_bounded(&p, 7).is_err());
        assert_eq!(read_bounded(&p, 8).unwrap(), b"original");
        let next = work.0.join("candidate.data");
        assert!(persist(&next, b"broken", |_| Err("validation failed".into())).is_err());
        assert!(!next.exists());
        assert!(persist(&p, b"candidate", |_| Ok(())).is_err());
        assert_eq!(std::fs::read(p).unwrap(), b"original");
    }
    #[cfg(windows)]
    #[test]
    fn r2_hevc_payload_roundtrips() {
        let work = crate::Temp::new().unwrap();
        // Reproduce both measured Q82 payload lengths, not user pixels.
        for cycle in 0..3 {
            for (lane, bytes) in [459_639, 2_826_878].into_iter().enumerate() {
                let frames = (0..N)
                    .map(|i| {
                        let len = bytes / N + usize::from(i < bytes % N);
                        (0..len)
                            .map(|j| (j + 17 * i + cycle) as u8)
                            .collect::<Vec<u8>>()
                    })
                    .collect::<Vec<_>>();
                let path = work.0.join(format!("{cycle}-{lane}.seg"));
                let written = save(&path, lane, 0, &frames).unwrap();
                assert!(written > bytes + HEADERS);
                assert_eq!(std::fs::metadata(&path).unwrap().len(), written as u64);
                assert!(!path.with_extension("part").exists());
                assert!(load(&path, lane, 0).unwrap() == frames);
            }
        }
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
