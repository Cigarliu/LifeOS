//! The only codec interface of the Windows runs. One worker owns its one
//! device, all contexts, samples and OCR session on a single MTA thread.
use crate::{metrics, Res, H, N, SIZE, W};
use base64::prelude::*;
use std::{ffi::c_void, ptr, time::Instant};
type Handle = *mut c_void;
type Close = unsafe extern "C" fn(Handle);
use std::ffi::CStr;
thread_local! {static TRACK: std::cell::Cell<i32> = const {std::cell::Cell::new(0)};}
pub fn track(n: usize) {
    TRACK.set(n as i32);
}
pub fn mark(label: &'static CStr, frame: usize) {
    unsafe { trace_mark(label.as_ptr(), TRACK.get(), frame as i32) }
}
pub fn init_trace(compat: bool) -> Res<()> {
    if unsafe { trace_init() } != 1 {
        return Err("无法创建独立阶段日志".into());
    }
    if compat {
        unsafe { cold_conservative() }
    }
    mark(c"start", 0);
    Ok(())
}
struct Owned(Handle, Close, &'static CStr);
impl Drop for Owned {
    fn drop(&mut self) {
        mark(self.2, 0);
        unsafe { (self.1)(self.0) }
    }
}

extern "C" {
    fn trace_init() -> i32;
    fn trace_mark(label: *const std::ffi::c_char, track: i32, frame: i32);
    fn cold_conservative();
    fn cold_init(s: *mut u8, n: i32) -> Handle;
    fn cold_done(d: Handle);
    fn cold_reset();
    fn cold_sample(v: *mut f64);
    fn process_ms() -> f64;
    fn win_build() -> i32;
    fn mf_open(d: Handle, w: i32, h: i32, av: i32, q: i32, s: *mut u8, n: i32) -> Handle;
    fn mf_frame(e: Handle, p: *const u8, o: *mut *const u8, l: *mut i32, s: *mut u8, n: i32)
        -> i32;
    fn mf_flush(e: Handle, o: *mut *const u8, l: *mut i32, s: *mut u8, n: i32) -> i32;
    fn mf_close(e: Handle);
    fn av12_open(d: Handle, w: i32, h: i32, screen: i32, s: *mut u8, n: i32) -> Handle;
    fn av12_frame(
        e: Handle,
        p: *const u8,
        o: *mut *const u8,
        l: *mut i32,
        s: *mut u8,
        n: i32,
    ) -> i32;
    fn av12_close(e: Handle);
    fn read_open(d: Handle, w: i32, h: i32, av: i32, s: *mut u8, n: i32) -> Handle;
    fn read_packet(e: Handle, p: *const u8, len: i32, o: *mut u8, s: *mut u8, n: i32) -> i32;
    fn read_close(e: Handle);
    fn fixture(bgra: *mut u8, lane: i32, pos: i32) -> i32;
    fn crop_png(src: *mut u8, w: i32, h: i32, out: *mut u8, cap: i32) -> i32;
}
const CAP: i32 = 2048;
fn msg(buf: &[u8]) -> String {
    String::from_utf8_lossy(buf.split(|x| *x == 0).next().unwrap()).into_owned()
}
pub fn cpu() -> f64 {
    unsafe { process_ms() }
}
pub fn os() -> i32 {
    unsafe { win_build() }
}
pub struct Device {
    owner: Owned,
    pub name: String,
}
pub struct Sample {
    pub peak: [f64; 6],
}
impl Sample {
    pub fn new() -> Self {
        mark(c"sample.reset", 0);
        unsafe { cold_reset() }
        Self { peak: [-1.; 6] }
    }
    pub fn tick(&mut self) {
        let mut v = [-1.; 6];
        mark(c"sample.collect", 0);
        unsafe { cold_sample(v.as_mut_ptr()) };
        for (i, p) in v.iter().enumerate() {
            self.peak[i] = self.peak[i].max(*p)
        }
    }
}
pub type Frames = Vec<Vec<u8>>;
pub struct Encoded {
    pub packets: Frames,
    pub details: String,
    pub d12: bool,
    pub ms: f64,
}
pub struct Decoded {
    pub frames: Frames,
    pub details: String,
    pub ms: f64,
    pub times: Vec<f64>,
}
impl Device {
    pub fn new() -> Res<Self> {
        let mut buf = [0; CAP as usize];
        mark(c"device.open", 0);
        let d = unsafe { cold_init(buf.as_mut_ptr(), CAP) };
        if d.is_null() {
            return Err(msg(&buf));
        }
        Ok(Self {
            owner: Owned(d, cold_done, c"device.close"),
            name: msg(&buf),
        })
    }
    pub fn encode(
        &self,
        input: &[Vec<u8>],
        av1: bool,
        q: i32,
        d12: bool,
        screen: bool,
        s: &mut Sample,
    ) -> Res<Encoded> {
        if input.len() != N || input.iter().any(|x| x.len() != SIZE) {
            return Err("Invalid input".into());
        }
        let mut buf = [0; CAP as usize];
        let b = buf.as_mut_ptr();
        let start = Instant::now();
        mark(if d12 { c"av12.open" } else { c"mft.open" }, 0);
        let h = unsafe {
            if d12 {
                av12_open(self.owner.0, W as i32, H as i32, screen as i32, b, CAP)
            } else {
                mf_open(self.owner.0, W as i32, H as i32, av1 as i32, q, b, CAP)
            }
        };
        if h.is_null() {
            let e = msg(&buf);
            let kind = if e.contains("No hardware")
                || e.contains("No AV1 hardware")
                || e.contains("No HEVC hardware")
                || e.contains("unsupported")
                || e.contains("not supported")
                || e.contains("E requires palette")
                || e.contains("no clean C/E")
            {
                "SKIP: "
            } else {
                ""
            };
            return Err(format!(
                "{kind}{}{e}",
                if d12 { "D3D12 · " } else { "MFT · " }
            ));
        }
        let h = Owned(
            h,
            if d12 { av12_close } else { mf_close },
            if d12 { c"av12.close" } else { c"mft.close" },
        );
        let details = msg(&buf);
        s.tick();
        let mut packets = Vec::new();
        for i in 0..=2 * N {
            let mut ptr = ptr::null();
            let mut n = 0;
            mark(
                if d12 {
                    c"av12.encode"
                } else if i < N {
                    c"mft.encode"
                } else {
                    c"mft.drain"
                },
                i + 1,
            );
            let r = unsafe {
                match input.get(i) {
                    Some(frame) if d12 => av12_frame(h.0, frame.as_ptr(), &mut ptr, &mut n, b, CAP),
                    Some(frame) => mf_frame(h.0, frame.as_ptr(), &mut ptr, &mut n, b, CAP),
                    None if d12 => break,
                    None => mf_flush(h.0, &mut ptr, &mut n, b, CAP),
                }
            };
            if r < 0 || d12 && r != 1 {
                return Err(format!("{details} · 编码 #{i} · {}", msg(&buf)));
            }
            if r == 0 {
                if i >= N {
                    break;
                }
                continue;
            }
            if n <= 0 || n > 16 << 20 || ptr.is_null() {
                return Err("Invalid encoded size".into());
            }
            mark(c"packet.copy", i + 1);
            packets.push(unsafe { std::slice::from_raw_parts(ptr, n as usize) }.to_vec());
            if i % 10 == 9 {
                s.tick();
            }
        }
        if packets.len() != N {
            return Err(format!("{details} · {} / {N} packets", packets.len()));
        }
        let ms = start.elapsed().as_secs_f64() * 1000.;
        Ok(Encoded {
            packets,
            details,
            d12,
            ms,
        })
    }

    pub fn decode(
        &self,
        packets: &[Vec<u8>],
        codec: i32,
        mut sample: Option<&mut Sample>,
    ) -> Res<Decoded> {
        if packets.is_empty() || packets.len() > N {
            return Err("Invalid GOP".into());
        }
        let mut buf = [0; CAP as usize];
        let b = buf.as_mut_ptr();
        let begin = Instant::now();
        mark(c"decode.open", 0);
        let d = unsafe { read_open(self.owner.0, W as i32, H as i32, codec, b, CAP) };
        if d.is_null() {
            return Err(msg(&buf));
        }
        let d = Owned(d, read_close, c"decode.close");
        let mut frames = vec![];
        let mut times = vec![];
        let mut tmp = vec![0; SIZE];
        for i in 0..=2 * packets.len() {
            let (ptr, len) = packets
                .get(i)
                .map_or((ptr::null(), 0), |p| (p.as_ptr(), p.len() as i32));
            mark(
                if ptr.is_null() {
                    c"decode.drain"
                } else {
                    c"decode.packet"
                },
                i + 1,
            );
            let r = unsafe { read_packet(d.0, ptr, len, tmp.as_mut_ptr(), b, CAP) };
            if r < 0 {
                return Err(format!("解码 #{i} · {}", msg(&buf)));
            }
            if r == 0 {
                if ptr.is_null() {
                    break;
                }
                continue;
            }
            times.push(begin.elapsed().as_secs_f64() * 1000.);
            frames.push(std::mem::replace(&mut tmp, vec![0; SIZE]));
            if frames.len() % 10 == 0 {
                if let Some(s) = sample.as_mut() {
                    s.tick()
                }
            }
        }
        if frames.len() != packets.len() {
            return Err(format!("解码帧数 {} / {}", frames.len(), packets.len()));
        }
        Ok(Decoded {
            frames,
            ms: begin.elapsed().as_secs_f64() * 1000.,
            times,
            details: msg(&buf),
        })
    }
}
pub fn reference(lane: usize) -> Res<Frames> {
    let mut b = vec![0; W * H * 4];
    let mut v = vec![];
    for i in 0..N {
        mark(c"render", i + 1);
        if unsafe { fixture(b.as_mut_ptr(), lane as i32, i as i32) } != 1 {
            return Err("Windows GDI fixture failed".into());
        }
        v.push(metrics::nv12(&b));
    }
    metrics::verify(&v, lane)?;
    Ok(v)
}
pub fn png(bgra: &[u8], w: usize, h: usize) -> Res<String> {
    assert_eq!(bgra.len(), w * h * 4);
    let mut bgr = Vec::with_capacity(w * h * 3);
    for p in bgra.chunks_exact(4) {
        bgr.extend_from_slice(&p[..3]);
    }
    let mut data = vec![0; w * h * 4 + 65536];
    mark(c"png", 0);
    let n = unsafe {
        crop_png(
            bgr.as_mut_ptr(),
            w as i32,
            h as i32,
            data.as_mut_ptr(),
            data.len() as i32,
        )
    };
    if n <= 8 || !data.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err("WIC PNG failed".into());
    }
    Ok(format!(
        "data:image/png;base64,{}",
        BASE64_STANDARD.encode(&data[..n as usize])
    ))
}

