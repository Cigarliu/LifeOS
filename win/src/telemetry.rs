//! GPU counters are opt-in and isolated per overlay. Closing the overlay
//! disconnects the worker without waiting on a potentially blocked provider.
use std::{
    cell::RefCell,
    sync::{mpsc, Arc, Mutex},
    thread,
    time::Duration,
};
use windows::{
    core::{w, Owned},
    Win32::{
        Foundation::*,
        System::{Performance::*, Threading::GetCurrentProcessId},
    },
};

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Sample {
    pub dedicated: f64,
    pub shared: f64,
    pub decode: f64,
    pub processing: f64,
    pub copy: f64,
    pub gpu3d: f64,
    pub status: u32,
}
impl Default for Sample {
    fn default() -> Self {
        Self {
            dedicated: -1.,
            shared: -1.,
            decode: -1.,
            processing: -1.,
            copy: -1.,
            gpu3d: -1.,
            status: 0,
        }
    }
}
const _: () = assert!(size_of::<Sample>() == 56);
impl Sample {
    fn update(&mut self, kind: usize, name: &[u16], value: f64) -> bool {
        if !value.is_finite() || value < 0. {
            return false;
        }
        if kind < 2 {
            let total = if kind == 0 {
                &mut self.dedicated
            } else {
                &mut self.shared
            };
            *total = total.max(0.) + value / 1048576.;
        } else {
            // Engine utilization is the peak per engine type, never the sum.
            let has = |suffix: &[u8]| {
                name.windows(suffix.len())
                    .any(|s| s.iter().copied().eq(suffix.iter().copied().map(u16::from)))
            };
            let peak = if has(b"engtype_VideoDecode") {
                &mut self.decode
            } else if has(b"engtype_VideoProcessing") {
                &mut self.processing
            } else if has(b"engtype_Copy") {
                &mut self.copy
            } else if has(b"engtype_3D") {
                &mut self.gpu3d
            } else {
                return false;
            };
            *peak = peak.max(value);
        }
        true
    }
}
struct Query {
    query: Owned<PDH_HQUERY>,
    counters: [PDH_HCOUNTER; 3],
    error: u32,
    prefix: Vec<u16>,
    buffer: Vec<u64>,
}
impl Query {
    unsafe fn new() -> Self {
        let mut q = Self {
            query: Default::default(),
            counters: Default::default(),
            error: 0,
            prefix: format!("pid_{}_", GetCurrentProcessId())
                .encode_utf16()
                .collect(),
            buffer: Vec::new(),
        };
        q.error = PdhOpenQueryW(None, 0, &mut *q.query);
        if q.error == 0 {
            for (c, path) in q.counters.iter_mut().zip([
                w!(r"\GPU Process Memory(*)\Dedicated Usage"),
                w!(r"\GPU Process Memory(*)\Shared Usage"),
                w!(r"\GPU Engine(*)\Utilization Percentage"),
            ]) {
                let error = PdhAddEnglishCounterW(*q.query, path, 0, c);
                if error != 0 {
                    *c = Default::default();
                    if q.error == 0 {
                        q.error = error;
                    }
                }
            }
        }
        q
    }
    unsafe fn read(&mut self, kind: usize, s: &mut Sample) -> u32 {
        let counter = self.counters[kind];
        if counter.is_invalid() {
            return self.error;
        }
        let (mut size, mut n) = (0, 0);
        let mut status =
            PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut size, &mut n, None);
        if status != PDH_MORE_DATA {
            return if status == 0 { PDH_NO_DATA } else { status };
        }
        // Other clients can appear between sizing and reading the counter.
        for _ in 0..3 {
            if size == 0 || size > 16 * 1024 * 1024 {
                return PDH_MORE_DATA;
            }
            let len = (size as usize).div_ceil(8);
            if self
                .buffer
                .try_reserve(len.saturating_sub(self.buffer.len()))
                .is_err()
            {
                return ERROR_NOT_ENOUGH_MEMORY.0;
            }
            self.buffer.resize(len, 0);
            let items = self
                .buffer
                .as_mut_ptr()
                .cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
            status = PdhGetFormattedCounterArrayW(
                counter,
                PDH_FMT_DOUBLE,
                &mut size,
                &mut n,
                Some(items),
            );
            if status == PDH_MORE_DATA {
                continue;
            }
            if status != 0 {
                return status;
            }
            if n as usize > len * 8 / size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>() {
                return PDH_NO_DATA;
            }
            let mut found = false;
            for item in std::slice::from_raw_parts(items, n as usize) {
                if item.szName.is_null() || item.FmtValue.CStatus > PDH_CSTATUS_NEW_DATA {
                    continue;
                }
                let name = item.szName.as_wide();
                if name.starts_with(&self.prefix) {
                    found |= s.update(kind, name, item.FmtValue.Anonymous.doubleValue);
                }
            }
            return if found { 0 } else { PDH_NO_DATA };
        }
        status
    }
    unsafe fn collect(&mut self) -> Sample {
        let mut s = Sample {
            status: self.error,
            ..Default::default()
        };
        if self.query.is_invalid() {
            return s;
        }
        let status = PdhCollectQueryData(*self.query);
        if status != 0 {
            s.status = status;
            return s;
        }
        for kind in 0..3 {
            let rc = self.read(kind, &mut s);
            if s.status == 0 {
                s.status = rc;
            }
        }
        s
    }
}
struct Probe {
    latest: Arc<Mutex<Sample>>,
    _stop: mpsc::Sender<()>,
}
thread_local! {
    static ACTIVE:RefCell<std::result::Result<Probe,u32>>=const {RefCell::new(Err(ERROR_NOT_READY.0))};
}
fn launch() -> std::result::Result<Probe, u32> {
    let latest = Arc::new(Mutex::new(Sample {
        status: ERROR_IO_PENDING.0,
        ..Default::default()
    }));
    let output = latest.clone();
    let (stop, rx) = mpsc::channel();
    thread::Builder::new()
        .spawn(move || {
            let mut q = unsafe { Query::new() };
            loop {
                let s = unsafe { q.collect() };
                *output.lock().unwrap_or_else(|e| e.into_inner()) = s;
                if !matches!(
                    rx.recv_timeout(Duration::from_secs(1)),
                    Err(mpsc::RecvTimeoutError::Timeout)
                ) {
                    break;
                }
            }
        })
        .map_err(|e| {
            e.raw_os_error()
                .map_or(ERROR_NOT_ENOUGH_MEMORY.0, |n| n as u32)
        })?;
    Ok(Probe {
        latest,
        _stop: stop,
    })
}
#[no_mangle]
pub extern "C" fn telemetry_start() {
    ACTIVE.with_borrow_mut(|p| {
        if p.is_err() {
            *p = launch();
        }
    });
}
pub fn poll() -> Sample {
    ACTIVE.with_borrow(|p| match p {
        Ok(probe) => *probe.latest.lock().unwrap_or_else(|e| e.into_inner()),
        Err(status) => Sample {
            status: *status,
            ..Default::default()
        },
    })
}
#[no_mangle]
pub unsafe extern "C" fn telemetry_poll(out: *mut Sample) {
    if !out.is_null() {
        *out = poll();
    }
}
#[no_mangle]
pub extern "C" fn telemetry_stop() {
    ACTIVE.set(Err(ERROR_NOT_READY.0));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn memory_sums_engines_peak_and_missing_stays_unknown() {
        let mut s = Sample::default();
        let name: Vec<u16> = "pid_1_engtype_VideoDecode".encode_utf16().collect();
        assert!(s.update(0, &name, 1048576.));
        assert!(s.update(0, &name, 524288.));
        assert!(s.update(2, &name, 12.));
        assert!(s.update(2, &name, 2.));
        assert!(!s.update(2, &name, f64::NAN));
        assert!(!s.update(2, &[], 5.));
        assert_eq!(
            (s.dedicated, s.shared, s.decode, s.copy),
            (1.5, -1., 12., -1.)
        );
    }
}
