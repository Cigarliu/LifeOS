//! Stateless boundaries shared by capture, playback and the Windows smoke tests.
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
pub fn crypt(src: &[u8], seal: bool) -> Res<Vec<u8>> {
    extern "C" {
        fn protect_blob(seal: i32, src: *const u8, n: u32, dst: *mut *mut u8) -> i32;
        fn release_blob(dst: *mut u8);
    }
    let mut ptr = std::ptr::null_mut();
    let n = unsafe {
        protect_blob(
            seal as _,
            src.as_ptr(),
            src.len().try_into().map_err(|_| "数据过大")?,
            &mut ptr,
        )
    };
    if n < 0 || ptr.is_null() {
        return Err("当前用户的 DPAPI 加解密失败".into());
    }
    let v = unsafe { std::slice::from_raw_parts(ptr, n as usize).to_vec() };
    unsafe { release_blob(ptr) };
    Ok(v)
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
