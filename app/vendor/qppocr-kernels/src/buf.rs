//! LifeOS modification of qppocr-kernels 0.5.0. The worker reuses bounded
//! scratch inside a scan. Large tensors own separate, releasable mappings
//! so that a small long-lived allocation cannot pin an entire heap segment.
//! See LIFEOS.md. The kernel contract for resize_uninit is unchanged.
#![allow(clippy::undocumented_unsafe_blocks)]

use std::{ptr::NonNull, sync::Mutex};

const PAGES: usize = 128 << 10;
const MAX_FREE: usize = 12 << 20;
const MAX_CLASS: usize = MAX_FREE.next_power_of_two().ilog2() as usize;

fn capacity(need: usize) -> usize {
    if need <= PAGES / 2 {
        return need.next_power_of_two();
    }
    // A wide detection layer can be just over a power of two. Avoid
    // committing almost twice its size. Round independent of page size.
    need.checked_next_multiple_of(16 << 10)
        .filter(|&n| n <= isize::MAX as usize)
        .expect("tensor too large")
}

fn class_of(bytes: usize) -> usize {
    usize::BITS as usize - (bytes - 1).leading_zeros() as usize
}

#[derive(Debug)]
struct Block {
    ptr: NonNull<f32>,
    bytes: usize,
}
// SAFETY: unique ownership moves between a single buffer and the pool.
// No pool entry aliases a live tensor and there is no thread-affine release.
unsafe impl Send for Block {}

impl Default for Block {
    fn default() -> Self {
        Self {
            ptr: NonNull::dangling(),
            bytes: 0,
        }
    }
}

thread_local! {
    static RECYCLE_LIMIT: std::cell::Cell<usize> = const { std::cell::Cell::new(MAX_FREE) };
}

/// Limit *newly retired*, page-backed scratch on the current thread only.
/// No other worker's free blocks are evicted. Nested runs and unwinding
/// restore the caller's limit. Live buffers are never inspected or changed.
pub fn with_large_block_limit<T>(limit: usize, run: impl FnOnce() -> T) -> T {
    struct Restore(usize);
    impl Drop for Restore {
        fn drop(&mut self) {
            RECYCLE_LIMIT.set(self.0);
        }
    }
    let _restore = Restore(RECYCLE_LIMIT.replace(limit.min(RECYCLE_LIMIT.get())));
    run()
}

impl Block {
    fn acquire(need: usize) -> Self {
        let bytes = capacity(need);
        if bytes <= MAX_FREE {
            let mut pool = PoolInner::get().lock().unwrap();
            let bin = &mut pool.free[class_of(bytes)];
            // Bins above 64 KiB can contain multiple sizes. Always match
            // the actual capacity, never just the bin index.
            if let Some(index) = bin.iter().rposition(|b| b.bytes == bytes) {
                let hit = bin.swap_remove(index);
                pool.held_bytes -= hit.bytes;
                return hit;
            }
        }
        // SAFETY: nonzero, f32-aligned size, bounded by isize::MAX.
        // Allocation and release must use the same capacity threshold.
        let raw = unsafe { allocate(bytes) };
        Self {
            ptr: NonNull::new(raw).expect("tensor allocation failed"),
            bytes,
        }
    }

    fn recycle(self) {
        if self.bytes == 0
            || self.bytes > MAX_FREE
            || (self.bytes >= PAGES && self.bytes > RECYCLE_LIMIT.get())
        {
            return;
        }
        let k = class_of(self.bytes);
        let count = if self.bytes < 64 << 10 { 16 } else { 8 };
        let mut pool = PoolInner::get().lock().unwrap();
        if pool.free[k].len() < count && pool.held_bytes + self.bytes <= MAX_FREE {
            pool.held_bytes += self.bytes;
            pool.free[k].push(self);
        }
        // Any block refused here drops after releasing the pool mutex.
    }
}

