//! A live DXGI/WGC session and its independent E pipelines. Never share textures across threads.
use crate::{
    archive::{Archive, Sample, Size},
    border::Border,
    native::{self, Codec, Decoder, Desktop, Device, Texture},
    now, ocr,
};
use lifeos::{is_idr, Res};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    rc::Rc,
    sync::mpsc::{self, Receiver, SyncSender},
    time::{Duration, Instant},
};
extern "C" {
    #[link_name = "monitors"]
    fn monitor_count() -> i32;
    fn battery_watts() -> f64;
}
type Scan = (i64, i64, Size, Vec<u8>);
pub struct Indexer {
    tx: SyncSender<Scan>,
    rx: Receiver<(i64, i64, Res<String>)>,
    pub status: String,
    last: [i64; 2],
    pub enabled: bool,
}
impl Indexer {
    pub fn new(enabled: bool) -> Self {
        let (tx, jobs) = mpsc::sync_channel::<Scan>(0);
        let (done, rx) = mpsc::channel();
        std::thread::spawn(move || {
            extern "C" {
                fn mta() -> i32;
                fn uninit();
            }
            if unsafe { mta() } == 0 {
                return;
            }
            while let Ok((m, t, (w, h), pixels)) = jobs.recv() {
                let res = ocr::recognize(w as _, h as _, &pixels);
                if done.send((m, t, res)).is_err() {
                    break;
                }
            }
            unsafe { uninit() }
        });
        Self {
            tx,
            rx,
            enabled,
            last: [0, 0],
            status: "等待采样".into(),
        }
    }
    fn offer(&mut self, m: usize, t: i64, size: Size, tex: &Texture) {
        if !self.enabled || t - self.last[m] < 20000 {
            return;
        }
        if let Ok(pix) = tex.pixels(size) {
            if self.tx.try_send((m as _, t, size, pix)).is_ok() {
                self.last[m] = t
            }
        }
    }
    pub fn collect(&mut self, db: &Archive) -> Res<()> {
        for (m, t, out) in self.rx.try_iter() {
            if !self.enabled {
                continue;
            }
            self.status = match out {
                Ok(text) => {
                    db.annotate(m, t, &text)?;
                    format!("已识别 · {} 字", text.chars().count())
                }
                Err(e) => e,
            }
        }
        Ok(())
    }
}
struct Stream {
    codec: Codec,
    tex: Rc<Texture>,
    size: Size,
    hevc: bool,
    pending: VecDeque<Sample>,
    previous: Option<i64>,
    key: Option<i64>,
    idr_request: i64,
    video_bytes: u64,
    committed: u64,
}
impl Stream {
    fn new(device: &Device, size: Size, hevc: bool) -> Res<Self> {
        // A machine must have a Windows decoder for the codec it will record.
        drop(Decoder::open(device, size, hevc)?);
        Ok(Self {
            codec: Codec::open(device, size, hevc)?,
            tex: device.alloc(size)?,
            size,
            hevc,
            pending: VecDeque::new(),
            previous: None,
            key: None,
            idr_request: 0,
            video_bytes: 0,
            committed: 0,
        })
    }
    fn packet(&mut self, db: &Archive, pkt: Vec<u8>) -> Res<()> {
        let s = self.pending.pop_front().ok_or("硬编输出与采样数不一致")?;
        if is_idr(&pkt, self.hevc) {
            self.key = Some(s.t)
        }
        let key = self.key.ok_or("首包没有可独立解码的 IDR")?;
        db.store(&s, key, self.previous, &pkt)?;
        self.committed += 1;
        self.video_bytes += pkt.len() as u64;
        self.previous = Some(s.t);
        Ok(())
    }
    fn pump(&mut self, db: &Archive, drain: bool) -> Res<()> {
        while let Some(packet) = self.codec.poll(drain)? {
            self.packet(db, packet)?
        }
        if drain && !self.pending.is_empty() {
            return Err("编码器排空后缺包".into());
        }
        Ok(())
    }
    fn tick(
        &mut self,
        device: &Device,
        desktop: &Desktop,
        db: &mut Archive,
        i: usize,
        t: i64,
    ) -> Res<bool> {
        let active = desktop.take(i, self.tex.clone())?;
        if !active && self.idr_request != 0 {
            if let Some(s) = self.pending.back_mut() {
                s.until = t + 2000
            } else if let Some(p) = self.previous {
                db.extend(i as _, p, t + 2000)?;
            }
            return Ok(false);
        }
        // If a driver ignores the key request, begin a new encoder stream rather than allow an unbounded chain.
        if self
            .key
            .is_some_and(|key| self.idr_request > key && t - self.idr_request >= 4000)
        {
            self.pump(db, true)?;
            if self.key.is_some_and(|key| self.idr_request > key) {
                self.codec = Codec::open(device, self.size, self.hevc)?;
                self.key = None;
                self.idr_request = t;
            }
        }
        if self.idr_request != 0 && t - self.idr_request >= 60000 {
            self.codec.force_key();
            self.idr_request = t;
        }
        if self.idr_request == 0 {
            self.idr_request = t
        }
        if self.pending.len() > 32 {
            return Err("硬件编码队列未返回数据".into());
        }
        let app = native::app(db, i)?;
        self.pending.push_back(Sample {
            m: i as _,
            t,
            until: t + 2000,
            app,
            size: self.size,
            hevc: self.hevc,
        });
        if let Some(pkt) = self.codec.submit(&self.tex)? {
            self.packet(db, pkt)?
        }
        Ok(true)
    }
}
pub struct Recorder {
    streams: Vec<Stream>,
    desktop: Desktop,
    device: Device,
    second: Option<Device>,
    next: Instant,
    last_poll: Instant,
    start: Instant,
    cpu: f64,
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
            "编码引擎采样峰值",
            "屏幕 2",
            "本段视频净量",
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
        let desktop = Desktop::open(
            &device,
            second.as_ref(),
            path,
            border.granted(),
            &mut border.screens,
        )?;
        let pick = |i| {
            if i == 1 {
                second.as_ref().unwrap_or(&device)
            } else {
                &device
            }
        };
        let build = |hv| {
            desktop
                .sizes
                .iter()
                .enumerate()
                .map(|(i, s)| Stream::new(pick(i), *s, hv))
                .collect::<Res<Vec<_>>>()
        };
        let streams = match build(true) {
            Ok(s) => {
                diag["编码格式"] = json!("HEVC · CQ 82");
                diag.as_object_mut().unwrap().remove("HEVC 不可用");
                s
            }
            Err(e) => {
                diag["HEVC 不可用"] = json!(e);
                diag["编码格式"] = json!("H.264 · CQ 82");
                build(false).map_err(|e| format!("Windows 硬编或解码器不可用 · {e}"))?
            }
        };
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
        let start = Instant::now();
        Ok(Self {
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
            cpu: native::cpu(),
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
    pub fn due(&self) -> bool {
        Instant::now() >= self.next
    }
    pub fn wait(&self) -> Duration {
        if self.desktop.path != 3 {
            return Duration::ZERO;
        }
        let d = self.next.saturating_duration_since(Instant::now());
        if self.streams.iter().any(|s| !s.pending.is_empty()) {
            d.min(Duration::from_millis(60))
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
        if self.desktop.path != 3 {
            self.desktop.pump(
                self.next
                    .saturating_duration_since(Instant::now())
                    .as_nanos()
                    .div_ceil(1_000_000)
                    .min(35) as i32,
            )?;
        }
        if super::cancelled() {
            return Ok(());
        }
        if self.last_poll.elapsed() >= Duration::from_millis(60) {
            self.last_poll = Instant::now();
            for s in &mut self.streams {
                if !s.pending.is_empty() {
                    s.pump(db, false)?
                }
            }
            if self.streams.iter().all(|s| s.pending.is_empty()) {
                idx.collect(db)?;
            }
        }
        if !self.due() || (lab && self.samples >= 30) {
            return Ok(());
        }
        let t = now();
        let before = Instant::now();
        if self.previous > 0 && (!(1..5000).contains(&(t - self.previous))) {
            return Err("采样时钟中断，重新连接".into());
        }
        self.previous = t;
        self.lag = self
            .lag
            .max(before.saturating_duration_since(self.next).as_secs_f64() * 1000.);
        self.next = before + Duration::from_secs(2);
        let mut changed = [false; 2];
        for (i, s) in self.streams.iter_mut().enumerate() {
            let device = if i == 1 {
                self.second.as_ref().unwrap_or(&self.device)
            } else {
                &self.device
            };
            changed[i] = s.tick(device, &self.desktop, db, i, t)?;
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
        for (i, s) in self.streams.iter().enumerate() {
            if changed[i] {
                idx.offer(i, t, s.size, &s.tex)
            }
        }
        let mut live = self.device.counters();
        if let Some(other) = &self.second {
            let more = other.counters();
            if more[1] >= 0. && live[1] >= 0. {
                live[1] += more[1]
            } else {
                live[1] = -1.
            }
        }
        if lab {
            let watts = unsafe { battery_watts() };
            if watts > 0. {
                self.battery.0 += watts;
                self.battery.1 += 1;
            }
        }
        for (p, v) in self.peak.iter_mut().zip(live) {
            *p = p.max(v)
        }
        if !lab && self.samples % 5 == 1 {
            self.measure(diag);
        }
        Ok(())
    }
    fn measure(&self, diag: &mut Value) {
        let secs = self.start.elapsed().as_secs_f64();
        let cpu = (native::cpu() - self.cpu)
            / secs.max(0.01)
            / 10.
            / std::thread::available_parallelism().map_or(1, usize::from) as f64;
        let mb = self.streams.iter().map(|s| s.video_bytes).sum::<u64>() as f64 / 1048576.;
        diag["本段视频净量"] = json!(if secs >= 60.0 {
            format!("{mb:.2} MiB · 折算 {:.1} MiB/h", mb * 3600. / secs)
        } else {
            format!("{mb:.2} MiB")
        });
        diag["本段时长"] = json!(format!("{secs:.0} s"));
        if secs >= 2. {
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
        let bytes = self.streams.iter().map(|s| s.video_bytes).sum::<u64>();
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
            "bytes":bytes,"peaks":self.peak,"copy":self.device.copy_peak(),"lanes":lanes,
            "p95":pct(&self.latencies),"age":(!self.ages.is_empty()).then(||pct(&self.ages)),
            "lag":self.lag,"skew":self.skew,"watts":(n>0).then(||watts/n as f64)})
    }
    pub fn finish(&mut self, db: &Archive, diag: &mut Value) -> Res<()> {
        let end = now();
        let mut result = Ok(());
        for (m, s) in self.streams.iter_mut().enumerate() {
            if let Err(e) = s.pump(db, true) {
                result = Err(e)
            }
            if let Some(p) = s.previous {
                db.extend(m as _, p, end.min(self.previous + 2000).max(p + 1))?
            }
        }
        self.measure(diag);
        for i in 0..self.streams.len() {
            let a = self.desktop.stats(i);
            diag[format!("采集统计 {}", i + 1)] = json!(format!(
                "取帧 {} · 拷贝 {} · 入库 {} · 脏区 {} · 移动 {} · 指针 {} · 超时 {} · 受保护 {}",
                a[0], a[1], self.streams[i].committed, a[2], a[3], a[5], a[7], a[11]
            ));
        }
        result
    }
}
pub struct Replay {
    dec: Option<Decoder>,
    device: Device,
    cache: VecDeque<((i64, i64, bool), String)>,
    pub info: String,
    durations: VecDeque<f64>,
}
impl Replay {
    pub fn new() -> Res<Self> {
        Ok(Self {
            dec: None,
            device: Device::open(cfg!(test))?,
            cache: VecDeque::new(),
            info: String::new(),
            durations: VecDeque::new(),
        })
    }
    fn decode(&mut self, db: &Archive, m: i64, c: &crate::archive::Clip) -> Res<Vec<u8>> {
        if !self
            .dec
            .as_ref()
            .is_some_and(|d| d.size == c.size && d.hevc == c.hevc)
        {
            self.dec = Some(Decoder::open(&self.device, c.size, c.hevc)?)
        }
        let d = self.dec.as_mut().unwrap();
        match d.read(db, m, c) {
            Ok(p) => {
                self.info = d.info.clone();
                Ok(p)
            }
            Err(e) => {
                self.dec = None;
                Err(e)
            }
        }
    }
    pub fn text(&mut self, db: &Archive, m: i64, t: i64) -> Res<String> {
        let c = db.clip(m, t)?;
        let pixels = self.decode(db, m, &c)?;
        let text = ocr::recognize(c.size.0 as _, c.size.1 as _, &pixels)?;
        db.annotate(m, c.t, &text)?;
        Ok(text)
    }
    pub fn frame(&mut self, db: &Archive, m: i64, t: i64, thumb: bool, id: i64) -> Res<Value> {
        let start = Instant::now();
        let c = db.clip(m, t)?;
        let k = (m, c.t, thumb);
        let data = if let Some((_, v)) = self.cache.iter().find(|v| id >= 0 && v.0 == k) {
            v.clone()
        } else {
            let pixels = self.decode(db, m, &c)?;
            let img = native::image(&pixels, c.size.0 as _, c.size.1 as _, thumb)?;
            while !self.cache.is_empty()
                && (self.cache.len() >= 12
                    || self.cache.iter().map(|(_, v)| v.len()).sum::<usize>() + img.len()
                        > 12000000)
            {
                self.cache.pop_front();
            }
            if id >= 0 {
                self.cache.push_back((k, img.clone()));
            }
            img
        };
        self.durations
            .push_back(start.elapsed().as_secs_f64() * 1000.);
        if self.durations.len() > 300 {
            self.durations.pop_front();
        }
        let info = format!(
            "{} · 取帧 P95 {:.1} ms / {} 次",
            self.info,
            pct(&self.durations),
            self.durations.len()
        );
        Ok(json!({"type":"frame","id":id,"at":c.t,"image":data,"decoder":info}))
    }
}
