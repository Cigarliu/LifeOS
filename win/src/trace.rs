//! Process-local breadcrumbs for the isolated HEVC acceptance worker. Leave
//! the view mapped through MF and COM teardown. No dump, absolute addresses,
//! desktop data or module paths are stored.
#![cfg(feature = "acceptance")]
use std::{
    ffi::{c_char, c_void},
    ptr,
    sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, Ordering::SeqCst},
};
use windows::{
    core::w,
    Win32::{
        Foundation::*,
        Storage::FileSystem::*,
        System::{
            Diagnostics::Debug::*, LibraryLoader::GetModuleFileNameW, Memory::*, Threading::*,
        },
    },
};

const STAGE: usize = 128;
const SIZE: usize = 1792;
static VIEW: AtomicPtr<u8> = AtomicPtr::new(ptr::null_mut());
static FAULT: AtomicBool = AtomicBool::new(false);
static WORKER: AtomicU32 = AtomicU32::new(0);

// Write the first failure in place with no heap, formatting or locks.
#[repr(C)]
struct Text {
    out: *mut u8,
    left: usize,
}
impl Text {
    fn put(&mut self, ch: u8) {
        if self.left > 0 {
            unsafe {
                self.out.write_volatile(ch);
                self.out = self.out.add(1);
            }
            self.left -= 1;
        }
    }
    fn add(&mut self, s: &[u8]) {
        for &ch in s {
            self.put(ch);
        }
    }
    fn number(&mut self, mut n: usize, base: usize, width: usize) {
        let mut digits = [0u8; 20];
        let mut len = 0;
        loop {
            digits[len] = b"0123456789ABCDEF"[n % base];
            n /= base;
            len += 1;
            if n == 0 && len >= width {
                break;
            }
        }
        for &d in digits[..len].iter().rev() {
            self.put(d);
        }
    }
    fn printable(&mut self, c: u16) {
        self.put(if (32..127).contains(&c) {
            c as u8
        } else {
            b'_'
        });
    }
    unsafe fn module(&mut self, ip: *const c_void) {
        let mut page = MEMORY_BASIC_INFORMATION::default();
        if VirtualQuery(Some(ip), &mut page, size_of::<MEMORY_BASIC_INFORMATION>()) == 0
            || page.Type != MEM_IMAGE
            || page.AllocationBase.is_null()
        {
            self.add(b"unknown");
            return;
        }
        // Only the first terminal exception can use this static scratch area.
        static mut PATH: [u16; 32768] = [0; 32768];
        let path = &mut *ptr::addr_of_mut!(PATH);
        let n = GetModuleFileNameW(Some(HMODULE(page.AllocationBase)), path) as usize;
        if n == 0 || n >= path.len() {
            self.add(b"unknown");
        } else {
            let start = path[..n]
                .iter()
                .rposition(|&ch| matches!(ch, 47 | 92))
                .map_or(0, |i| i + 1);
            for &ch in path[start..n].iter().take(128) {
                self.printable(ch);
            }
        }
        self.add(b"+0x");
        self.number(
            (ip as usize).wrapping_sub(page.AllocationBase as usize),
            16,
            1,
        );
    }
}

// Keep raw BOOL results on the fault path. An error object could invoke COM.
#[link(name = "kernel32")]
extern "system" {
    #[cfg(target_arch = "x86_64")]
    #[link_name = "ReadProcessMemory"]
    fn read_memory(
        process: HANDLE,
        source: *const c_void,
        destination: *mut c_void,
        bytes: usize,
        read: *mut usize,
    ) -> i32;
    #[link_name = "FlushViewOfFile"]
    fn flush_view(base: *const c_void, size: usize) -> i32;
}

// Rust catch_unwind cannot catch a native access violation in RtlVirtualUnwind.
// Supply a Windows x64 SEH scope around just this best-effort walk. The single
// scope uses EXCEPTION_EXECUTE_HANDLER (1) and falls through to the epilogue.
#[cfg(target_arch = "x86_64")]
core::arch::global_asm!(
    r#"
    .text
    .globl lifeos_trace_walk_guarded
    .seh_proc lifeos_trace_walk_guarded
lifeos_trace_walk_guarded:
    sub rsp, 40
    .seh_stackalloc 40
    .seh_endprologue
.Ltrace_begin:
    call {walk}
    nop
.Ltrace_end:
.Ltrace_recover:
    add rsp, 40
    ret
    .seh_handler __C_specific_handler, @except
    .seh_handlerdata
    .long 1
    .rva .Ltrace_begin
    .rva .Ltrace_end
    .long 1
    .rva .Ltrace_recover
    .text
    .seh_endproc
    "#,
    walk=sym walk,
);
#[cfg(target_arch = "x86_64")]
extern "system" {
    fn lifeos_trace_walk_guarded(text: *mut Text, source: *const CONTEXT);
}
#[cfg(target_arch = "x86_64")]
unsafe extern "system-unwind" fn walk(text: *mut Text, source: *const CONTEXT) {
    if source.is_null() {
        return;
    }
    let line = &mut *text;
    let mut c = *source;
    for _ in 0..8 {
        if c.Rip == 0 || line.left <= 160 {
            break;
        }
        let old = c.Rsp;
        let (mut base, mut frame, mut data) = (0, 0, ptr::null_mut());
        let entry = RtlLookupFunctionEntry(c.Rip, &mut base, None);
        if !entry.is_null() {
            let _ = RtlVirtualUnwind(
                UNW_FLAG_NHANDLER,
                base,
                c.Rip,
                entry,
                &mut c,
                &mut data,
                &mut frame,
                None,
            );
        } else {
            let mut read = 0;
            if read_memory(
                GetCurrentProcess(),
                c.Rsp as _,
                ptr::addr_of_mut!(c.Rip).cast(),
                8,
                &mut read,
            ) == 0
                || read != 8
            {
                break;
            }
            c.Rsp = c.Rsp.wrapping_add(8);
        }
        if c.Rip == 0 || c.Rsp <= old || c.Rsp - old > 1 << 20 {
            break;
        }
        line.add(b" <- ");
        line.module(c.Rip as _);
    }
}

