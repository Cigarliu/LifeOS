//! A live DXGI/WGC session and its independent E pipelines. Capture textures stay on the engine thread.
#[cfg(feature = "acceptance")]
use crate::native::Decoder;
#[path = "adaptive.rs"]
mod adaptive;
#[cfg(feature = "acceptance")]
#[path = "hevc_check.rs"]
mod hevc_check;
use crate::{
    archive::{Archive, Sample, Size},
    border::Border,
    health::{self, OutputWatch, PERIOD},
    native::{self, Codec, Desktop, Device, Texture},
    now,
    platform::{self, Format, Media, Reconfigure, System},
};
#[cfg(feature = "acceptance")]
pub use hevc_check::{hevc_check, hevc_child};
use lifeos::{is_idr, Res};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    rc::Rc,
    time::{Duration, Instant},
};
extern "C" {
    #[link_name = "monitors"]
    fn monitor_count() -> i32;
    fn battery_watts() -> f64;
    fn resident_memory(mib: *mut f64) -> i32;
}
pub use crate::indexing::Indexer;
fn footprint() -> Option<[f64; 2]> {
    let mut mib = [0.; 2];
    (unsafe { resident_memory(mib.as_mut_ptr()) } == 1).then_some(mib)
}
struct Stream {
    codec: Codec,
    tex: Rc<Texture>,
    size: Size,
    hevc: bool,
    idr_request: i64,
    idle_drained: bool,
    adaptive: adaptive::Adaptive,
    stored: Stored,
}
// The FIFO stays separate from the MFT so that we can borrow an encoded
// packet without cloning it or holding onto its allocation between ticks.
#[derive(Default)]
struct Stored {
    pending: VecDeque<Sample>,
    previous: Option<i64>,
    key: Option<i64>,
    failed: bool,
    watch: OutputWatch,
    // Actual last approved boundary for this lane, including static reuse.
    covered: i64,
    video_bytes: u64,
    committed: u64,
}
impl Stored {
    fn packet(&mut self, db: &Archive, pkt: &[u8]) -> Res<()> {
        if self.failed {
            return Err("编码流缺包，已停止写入".into());
        }
        // MFT has consumed this output. Until commit succeeds, the FIFO
        // head is the first missing picture. Never pair it with later bytes.
        self.failed = true;
        let s = self.pending.front().ok_or("硬编输出与采样数不一致")?;
        let key = if is_idr(pkt, s.hevc) {
            s.t
        } else {
            self.key.ok_or("首包没有可独立解码的 IDR")?
        };
        db.store(s, key, self.previous, pkt)?;
        self.failed = false;
        self.key = Some(key);
        self.committed += 1;
        self.video_bytes += pkt.len() as u64;
        self.previous = Some(s.t);
        self.covered = s.until;
        self.pending.pop_front();
        self.watch
            .committed(!self.pending.is_empty(), Instant::now());
        Ok(())
    }
    fn close(&self, db: &Archive, lane: i64, end: i64) -> Res<()> {
        if let Some(p) = self.previous {
            let stop = self.pending.front().map_or(end, |s| end.min(s.t));
            db.truncate_sample(lane, p, stop.min(self.covered))?;
        }
        Ok(())
    }
}
#[test]
fn failed_insert_never_bridges_missing_picture_or_commits_dependents() {
    let src = crate::resident::stress_packets(0).unwrap();
    for rejected in [src[0], src[1]] {
        let db = Archive::open(std::path::Path::new(":memory:")).unwrap();
        db.db
            .exec(
                "CREATE TRIGGER fail_one BEFORE INSERT ON frames WHEN NEW.m=0 AND NEW.t=3000
             BEGIN SELECT RAISE(ABORT, 'injected write failure'); END",
                &[],
            )
            .unwrap();
        for lane in 0..=1 {
            let mut stored = Stored::default();
            for t in [1000, 3000, 5000] {
                stored.pending.push_back(Sample {
                    m: lane,
                    t,
                    until: t + 2000,
                    app: 1,
                    size: (1920, 1080),
                    hevc: false,
                });
            }
            stored.packet(&db, src[0]).unwrap();
            if lane == 0 {
                let err = stored.packet(&db, rejected).unwrap_err();
                assert!(err.contains("injected write failure"));
                assert!(stored.packet(&db, src[2]).is_err());
                assert_eq!(stored.key, Some(1000));
                assert_eq!(stored.pending.front().unwrap().t, 3000);
                assert_eq!(stored.committed, 1);
            } else {
                stored.packet(&db, src[1]).unwrap();
                stored.packet(&db, src[2]).unwrap();
                assert_eq!(stored.committed, 3);
            }
            stored.close(&db, lane, 7000).unwrap();
        }
        assert_eq!(
            db.db
                .one("SELECT COUNT(*) FROM frames WHERE m=0", &[])
                .unwrap(),
            1
        );
        assert_eq!(db.clip(0, 2999).unwrap().t, 1000);
        assert!(db.clip(0, 3000).is_err());
        assert!(db.clip(0, 5000).is_err());
        assert_eq!(db.clip(1, 6999).unwrap().t, 5000);
    }
}
#[test]
fn independent_pending_frames_roundtrip_after_input_release() {
    let db = Archive::open(std::path::Path::new(":memory:")).unwrap();
    let source = [
        crate::resident::stress_packets(0).unwrap(),
        crate::resident::stress_packets(1).unwrap(),
    ];
    let mut queues = [Stored::default(), Stored::default()];
    // Queue both streams before the first callback. Interleave output in
    // reverse monitor order and destroy each borrowed buffer immediately.
    for (lane, samples) in source.iter().enumerate() {
        for n in 0..samples.len() as i64 {
            let t = 1000 + 2000 * n;
            queues[lane].pending.push_back(Sample {
                m: lane as i64,
                t,
                until: t + 2000,
                app: 1,
                size: (128, 96),
                hevc: false,
            });
        }
    }
    for index in 0..source[0].len().max(source[1].len()) {
        for lane in [1, 0] {
            if let Some(bytes) = source[lane].get(index) {
                let mut packet = bytes.to_vec();
                queues[lane].packet(&db, &packet).unwrap();
                packet.fill(0);
            }
        }
    }
    for (m, stored) in queues.iter_mut().enumerate() {
        let expected = &source[m];
        assert_eq!(stored.committed, expected.len() as u64);
        assert_eq!(
            stored.video_bytes,
            expected.iter().map(|p| p.len() as u64).sum::<u64>()
        );
        assert!(stored.pending.is_empty());
        assert!(stored.packet(&db, expected[0]).is_err());
        let lane = m as i64;
        let end = 1000 + 2000 * expected.len() as i64;
        let clip = db.clip(lane, end - 1).unwrap();
        assert_eq!(clip.key, 1000);
        assert_eq!(clip.t, end - 2000);
        assert!(db.clip(lane, end).is_err());
        let mut i = 0;
        db.packets(lane, &clip, |data, last| {
            assert!(data == expected[i]);
            i += 1;
            assert_eq!(last, i == expected.len());
            Ok(())
        })
        .unwrap();
        assert_eq!(i, expected.len());
    }
}
impl Stream {
    fn new(device: &Device, size: Size, hevc: bool, peer: Option<&Self>) -> Res<Self> {
        // A machine must have a Windows decoder for the codec it will record.

        Ok(Self {
            codec: platform::pipeline::<System>(
                device,
                size,
                Format::from_hevc(hevc),
                peer.map(|s| &s.codec),
            )?,
            tex: System::surface(device, size)?,
            size,
            hevc,
            idr_request: 0,
            idle_drained: false,
            adaptive: adaptive::Adaptive::new(
                hevc && std::env::var_os("LIFEOS_ADAPTIVE_HEVC").as_deref()
                    == Some(std::ffi::OsStr::new("1")),
            ),
            stored: Stored::default(),
        })
    }
    fn pump(&mut self, db: &Archive, drain: bool) -> Res<()> {
        if self.idle_drained {
            return Ok(());
        }
        if self.stored.failed {
            return Err("编码或写入失败，已隔离剩余输出".into());
        }
        let mut result = Ok(());
        loop {
            let packet = match System::poll(&mut self.codec, drain) {
                Ok(Some(packet)) => packet,
                Ok(None) => break,
                Err(e) => {
                    // The MFT may have consumed a packet before reporting the
                    // error. Never assign later drain output to that FIFO head.
                    self.stored.failed = true;
                    return result.and(Err(e));
                }
            };
            // Even if the write failed during the final drain, release all
            // remaining MFT outputs without publishing any dependent frames.
            if drain && self.stored.failed {
                continue;
            }
            result = self.stored.packet(db, packet.bytes());
            if result.is_err() && !drain {
                return result;
            }
        }
        result?;
        if drain && !self.stored.pending.is_empty() {
            return Err("编码器排空后缺包".into());
        }
        Ok(())
    }
    fn tick(
        &mut self,
        device: &Device,
        (active, damage): (bool, Option<u32>),
        foreground: Option<native::AppSnapshot>,
        db: &mut Archive,
        i: usize,
        t: i64,
    ) -> Res<bool> {
        if !active && self.idr_request != 0 {
            self.adaptive.observe(None, false, false);
            // A look-ahead MFT can wait forever for one more input on a
            // quiet display. Flush this lane once, not the whole recorder.
            if self.stored.watch.flush_quiet(Instant::now()) {
                self.codec.limit_idle_drain();
                self.pump(db, true)?;
                self.idle_drained = true;
            }
            if let Some(s) = self.stored.pending.back_mut() {
                s.until = t + PERIOD
            } else if let Some(p) = self.stored.previous {
                db.extend(i as _, p, t + PERIOD)?;
                self.stored.covered = t + PERIOD;
            }
            return Ok(false);
        }
        if self.idle_drained {
            System::restart(&mut self.codec, device, Format::from_hevc(self.hevc))?;
            self.adaptive.reset(true);
            self.stored.key = None;
            self.idr_request = 0;
            self.idle_drained = false;
        }
        self.prepare(device, db, damage, t)?;
        let app = native::save_app(db, foreground.ok_or("缺少屏幕应用标识")?)?;
        self.submit(db, i, t, app)?;
        Ok(true)
    }
    fn prepare(&mut self, device: &Device, db: &Archive, damage: Option<u32>, t: i64) -> Res<()> {
        // If a driver ignores the key request, begin a new encoder stream rather than allow an unbounded chain.
        if self
            .stored
            .key
            .is_some_and(|key| self.idr_request > key && t - self.idr_request >= 4000)
        {
            self.pump(db, true)?;
            // Drain is terminal, even if the requested IDR arrived during
            // the drain. Never try to submit to a drained hardware MFT.
            System::restart(&mut self.codec, device, Format::from_hevc(self.hevc))?;
            self.adaptive.reset(true);
            self.stored.key = None;
            self.idr_request = t;
        }
        let due = self.idr_request != 0 && t - self.idr_request >= 60_000;
        if let Some(q) = self
            .adaptive
            .observe(damage, due, self.stored.pending.is_empty())
        {
            // A successful change includes the force-key request. Never rely on
            // a driver's SetValue response alone or discard delayed output.
            let result = if self.stored.pending.is_empty() {
                System::reconfigure(&mut self.codec, q)
            } else {
                Reconfigure::RestartRequired
            };
            match result {
                Reconfigure::Applied => {
                    self.adaptive.changed(q);
                    self.idr_request = t;
                }
                Reconfigure::Unsupported => {
                    self.adaptive.reset(true);
                }
                Reconfigure::RestartRequired => {
                    self.pump(db, true)?;
                    System::restart(&mut self.codec, device, Format::from_hevc(self.hevc))?;
                    self.adaptive.reset(true);
                    self.stored.key = None;
                    self.idr_request = t;
                }
            }
        }
        if due && self.idr_request != t {
            System::request_key(&mut self.codec);
            self.idr_request = t;
        }
        if self.idr_request == 0 {
            self.idr_request = t
        }
        if self.stored.pending.len() > 32 {
            return Err("硬件编码队列未返回数据".into());
        }
        Ok(())
    }
    fn submit(&mut self, db: &Archive, i: usize, t: i64, app: i64) -> Res<()> {
        self.stored.pending.push_back(Sample {
            m: i as _,
            t,
            until: t + PERIOD,
            app,
            size: self.size,
            hevc: self.hevc,
        });
        self.stored.watch.submit(Instant::now());
        match System::submit(&mut self.codec, &self.tex) {
            Ok(Some(pkt)) => self.stored.packet(db, pkt.bytes())?,
            Ok(None) => (),
            Err(e) => {
                self.stored.failed = true;
                return Err(e);
            }
        }
        if self.adaptive.quality == adaptive::MOTION {
            self.adaptive.at_motion += 1;
        }
        Ok(())
    }
}
fn guard_state() -> Res<u64> {
    crate::privacy::check().map_err(|_| crate::privacy::BLOCKED.to_owned())
}
fn verify_state(before: u64, after: Res<u64>) -> Res<()> {
    if after.ok() == Some(before) {
        Ok(())
    } else {
        Err(crate::privacy::BLOCKED.to_owned())
    }
}
#[test]
fn guard_rejects_mutation_or_unknown_identity() {
    assert!(verify_state(42, Ok(42)).is_ok());
    assert!(verify_state(42, Ok(43)).is_err());
    assert!(verify_state(42, Err("unavailable".into())).is_err());
}
pub struct Recorder {
    guarded: bool,
    wgc_owner: u64,
    streams: Vec<Stream>,
    desktop: Desktop,
    device: Device,
    second: Option<Device>,
    next: Instant,
    last_poll: Instant,
    start: Instant,
    memory: [Option<[f64; 2]>; 2],
    cpu: f64,
    budget: crate::budget::Budget,
    cpu_at: Instant,
    cpu_mark: f64,
    stages: [u64; 3],
    processors: usize,
    previous: i64,
    reused: u64,
    submitted: u64,
    latencies: VecDeque<f64>,
    peak: [f64; 6],
    cycles: u64,
    warm: [u64; 2],
    pub samples: u32,
    ages: VecDeque<f64>,
    lag: f64,
    skew: f64,
    battery: (f64, u32),
}
fn pct(v: &VecDeque<f64>) -> f64 {
    let mut a = v.iter().copied().collect::<Vec<_>>();
    a.sort_by(f64::total_cmp);
    if a.is_empty() {
        0.0
    } else {
        a[(a.len() * 95).div_ceil(100) - 1]
    }
}
impl Recorder {
    pub fn open(diag: &mut Value, border: &mut Border, path: i32) -> Res<Self> {
        let baseline = footprint();
        let device = if path == 3 {
            Device::for_display(0)?
        } else {
            Device::open(false)?
        };
        let second = if path == 3 && unsafe { monitor_count() } == 2 && !device.shares() {
            Some(Device::for_display(1)?)
        } else {
            None
        };
        for old in [
            "本段平均 CPU",
            "后台 CPU",
            "采集线程累计 CPU",
            "编码引擎采样峰值",
            "屏幕 2",
            "本段视频净量",
            "采集内存",
            "采集核对",
            "资源复用",
            "采集统计 1",
            "采集统计 2",
            "采样提交 P95",
            "工作集 / 显存峰值",
            "本段时长",
            "提交 / 复用",
        ] {
            diag.as_object_mut().unwrap().remove(old);
        }
        diag["图形设备"] = json!(device.name);
        extern "C" {
            fn check_border_access() -> i32;
        }
        if let Some(gpu) = second.as_ref() {
            diag["第二显卡"] = json!(gpu.name)
        } else {
            diag.as_object_mut().unwrap().remove("第二显卡");
        }
        if path != 3 {
            border.recheck(|| unsafe { check_border_access() });
        }
        let owner = guard_state()?;
        let desktop = System::display(
            &device,
            second.as_ref(),
            (path, border.granted()),
            &mut border.screens,
        )?;
        verify_state(owner, guard_state())?;
        let pick = |i| {
            if i == 1 {
                second.as_ref().unwrap_or(&device)
            } else {
                &device
            }
        };
        let build = |hv| {
            let mut streams = Vec::with_capacity(desktop.sizes.len());
            for (i, &size) in desktop.sizes.iter().enumerate() {
                let next = Stream::new(pick(i), size, hv, streams.first())?;
                streams.push(next);
            }
            Ok::<_, String>(streams)
        };
        let (streams, fallback) = platform::negotiate(|f| build(f.hevc()))?;
        if let Some(e) = fallback {
            diag["HEVC 不可用"] = json!(e);
            diag["编码格式"] = json!("H.264 · CQ 82");
        } else {
            diag["编码格式"] = json!("HEVC · CQ 82");
            diag.as_object_mut().unwrap().remove("HEVC 不可用");
        }
        let method = match path {
            1 => "A · WGC ReportOnly",
            2 => "B · WGC 限频",
            _ => "C · DXGI Desktop Duplication",
        };
        diag["采集"] = json!(format!("{method} · {} 屏 · 2 秒", streams.len()));
        if path == 2 {
            diag["WGC 最小间隔"] = json!(format!("{} ms", desktop.stats(0)[10] / 1000))
        } else {
            diag.as_object_mut().unwrap().remove("WGC 最小间隔");
        }
        for (i, s) in streams.iter().enumerate() {
            diag[format!("屏幕 {}", i + 1)] =
                json!(format!("{} × {} · {}", s.size.0, s.size.1, s.codec.info))
        }
        diag["资源复用"] = json!(if streams[0].codec.shared() {
            "双屏共用 NV12 转换目标 · 每屏独立硬编 · OCR 直读 RGB24"
        } else {
            "各屏独立转换与硬编 · OCR 直读 RGB24"
        });
        let start = Instant::now();
        Ok(Self {
            guarded: true,
            wgc_owner: owner,
            streams,
            warm: desktop.waits(),
            desktop,
            device,
            second,
            cycles: 0,
            samples: 0,
            ages: VecDeque::new(),
            lag: 0.,
            skew: 0.,
            battery: (0., 0),
            next: start,
            start,
            memory: [baseline, footprint()],
            cpu: native::cpu(),
            cpu_mark: native::cpu(),
            cpu_at: start,
            stages: [0; 3],
            budget: Default::default(),
            processors: std::thread::available_parallelism().map_or(1, usize::from),
            last_poll: start,
            previous: 0,
            reused: 0,
            submitted: 0,
            latencies: VecDeque::new(),
            peak: [-1.; 6],
        })
    }
    pub fn displays(&self) -> usize {
        self.streams.len()
    }
    pub fn has_video(&self) -> bool {
        !self.streams.is_empty() && self.streams.iter().all(|s| s.stored.committed > 0)
    }
    pub fn pending_labels(&self) -> Vec<i64> {
        self.streams
            .iter()
            .flat_map(|s| s.stored.pending.iter().map(|sample| sample.app))
            .collect()
    }
    pub fn any_committed(&self) -> bool {
        self.streams.iter().any(|s| s.stored.previous.is_some())
    }
    pub fn maintenance_ready(&self) -> bool {
        self.has_video()
            && self.streams.iter().all(|s| s.stored.pending.len() <= 2)
            && self.next.saturating_duration_since(Instant::now()) >= Duration::from_millis(750)
    }
    pub fn gap_start(&self, at: i64) -> i64 {
        if self.previous > 0 {
            health::stop_boundary(self.previous, at)
        } else {
            at
        }
    }
    pub fn privacy_cut(&self, db: &Archive, at: i64) -> Res<()> {
        db.db.transaction(|| {
            for (i, stream) in self.streams.iter().enumerate() {
                if let Some(t) = stream.stored.previous {
                    db.truncate_sample(i as _, t, at)?;
                }
            }
            Ok(())
        })
    }
    pub fn due(&self) -> bool {
        Instant::now() >= self.next
    }
    pub fn wait(&self) -> Duration {
        if self.desktop.path != 3 {
            return Duration::ZERO;
        }
        let d = self
            .next
            .saturating_duration_since(Instant::now())
            .min(Duration::from_secs(1).saturating_sub(self.cpu_at.elapsed()));
        if self.streams.iter().any(|s| !s.stored.pending.is_empty()) {
            // The first check usually reaps the submitted packet. Bound the
            // polling cost of delayed drivers without scheduling video late.
            let poll = if self.next.saturating_duration_since(Instant::now())
                > Duration::from_millis(1750)
            {
                60
            } else {
                200
            };
            d.min(Duration::from_millis(poll))
        } else {
            d
        }
    }
    pub fn cycle(
        &mut self,
        db: &mut Archive,
        idx: &mut Indexer,
        diag: &mut Value,
        lab: bool,
    ) -> Res<()> {
        self.cycles += 1;
        if self.cpu_at.elapsed() >= Duration::from_secs(1) {
            let at = Instant::now();
            let cpu = native::cpu();
            if self.cpu_mark >= 0. {
                self.budget.sample(
                    (at - self.cpu_at).as_secs_f64() * 1000.,
                    cpu - self.cpu_mark,
                    self.processors,
                );
            }
            self.cpu_mark = cpu;
            self.cpu_at = at;
        }
        // Treat the pair as one privacy decision. No texture from a failed
        // pair is offered to the encoder, the OCR queue or static extension.
        let mut scope = None;
        if self.desktop.path != 3 {
            self.guarded = false;
            let before = guard_state()?;
            if before != self.wgc_owner {
                return Err(crate::privacy::BLOCKED.to_owned());
            }
            let pumped = self.desktop.pump(
                self.next
                    .saturating_duration_since(Instant::now())
                    .as_nanos()
                    .div_ceil(1_000_000)
                    .min(if self.desktop.path == 2 { 100 } else { 35 }) as i32,
            );
            verify_state(before, guard_state())?;
            scope = Some(before);
            self.guarded = true;
            pumped?;
        }
        if super::cancelled() {
            return Ok(());
        }
        let capture = self.due() && (!lab || self.samples < 30);
        let before = Instant::now();
        let cpu0 = crate::budget::thread_ms();
        let mut frames = [(false, None); 2];
        let mut foreground = [None, None];
        if capture {
            self.guarded = false;
            let identity = match scope {
                Some(value) => value,
                None => guard_state()?,
            };
            let taken = self.streams.iter().enumerate().try_for_each(|(i, s)| {
                frames[i] = System::take(&self.desktop, i, s.tex.clone())?;
                if frames[i].0 || s.idr_request == 0 {
                    foreground[i] = Some(native::foreground(i));
                }
                Ok::<(), String>(())
            });
            verify_state(identity, guard_state())?;
            self.guarded = true;
            taken?;
            if super::cancelled() {
                return Ok(());
            }
        }
        // Timestamp the approved sample before any potentially slow storage work.
        let t = if capture { now() } else { 0 };
        if capture && !health::contiguous(self.previous, t) {
            return Err("采样时钟中断，重新连接".into());
        }
        if self.last_poll.elapsed() >= Duration::from_millis(60) || capture {
            self.last_poll = Instant::now();
            for (lane, s) in self.streams.iter_mut().enumerate() {
                if !s.stored.pending.is_empty() {
                    s.pump(db, false)?;
                    // Let the due sample satisfy a one-more-input MFT. The next
                    // non-capture poll still enforces the per-lane deadline.
                    if !capture && s.stored.watch.stalled(Instant::now()) {
                        return Err(format!("屏幕 {} 编码输出停滞超过 6 秒", lane + 1));
                    }
                }
            }
            if let Err(e) = idx.collect_committed(
                db,
                std::array::from_fn(|m| self.streams.get(m).and_then(|s| s.stored.previous)),
            ) {
                // A failed annotation is not evidence that a video packet
                // was lost. Keep the codec alive and surface the OCR error.
                diag["上次文字索引异常"] = json!(e);
            }
        }
        if !capture {
            return Ok(());
        }
        if super::cancelled() {
            return Ok(());
        }
        self.previous = t;
        self.lag = self
            .lag
            .max(before.saturating_duration_since(self.next).as_secs_f64() * 1000.);
        self.next = before + Duration::from_millis(PERIOD as u64);
        let mut changed = [false; 2];
        for (i, s) in self.streams.iter_mut().enumerate() {
            let device = if i == 1 {
                self.second.as_ref().unwrap_or(&self.device)
            } else {
                &self.device
            };
            changed[i] = s.tick(device, frames[i], foreground[i].take(), db, i, t)?;
            let age = self.desktop.stats(i)[9];
            if age > 0 {
                self.ages.push_back((age - 1) as f64);
                if self.ages.len() > 1800 {
                    self.ages.pop_front();
                }
            }
            if i == 0 && self.desktop.sizes.len() == 2 {
                self.skew = self.skew.max(before.elapsed().as_secs_f64() * 1000.)
            }
            if changed[i] {
                self.submitted += 1
            } else {
                self.reused += 1
            }
        }
        self.samples += 1;
        self.latencies
            .push_back(before.elapsed().as_secs_f64() * 1000.);
        if self.latencies.len() > 900 {
            self.latencies.pop_front();
        }
        let cpu1 = crate::budget::thread_ms();
        if let Some(i) = idx.choose(t, changed, self.streams.len(), &mut self.budget) {
            let s = &self.streams[i];
            idx.offer_rgb(i, t, changed[i], s.size, || s.tex.rgb(s.size));
        }
        let cpu2 = crate::budget::thread_ms();
        // Keep full lab resolution. Ordinary diagnostics don't need a PDH
        // collection on every desktop sample.
        if lab || self.samples % 5 == 1 {
            let mut live = self.device.counters();
            if let Some(other) = &self.second {
                let more = other.counters();
                if more[1] >= 0. && live[1] >= 0. {
                    live[1] += more[1]
                } else {
                    live[1] = -1.
                }
            }
            for (p, v) in self.peak.iter_mut().zip(live) {
                *p = p.max(v)
            }
        }
        let cpu3 = crate::budget::thread_ms();
        for (stage, (a, b)) in
            self.stages
                .iter_mut()
                .zip([(cpu0, cpu1), (cpu1, cpu2), (cpu2, cpu3)])
        {
            if let Some((start, stop)) = a.zip(b) {
                *stage += stop.saturating_sub(start);
            }
        }
        if lab {
            let watts = unsafe { battery_watts() };
            if watts > 0. {
                self.battery.0 += watts;
                self.battery.1 += 1;
            }
        }
        if !lab && self.samples % 5 == 1 {
            self.measure(diag);
        }
        Ok(())
    }
    fn counts(&self) -> (u64, usize) {
        self.streams.iter().fold((0, 0), |(committed, pending), s| {
            (
                committed + s.stored.committed,
                pending + s.stored.pending.len(),
            )
        })
    }
    fn measure(&self, diag: &mut Value) {
        let report = |m: Option<[f64; 2]>| {
            m.map(|[ws, private]| format!("{ws:.1}/{private:.1}"))
                .unwrap_or_else(|| "未采样".into())
        };
        diag["采集内存"] = json!(format!(
            "进程工作集/私有提交 MiB · 采集前 {} · 初始化后 {} · 末次采样 {}",
            report(self.memory[0]),
            report(self.memory[1]),
            report(footprint())
        ));
        diag["HEVC 自适应"] = json!(self
            .streams
            .iter()
            .enumerate()
            .map(|(index, s)| {
                let a = &s.adaptive;
                let state = if a.blocked {
                    "已回退"
                } else if !a.enabled {
                    "关闭"
                } else {
                    "在线"
                };
                format!(
                    "屏 {} {} · Q{} / 切换 {} 次 / Q70 提交 {} 帧",
                    index + 1,
                    state,
                    a.quality,
                    a.switches,
                    a.at_motion
                )
            })
            .collect::<Vec<_>>()
            .join("　"));
        let (stored, pending) = self.counts();
        diag["采集核对"] = json!(format!(
            "{} 轮 × {} 屏 · 提交 {} · 入库 {stored} · 待写 {pending} · 复用 {} · 最大晚到 {:.0} ms",
            self.samples, self.displays(), self.submitted, self.reused, self.lag
        ));
        let secs = self.start.elapsed().as_secs_f64();
        let cpu = (native::cpu() - self.cpu)
            / secs.max(0.01)
            / 10.
            / std::thread::available_parallelism().map_or(1, usize::from) as f64;
        let mb = self
            .streams
            .iter()
            .map(|s| s.stored.video_bytes)
            .sum::<u64>() as f64
            / 1048576.;
        diag["本段视频净量"] = json!(if secs >= 60.0 {
            format!("{mb:.2} MiB · 折算 {:.1} MiB/h", mb * 3600. / secs)
        } else {
            format!("{mb:.2} MiB")
        });
        diag["本段时长"] = json!(format!("{secs:.0} s"));
        if let (Some(short), Some(long), Some(p95)) = (
            self.budget.mean(10),
            self.budget.mean(60),
            self.budget.p95(),
        ) {
            let peak = self.budget.peak;
            let deferred = self.budget.deferred;
            diag["后台 CPU"]=json!(format!("近 10 / 60 秒 {short:.2}% / {long:.2}% · 秒样本 P95 {p95:.2}% · 本段峰值 {peak:.2}% · OCR 延后 {deferred} 次"));
            let [tick, read, diag_ms] = self.stages;
            diag["采集线程累计 CPU"] = json!(format!(
                "取帧与提交 {tick} ms · 文字回读 {read} ms · 诊断 {diag_ms} ms"
            ));
        }
        if secs >= 2. && self.cpu >= 0. && cpu >= 0. {
            diag["本段平均 CPU"] = json!(format!("{cpu:.3}%"))
        }
        let mib = |value: f64| {
            if value >= 0. {
                format!("{value:.1} MiB")
            } else {
                "未采样".to_owned()
            }
        };
        diag["工作集 / 显存峰值"] = json!(format!("{} / {}", mib(self.peak[0]), mib(self.peak[1])));
        if self.peak[4] >= 0. {
            diag["编码引擎采样峰值"] = json!(format!("{:.2}%", self.peak[4]))
        }
        diag["提交 / 复用"] = json!(format!("{} / {} 帧", self.submitted, self.reused));
        diag["采样提交 P95"] = json!(if self.latencies.is_empty() {
            "尚无完整采样".to_owned()
        } else {
            format!(
                "{:.2} ms · {} 次",
                pct(&self.latencies),
                self.latencies.len()
            )
        });
    }
    pub fn metrics(&self) -> Value {
        let millis = self.start.elapsed().as_secs_f64() * 1000.;
        let cpu = (native::cpu() - self.cpu) * 100.
            / millis.max(1.)
            / std::thread::available_parallelism().map_or(1, usize::from) as f64;
        let lanes = (0..self.streams.len())
            .map(|i| self.desktop.stats(i))
            .collect::<Vec<_>>();
        let bytes = self
            .streams
            .iter()
            .map(|s| s.stored.video_bytes)
            .sum::<u64>();
        let (watts, n) = self.battery;
        let [signals, timers] = self.desktop.waits();
        let paths = self
            .streams
            .iter()
            .map(|s| &s.codec.info)
            .collect::<Vec<_>>();
        json!({"path":self.desktop.path,"size":self.desktop.sizes,"hevc":self.streams[0].hevc,
            "ms":millis,"cpu":(self.cpu>=0.&&cpu>=0.).then_some(cpu),"loops":self.cycles,
            "signals":signals-self.warm[0],"timers":timers-self.warm[1],"encoders":paths,"samples":self.samples,"sent":self.submitted,"reuse":self.reused,
            "committed":self.counts().0,"peakCpu":self.budget.p95().map(|_|self.budget.peak),
            "bytes":bytes,"peaks":self.peak,"copy":self.device.copy_peak(),"lanes":lanes,
            "p95":pct(&self.latencies),"age":(!self.ages.is_empty()).then(||pct(&self.ages)),
            "lag":self.lag,"skew":self.skew,"watts":(n>0).then(||watts/n as f64)})
    }
    pub fn finish(&mut self, db: &Archive, diag: &mut Value) -> Res<()> {
        if !self.guarded {
            return Err(crate::privacy::BLOCKED.to_owned());
        }
        let end = now();
        let mut result = Ok(());
        for (m, s) in self.streams.iter_mut().enumerate() {
            if let Err(e) = s.pump(db, true) {
                result = result.and(Err(e));
            }
            // Attempt both drains even if closing the first interval
            // fails. Keep the first error for the tray diagnosis.
            result = result.and(s.stored.close(
                db,
                m as _,
                health::stop_boundary(self.previous, end),
            ));
        }
        self.measure(diag);
        let (stored, pending) = self.counts();
        if result.is_ok()
            && (stored != self.submitted
                || pending != 0
                || self.submitted + self.reused != u64::from(self.samples) * self.displays() as u64)
        {
            result = Err("采集核对不一致，请检查采集统计".into());
        }
        for i in 0..self.streams.len() {
            let a = self.desktop.stats(i);
            diag[format!("采集统计 {}", i + 1)] = json!(format!(
                "取帧 {} · 拷贝 {} · 入库 {} · 脏区 {} · 移动 {} · 指针 {} · 超时 {} · 受保护 {}",
                a[0], a[1], self.streams[i].stored.committed, a[2], a[3], a[5], a[7], a[11]
            ));
        }
        result
    }
}
pub struct Replay {
    playback: Option<native::Playback>,
    pub info: String,
    durations: VecDeque<f64>,
}
impl Replay {
    pub fn new() -> Res<Self> {
        Ok(Self {
            playback: None,
            info: String::new(),
            durations: VecDeque::new(),
        })
    }
    fn worker(&mut self) -> Res<&mut native::Playback> {
        // A removed device can be recreated without closing the overlay.
        if self.playback.as_ref().is_some_and(|p| !p.is_bound()) {
            self.playback = None;
        }
        if self.playback.is_none() {
            self.playback = Some(native::Playback::new()?);
        }
        Ok(self.playback.as_mut().unwrap())
    }
    pub fn text(&mut self, db: &Archive, m: i64, t: i64, id: i64, idx: &mut Indexer) -> Res<()> {
        let c = db.clip(m, t)?;
        let pixels = self.worker()?.read(db, m, &c)?;
        idx.manual(m as usize, c.t, c.size, pixels, id)
    }
    pub fn frame(
        &mut self,
        db: &Archive,
        m: i64,
        t: i64,
        thumb: bool,
        id: i64,
        fast: bool,
    ) -> Res<Value> {
        #[cfg(feature = "acceptance")]
        crate::archive::timing::reset();
        let start = Instant::now();
        let c = db.clip(m, t)?;
        let label = if fast && !thumb {
            self.worker()?.frame_fast(db, m, &c, id, start)?
        } else {
            self.worker()?.frame(db, m, &c, thumb, id, start)?
        };
        #[cfg(feature = "acceptance")]
        crate::archive::timing::finish(start);
        if let Some(path) = label {
            self.info = path;
        }
        self.durations
            .push_back(start.elapsed().as_secs_f64() * 1000.);
        if self.durations.len() > 300 {
            self.durations.pop_front();
        }
        let stats = native::replay_stats();
        let info = format!(
            "{} · 取帧 P95 {:.1} ms · 直通 {} / 回读 {} / 命中 {} · 纹理 {:.1} / {:.1} MiB · 顺序续解 {} / 回退 {} · 省送 {} 包",
            self.info,
            pct(&self.durations),
            stats.direct,
            stats.staged,
            stats.hits,
            stats.bytes as f64 / 1048576.,
            stats.budget as f64 / 1048576.,stats.sequential,stats.retries,stats.avoided
        );
        Ok(
            json!({"type":"frame","id":id,"m":m,"at":c.t,"thumb":thumb,"decoder":info,
                 "direct":stats.direct,"staged":stats.staged,"hits":stats.hits,"bytes":stats.bytes,
                 "cancelled":stats.cancelled,"decodeMs":stats.decode_ms,"warp":stats.warps,"failure":stats.failure}),
        )
    }
}