// SAFETY: caller supplies a nonzero size valid for an f32 slice. Fresh
// blocks are initialized. A failed mapping never falls back to another
// allocator, so the recorded capacity uniquely determines the backend.
unsafe fn allocate(bytes: usize) -> *mut f32 {
    #[cfg(windows)]
    if bytes >= PAGES {
        use windows_sys::Win32::System::Memory::*;
        return unsafe {
            VirtualAlloc(
                std::ptr::null(),
                bytes,
                MEM_RESERVE | MEM_COMMIT,
                PAGE_READWRITE,
            )
        }
        .cast();
    }
    #[cfg(unix)]
    if bytes >= PAGES {
        let p = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                bytes,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                -1,
                0,
            )
        };
        return if p == libc::MAP_FAILED {
            std::ptr::null_mut()
        } else {
            p.cast()
        };
    }
    let layout = std::alloc::Layout::from_size_align(bytes, 16).unwrap();
    unsafe { std::alloc::alloc_zeroed(layout) }.cast()
}

impl Drop for Block {
    fn drop(&mut self) {
        if self.bytes == 0 {
            return;
        }
        let p = self.ptr.as_ptr();
        // SAFETY: this is the unique original allocation and its exact
        // capacity. Only the base address can be released.
        #[cfg(windows)]
        if self.bytes >= PAGES {
            use windows_sys::Win32::System::Memory::*;
            let ok = unsafe { VirtualFree(p.cast(), 0, MEM_RELEASE) };
            debug_assert_ne!(ok, 0);
            return;
        }
        #[cfg(unix)]
        if self.bytes >= PAGES {
            let rc = unsafe { libc::munmap(p.cast(), self.bytes) };
            debug_assert_eq!(rc, 0);
            return;
        }
        let layout = std::alloc::Layout::from_size_align(self.bytes, 16).unwrap();
        unsafe { std::alloc::dealloc(p.cast(), layout) }
    }
}

#[derive(Default)]
struct PoolInner {
    free: [Vec<Block>; MAX_CLASS + 1],
    held_bytes: usize,
}
impl PoolInner {
    fn get() -> &'static Mutex<Self> {
        static POOL: std::sync::OnceLock<Mutex<PoolInner>> = std::sync::OnceLock::new();
        POOL.get_or_init(|| Mutex::new(Self::default()))
    }
}

/// Releases only unused blocks. Returns the free bytes before and after
/// eviction. Dropping mappings is intentionally outside the pool lock.
pub fn trim_free(limit: usize) -> (usize, usize) {
    let mut retired = Vec::new();
    let mut pool = PoolInner::get().lock().unwrap();
    let before = pool.held_bytes;
    for k in (0..=MAX_CLASS).rev() {
        while pool.held_bytes > limit {
            let Some(block) = pool.free[k].pop() else {
                break;
            };
            pool.held_bytes -= block.bytes;
            retired.push(block);
        }
    }
    let after = pool.held_bytes;
    drop(pool);
    (before, after)
}

#[derive(Debug)]
pub struct F32Buf {
    block: Block,
    len: usize,
}

// SAFETY: shared access exposes only immutable f32 data. The block stays
// owned until the last borrow ends and mutation requires &mut self.
unsafe impl Sync for F32Buf {}

impl F32Buf {
    pub fn new() -> Self {
        F32Buf {
            block: Block::default(),
            len: 0,
        }
    }

    /// n 个清零元素。
    pub fn with_zeroed(n: usize) -> Self {
        let mut b = Self::new();
        b.resize_zeroed(n);
        b
    }

    /// n 个**未初始化**元素。
    ///
    /// # Safety
    ///
    /// 调用方合约：任何读（Deref 到的切片）之前必须写满全部元素；否则读到池里
    /// 上一任的陈旧位模式。 `resize_uninit` 同款合约。
    pub unsafe fn with_uninit(n: usize) -> Self {
        let mut b = Self::new();
        unsafe { b.resize_uninit(n) };
        b
    }

