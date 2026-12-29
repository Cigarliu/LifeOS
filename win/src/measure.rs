//! Opt-in, read-only replay measurement. Only elapsed intervals, numeric
//! counters and a bounded decoder diagnostic enter the report.
use crate::{
    background::native::{folder, memory, processes, ticks},
    playback, telemetry,
};
use std::{
    cell::RefCell,
    fmt::Write,
    sync::{
        atomic::{AtomicBool, Ordering::SeqCst},
        Mutex,
    },
};
use windows::Win32::{
    Foundation::ERROR_IO_PENDING,
    Graphics::Dwm::DwmFlush,
    System::{
        SystemInformation::GetTickCount64,
        Threading::{
            GetActiveProcessorCount, GetCurrentProcess, GetCurrentProcessId, ALL_PROCESSOR_GROUPS,
        },
    },
};

static STRESS: AtomicBool = AtomicBool::new(false);
#[no_mangle]
pub extern "C" fn benchmark_stress() {
    STRESS.store(true, SeqCst);
}
#[derive(Default, Clone, Copy)]
struct Requests {
    count: usize,
    sql: f64,
    decrypt: f64,
    rest: f64,
}
struct Probe {
    totals: Requests,
    durations: [f64; 8192],
    retry: [String; 2],
}
static PROBE: Mutex<Probe> = Mutex::new(Probe {
    totals: Requests {
        count: 0,
        sql: 0.,
        decrypt: 0.,
        rest: 0.,
    },
    durations: [0.; 8192],
    retry: [String::new(), String::new()],
});
fn probe() -> std::sync::MutexGuard<'static, Probe> {
    PROBE.lock().unwrap_or_else(|e| e.into_inner())
}
#[no_mangle]
pub unsafe extern "C" fn benchmark_retry(lane: i32, kind: i32, detail: *const u8) {
    if !(0..=1).contains(&lane) {
        return;
    }
    let mut text = String::from(match kind {
        1 => "MFT",
        2 => "预读上限",
        3 => "帧序号",
        _ => "输入或读取",
    });
    if matches!(kind, 1 | 2) {
        text.push_str(" · ");
        if !detail.is_null() {
            for i in 0..255 {
                let c = *detail.add(i);
                if c == 0 {
                    break;
                }
                if (b' '..=b'~').contains(&c) && !matches!(c, b'<' | b'>' | b'&') {
                    text.push(c as char);
                }
            }
        }
    }
    let p = &mut probe().retry[lane as usize];
    if p.is_empty() {
        *p = text;
    }
}
#[no_mangle]
pub extern "C" fn benchmark_frame(sql: f64, decrypt: f64, rest: f64) {
    let mut p = probe();
    let i = p.totals.count;
    if i < p.durations.len() {
        p.durations[i] = sql + decrypt + rest;
    }
    p.totals.sql += sql;
    p.totals.decrypt += decrypt;
    p.totals.rest += rest;
    p.totals.count += 1;
}
fn cpu_time() -> f64 {
    ticks(unsafe { GetCurrentProcess() }).map_or(-1., |v| v as f64 / 10000.)
}
fn cpu_share(initial: f64, wall: f64) -> f64 {
    let n = unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) };
    let end = cpu_time();
    if n != 0 && initial >= 0. && end >= initial && wall > 0. {
        (end - initial) * 100. / n as f64 / wall
    } else {
        -1.
    }
}
fn percentile(x: &[f64], q: f64) -> f64 {
    if x.is_empty() {
        return -1.;
    }
    let mut v = x.to_vec();
    v.sort_unstable_by(f64::total_cmp);
    v[(q * v.len() as f64).ceil() as usize - 1]
}
fn stats() -> playback::Stats {
    let mut out = playback::Stats::default();
    unsafe {
        playback::pb_stats(&mut out);
    }
    out
}
fn textures() -> [u64; 3] {
    let mut out = [0; 3];
    unsafe {
        playback::pb_test_texture_stats(out.as_mut_ptr());
    }
    out
}