#[test]
fn real_windows_decoder() {
    let d = Device::new().unwrap();
    let bytes = include_bytes!("../../../app/qa/samples/left.avc");
    let mut cuts = bytes
        .windows(5)
        .enumerate()
        .filter_map(|(i, b)| (b == [0, 0, 0, 1, 9]).then_some(i))
        .collect::<Vec<_>>();
    assert_eq!(cuts.len(), 13);
    cuts.push(bytes.len());
    let pkts = cuts
        .windows(2)
        .map(|v| bytes[v[0]..v[1]].to_vec())
        .collect::<Frames>();
    let all = d.decode(&pkts, 2, None).unwrap();
    assert_eq!(all.frames.len(), 13);
    assert_ne!(all.frames[0], all.frames[12]);
    for n in [13, 2, 6, 12, 1, 8, 7, 3, 11, 5].repeat(2) {
        assert_eq!(
            d.decode(&pkts[..n], 2, None).unwrap().frames[n - 1],
            all.frames[n - 1]
        )
    }
    println!("{}", all.details);
    unsafe { cold_conservative() }
    let mut sample = Sample::new();
    sample.tick();
    let fallback = d.decode(&pkts, 2, Some(&mut sample)).unwrap();
    assert_eq!(fallback.frames.len(), 13);
    assert!(fallback.details.contains("system MFT"));
    assert!(sample.peak[0] > 0.);
    assert_eq!(sample.peak[3..], [-1.; 3]);
}