    /// [`Self::with_uninit`] 的安全门：给 `forbid(unsafe_code)` 的调用方
    /// （qppocr-core 的 Concat 零拷贝别名执行器）开共享缓冲。
    ///
    /// 合约与 [`Self::with_uninit`] 完全相同——**读之前写满**：别名生产者
    /// 内核全量写出自己的槽位，Concat 装配把剩余槽位按平面拷入，之后这块
    /// 缓冲才以 `F32Buf` 身份进 arena 被读。除别名执行器外不要用这个
    /// 构造器（常规代码用 [`Self::with_zeroed`]）。
    pub fn with_uninit_for_concat_alias(n: usize) -> Self {
        // SAFETY: 见上——唯一调用方（别名执行器）在进 arena 前写满每个槽位。
        unsafe { Self::with_uninit(n) }
    }

    /// 从 Vec 拷贝。
    ///
    /// 复制到由本池拥有的独立块，保证容量与回收方式一致。
    pub fn from_vec(v: &[f32]) -> Self {
        let mut b = Self::with_zeroed(v.len());
        b.as_mut_slice().copy_from_slice(v);
        b
    }

    /// 长度。
    pub fn len(&self) -> usize {
        self.len
    }
    /// 是否为空。
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    /// 拷贝成 Vec（测试与序列化）。
    pub fn to_vec(&self) -> Vec<f32> {
        self.as_slice().to_vec()
    }
    /// 切片视图。
    pub fn as_slice(&self) -> &[f32] {
        // SAFETY: len 只有 with_zeroed/resize_zeroed（清零）或调用方写满
        // uninit 后才被外界读到；指向的块在 drop 前有效。
        unsafe { std::slice::from_raw_parts(self.block.ptr.as_ptr(), self.len) }
    }
    /// 可变切片视图。
    pub fn as_mut_slice(&mut self) -> &mut [f32] {
        // SAFETY: 同上；&mut 保证独占。
        unsafe { std::slice::from_raw_parts_mut(self.block.ptr.as_ptr(), self.len) }
    }

    /// 扩到 n：新元素清零（与 `Vec::resize(n, 0.)` 等价）。
    pub fn resize_zeroed(&mut self, n: usize) {
        let old = self.len;
        self.reserve(n);
        self.len = n;
        if n > old {
            // SAFETY: [old, n) 刚保留、尚未暴露。
            unsafe { std::ptr::write_bytes(self.block.ptr.as_ptr().add(old), 0, n - old) };
        }
    }

    /// 扩到 n：**不碰新元素**。
    ///
    /// # Safety
    ///
    /// 调用方合约：读之前写满（同 [`Self::with_uninit`]）。
    pub unsafe fn resize_uninit(&mut self, n: usize) {
        self.reserve(n);
        self.len = n;
    }

    /// 保证容量 ≥ n×4 字节（池块重分配：新块 + memcpy 旧内容 + 归还旧块）。
    fn reserve(&mut self, n: usize) {
        let need = n
            .checked_mul(std::mem::size_of::<f32>())
            .expect("tensor too large");
        if need <= self.block.bytes {
            return;
        }
        let next = Block::acquire(need);
        if self.len != 0 {
            // SAFETY: both allocations are live and disjoint, and the
            // destination is larger than the previous capacity.
            unsafe {
                std::ptr::copy_nonoverlapping(self.block.ptr.as_ptr(), next.ptr.as_ptr(), self.len);
            }
        }
        // Even a zero-length buffer may still own storage.
        std::mem::replace(&mut self.block, next).recycle();
    }
}

impl Default for F32Buf {
    fn default() -> Self {
        Self::new()
    }
}

impl std::ops::Deref for F32Buf {
    type Target = [f32];
    fn deref(&self) -> &[f32] {
        self.as_slice()
    }
}
impl std::ops::DerefMut for F32Buf {
    fn deref_mut(&mut self) -> &mut [f32] {
        self.as_mut_slice()
    }
}

impl Clone for F32Buf {
    fn clone(&self) -> Self {
        let mut b = F32Buf::with_zeroed(self.len);
        b.as_mut_slice().copy_from_slice(self.as_slice());
        b
    }
}

impl PartialEq for F32Buf {
    fn eq(&self, other: &Self) -> bool {
        self.as_slice() == other.as_slice()
    }
}
impl Eq for F32Buf {}