#[repr(C)]
pub struct MeasurementUi {
    now: extern "C" fn() -> f64,
    frame_at: extern "C" fn(i32, i64) -> i64,
    segment: extern "C" fn(i32, usize, *mut i64, *mut i64),
    times: [*const i64; 2],
    counts: [usize; 2],
    runs: [usize; 2],
    pos: i64,
    front_at: [i64; 2],
    reveal: u64,
    present: u64,
    trace: [u64; 4],
    last_draw: f64,
    pair_ready: f64,
    ready: f64,
    feedback: f64,
    milestones: [f64; 6],
    width: i32,
    height: i32,
    lane: i32,
    open: bool,
    locked: bool,
    entered: bool,
    timeline: bool,
    cover: bool,
    have: bool,
    painted: bool,
    reused: bool,
    playing: bool,
    complete: bool,
    dirty: bool,
    front: [bool; 2],
    failure: [bool; 2],
}
const _: () = assert!(size_of::<MeasurementUi>() == 256);
impl MeasurementUi {
    fn time(&self) -> f64 {
        (self.now)()
    }
    fn span(&self, m: i32, i: usize) -> (i64, i64) {
        let (mut a, mut b) = (0, 0);
        (self.segment)(m, i, &mut a, &mut b);
        (a, b)
    }
    fn frames(&self, at: i64) -> [i64; 2] {
        [(self.frame_at)(0, at), (self.frame_at)(1, at)]
    }
    fn times(&self, i: usize) -> &[i64] {
        if self.counts[i] == 0 {
            return &[];
        }
        // The bridge lends these immutable vectors for one synchronous step.
        unsafe { std::slice::from_raw_parts(self.times[i], self.counts[i]) }
    }
}
#[derive(Clone, Copy, PartialEq, Default)]
enum Phase {
    #[default]
    Open,
    Seek,
    Drag,
    Prime,
    Play,
    Done,
}
#[derive(Default)]
struct Session {
    phase: Phase,
    started: f64,
    issued: f64,
    cpu0: f64,
    wall0: f64,
    cpu_ops: f64,
    cpu_play: f64,
    play_time: f64,
    drag_rate: f64,
    ui_rate: f64,
    pair_rate: f64,
    possible: f64,
    last_present: f64,
    peak_ws: f64,
    private_bytes: f64,
    sampled: f64,
    longest: f64,
    drag_wall: f64,
    phase_commit: [f64; 6],
    processes: i32,
    width: i32,
    height: i32,
    frame_count: i32,
    pairs: i32,
    loops: i32,
    drags_with_change: i32,
    first: i64,
    end: i64,
    target: i64,
    prev: [i64; 2],
    source: [i64; 2],
    source_at: i64,
    have_telemetry: bool,
    software: bool,
    process_failure: bool,
    decode_error: bool,
    pdh: u32,
    gpu: telemetry::Sample,
    feedback: Vec<f64>,
    ready: Vec<f64>,
    warm: Vec<f64>,
    seeks: Vec<f64>,
    drags: Vec<f64>,
    delta: Vec<f64>,
    milestones: [Vec<f64>; 6],
    first_decoder: Vec<f64>,
    drag_decode: Vec<f64>,
    drag_submit: Vec<f64>,
    drag_flush: Vec<f64>,
    private_open: Vec<f64>,
    pair_intervals: Vec<f64>,
    private_play: Vec<f64>,
    private_times: Vec<f64>,
    before_requests: Requests,
    before_textures: [u64; 3],
    before_trace: [u64; 4],
    before_inputs: u64,
    last_slot: i32,
    last_pair: f64,
    wrapping: bool,
    reused: i32,
    updates: [i32; 2],
    prior_frame: [i64; 2],
    before_present: u64,
    drag_presents: u64,
    cycles: usize,
    stress: bool,
    seed: u32,
}
impl Session {
    fn new(started: f64) -> Self {
        let stress = STRESS.load(SeqCst);
        Self {
            started,
            cpu0: -1.,
            cpu_ops: -1.,
            cpu_play: -1.,
            drag_rate: -1.,
            ui_rate: -1.,
            pair_rate: -1.,
            possible: -1.,
            peak_ws: -1.,
            private_bytes: -1.,
            sampled: -1000.,
            phase_commit: [-1.; 6],
            processes: -1,
            pdh: ERROR_IO_PENDING.0,
            last_slot: -1,
            cycles: if stress { 100 } else { 6 },
            stress,
            seed: 0x5a7c30fb,
            ..Default::default()
        }
    }
    // Adjacent app segments on either screen belong to one continuous span.
    fn overlap(&mut self, ui: &MeasurementUi) {
        let (mut start, mut stop) = (-1, -1);
        let (mut i, mut j) = (0, 0);
        while i < ui.runs[0] && j < ui.runs[1] {
            let (a, b) = ui.span(0, i);
            let (c, d) = ui.span(1, j);
            let (x, y) = (a.max(c), b.min(d));
            if y > x {
                if x > stop {
                    start = x;
                }
                stop = y;
                if y - start >= self.end - self.first {
                    self.first = start;
                    self.end = y;
                }
            }
            if b < d {
                i += 1;
            } else {
                j += 1;
            }
        }
    }
    fn process_sample(&mut self) {
        let pid = unsafe { GetCurrentProcessId() };
        let mut n = 1;
        if processes(|e| {
            if e.th32ParentProcessID == pid {
                n += 1;
            }
            true
        }) {
            self.processes = self.processes.max(n);
        } else {
            self.process_failure = true;
        }
    }
    fn sample(&mut self, ui: &MeasurementUi, force: bool, slot: i32) {
        if !force && ui.time() - self.sampled < 180. {
            return;
        }
        self.sampled = ui.time();
        if slot >= 0 {
            self.last_slot = slot;
        }
        if let Some(mem) = memory(unsafe { GetCurrentProcess() }) {
            self.peak_ws = self.peak_ws.max(mem.PeakWorkingSetSize as f64 / 1048576.);
            let commit = mem.PrivateUsage as f64 / 1048576.;
            self.private_bytes = self.private_bytes.max(commit);
            let phase = &mut self.phase_commit[self.phase as usize];
            *phase = phase.max(commit);
            if slot >= 0 {
                self.private_times.push(self.sampled - self.wall0);
                self.private_play.push(commit);
            }
        }
        let v = telemetry::poll();
        if v.status != ERROR_IO_PENDING.0 {
            self.pdh = v.status;
        }
        self.have_telemetry |= v.status == 0;
        let g = &mut self.gpu;
        g.dedicated = g.dedicated.max(v.dedicated);
        g.shared = g.shared.max(v.shared);
        g.decode = g.decode.max(v.decode);
        g.processing = g.processing.max(v.processing);
        g.copy = g.copy.max(v.copy);
        g.gpu3d = g.gpu3d.max(v.gpu3d);
    }
    fn matched(&self, ui: &MeasurementUi) -> bool {
        ui.complete
            && !ui.dirty
            && ui.last_draw >= self.issued
            && ui.front == [true, true]
            && ui.front_at.iter().all(|&v| v >= 0)
            && ui.frames(self.target) == ui.front_at
    }
    fn move_to(&mut self, ui: &MeasurementUi, target: i64) -> i32 {
        self.target = target;
        self.before_present = ui.present;
        3
    }
    fn seek(&mut self, ui: &MeasurementUi) -> i32 {
        self.seed = self.seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let target = self.first
            + ((self.end - self.first - 1) as f64 * (self.seed as f64 / 4294967296.)) as i64;
        self.move_to(ui, target);
        2
    }
    fn count_source(&mut self, ui: &MeasurementUi, to: i64) {
        if to <= self.source_at {
            return;
        }
        for i in 0..2 {
            let times = ui.times(i);
            self.source[i] += (times.partition_point(|&v| v <= to)
                - times.partition_point(|&v| v <= self.source_at))
                as i64;
        }
        self.source_at = to;
    }
    fn run(&mut self, ui: &MeasurementUi) -> i32 {
        if self.phase == Phase::Done {
            return 0;
        }
        if !ui.open || ui.locked {
            return self.report(ui, "测试已取消");
        }
        let now = ui.time();
        if now - self.started > 168000. {
            return self.report(ui, "超过测试时限");
        }
        if !ui.entered || !ui.timeline {
            return 0;
        }
        self.sample(ui, false, -1);
        if self.phase == Phase::Open {
            if ui.cover || unsafe { GetTickCount64() }.wrapping_sub(ui.reveal) < 220 {
                return 0;
            }
            self.width = ui.width;
            self.height = ui.height;
            if !ui.have {
                return self.report(ui, "未找到可用历史，请先在 LifeOS 中记录双屏画面");
            }
            if !ui.front[usize::from(ui.lane == 1)] {
                return self.report(ui, "首次回放未能取得有效画面");
            }
            for (values, v) in self.milestones.iter_mut().zip(ui.milestones) {
                values.push(v);
            }
            self.reused += ui.reused as i32;
            let d = stats().first_decoder_ms;
            if d > 0. {
                self.first_decoder.push(d);
            }
            if let Some(mem) = memory(unsafe { GetCurrentProcess() }) {
                self.private_open.push(mem.PrivateUsage as f64 / 1048576.);
            }
            self.ready.push(ui.ready);
            if ui.painted {
                self.feedback.push(ui.feedback);
            }
            if self.ready.len() > 1 {
                self.warm.push(ui.ready);
            }
            self.software |= stats().warps != 0;
            self.process_sample();
            if self.ready.len() < self.cycles {
                return 1;
            }
            self.overlap(ui);
            self.longest = (self.end - self.first) as f64;
            if self.end - self.first < 246000 {
                return self.report(
                    ui,
                    "连续双屏历史不足 4 分 06 秒，无法完成 40 步双屏拖动。建议先记录至少 31 分钟",
                );
            }
            telemetry::telemetry_start();
            self.cpu0 = cpu_time();
            self.wall0 = ui.time();
            self.phase = Phase::Seek;
            self.seek(ui);
            return 6;
        }
        if self.phase != Phase::Play {
            if !self.matched(ui) {
                if now - self.issued > 8000. {
                    self.decode_error = true;
                    return self.report(ui, "双屏画面未按时就绪");
                }
                return 0;
            }
            let pre_flush = ui.time();
            if unsafe { DwmFlush() }.is_err() {
                return self.report(ui, "DWM 刷新失败");
            }
            let now = ui.time();
            if self.phase == Phase::Seek {
                self.seeks.push(now - self.issued);
                if self.seeks.len() < 20 {
                    return self.seek(ui);
                }
                self.phase = Phase::Prime;
                return self.move_to(ui, self.first);
            }
            if self.phase == Phase::Prime && self.drags.is_empty() {
                self.prev = ui.front_at;
                self.phase = Phase::Drag;
                self.drag_wall = ui.time();
                return self.move_to(ui, self.first + 6000);
            }
            if self.phase == Phase::Drag {
                if ui.pair_ready >= self.issued && ui.pair_ready <= ui.last_draw {
                    self.drag_decode.push(ui.pair_ready - self.issued);
                    self.drag_submit.push(ui.last_draw - ui.pair_ready);
                }
                self.drag_presents += ui.present.wrapping_sub(self.before_present);
                self.drag_flush.push(now - pre_flush);
                self.drags.push(now - self.issued);
                if self.prev[0] != ui.front_at[0] && self.prev[1] != ui.front_at[1] {
                    self.drags_with_change += 1;
                }
                self.prev = ui.front_at;
                if self.drags.len() < 40 {
                    return self.move_to(ui, self.target + 6000);
                }
                self.drag_rate = 40000. / (now - self.drag_wall);
                self.cpu_ops = cpu_share(self.cpu0, now - self.wall0);
                self.phase = Phase::Prime;
                return self.move_to(ui, self.first);
            }
            self.process_sample();
            self.sample(ui, true, -1);
            self.prev = ui.front_at;
            self.prior_frame = self.prev;
            self.source_at = self.first;
            self.delta.reserve(2400);
            self.phase = Phase::Play;
            self.pair_intervals.reserve(1000);
            self.private_play.reserve(31);
            self.private_times.reserve(31);
            self.before_requests = probe().totals;
            self.before_inputs = stats().submitted;
            self.before_textures = textures();
            self.before_trace = ui.trace;
            self.cpu0 = cpu_time();
            self.wall0 = ui.time();
            self.last_present = self.wall0;
            self.last_pair = self.wall0;
            self.sample(ui, true, 0);
            return 4;
        }
        if ui.last_draw <= self.last_present {
            return 0;
        }
        self.frame_count += 1;
        self.delta.push(ui.last_draw - self.last_present);
        self.last_present = ui.last_draw;
        self.play_time = self.last_present - self.wall0;
        let slot = 30.min((self.play_time / 1000.) as i32);
        if slot > self.last_slot {
            self.sample(ui, true, slot);
        }
        if ui.failure.contains(&true) {
            self.decode_error = true;
            return self.report(ui, "播放期间解码失败");
        }
        if self.wrapping && ui.front.contains(&true) {
            self.wrapping = false;
        }
        if !self.wrapping && ui.pos < self.end {
            let [a, b] = ui.front_at;
            let at = a.max(b).max(self.first);
            if ui.front != [true, true]
                || at > ui.pos
                || a < self.prior_frame[0]
                || b < self.prior_frame[1]
                || ui.frames(at) != ui.front_at
            {
                self.decode_error = true;
                return self.report(ui, "双屏提前呈现、回退或时间不一致");
            }
            for i in 0..2 {
                if ui.front_at[i] > self.prior_frame[i] {
                    self.updates[i] += 1;
                    self.prior_frame[i] = ui.front_at[i];
                }
            }
            if self.prev[0] < a && self.prev[1] < b {
                self.pairs += 1;
                self.prev = ui.front_at;
                self.pair_intervals.push(self.last_present - self.last_pair);
                self.last_pair = self.last_present;
            }
        }
        self.count_source(ui, ui.pos.min(self.end - 1));
        let possible = self.source[0].min(self.source[1]);
        if self.pairs as i64 > possible {
            self.decode_error = true;
            return self.report(ui, "双屏换画超出素材上限");
        }
        if self.play_time >= 30000. {
            self.cpu_play = cpu_share(self.cpu0, self.play_time);
            self.ui_rate = 1000. * self.frame_count as f64 / self.play_time;
            self.pair_rate = 1000. * self.pairs as f64 / self.play_time;
            self.possible = 1000. * possible as f64 / self.play_time;
            return self.report(ui, "已完成双屏实测");
        }
        if !ui.playing || ui.pos >= self.end - 1 {
            self.loops += 1;
            self.wrapping = true;
            self.prev = ui.frames(self.first);
            self.prior_frame = self.prev;
            self.target = self.first;
            self.source_at = self.first;
            return 5;
        }
        0
    }