#[test]
fn staged_upload_pitch_and_planes() {
    extern "C" {
        fn cold_upload_test() -> i32;
    }
    let _device = Device::new().unwrap();
    assert_eq!(unsafe { cold_upload_test() }, 1);
}

#[test]
fn fault_probe() {
    // Confined to the test harness. Generate an exception record, without
    // an invalid memory access, in a throwaway worker, never the parent.
    if std::env::var_os("COLD_TEST_EXCEPTION").is_none() {
        return;
    }
    init_trace(false).unwrap();
    track(2);
    mark(c"probe", 7);
    #[link(name = "kernel32")]
    extern "system" {
        fn RaiseException(code: u32, flags: u32, count: u32, args: *const usize);
    }
    unsafe { RaiseException(0xc0000005, 1, 2, [1usize, 0].as_ptr()) };
    panic!("fault unexpectedly returned")
}

#[test]
fn isolated_exception_keeps_stage() {
    let tmp = crate::Temp::new().unwrap();
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "native::fault_probe", "--test-threads=1"])
        .env("COLD_TEST_EXCEPTION", "1")
        .current_dir(&tmp.0)
        .status()
        .unwrap();
    let detail = crate::runner::breadcrumb(&tmp.0);
    println!("exception probe {status} {detail}");
    assert_eq!(status.code().map(|v| v as u32), Some(0xc0000005));
    assert!(detail.contains("probe track=2 frame=7") && detail.contains("code=0xC0000005"));
    assert!(detail.contains("op=write") && detail.contains("module=") && detail.contains("+0x"));
    assert!(!detail.contains(":\\"));
}