unsafe extern "system" fn terminal(e: *const EXCEPTION_POINTERS) -> i32 {
    let view = VIEW.load(SeqCst);
    if view.is_null() || e.is_null() || (*e).ExceptionRecord.is_null() || FAULT.swap(true, SeqCst) {
        return EXCEPTION_EXECUTE_HANDLER;
    }
    let r = &*(*e).ExceptionRecord;
    let mut line = Text {
        out: view.add(STAGE),
        left: SIZE - STAGE - 1,
    };
    line.add(b" | code=0x");
    line.number(r.ExceptionCode.0 as u32 as usize, 16, 8);
    if matches!(
        r.ExceptionCode,
        EXCEPTION_ACCESS_VIOLATION | EXCEPTION_IN_PAGE_ERROR
    ) {
        line.add(b" op=");
        let op = if r.NumberParameters == 0 {
            9
        } else {
            r.ExceptionInformation[0]
        };
        line.add(match op {
            0 => b"read",
            1 => b"write",
            8 => b"execute",
            _ => b"unknown",
        });
    }
    line.add(if GetCurrentThreadId() == WORKER.load(SeqCst) {
        b" thread=worker"
    } else {
        b" thread=async"
    });
    line.add(b" module=");
    line.module(r.ExceptionAddress);
    #[cfg(target_arch = "x86_64")]
    if r.ExceptionCode != EXCEPTION_STACK_OVERFLOW {
        lifeos_trace_walk_guarded(&mut line, (*e).ContextRecord);
    }
    flush_view(view.cast(), SIZE);
    EXCEPTION_EXECUTE_HANDLER
}

unsafe fn stage_text(stage: *const c_char, track: i32, frame: i32) -> [u8; STAGE] {
    let mut buffer = [b' '; STAGE];
    let mut line = Text {
        out: buffer.as_mut_ptr(),
        left: STAGE,
    };
    for i in 0..88 {
        let ch = *stage.add(i) as u8;
        if ch == 0 {
            break;
        }
        line.printable(ch as u16);
    }
    if track > 0 {
        line.add(b" track=");
        line.number(track as _, 10, 1);
    }
    if frame > 0 {
        line.add(b" frame=");
        line.number(frame as _, 10, 1);
    }
    buffer
}

#[no_mangle]
pub unsafe extern "C" fn trace_mark(stage: *const c_char, track: i32, frame: i32) {
    let view = VIEW.load(SeqCst);
    if view.is_null() || stage.is_null() || FAULT.load(SeqCst) {
        return;
    }
    let buffer = stage_text(stage, track, frame);
    ptr::copy_nonoverlapping(buffer.as_ptr(), view, STAGE);
}
#[no_mangle]
pub unsafe extern "C" fn trace_init() -> i32 {
    if !VIEW.load(SeqCst).is_null() {
        return 0;
    }
    SetErrorMode(
        THREAD_ERROR_MODE(GetErrorMode()) | SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX,
    );
    let Ok(file) = CreateFileW(
        w!("last-stage.txt"),
        GENERIC_READ.0 | GENERIC_WRITE.0,
        FILE_SHARE_READ,
        None,
        CREATE_NEW,
        FILE_ATTRIBUTE_NORMAL,
        None,
    ) else {
        return 0;
    };
    let mapping = CreateFileMappingW(file, None, PAGE_READWRITE, 0, SIZE as _, None);
    let _ = CloseHandle(file);
    let Ok(mapping) = mapping else { return 0 };
    let view = MapViewOfFile(mapping, FILE_MAP_WRITE, 0, 0, SIZE)
        .Value
        .cast::<u8>();
    let _ = CloseHandle(mapping);
    if view.is_null() {
        return 0;
    }
    ptr::write_bytes(view, 0, SIZE);
    WORKER.store(GetCurrentThreadId(), SeqCst);
    VIEW.store(view, SeqCst);
    trace_mark(c"worker".as_ptr(), 0, 0);
    let _ = SetUnhandledExceptionFilter(Some(terminal));
    1
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stage_is_printable_bounded_and_space_padded() {
        let buf = unsafe { stage_text(c"read\n".as_ptr(), 2, 62) };
        let expected = b"read_ track=2 frame=62";
        assert_eq!(&buf[..expected.len()], expected);
        assert!(buf[expected.len()..].iter().all(|&b| b == b' '));
        let long = [b'z'; 89];
        let buf = unsafe { stage_text(long.as_ptr().cast(), -1, 0) };
        assert_eq!(&buf[..88], &long[..88]);
        assert_eq!(buf[88], b' ');
    }
    #[test]
    fn fault_codes_use_eight_hex_digits() {
        let mut b = [0u8; 9];
        let mut line = Text {
            out: b.as_mut_ptr(),
            left: 8,
        };
        line.number(0xabc, 16, 8);
        line.put(1);
        assert_eq!(&b, b"00000ABC\0");
    }
}
