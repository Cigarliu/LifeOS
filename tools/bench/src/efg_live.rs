use super::*;
#[path = "efg_ffi.rs"]
mod ffi;
use ffi::{Codec, Compare, Desktop, Device, Texture};
use std::{
    rc::Rc,
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};
static STOP: AtomicBool = AtomicBool::new(false);
#[link(name = "kernel32")]
extern "system" {
    fn SetConsoleCtrlHandler(cb: Option<unsafe extern "system" fn(u32) -> i32>, add: i32) -> i32;
}
unsafe extern "system" fn interrupt(kind: u32) -> i32 {
    if kind < 2 {
        STOP.store(true, Ordering::Relaxed);
        1
    } else {
        0
    }
}
fn check_stop() -> Res<()> {
    if STOP.load(Ordering::Relaxed) {
        Err("cancelled".into())
    } else {
        Ok(())
    }
}
fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.
}
struct Sample {
    tex: Rc<Texture>,
    mask: Vec<u8>,
    meta: [i32; 5],
}
impl Sample {
    fn coverage(&self) -> f64 {
        100. * self.meta[4] as f64 / self.mask.len() as f64
    }
    fn json(&self, changed: bool) -> Value {
        json!({"frames":self.meta[0],"rects":self.meta[1],"full":self.meta[2],"unknown":self.meta[3],"coverage":self.coverage(),"changed":changed})
    }
}
type Pair = [Sample; 2];
fn both<T>(mut f: impl FnMut(usize) -> Res<T>) -> Res<[T; 2]> {
    Ok([f(0)?, f(1)?])
}
struct Stats {
    start: Instant,
    last: Instant,
    cpu: f64,
    peak: [Option<f64>; 6],
    samples: usize,
}
impl Stats {
    fn start(d: &Device) -> Self {
        d.reset();
        d.counters(); // establish this phase's PDH baseline
        let mut s = Self {
            start: Instant::now(),
            last: Instant::now(),
            cpu: ffi::cpu(),
            peak: [None; 6],
            samples: 0,
        };
        s.poll(d);
        s
    }
    fn poll(&mut self, d: &Device) {
        let v = d.counters();
        if v[3] >= 0. {
            self.samples += 1
        }
        for (value, x) in self.peak.iter_mut().zip(v) {
            if x.is_finite() && x >= 0. {
                *value = Some(x.max(value.unwrap_or(0.)))
            }
        }
        self.last = Instant::now();
    }
    fn periodic(&mut self, d: &Device) {
        if self.last.elapsed() >= Duration::from_millis(475) {
            self.poll(d)
        }
    }
    fn finish(&mut self, d: &Device) -> Value {
        self.poll(d);
        let total = ms(self.start);
        let end = ffi::cpu();
        let cpu = (self.cpu >= 0. && end >= self.cpu).then_some(end - self.cpu);
        json!({"durationSec":total/1000.,"cpuMs":cpu,"cpuPct":cpu.map(|v|100.*v/total/processors() as f64),
        "ramMiB":self.peak[0],"vramMiB":self.peak[1],"gpuPct":self.peak[3],"encPct":self.peak[4],"samples":self.samples})
    }
}
// Pair boundaries are defined by a single consumer drain. Both textures are
// copied before the next drain, so processing one screen can't advance the other.
fn tick(
    desk: &Desktop,
    d: &Device,
    stats: &mut Stats,
    t: usize,
    tex: [Rc<Texture>; 2],
) -> Res<Pair> {
    let due = stats.start + Duration::from_millis((t + 1) as u64 * INTERVAL);
    while let Some(rem) = due.checked_duration_since(Instant::now()) {
        check_stop()?;
        desk.pump(rem.as_millis().clamp(1, 100) as i32)?;
        stats.periodic(d)
    }
    if due.elapsed() > Duration::from_millis(500) {
        return Err("采样超期 500 ms，请检查休眠或驱动阻塞".into());
    }
    desk.pump(0)?;
    both(|i| desk.take(i, Rc::clone(&tex[i])))
}
struct Gate {
    group: char,
    compare: Option<Compare>,
    reference: Option<Rc<Texture>>,
    kept: Vec<usize>,
    skipped: usize,
    filtered: usize,
    compared: usize,
    bypassed: usize,
    totals: [i64; 4],
    coverage: f64,
}
impl Gate {
    fn open(d: &Device, size: Size, group: char) -> Res<Self> {
        Ok(Self {
            group,
            compare: if group == 'E' {
                None
            } else {
                Some(Compare::new(d, size)?)
            },
            reference: None,
            kept: Vec::new(),
            skipped: 0,
            filtered: 0,
            compared: 0,
            bypassed: 0,
            totals: [0; 4],
            coverage: 0.,
        })
    }
    fn begin(&mut self, t: usize, s: &Sample) -> Res<Option<bool>> {
        for (count, add) in self.totals.iter_mut().zip(s.meta) {
            *count += i64::from(add)
        }
        if t > 0 {
            self.coverage += s.coverage()
        }
        let a = action(self.group, t == 0, s.meta[4] as usize, s.mask.len());
        match a {
            Action::Keep => Ok(Some(true)),
            Action::Bypass => {
                self.bypassed += 1;
                Ok(Some(true))
            }
            Action::Skip => {
                self.skipped += 1;
                Ok(Some(false))
            }
            Action::Full | Action::Sparse => {
                self.compared += 1;
                let cmp = self.compare.as_ref().ok_or("Missing comparison")?;
                let prev = self.reference.as_deref().ok_or("Missing baseline")?;
                cmp.submit(
                    prev,
                    &s.tex,
                    if a == Action::Sparse {
                        Some(&s.mask)
                    } else {
                        None
                    },
                )?;
                if a == Action::Full {
                    cmp.poll(true)
                } else {
                    Ok(None)
                }
            }
        }
    }
    fn end(&mut self, t: usize, s: &Sample, accept: bool) {
        if accept {
            self.reference = Some(s.tex.clone());
            self.kept.push(t);
        } else if s.meta[4] > 0 {
            self.filtered += 1
        }
    }
    fn result(&self, codec: &Codec, ticks: usize, truth: Option<&[bool]>) -> Res<Value> {
        if self.kept.len() + self.skipped + self.filtered != ticks {
            return Err("帧计数不守恒".into());
        }
        let qa = truth.map(|a| audit(&self.kept, a));
        Ok(
            json!({"encoder":codec.info,"bytes":codec.bits.bytes,"kept":self.kept.len(),"skipped":self.skipped,
        "filtered":self.filtered,"compared":self.compared,"bypassed":self.bypassed,"misses":qa.map(|a|a.0),
        "duplicates":qa.map(|a|a.1),"idrs":codec.bits.idrs,"frames":self.totals[0],"rects":self.totals[1],
        "full":self.totals[2],"unknown":self.totals[3],"coverage":self.coverage/(ticks-1).max(1) as f64,"selected":self.kept}),
        )
    }
}
// G queues both tile lists before any result readback. While waiting for
// the 4-byte flags, continue draining both WGC queues for the next interval.
fn decide(g: &mut [Gate; 2], t: usize, pair: &Pair, desk: Option<&Desktop>) -> Res<[bool; 2]> {
    let mut answer = both(|i| g[i].begin(t, &pair[i]))?;
    let mut polls = 0;
    while answer.iter().any(Option::is_none) {
        check_stop()?;
        for i in 0..2 {
            if answer[i].is_none() {
                answer[i] = g[i]
                    .compare
                    .as_ref()
                    .ok_or("Missing GPU decision")?
                    .poll(false)?
            }
        }
        if answer.iter().any(Option::is_none) {
            if let Some(d) = desk {
                d.pump(if polls < 12 { 0 } else { 1 })?
            } else if polls >= 12 {
                thread::sleep(Duration::from_millis(1))
            }
            if polls < 12 {
                thread::yield_now()
            }
            polls += 1;
        }
    }
    let accepted = answer.map(Option::unwrap);
    for i in 0..2 {
        g[i].end(t, &pair[i], accepted[i]);
    }
    Ok(accepted)
}
struct Trial {
    gates: [Gate; 2],
    codecs: [Codec; 2],
    decisions: Vec<f64>,
    submits: Vec<f64>,
    setup: f64,
}
impl Trial {
    fn new(d: &Device, sizes: &[Size], group: char) -> Res<Self> {
        let s = Instant::now();
        let gates = both(|i| Gate::open(d, sizes[i], group))?;
        let codecs =
            both(|i| Codec::open(d, sizes[i]).map_err(|e| format!("屏幕 {} · {e}", i + 1)))?;
        Ok(Self {
            gates,
            codecs,
            decisions: Vec::new(),
            submits: Vec::new(),
            setup: ms(s),
        })
    }
    fn push(&mut self, pair: &Pair, desk: Option<&Desktop>) -> Res<()> {
        let t = self.submits.len();
        let start = Instant::now();
        let accept = decide(&mut self.gates, t, pair, desk)?;
        self.decisions.push(ms(start));
        for i in 0..2 {
            if accept[i] {
                self.codecs[i].submit(&pair[i].tex)?
            }
        }
        self.submits.push(ms(start));
        Ok(())
    }
    fn finish(
        &mut self,
        d: &Device,
        mut stats: Stats,
        seconds: f64,
        truth: Option<&[Vec<bool>; 2]>,
    ) -> Res<Value> {
        let start = Instant::now();
        for i in 0..2 {
            self.codecs[i].drain(self.gates[i].kept.len())?
        }
        let drain = ms(start);
        let resources = stats.finish(d);
        let ticks = self.submits.len();
        let streams =
            both(|i| self.gates[i].result(&self.codecs[i], ticks, truth.map(|a| a[i].as_slice())))?;
        let bytes = self.codecs.iter().map(|c| c.bits.bytes).sum::<u64>();
        Ok(
            json!({"status":"ok","reason":"","ticks":ticks,"seconds":seconds,"bytes":bytes,
      "mibHour":bytes as f64*3600./seconds/1048576.,"setupMs":self.setup,"drainMs":drain,
      "submitP95":p95(&self.submits),"decisionP95":p95(&self.decisions),"resource":resources,"streams":streams}),
        )
    }
}
fn record(data: &mut Value, key: &str, group: char, r: Res<Value>) -> Res<()> {
    check_stop()?;
    let mut row = r.unwrap_or_else(|why| json!({"status":"error","reason":why}));
    row["group"] = json!(group);
    if row["status"] != "ok" {
        println!("  {group} · {}", row["reason"])
    }
    data[key].as_array_mut().unwrap().push(row);
    Ok(())
}
fn oracle(d: &Device, sizes: &[Size], pairs: &[Pair]) -> Res<[Vec<bool>; 2]> {
    let check = both(|i| ffi::Oracle::new(d, sizes[i]))?;
    let mut truth = [vec![], vec![]];
    for pair in pairs {
        check_stop()?;
        for i in 0..2 {
            truth[i].push(check[i].changed(&pair[i].tex)?)
        }
    }
    Ok(truth)
}
fn replay(
    d: &Device,
    group: char,
    sizes: &[Size],
    pairs: &[Pair],
    seconds: f64,
    truth: &[Vec<bool>; 2],
) -> Res<Value> {
    let mut run = Trial::new(d, sizes, group)?;
    let mut stats = Stats::start(d);
    for pair in pairs {
        check_stop()?;
        run.push(pair, None)?;
        stats.periodic(d)
    }
    run.finish(d, stats, seconds, Some(truth))
}
fn paired(
    d: &Device,
    data: &mut Value,
    save: &mut impl FnMut(&Value) -> Res<()>,
) -> Res<Vec<Size>> {
    let desk = Desktop::open(d, false)?;
    let sizes = desk.sizes.clone();
    data["dims"] = json!(sizes);
    // A bounded VRAM fixture gives all three encoders identical monitor
    // pixels, cadence and damage signals. Never spool to user storage.
    let pair_mib = sizes
        .iter()
        .map(|(w, h)| (*w as f64) * (*h as f64) * 4. / 1048576.)
        .sum::<f64>();
    let room = d.headroom();
    let cap = if room < 0. {
        512.
    } else {
        (room * 0.45).min(512.)
    };
    let ticks = TICKS.min((cap / pair_mib).floor() as usize);
    if ticks < 6 {
        return Err("可用显存不足以完成同源采样，关闭占用显存较大的程序后重试".into());
    }
    data["cacheMiB"] = json!(pair_mib * ticks as f64);
    let mut storage = Vec::with_capacity(ticks);
    for _ in 0..ticks {
        storage.push(both(|i| d.alloc(sizes[i]))?)
    }
    let mut pairs = Vec::with_capacity(ticks);
    let mut stats = Stats::start(d);
    for (idx, target) in storage.into_iter().enumerate() {
        pairs.push(tick(&desk, d, &mut stats, idx, target)?)
    }
    let seconds = stats.start.elapsed().as_secs_f64();
    data["pairedCapture"] = stats.finish(d);
    drop(desk);
    println!("双屏同源采样完成，共 {ticks} 对。正在校验并依次编码，期间不采集。");
    let truth = oracle(d, &sizes, &pairs)?;
    data["timeline"] = Value::Array(
        pairs
            .iter()
            .enumerate()
            .map(|(t, p)| json!([p[0].json(truth[0][t]), p[1].json(truth[1][t])]))
            .collect(),
    );
    save(data)?;
    for group in GROUPS {
        check_stop()?;
        let row = replay(d, group, &sizes, &pairs, seconds, &truth);
        record(data, "paired", group, row)?;
        save(data)?
    }
    Ok(sizes)
}
fn realtime(d: &Device, sizes: &[Size], group: char) -> Res<Value> {
    let mut run = Trial::new(d, sizes, group)?;
    // Two textures per monitor suffice. Never let a WGC copy overwrite
    // the last accepted sample, even after a long sequence of duplicates.
    let pool = both(|i| both(|_| d.alloc(sizes[i])))?;
    let desk = Desktop::open(d, false)?;
    if desk.sizes != sizes {
        return Err("显示器配置已经变化".into());
    }
    let mut stats = Stats::start(d);
    for t in 0..TICKS {
        let dst = both(|i| {
            let used = run.gates[i]
                .reference
                .as_ref()
                .is_some_and(|last| Rc::ptr_eq(last, &pool[i][0]));
            Ok(pool[i][usize::from(used)].clone())
        })?;
        let pair = tick(&desk, d, &mut stats, t, dst)?;
        run.push(&pair, Some(&desk))?;
    }
    let seconds = stats.start.elapsed().as_secs_f64();
    run.finish(d, stats, seconds, None)
}
pub fn run(data: &mut Value, save: &mut impl FnMut(&Value) -> Res<()>) -> Res<()> {
    unsafe {
        SetConsoleCtrlHandler(Some(interrupt), 1);
    }
    data["build"] = json!(ffi::build());
    if ffi::build() < 26100 {
        return Err("请在 Windows 11 24H2 或更高版本运行".into());
    }
    for _ in 0..50 {
        check_stop()?;
        thread::sleep(Duration::from_millis(100))
    }
    let d = Device::open(false)?;
    data["gpu"] = json!(d.name);
    println!("[1/4] 同源双屏采样 · 最长 60 秒，保持正常操作。");
    let sizes = paired(&d, data, save)?;
    for (n, group) in GROUPS.into_iter().enumerate() {
        check_stop()?;
        println!("[{}/4] 实时 {group} · 60 秒。请尽量保持相似操作。", n + 2);
        let r = realtime(&d, &sizes, group);
        if let Err(ref why) = r {
            if why.contains("OpenInputDesktop")
                || why.contains("configuration changed")
                || why.contains("显示器配置")
                || why.contains("Captured display closed")
                || why.contains("Display size changed")
                || why.contains("EnumDisplayMonitors")
            {
                return Err(why.clone());
            }
        }
        record(data, "live", group, r)?;
        save(data)?;
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn windows_paired_gates_and_capture() {
        let d = Device::open(true).unwrap();
        d.self_test().unwrap();
        let size = (96, 64);
        let mut pairs = Vec::new();
        for (t, level) in [0u8, 0, 1, 1, 1, 2].into_iter().enumerate() {
            let pair = both(|i| {
                let mut bytes = vec![0; 96 * 64 * 4];
                let off = if i == 0 { 0 } else { bytes.len() - 2 };
                bytes[off] = level;
                let mut mask = vec![0u8; 6];
                if t == 0 || t == 4 {
                    mask.fill(1)
                } else if t != 1 {
                    mask[if i == 0 { 0 } else { 5 }] = 1
                }
                let count = mask.iter().filter(|b| **b != 0).count();
                Ok(Sample {
                    tex: d.upload(size, &bytes),
                    mask,
                    meta: [1, 1, 0, 0, count as i32],
                })
            })
            .unwrap();
            pairs.push(pair)
        }
        let truth = oracle(&d, &[size; 2], &pairs).unwrap();
        for t in &truth {
            assert_eq!(t, &[true, false, true, false, false, true])
        }
        for (g, expected) in [
            ('E', vec![0, 2, 3, 4, 5]),
            ('F', vec![0, 2, 5]),
            ('G', vec![0, 2, 4, 5]),
        ] {
            let mut gates = both(|_| Gate::open(&d, size, g)).unwrap();
            for (t, p) in pairs.iter().enumerate() {
                decide(&mut gates, t, p, None).unwrap();
            }
            for (i, gate) in gates.iter().enumerate() {
                assert_eq!(gate.kept, expected);
                assert_eq!(audit(&gate.kept, &truth[i]).0, 0)
            }
        }
        // Inject a plausible but incorrect sparse mask on screen 2. Our
        // independent dense oracle must reject the resulting false saving.
        pairs[2][1].mask.swap(0, 5);
        let mut gates = both(|_| Gate::open(&d, size, 'G')).unwrap();
        for (t, p) in pairs.iter().enumerate() {
            decide(&mut gates, t, p, None).unwrap();
        }
        assert_eq!(audit(&gates[1].kept, &truth[1]).0, 1);
        if std::env::var_os("GITHUB_ACTIONS").is_some() {
            // Only the ephemeral single-screen Windows runner. No recording,
            // files, logs of pixels, or software HEVC pretending to be hardware.
            for _ in 0..6 {
                let desk = Desktop::open(&d, true).unwrap();
                let dim = desk.sizes[0];
                let a = desk.take(0, d.alloc(dim).unwrap()).unwrap();
                assert_eq!(a.meta[4] as usize, tiles(dim));
                assert!(a.meta[0] > 0);
                let b = desk.take(0, d.alloc(dim).unwrap()).unwrap();
                assert_eq!(b.meta, [0; 5]);
                let cmp = Compare::new(&d, dim).unwrap();
                cmp.submit(&a.tex, &b.tex, None).unwrap();
                assert_eq!(cmp.poll(true).unwrap(), Some(false));
                desk.pump(20).unwrap();
                println!("Windows WARP monitor acquisition + idle reuse verified {dim:?}");
            }
            assert!(Desktop::open(&d, false).is_err());
            drop(gates);
            drop(pairs);
            drop(d);
            // Catch asynchronous faults after releasing the final device.
            thread::sleep(Duration::from_millis(500));
            println!("WGC device and apartment teardown verified");
        }
    }
}
