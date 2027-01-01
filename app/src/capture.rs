//! One owner-thread recording session. Both lanes share one privacy decision.
//! The platform controls GPU resources and clocks, the session owns scheduling,
//! fallback, encoder queues, archive coverage and OCR admission.
mod telemetry;
mod viewer;
use lifeos_core::adaptive;
pub use viewer::Viewer;
#[cfg(all(windows, feature = "acceptance"))]
#[path = "hevc_check.rs"]
mod hevc_check;
pub use crate::indexing::Indexer;
use crate::{
    archive::{Archive, Sample, Size},
    health::{self, OutputWatch, PERIOD},
    platform::{self, Capture, Format, Reconfigure, Telemetry},
};
#[cfg(all(windows, feature = "acceptance"))]
pub use hevc_check::{hevc_check, hevc_child};
use lifeos::{is_idr, Res};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};
#[cfg(windows)]
pub type Recorder = Session<platform::System>;
#[cfg(windows)]
pub type Replay = Viewer<platform::FrameSink>;
#[cfg(all(windows, feature = "acceptance"))]
type Stream = Lane<platform::System>;

struct Lane<M: Capture> {
    codec: M::Encoder,
    tex: M::Surface,
    size: Size,
    hevc: bool,
    idr_request: i64,
    idle_drained: bool,
    adaptive: adaptive::Adaptive,
    stored: Stored,
}
// The FIFO stays separate from the encoder so that we can borrow an encoded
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
    fn packet(&mut self, db: &Archive, pkt: &[u8], instant: impl FnOnce() -> Instant) -> Res<()> {
        if self.failed {
            return Err("编码流缺包，已停止写入".into());
        }
        // encoder has consumed this output. Until commit succeeds, the FIFO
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
        self.watch.committed(!self.pending.is_empty(), instant());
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
impl<M: Capture> Lane<M> {
    fn new(device: &M::Device, size: Size, hevc: bool, peer: Option<&Self>) -> Res<Self> {
        // Probe the matching decoder before opening the encoder.
        Ok(Self {
            codec: platform::pipeline::<M>(
                device,
                size,
                Format::from_hevc(hevc),
                peer.map(|s| &s.codec),
            )?,
            tex: M::surface(device, size)?,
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
            let packet = match M::poll(&mut self.codec, drain) {
                Ok(Some(packet)) => packet,
                Ok(None) => break,
                Err(e) => {
                    // The encoder may have consumed a packet before reporting the
                    // error. Never assign later drain output to that FIFO head.
                    self.stored.failed = true;
                    return result.and(Err(e));
                }
            };
            // Even if the write failed during the final drain, release all
            // remaining encoder outputs without publishing any dependent frames.
            if drain && self.stored.failed {
                continue;
            }
            result = self.stored.packet(db, packet.as_ref(), M::instant);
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
        device: &M::Device,
        (active, damage): (bool, Option<u32>),
        foreground: Option<M::Foreground>,
        db: &mut Archive,
        i: usize,
        t: i64,
    ) -> Res<bool> {
        if !active && self.idr_request != 0 {
            self.adaptive.observe(None, false, false);
            // A look-ahead encoder can wait forever for one more input on a
            // quiet display. Flush this lane once, not the whole recorder.
            if self.stored.watch.flush_quiet(M::instant()) {
                M::limit_idle_drain(&mut self.codec);
                self.pump(db, true)?;
                self.idle_drained = true;
            }
            if let Some(s) = self.stored.pending.back_mut() {
                s.until = t + PERIOD
            }
            // Committed tails are extended by the session after both ticks.
            return Ok(false);
        }
        if self.idle_drained {
            M::restart(&mut self.codec, device, Format::from_hevc(self.hevc))?;
            self.adaptive.reset(true);
            self.stored.key = None;
            self.idr_request = 0;
            self.idle_drained = false;
        }
        self.prepare(device, db, damage, t)?;
        let app = M::save_app(db, foreground.ok_or("缺少屏幕应用标识")?)?;
        self.submit(db, i, t, app)?;
        Ok(true)
    }
    fn prepare(
        &mut self,
        device: &M::Device,
        db: &Archive,
        damage: Option<u32>,
        t: i64,
    ) -> Res<()> {
        // If a driver ignores the key request, begin a new encoder stream rather than allow an unbounded chain.
        if self
            .stored
            .key
            .is_some_and(|key| self.idr_request > key && t - self.idr_request >= 4000)
        {
            self.pump(db, true)?;
            // Drain is terminal, even if the requested IDR arrived during
            // the drain. Never try to submit to a drained hardware encoder.
            M::restart(&mut self.codec, device, Format::from_hevc(self.hevc))?;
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
                M::reconfigure(&mut self.codec, q)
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
                    M::restart(&mut self.codec, device, Format::from_hevc(self.hevc))?;
                    self.adaptive.reset(true);
                    self.stored.key = None;
                    self.idr_request = t;
                }
            }
        }
        if due && self.idr_request != t {
            M::request_key(&mut self.codec);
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
        self.stored.watch.submit(M::instant());
        match M::submit(&mut self.codec, &self.tex) {
            Ok(Some(pkt)) => self.stored.packet(db, pkt.as_ref(), M::instant)?,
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
fn guard_state<M: Capture>() -> Res<u64> {
    M::guard().map_err(|_| crate::privacy::BLOCKED.to_owned())
}
fn verify_state(before: u64, after: Res<u64>) -> Res<()> {
    if after.ok() == Some(before) {
        Ok(())
    } else {
        Err(crate::privacy::BLOCKED.to_owned())
    }
}
pub struct Session<M: Capture + Telemetry> {
    guarded: bool,
    pump_owner: u64,
    streams: Vec<Lane<M>>,
    desktop: M::Display,
    device: M::Device,
    second: Option<M::Device>,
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
    pair_extensions: u64,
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
impl<M: Capture + Telemetry> Session<M> {
    pub fn open(diag: &mut Value, permission: &mut M::Access, options: M::Options) -> Res<Self> {
        let baseline = M::footprint();
        let (device, second) = M::devices(&options)?;
        for old in [
            "本段平均 CPU",
            "后台 CPU",
            "采集线程累计 CPU",
            "编码引擎采样峰值",
            "屏幕 1",
            "屏幕 2",
            "编码格式",
            "HEVC 不可用",
            "HEVC 自适应",
            "采集",
            "WGC 最小间隔",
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
        diag["图形设备"] = json!(M::device_name(&device));
        if let Some(gpu) = second.as_ref() {
            diag["第二显卡"] = json!(M::device_name(gpu))
        } else {
            diag.as_object_mut().unwrap().remove("第二显卡");
        }
        M::recheck(&options, permission);
        let owner = guard_state::<M>()?;
        let desktop = M::display(&device, second.as_ref(), options, permission)?;
        verify_state(owner, guard_state::<M>())?;
        let sizes = M::sizes(&desktop);
        if !(1..=2).contains(&sizes.len()) {
            return Err("仅支持一块或两块屏幕".into());
        }
        let pick = |i| {
            if i == 1 {
                second.as_ref().unwrap_or(&device)
            } else {
                &device
            }
        };
        let build = |hv| {
            let mut streams = Vec::with_capacity(sizes.len());
            for (i, &size) in sizes.iter().enumerate() {
                let next = Lane::<M>::new(pick(i), size, hv, streams.first())?;
                streams.push(next);
            }
            Ok::<_, String>(streams)
        };
        let (streams, fallback) = platform::negotiate(|f| build(f.hevc()))?;
        if let Some(e) = fallback {
            diag["HEVC 不可用"] = json!(e);
            diag["编码格式"] = json!("H.264");
        } else {
            diag["编码格式"] = json!("HEVC");
        }
        M::describe(&desktop, &streams[0].codec, diag);
        for (i, s) in streams.iter().enumerate() {
            diag[format!("屏幕 {}", i + 1)] = json!(format!(
                "{} × {} · {}",
                s.size.0,
                s.size.1,
                M::encoder_name(&s.codec)
            ))
        }
        let start = M::instant();
        Ok(Self {
            guarded: true,
            pump_owner: owner,
            streams,
            warm: M::waits(&desktop),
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
            memory: [baseline, M::footprint()],
            cpu: M::cpu(),
            cpu_mark: M::cpu(),
            cpu_at: start,
            stages: [0; 3],
            budget: Default::default(),
            processors: std::thread::available_parallelism().map_or(1, usize::from),
            last_poll: start,
            previous: 0,
            reused: 0,
            pair_extensions: 0,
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
            && self.next.saturating_duration_since(M::instant()) >= Duration::from_millis(750)
    }
    pub fn gap_start(&self, at: i64) -> i64 {
        if self.previous > 0 {
            health::stop_boundary(self.previous, at)
        } else {
            at
        }
    }
    pub fn privacy_cut(&self, db: &Archive, at: i64) -> Res<()> {
        M::track(&self.desktop, false);
        db.commit_batch(|| {
            for (i, stream) in self.streams.iter().enumerate() {
                if let Some(t) = stream.stored.previous {
                    db.truncate_sample(i as _, t, at)?;
                }
            }
            Ok(())
        })
    }
    pub fn due(&self) -> bool {
        M::instant() >= self.next
    }
    pub fn wait(&self) -> Duration {
        if M::pump_budget(&self.desktop).is_some() {
            return Duration::ZERO;
        }
        let now = M::instant();
        let until_sample = self.next.saturating_duration_since(now);
        let d = until_sample
            .min(Duration::from_secs(1).saturating_sub(now.saturating_duration_since(self.cpu_at)));
        if self.streams.iter().any(|s| !s.stored.pending.is_empty()) {
            // The first check usually reaps the submitted packet. Bound the
            // polling cost of delayed drivers without scheduling video late.
            let poll = if until_sample > Duration::from_millis(1750) {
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
        if M::instant().saturating_duration_since(self.cpu_at) >= Duration::from_secs(1) {
            let at = M::instant();
            let cpu = M::cpu();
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
        if let Some(budget) = M::pump_budget(&self.desktop) {
            self.guarded = false;
            let before = guard_state::<M>()?;
            if before != self.pump_owner {
                return Err(crate::privacy::BLOCKED.to_owned());
            }
            let pumped = M::pump(
                &self.desktop,
                self.next
                    .saturating_duration_since(M::instant())
                    .min(budget),
            );
            verify_state(before, guard_state::<M>())?;
            scope = Some(before);
            self.guarded = true;
            pumped?;
        }
        if M::cancelled() {
            return Ok(());
        }
        let capture = self.due() && (!lab || self.samples < 30);
        let before = M::instant();
        let cpu0 = capture.then(crate::budget::thread_ms).flatten();
        let mut frames = [(false, None); 2];
        let mut foreground = [None, None];
        let mut permission = 0;
        if capture {
            self.guarded = false;
            let identity = match scope {
                Some(value) => value,
                None => guard_state::<M>()?,
            };
            if identity == 0 && !lab {
                permission = crate::continuity::generation();
            }
            M::track(&self.desktop, permission % 2 == 1);
            // Keep potentially slow window/process lookups out of the gap
            // between the two snapshots. Both labels stay inside the guard.
            let first = M::instant();
            let taken = self.streams.iter().enumerate().try_for_each(|(i, s)| {
                if i == 1 {
                    let delta = M::instant().saturating_duration_since(first);
                    self.skew = self.skew.max(delta.as_secs_f64() * 1000.);
                }
                frames[i] = M::take(&self.desktop, i, s.tex.clone())?;
                Ok::<(), String>(())
            });
            if taken.is_ok() && !M::cancelled() {
                for (i, s) in self.streams.iter().enumerate() {
                    if frames[i].0 || s.idr_request == 0 {
                        foreground[i] = Some(M::foreground(i));
                    }
                }
            }
            verify_state(identity, guard_state::<M>())?;
            self.guarded = true;
            taken?;
            if M::cancelled() {
                return Ok(());
            }
        }
        // Timestamp the approved sample before any potentially slow storage work.
        let t = if capture { M::wall_ms() } else { 0 };
        if capture && !health::contiguous(self.previous, t) {
            return Err("采样时钟中断，重新连接".into());
        }
        let mut result = Ok(());
        if M::instant().saturating_duration_since(self.last_poll) >= Duration::from_millis(60)
            || capture
        {
            self.last_poll = M::instant();
            for (lane, s) in self.streams.iter_mut().enumerate() {
                if !s.stored.pending.is_empty() {
                    if let Err(e) = s.pump(db, false) {
                        // This FIFO has lost an output. Still service the peer
                        // and preserve the first fault for session recovery.
                        result = result.and(Err(e));
                        continue;
                    }
                    // A due sample can unblock a look-ahead encoder.
                    if !capture && s.stored.watch.stalled(M::instant()) {
                        result =
                            result.and(Err(format!("屏幕 {} 编码输出停滞超过 6 秒", lane + 1)));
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
        if !capture || M::cancelled() {
            return result;
        }
        let prior = self.previous;
        self.previous = t;
        self.lag = self
            .lag
            .max(before.saturating_duration_since(self.next).as_secs_f64() * 1000.);
        // Absorb normal timer jitter without accumulating drift. After a
        // significant delay restart the cadence; never synthesize catch-up frames.
        if before.saturating_duration_since(self.next) > Duration::from_millis(100) {
            self.next = before;
        }
        self.next += Duration::from_millis(PERIOD as u64);
        let mut changed = [false; 2];
        let mut tails = [None, None];
        for (i, s) in self.streams.iter_mut().enumerate() {
            if s.stored.failed {
                continue;
            }
            let device = if i == 1 {
                self.second.as_ref().unwrap_or(&self.device)
            } else {
                &self.device
            };
            // Both snapshots are authorized. A lane-local encoder or write
            // failure must not discard the other lane's approved frame.
            match s.tick(device, frames[i], foreground[i].take(), db, i, t) {
                Ok(active) => changed[i] = active,
                Err(e) => {
                    // A new image was not accepted. Bound the previous image
                    // even if an early tick overlaps its provisional end.
                    s.stored.covered = s.stored.covered.min(t);
                    if let Some(pending) = s.stored.pending.back_mut().filter(|p| p.t < t) {
                        pending.until = pending.until.min(t);
                    }
                    result = result.and(Err(e));
                    continue;
                }
            }
            let age = M::stats(&self.desktop, i)[9];
            if age > 0 {
                self.ages.push_back((age - 1) as f64);
                if self.ages.len() > 1800 {
                    self.ages.pop_front();
                }
            }
            if changed[i] {
                self.submitted += 1;
            } else {
                self.reused += 1;
                if s.stored.pending.is_empty() {
                    tails[i] = s.stored.previous;
                }
            }
        }
        let end = t + PERIOD;
        let write = match tails {
            [Some(a), Some(b)] => db.extend_pair(a, b, end),
            [Some(a), None] => db.extend_idle(0, a, end),
            [None, Some(b)] => db.extend_idle(1, b, end),
            [None, None] => Ok(()),
        };
        if write.is_ok() {
            for (s, tail) in self.streams.iter_mut().zip(tails) {
                if tail.is_some() {
                    s.stored.covered = end;
                }
            }
            self.pair_extensions += u64::from(tails.iter().all(Option::is_some));
        }
        result.and(write)?;
        // The existing deadline, two privacy checks and both lane writes must
        // all succeed. No alternate wakeups or extra texture copies.
        if permission % 2 == 1 && !M::cancelled() && permission == crate::continuity::generation() {
            let signals = M::signals(&self.desktop, prior, t);
            if prior != 0 {
                crate::continuity::record(permission, prior, t, signals);
            }
        }
        self.samples += 1;
        self.latencies
            .push_back(M::instant().saturating_duration_since(before).as_secs_f64() * 1000.);
        if self.latencies.len() > 900 {
            self.latencies.pop_front();
        }
        let cpu1 = crate::budget::thread_ms();
        if let Some(i) = idx.choose(t, changed, self.streams.len(), &mut self.budget) {
            let s = &self.streams[i];
            idx.offer_rgb(i, t, changed[i], s.size, || M::rgb(&s.tex, s.size));
        }
        let cpu2 = crate::budget::thread_ms();
        // Keep ordinary memory readings at the existing cadence. The opt-in
        // lab samples all engines for our PID through a single PDH query,
        // including engines on the second adapter. Only VRAM is per adapter.
        if lab || self.samples % 5 == 1 {
            let mut live = M::counters(&self.device, lab);
            if let Some(other) = &self.second {
                let more = M::counters(other, false);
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
            let watts = M::watts();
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
    pub fn finish(&mut self, db: &Archive, diag: &mut Value) -> Res<()> {
        M::track(&self.desktop, false);
        if !self.guarded {
            return Err(crate::privacy::BLOCKED.to_owned());
        }
        let end = M::wall_ms();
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
            let a = M::stats(&self.desktop, i);
            diag[format!("采集统计 {}", i + 1)] = json!(format!(
                "取帧 {} · 拷贝 {} · 入库 {} · 脏区 {} · 移动 {} · 指针 {} · 超时 {} · 受保护 {}",
                a[0], a[1], self.streams[i].stored.committed, a[2], a[3], a[5], a[7], a[11]
            ));
        }
        result
    }
}
#[cfg(test)]
mod tests;
