//! Stateless boundaries shared by capture, playback and the Windows smoke tests.
#[cfg(windows)]
extern crate lifeos_win;

pub type Res<T> = Result<T, String>;
pub fn is_idr(data: &[u8], hevc: bool) -> bool {
    data.windows(4).any(|n| {
        n[..3] == [0, 0, 1]
            && if hevc {
                matches!((n[3] >> 1) & 63, 19 | 20)
            } else {
                n[3] & 31 == 5
            }
    })
}

#[cfg(windows)]
pub struct LocalBlob {
    data: *mut u8,
    len: usize,
}
#[cfg(windows)]
impl std::ops::Deref for LocalBlob {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        // SAFETY: DPAPI returned this many bytes owned by this guard.
        // The pointer is never exposed mutably and LocalFree runs in Drop.
        unsafe { std::slice::from_raw_parts(self.data, self.len) }
    }
}
#[cfg(windows)]
impl Drop for LocalBlob {
    fn drop(&mut self) {
        extern "C" {
            fn release_blob(dst: *mut u8);
        }
        if !self.data.is_null() {
            unsafe { release_blob(self.data) };
            #[cfg(test)]
            RELEASES.with(|n| n.set(n.get() + 1));
        }
    }
}
#[cfg(all(windows, test))]
thread_local! {
    static RELEASES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
#[cfg(windows)]
fn local_blob(src: &[u8], seal: bool) -> Res<LocalBlob> {
    extern "C" {
        fn protect_blob(seal: i32, src: *const u8, n: u32, dst: *mut *mut u8) -> i32;
    }
    let mut blob = LocalBlob {
        data: std::ptr::null_mut(),
        len: 0,
    };
    let n = unsafe {
        protect_blob(
            seal as _,
            src.as_ptr(),
            src.len().try_into().map_err(|_| "数据过大")?,
            &mut blob.data,
        )
    };
    if n < 0 || blob.data.is_null() {
        return Err("当前用户的 DPAPI 加解密失败".into());
    }
    blob.len = n as usize;
    Ok(blob)
}
/// Each backend owns the allocation returned by its OS. An unavailable
/// user key is a hard failure, never an implicit switch to plaintext.
pub trait UserVault {
    type Blob: std::ops::Deref<Target = [u8]>;
    fn seal(data: &[u8]) -> Res<Self::Blob>;
    fn unseal(data: &[u8]) -> Res<Self::Blob>;
}
#[cfg(windows)]
pub struct WindowsVault;
#[cfg(windows)]
impl UserVault for WindowsVault {
    type Blob = LocalBlob;
    fn seal(data: &[u8]) -> Res<Self::Blob> {
        local_blob(data, true)
    }
    fn unseal(data: &[u8]) -> Res<Self::Blob> {
        local_blob(data, false)
    }
}
// The synchronous archive write can borrow the sealed packet directly.
// Decrypted playback packets retain their normal Vec ownership.
#[cfg(windows)]
pub fn encrypted_packet(src: &[u8]) -> Res<impl std::ops::Deref<Target = [u8]>> {
    WindowsVault::seal(src)
}
#[cfg(windows)]
pub fn crypt(src: &[u8], seal: bool) -> Res<Vec<u8>> {
    Ok(if seal {
        WindowsVault::seal(src)
    } else {
        WindowsVault::unseal(src)
    }?
    .to_vec())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn idr_is_not_a_parameter_set_or_predicted_frame() {
        assert!(is_idr(&[0, 0, 0, 1, 38, 0], true));
        assert!(is_idr(&[0, 0, 1, 40, 0], true));
        assert!(is_idr(&[0, 0, 0, 1, 103, 0, 0, 1, 101], false));
        assert!(!is_idr(&[0, 0, 1, 66, 0, 0, 1, 2], true));
        assert!(!is_idr(&[0, 0, 0, 1, 65], false));
    }
    #[cfg(windows)]
    #[test]
    fn dpapi_roundtrip_and_tamper() {
        let mut blob = crypt(b"lifeos-private", true).unwrap();
        assert_eq!(crypt(&blob, false).unwrap(), b"lifeos-private");
        *blob.last_mut().unwrap() ^= 1;
        assert!(crypt(&blob, false).is_err());
    }
    #[cfg(windows)]
    #[test]
    fn dpapi_packet_guard_releases_on_success_and_error() {
        fn store(fail: bool) -> Res<()> {
            let blob = encrypted_packet(b"sample")?;
            if fail {
                return Err("simulated write failure".into());
            }
            assert_eq!(crypt(&blob, false)?, b"sample");
            Ok(())
        }
        let initial = RELEASES.with(|n| n.get());
        store(false).unwrap();
        assert_eq!(RELEASES.with(|n| n.get()), initial + 2);
        assert!(store(true).is_err());
        assert_eq!(RELEASES.with(|n| n.get()), initial + 3);
    }
}
#[cfg(all(test, windows))]
#[test]
fn native_tray_uses_dpi_and_restores_gdi_state() {
    extern "C" {
        fn test_tray_render() -> i32;
    }
    assert_eq!(unsafe { test_tray_render() }, 0);
}

#[cfg(all(test, windows))]
#[test]
fn hotkey_burst_stale_messages_conflict_rollback_and_restart() {
    extern "C" {
        fn test_shortcuts() -> i32;
    }
    assert_eq!(unsafe { test_shortcuts() }, 0);
}

// The library test target links the same C++ archive as the executable.
// Supply its Rust message ownership functions when testing that archive.
#[cfg(all(windows, test))]
mod view;