    fn report(&mut self, ui: &MeasurementUi, reason: &str) -> i32 {
        let played = self.phase == Phase::Play;
        self.phase = Phase::Done;
        let (all, retry, request_p95) = {
            let p = probe();
            // A trace overflow invalidates the percentile. Do not sample
            // just the fast prefix when more than 8192 requests completed.
            let p95 = p
                .durations
                .get(self.before_requests.count..p.totals.count)
                .map_or(-1., |v| percentile(v, 0.95));
            (p.totals, p.retry.clone(), p95)
        };
        let pool = textures();
        let stats = stats();
        self.sample(ui, true, -1);
        self.process_sample();
        let completed = self.play_time >= 30000. && !self.decode_error;
        let mut rows = Rows::default();
        let initial = self.ready.first().copied().unwrap_or(-1.);
        let hot = percentile(&self.warm, 0.95);
        let first = percentile(&self.feedback, 1.);
        let p95 = percentile(&self.drags, 0.95);
        let gap = percentile(&self.delta, 1.);
        let size = folder()
            .and_then(|p| std::fs::metadata(p.join("LifeOS.exe")).ok())
            .map_or(-1., |m| m.len() as f64);
        rows.row(
            "首次视觉反馈 · 最慢",
            first,
            "ms",
            "≤ 50",
            self.feedback.len() == self.cycles,
            first <= 50.,
            2,
        );
        rows.row(
            "进程内首次打开 · 首帧",
            initial,
            "ms",
            "≤ 300",
            !self.ready.is_empty(),
            initial <= 300.,
            2,
        );
        rows.row(
            "连续重开 · P95",
            hot,
            "ms",
            "≤ 150",
            self.warm.len() + 1 == self.cycles,
            hot <= 150.,
            2,
        );
        rows.row(
            "进程与直接子进程 · 抽样",
            self.processes as f64,
            "个",
            "1",
            completed && !self.process_failure,
            self.processes == 1,
            0,
        );
        rows.row(
            "工作集峰值",
            self.peak_ws,
            "MiB",
            "≤ 200",
            completed,
            self.peak_ws <= 200.,
            2,
        );
        rows.row(
            "私有提交 · 抽样峰值",
            self.private_bytes,
            "MiB",
            "≤ 350",
            completed,
            self.private_bytes <= 350.,
            2,
        );
        rows.row(
            "呼出成功次数",
            self.ready.len() as f64,
            "次",
            if self.stress { "100" } else { "6" },
            true,
            self.ready.len() == self.cycles,
            0,
        );
        for (name, peak) in [
            "呼出阶段私有提交峰值",
            "随机定位私有提交峰值",
            "双屏拖动私有提交峰值",
            "定位首帧私有提交峰值",
            "持续回放私有提交峰值",
        ]
        .into_iter()
        .zip(self.phase_commit)
        {
            rows.info(name, peak, "MiB", 2);
        }
        if let (Some(&start), Some(&end)) = (self.private_play.first(), self.private_play.last()) {
            rows.info("播放起始私有提交", start, "MiB", 2);
            rows.info(
                "播放逐秒私有提交 P95",
                percentile(&self.private_play, 0.95),
                "MiB",
                2,
            );
            rows.info("播放末次私有提交", end, "MiB", 2);
        }
        rows.row(
            "回放私有提交采样",
            self.private_play.len() as f64,
            "次",
            "31",
            completed,
            self.private_play.len() == 31,
            0,
        );
        rows.info("图形设备复用", self.reused as f64, "次", 0);
        if let (Some(&start), Some(&end)) = (self.private_open.first(), self.private_open.last()) {
            rows.info("首轮私有提交", start, "MiB", 2);
            rows.info("末轮私有提交", end, "MiB", 2);
            if self.stress && self.private_open.len() == self.cycles {
                rows.info(
                    "第 10 轮至末轮私有提交增长",
                    (end - self.private_open[9]).max(0.),
                    "MiB",
                    2,
                );
            }
        }
        rows.info(
            "首个 MFT 初始化 P95",
            percentile(&self.first_decoder, 0.95),
            "ms",
            2,
        );
        rows.info(
            "目标双屏就绪 P95",
            percentile(&self.drag_decode, 0.95),
            "ms",
            2,
        );
        rows.info(
            "双屏就绪至提交 P95",
            percentile(&self.drag_submit, 0.95),
            "ms",
            2,
        );
        rows.info(
            "提交后等待 DWM P95",
            percentile(&self.drag_flush, 0.95),
            "ms",
            2,
        );
        rows.info("拖动总提交次数", self.drag_presents as f64, "次", 0);
        let avg = |v: f64, n: usize| if n > 0 { v / n as f64 } else { -1. };
        rows.info("成功取帧请求", all.count as f64, "次", 0);
        rows.info("每请求 · SQLite 查询均值", avg(all.sql, all.count), "ms", 3);
        rows.info(
            "每请求 · DPAPI 解密均值",
            avg(all.decrypt, all.count),
            "ms",
            3,
        );
        rows.info(
            "每请求 · 解码、缓存与其余处理均值",
            avg(all.rest, all.count),
            "ms",
            3,
        );
        rows.info("定位与拖动 CPU", self.cpu_ops, "%", 2);
        rows.info("60× 回放 CPU", self.cpu_play, "%", 2);
        if played {
            let before = self.before_requests;
            let n = all.count - before.count;
            let (sql, decrypt, rest) = (
                all.sql - before.sql,
                all.decrypt - before.decrypt,
                all.rest - before.rest,
            );
            rows.info("播放成功取帧请求", n as f64, "次", 0);
            rows.info("播放每请求 · SQLite 查询均值", avg(sql, n), "ms", 3);
            rows.info("播放每请求 · DPAPI 解密均值", avg(decrypt, n), "ms", 3);
            rows.info(
                "播放每请求 · 解码、缓存与其余处理均值",
                avg(rest, n),
                "ms",
                3,
            );
            rows.info(
                "播放每请求 · 总耗时均值",
                avg(sql + decrypt + rest, n),
                "ms",
                3,
            );
            rows.info("播放每请求 · 总耗时 P95", request_p95, "ms", 3);
            let diff = |end: u64, start: u64| end.checked_sub(start).map_or(-1., |v| v as f64);
            let packets = diff(stats.submitted, self.before_inputs);
            rows.info("播放实际输入压缩包", packets, "包", 0);
            rows.info(
                "播放每请求 · 输入压缩包",
                if packets >= 0. { avg(packets, n) } else { -1. },
                "包",
                3,
            );
            rows.info(
                "播放新建纹理",
                diff(pool[0], self.before_textures[0]),
                "张",
                0,
            );
            rows.info(
                "播放复用纹理",
                diff(pool[1], self.before_textures[1]),
                "次",
                0,
            );
            rows.row(
                "纹理缓存及输出峰值",
                pool[2] as f64 / 1048576.,
                "MiB",
                "≤ 96",
                completed && pool[2] > 0,
                pool[2] <= 96 << 20,
                2,
            );
            for (i, name) in [
                "播放预取",
                "到期呈现",
                "延迟超过一个采样周期",
                "追赶时跳过过期目标",
            ]
            .iter()
            .enumerate()
            {
                rows.info(
                    name,
                    diff(ui.trace[i], self.before_trace[i]),
                    if i == 3 { "次" } else { "组" },
                    0,
                );
            }
        }
        rows.info("随机双屏定位 P50", percentile(&self.seeks, 0.5), "ms", 2);
        rows.info("随机双屏定位 P95", percentile(&self.seeks, 0.95), "ms", 2);
        rows.info("双屏拖动 P50", percentile(&self.drags, 0.5), "ms", 2);
        let drag_complete = self.drags.len() == 40 && self.drags_with_change == 40;
        rows.row(
            "双屏拖动 P95",
            p95,
            "ms",
            "≤ 33.3",
            drag_complete,
            p95 <= 33.3,
            2,
        );
        rows.row(
            "双屏拖动吞吐",
            self.drag_rate,
            "步/s",
            "≥ 45",
            drag_complete,
            self.drag_rate >= 45.,
            2,
        );
        rows.info(
            "双屏均变化的拖动步数",
            self.drags_with_change as f64,
            "/ 40",
            0,
        );
        rows.row(
            "持续播放时长",
            self.play_time / 1000.,
            "s",
            "≥ 30",
            self.play_time > 0.,
            completed,
            2,
        );
        rows.info("素材时间戳更新上限", self.possible, "组/s", 2);
        rows.info("双屏同步换画次数", self.pairs as f64, "组", 0);
        rows.info(
            "同步换画间隔 P95",
            percentile(&self.pair_intervals, 0.95),
            "ms",
            2,
        );
        rows.info(
            "同步换画最长间隔",
            percentile(&self.pair_intervals, 1.),
            "ms",
            2,
        );
        rows.info(
            "末次同步换画至测量结束",
            if played {
                self.last_present - self.last_pair
            } else {
                -1.
            },
            "ms",
            2,
        );
        for (name, n) in ["主屏实际换画", "副屏实际换画"]
            .into_iter()
            .zip(self.updates)
        {
            rows.info(
                name,
                if self.play_time > 0. {
                    n as f64 * 1000. / self.play_time
                } else {
                    -1.
                },
                "帧/s",
                2,
            );
        }
        // Only synthetic low-delay AVC GOPs guarantee sequential reuse.
        for (name, v, unit, limit, pass) in [
            (
                "顺序续解",
                stats.sequential,
                "次",
                "> 0",
                stats.sequential > 0,
            ),
            ("解码回退重试", stats.retries, "次", "0", stats.retries == 0),
            (
                "相对逐帧重解少送",
                stats.avoided,
                "包",
                "> 0",
                stats.avoided > 0,
            ),
        ] {
            if self.stress {
                rows.row(name, v as f64, unit, limit, completed, pass, 0);
            } else {
                rows.info(name, v as f64, unit, 0);
            }
        }
        for (i, issue) in retry.iter().enumerate() {
            if !issue.is_empty() {
                let _ = write!(
                    rows.body,
                    "<tr><td>屏 {} 首次续解回退</td><td colspan='3'>{issue}</td></tr>",
                    i + 1
                );
            }
        }
        rows.info("实际输入压缩包", stats.submitted as f64, "包", 0);
        rows.info("末次纹理缓存预算", stats.budget as f64 / 1048576., "MiB", 2);
        rows.row(
            "60× 双屏同步换画",
            self.pair_rate,
            "组/s",
            "≥ 28",
            completed && self.possible >= 28. && self.loops == 0,
            self.pair_rate >= 28.,
            2,
        );
        rows.row(
            "UI 提交频率",
            self.ui_rate,
            "Hz",
            "≥ 58",
            completed,
            self.ui_rate >= 58.,
            2,
        );
        rows.info("UI 提交间隔 P95", percentile(&self.delta, 0.95), "ms", 2);
        rows.row(
            "UI 最长提交间隔",
            gap,
            "ms",
            "≤ 33.3",
            completed,
            gap <= 33.3,
            2,
        );
        let software = self.software || stats.warps != 0;
        let counted = stats.direct + stats.staged;
        rows.row(
            "D3D11 设备",
            software as i32 as f64,
            "WARP",
            "0",
            !self.ready.is_empty(),
            !software,
            0,
        );
        rows.row(
            "纹理直通率",
            if counted > 0 {
                100. * stats.direct as f64 / counted as f64
            } else {
                -1.
            },
            "%",
            "100",
            completed && !software,
            stats.staged == 0 && stats.direct > 0,
            2,
        );
        rows.info("D3D11 处理", stats.direct as f64, "次", 0);
        rows.info("CPU 回退", stats.staged as f64, "次", 0);
        rows.info("缓存驻留纹理", stats.bytes as f64 / 1048576., "MiB", 2);
        rows.row(
            "专用显存峰值",
            self.gpu.dedicated,
            "MiB",
            "须有效",
            completed && self.have_telemetry,
            true,
            2,
        );
        rows.row(
            "共享显存峰值",
            self.gpu.shared,
            "MiB",
            "须有效",
            completed && self.have_telemetry,
            true,
            2,
        );
        rows.info("Video Decode 峰值", self.gpu.decode, "%", 2);
        rows.info("Video Processing 峰值", self.gpu.processing, "%", 2);
        rows.info("3D 峰值", self.gpu.gpu3d, "%", 2);
        rows.info("Copy 峰值", self.gpu.copy, "%", 2);
        rows.row(
            "便携正式版体积",
            size,
            "B",
            "≤ 10,485,760",
            size > 0.,
            size <= 10485760.,
            0,
        );

        let mut html = String::from(
            r#"<!doctype html><html lang="zh-CN"><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>LifeOS 0.6.7 · 双屏回放</title><style>
body{margin:0 auto;max-width:850px;padding:44px 4vw;background:#f2f5fa;color:#18273d;font:15px/1.7 "Segoe UI","Microsoft YaHei",sans-serif}
h1{font-size:30px;letter-spacing:-.6px;margin:12px 0}small,p,details{color:#50647e}table{border-collapse:collapse;width:100%;background:white;border-radius:13px;overflow:hidden;font-variant-numeric:tabular-nums}
td,th{padding:10px 14px;text-align:right;border-bottom:1px solid #e7edf5}th{background:#233655;color:#fff}td:first-child,th:first-child{text-align:left}.ok{color:#007658}.na{color:#935909}.bad{color:#c23924}summary{cursor:pointer;margin-top:22px}details{overflow-wrap:anywhere}
</style><small>LifeOS 0.6.7　/　Windows 原生回放　/　只读实测</small><h1>双屏回放表现</h1>"#,
        );
        html.push_str(if self.stress {
            "<p>隔离压力测试 · 合成 1080p AVC 双轨，每屏 930 帧，重复短 GOP。未读取个人历史。</p>"
        } else {
            "<p>个人历史 · 最长连续双屏片段，只读播放。</p>"
        });
        let status = if rows.fail > 0 {
            "存在未达标项"
        } else if rows.missing > 0 {
            "仍有指标待验证"
        } else {
            "本页性能门槛已通过"
        };
        let _=write!(html,"<b>{reason} · {status}</b><p>{} 项通过　{} 项未通过　{} 项待验证</p><p>画布 {} × {}　最长双屏重叠 {} s　回放循环 {} 次　PDH 末次状态 {}　GPU 转换 HRESULT {}</p><table><tr><th>测量项目</th><th>本机结果</th><th>目标</th><th>判定</th></tr>{}</table>",
            rows.pass,rows.fail,rows.missing,self.width,self.height,fmt(self.longest/1000.,1),self.loops,self.pdh,stats.failure,rows.body);
        html.push_str("<p>未导出画面、识别文本、应用名或历史时间。首次打开计时从创建回溯界面开始，不含操作系统启动进程。重开会释放画面与解码器，短时复用图形设备。展开的首帧里程碑从发起呼出累计，不能相加。每次定位前清空纹理缓存。定位与拖动等待双屏目标画面提交及 DWM 刷新，拖动每步前进 6 秒。CPU 按全机归一化。</p><p>60× 播放统计实际提交的 UI 帧与左右屏时间戳均有变化的已提交画面，无法证明物理显示器逐帧扫描。静态画面复用、双屏连续历史不足 30 分钟导致循环、或源素材更新上限低于目标时，相关指标仅供参考。引擎利用率按当前进程每秒采样，缺少某类引擎实例不代表占用为零。设备直通率仅反映目标画面转换。本页只评估前台性能，完整验收另需视觉、交互、后台与长期稳定性测试。</p>");
        for (label, values) in [
            ("反馈", &self.feedback),
            ("就绪", &self.ready),
            ("随机定位", &self.seeks),
            ("双屏拖动", &self.drags),
            ("播放 UI 间隔", &self.delta),
            ("同步换画间隔", &self.pair_intervals),
            ("私有提交采样偏移", &self.private_times),
            ("回放逐秒私有提交", &self.private_play),
            ("设备就绪", &self.milestones[0]),
            ("时间轴就绪", &self.milestones[1]),
            ("申请首帧", &self.milestones[2]),
            ("画布就绪", &self.milestones[3]),
            ("首画面解码就绪", &self.milestones[4]),
            ("首画面提交", &self.milestones[5]),
            ("拖动至双屏就绪", &self.drag_decode),
            ("拖动提交阶段", &self.drag_submit),
            ("等待桌面合成", &self.drag_flush),
        ] {
            let unit = if label == "回放逐秒私有提交" {
                "MiB"
            } else {
                "ms"
            };
            let _ = write!(
                html,
                "<details><summary>{label} · {} 个样本（{unit}）</summary>",
                values.len()
            );
            for &v in values {
                let _ = write!(html, "{} ", fmt(v, 3));
            }
            html.push_str("</details>");
        }
        html.push_str("<p>播放每请求仅统计连续播放期间完成的成功请求，含预取与缓存命中。全程每请求均值还包含呼出、定位和拖动。输入包计数按解码器提交计，边界上可能有未完成的请求。纹理峰值统计最后一次打开时的缓存和解码目标，不含已移出缓存但仍被引用的纹理。同步换画间隔从播放开始计至每次双屏共同更新的提交。逐秒私有提交按启动点及此后各秒首次提交抽样，附实际偏移，未采到的点不补值。阶段峰值仍按约 180 ms 采样。拖动等待包含提交后的 DwmFlush。</p>");
        if !self.private_open.is_empty() {
            html.push_str("<details><summary>每次打开私有提交（MiB）</summary>");
            for &v in &self.private_open {
                let _ = write!(html, "{} ", fmt(v, 2));
            }
            html.push_str("</details>");
        }
        html.push_str("</html>");
        let path = if self.stress {
            "LifeOS-067-stress.html"
        } else {
            "LifeOS-067-results.html"
        };
        if std::fs::write(path, html).is_ok() {
            -1
        } else {
            -2
        }
    }
}

fn fmt(value: f64, precision: usize) -> String {
    if value < 0. || !value.is_finite() {
        "缺测".into()
    } else {
        format!("{value:.precision$}")
    }
}
#[derive(Default)]
struct Rows {
    body: String,
    pass: u32,
    fail: u32,
    missing: u32,
}
impl Rows {
    fn row(
        &mut self,
        name: &str,
        value: f64,
        unit: &str,
        limit: &str,
        covered: bool,
        within: bool,
        precision: usize,
    ) {
        let (class, label) = if !covered || value < 0. || !value.is_finite() {
            self.missing += 1;
            ("na", "待验证")
        } else if within {
            self.pass += 1;
            ("ok", "通过")
        } else {
            self.fail += 1;
            ("bad", "未通过")
        };
        let _=write!(self.body,"<tr><td>{name}</td><td>{} {unit}</td><td>{limit}</td><td class='{class}'>{label}</td></tr>",fmt(value,precision));
    }
    fn info(&mut self, name: &str, value: f64, unit: &str, precision: usize) {
        let _ = write!(
            self.body,
            "<tr><td>{name}</td><td>{} {unit}</td><td colspan='2'>{}</td></tr>",
            fmt(value, precision),
            if value < 0. { "缺测" } else { "观察项" }
        );
    }
}

thread_local! {static SESSION:RefCell<Option<Session>>=const{RefCell::new(None)};}
#[no_mangle]
pub extern "C" fn benchmark_issued(now: f64) {
    SESSION.with_borrow_mut(|s| {
        if let Some(s) = s {
            s.issued = now;
        }
    });
}
#[no_mangle]
pub unsafe extern "C" fn benchmark_step(ui: *const MeasurementUi, target: *mut i64) -> i32 {
    let (Some(ui), Some(target)) = (ui.as_ref(), target.as_mut()) else {
        return -2;
    };
    SESSION.with_borrow_mut(|slot| {
        let s = slot.get_or_insert_with(|| Session::new(ui.time()));
        let command = s.run(ui);
        *target = s.target;
        command
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn incomplete_or_nonfinite_metrics_remain_unverified() {
        let mut rows = Rows::default();
        rows.row("test", 1., "ms", "", false, true, 2);
        rows.row("test", f64::NAN, "ms", "", true, false, 2);
        rows.row("test", 5., "ms", "", true, false, 2);
        rows.row("test", 0., "ms", "", true, true, 2);
        assert_eq!((rows.pass, rows.fail, rows.missing), (1, 1, 2));
        assert_eq!(percentile(&[], 0.95), -1.);
        let points: Vec<_> = (1..=120).rev().map(f64::from).collect();
        assert_eq!(percentile(&points, 0.95), 114.);
    }
}