impl Drop for F32Buf {
    fn drop(&mut self) {
        std::mem::take(&mut self.block).recycle();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scoped_limit_restores_on_unwind_and_is_thread_local() {
        let live = F32Buf::from_vec(&[1., -1.]);
        with_large_block_limit(PAGES, || {
            assert_eq!(RECYCLE_LIMIT.get(), PAGES);
            with_large_block_limit(MAX_FREE, || assert_eq!(RECYCLE_LIMIT.get(), PAGES));
            assert_eq!(
                std::thread::spawn(|| RECYCLE_LIMIT.get()).join().unwrap(),
                MAX_FREE
            );
            let panic = std::panic::catch_unwind(|| with_large_block_limit(0, || panic!("cancel")));
            assert!(panic.is_err());
            assert_eq!(RECYCLE_LIMIT.get(), PAGES);
        });
        assert_eq!(RECYCLE_LIMIT.get(), MAX_FREE);
        assert_eq!(live.as_slice(), &[1., -1.]);
    }

    #[test]
    fn buf_basic() {
        let mut b = F32Buf::with_zeroed(100);
        assert_eq!(b.len(), 100);
        assert!(b.iter().all(|&v| v == 0.0));
        b[5] = 3.5;
        assert_eq!(b[5], 3.5);
        b.resize_zeroed(200);
        assert_eq!(b.len(), 200);
        assert_eq!(b[5], 3.5); // 扩容保留旧内容
                               // 池回收：drop 后再分配同尺寸应命中桶（行为验证——不崩溃即可）
        {
            let _ = F32Buf::with_zeroed(200);
        }
        let c = b.clone();
        assert_eq!(c, b);
    }

    #[test]
    fn rounded_capacity_and_mapping_boundary() {
        for bytes in [
            65536,
            65540,
            PAGES - (16 << 10),
            PAGES - (16 << 10) + 4,
            PAGES - 4,
            PAGES,
            PAGES + 4,
            (1 << 20) + 4,
            MAX_FREE + 4,
        ] {
            let mut b = F32Buf::with_zeroed(bytes / 4);
            assert!(b.block.bytes >= bytes);
            assert!(b.block.bytes - bytes < (16 << 10));
            b[0] = 17.;
            *b.last_mut().unwrap() = 19.;
            let mut b = std::thread::spawn(move || {
                trim_free(0);
                assert_eq!(b[0], 17.);
                assert_eq!(*b.last().unwrap(), 19.);
                b
            })
            .join()
            .unwrap();
            b.resize_zeroed(0);
            b.resize_zeroed(bytes / 4 + 65536);
            assert!(b.iter().all(|&x| x == 0.));
        }
    }

    #[test]
    fn buffers_within_one_bin_never_trade_capacity() {
        let mut small = F32Buf::with_zeroed(65536 + 1);
        small.fill(1.);
        drop(small);
        let mut large = F32Buf::with_zeroed(125000);
        assert!(large.block.bytes >= 500000);
        assert!(large.iter().all(|&v| v == 0.));
        large[42] = 3.;
        let ptr = large.block.ptr;
        large.resize_zeroed(125001);
        assert_eq!(ptr, large.block.ptr);
        assert_eq!(large[42], 3.);
        assert_eq!(large[125000], 0.);
        trim_free(0);
        assert_eq!(large[42], 3.);
    }

    #[test]
    fn growth_overflow_preserves_original() {
        let mut b = F32Buf::from_vec(&[1., 2.]);
        for n in [usize::MAX / 4 + 1, isize::MAX as usize / 4 + 1] {
            let result =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| b.resize_zeroed(n)));
            assert!(result.is_err());
            assert_eq!(b.as_slice(), &[1., 2.]);
        }
    }

    #[test]
    fn buf_growth_patterns() {
        // 反复增长（模拟 tile 的 cols 复用）
        let mut b = F32Buf::new();
        for round in 0..10 {
            let n = 1000 * (round + 1);
            b.resize_zeroed(n);
            b[n - 1] = round as f32;
            assert_eq!(b[n - 1], round as f32);
        }
        // 清零语义
        b.resize_zeroed(10);
        assert_eq!(b.len(), 10);
    }
}
