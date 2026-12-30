//! Process meters, thread scheduling and in-memory model loading.
pub(crate) fn process_ms() -> Option<u64> {
    #[cfg(windows)]
    {
        let ms = crate::native::cpu();
        (ms >= 0. && ms.is_finite()).then_some(ms as u64)
    }
    #[cfg(not(windows))]
    None
}

#[cfg(windows)]
pub fn thread_ms() -> Option<u64> {
    extern "system" {
        fn GetCurrentThread() -> *mut std::ffi::c_void;
        fn GetThreadTimes(
            thread: *mut std::ffi::c_void,
            start: *mut u64,
            end: *mut u64,
            kernel: *mut u64,
            user: *mut u64,
        ) -> i32;
    }
    let (mut a, mut b, mut k, mut u) = (0, 0, 0, 0);
    let ok = unsafe { GetThreadTimes(GetCurrentThread(), &mut a, &mut b, &mut k, &mut u) };
    (ok != 0).then_some((k + u) / 10_000)
}
#[cfg(not(windows))]
pub fn thread_ms() -> Option<u64> {
    None
}

pub(crate) fn prepare_indexer() {
    #[cfg(windows)]
    unsafe {
        extern "system" {
            fn SetThreadPriority(h: *mut std::ffi::c_void, priority: i32) -> i32;
            fn GetCurrentThread() -> *mut std::ffi::c_void;
        }
        // Only lower the indexer. Never change priority of the host/UI.
        SetThreadPriority(GetCurrentThread(), -1);
    }
}
#[cfg(all(windows, target_env = "msvc"))]
pub(crate) fn decompress(input: &[u8], len: usize) -> lifeos::Res<Vec<u8>> {
    #[link(name = "cabinet")]
    extern "system" {
        fn CreateDecompressor(algorithm: u32, allocator: usize, result: *mut usize) -> i32;
        fn Decompress(
            h: usize,
            src: *const u8,
            n: usize,
            dst: *mut u8,
            capacity: usize,
            written: *mut usize,
        ) -> i32;
        fn CloseDecompressor(h: usize) -> i32;
    }
    // One model at a time, once per recognition session. Preserve the
    // exact quantized bytes, using the inbox MSZIP decoder in memory.
    let (mut h, mut n) = (0, 0);
    let mut buf = vec![0u8; len];
    unsafe {
        if CreateDecompressor(2, 0, &mut h) == 0 {
            return Err("无法启动本地解压".into());
        }
        let ok = Decompress(
            h,
            input.as_ptr(),
            input.len(),
            buf.as_mut_ptr(),
            len,
            &mut n,
        );
        CloseDecompressor(h);
        if ok != 0 && n == len {
            return Ok(buf);
        }
    }
    Err("内置识别模型长度不符".into())
}
