//! Exercise the production state machine with a virtual clock, thread-local
//! GPU handles and a real in-memory archive. Never wait for a physical display.
use super::*;
use crate::platform::Media;
use std::{
    cell::{Cell, RefCell},
    path::Path,
    rc::Rc,
};

const SIZE: Size = (128, 96);
#[derive(Default)]
struct Rig {
    elapsed: u64,
    guards: VecDeque<Res<u64>>,
    opens: Vec<(usize, Format)>,
    fail_hevc: bool,
    fail_both: bool,
    take_error: bool,
    single: bool,
    take_ms: [u64; 2],
    lookup_ms: [u64; 2],
    take_start: [u64; 2],
    pause_after_take: bool,
    cancelled: bool,
    active: [bool; 2],
    delayed: [bool; 2],
    drain_error: Option<usize>,
    submit_error: Option<usize>,
    poll_error: Option<usize>,
    drains: [usize; 2],
    restarts: [usize; 2],
    submits: [usize; 2],
    labels: usize,
    label_error: Option<usize>,
    live: usize,
    push: bool,
    pumps: Vec<Duration>,
    probes: Vec<(usize, bool)>,
}
thread_local! {
    static START: Instant = Instant::now();
    static RIG: RefCell<Rig> = RefCell::default();
}
fn rig<T>(f: impl FnOnce(&mut Rig) -> T) -> T {
    RIG.with_borrow_mut(f)
}
struct Fake;
struct Encoder {
    lane: usize,
    format: Format,
    queue: VecDeque<[u8; 6]>,
    packet: [u8; 6],
}
impl Drop for Encoder {
    fn drop(&mut self) {
        rig(|r| r.live -= 1);
    }
}
impl Media for Fake {
    type Device = usize;
    type Display = [Size; 2];
    type Surface = Rc<Cell<usize>>;
    type Encoder = Encoder;
    type Decoder = ();
    type Options = ();
    type Access = ();
    type Packet<'a> = &'a [u8];
    fn display(_: &usize, _: Option<&usize>, _: (), _: &mut ()) -> Res<Self::Display> {
        Ok([SIZE; 2])
    }
    fn surface(_: &usize, _: Size) -> Res<Self::Surface> {
        Ok(Rc::default())
    }
    fn take(_: &Self::Display, lane: usize, dst: Self::Surface) -> Res<(bool, Option<u32>)> {
        assert_eq!(Rc::strong_count(&dst), 2);
        dst.set(lane);
        rig(|r| {
            r.take_start[lane] = r.elapsed;
            r.elapsed += r.take_ms[lane];
            if r.pause_after_take && lane == 1 {
                r.cancelled = true;
            }
            if r.take_error && lane == 1 {
                return Err("take".into());
            }
            Ok((r.active[lane], None))
        })
    }
    fn decoder(_: &usize, _: Size, _: Format) -> Res<()> {
        Ok(())
    }
    fn encoder(&lane: &usize, _: Size, format: Format, peer: Option<&Encoder>) -> Res<Encoder> {
        rig(|r| {
            assert_eq!(r.live, lane);
            assert_eq!(peer.map(|p| p.format), (lane == 1).then_some(format));
            r.opens.push((lane, format));
            if lane == 1 && (r.fail_both || (r.fail_hevc && format.hevc())) {
                return Err("encoder".into());
            }
            r.live += 1;
            Ok(Encoder {
                lane,
                format,
                queue: Default::default(),
                packet: [0; 6],
            })
        })
    }
    fn poll(e: &mut Encoder, drain: bool) -> Res<Option<&[u8]>> {
        let lane = e.lane;
        let output = rig(|r| {
            if drain {
                r.drains[lane] += 1;
                if r.drain_error == Some(lane) {
                    return Err("drain".to_owned());
                }
            } else if r.poll_error == Some(lane) {
                return Err("poll".to_owned());
            }
            Ok(drain || !r.delayed[lane])
        })?;
        if output {
            if let Some(p) = e.queue.pop_front() {
                e.packet = p;
                return Ok(Some(&e.packet));
            }
        }
        Ok(None)
    }
    fn request_key(_: &mut Encoder) {}
    fn reconfigure(_: &mut Encoder, _: u32) -> Reconfigure {
        Reconfigure::Unsupported
    }
    fn restart(e: &mut Encoder, d: &usize, fmt: Format) -> Res<()> {
        assert_eq!((e.lane, e.format), (*d, fmt));
        assert!(e.queue.is_empty());
        rig(|r| r.restarts[*d] += 1);
        Ok(())
    }
    fn submit<'a>(e: &'a mut Encoder, image: &Self::Surface) -> Res<Option<&'a [u8]>> {
        assert_eq!(image.get(), e.lane);
        assert_eq!(Rc::strong_count(image), 1);
        let lane = e.lane;
        let count = rig(|r| {
            if r.submit_error == Some(lane) {
                return Err("submit".to_owned());
            }
            r.submits[lane] += 1;
            Ok(r.submits[lane] as u8)
        })?;
        e.queue.push_back([
            0,
            0,
            1,
            if e.format.hevc() { 38 } else { 101 },
            lane as _,
            count,
        ]);
        Self::poll(e, false)
    }
}
impl Capture for Fake {
    type Foreground = usize;
    fn devices(_: &()) -> Res<(usize, Option<usize>)> {
        Ok((0, Some(1)))
    }
    fn recheck(_: &(), _: &mut ()) {}
    fn sizes(d: &Self::Display) -> &[Size] {
        if rig(|r| r.single) {
            &d[..1]
        } else {
            d
        }
    }
    fn pump_budget(_: &Self::Display) -> Option<Duration> {
        rig(|r| r.push.then_some(Duration::from_millis(35)))
    }
    fn pump(_: &Self::Display, d: Duration) -> Res<()> {
        rig(|r| r.pumps.push(d));
        Ok(())
    }
    fn guard() -> Res<u64> {
        rig(|r| r.guards.pop_front().unwrap_or(Ok(1)))
    }
    fn cancelled() -> bool {
        rig(|r| r.cancelled)
    }
    fn foreground(lane: usize) -> usize {
        rig(|r| r.elapsed += r.lookup_ms[lane]);
        lane
    }
    fn save_app(db: &mut Archive, lane: usize) -> Res<i64> {
        if rig(|r| r.label_error == Some(lane)) {
            return Err("label".into());
        }
        rig(|r| r.labels += 1);
        db.label(format!("fake-{lane}"), String::new)
    }
    fn rgb(_: &Self::Surface, _: Size) -> Res<Vec<u8>> {
        panic!("unexpected readback")
    }
    fn limit_idle_drain(_: &mut Encoder) {}
    fn instant() -> Instant {
        START.with(|start| *start + Duration::from_millis(rig(|r| r.elapsed)))
    }
    fn wall_ms() -> i64 {
        1000 + rig(|r| r.elapsed) as i64
    }
}
impl Telemetry for Fake {
    fn device_name(_: &usize) -> &str {
        "fake"
    }
    fn describe(_: &Self::Display, _: &Encoder, _: &mut Value) {}
    fn encoder_name(_: &Encoder) -> &str {
        "fake"
    }
    fn encoder_details(_: &Encoder) -> Value {
        json!({})
    }
    fn path(_: &Self::Display) -> i32 {
        0
    }
    fn stats(_: &Self::Display, _: usize) -> [u64; 13] {
        [0; 13]
    }
    fn waits(_: &Self::Display) -> [u64; 2] {
        [0; 2]
    }
    fn counters(&adapter: &usize, engines: bool) -> [f64; 6] {
        rig(|r| r.probes.push((adapter, engines)));
        [
            12.,
            3. + adapter as f64,
            -1.,
            -1.,
            if engines { 7.5 } else { -1. },
            -1.,
        ]
    }
    fn copy_peak(_: &usize) -> f64 {
        0.
    }
    fn cpu() -> f64 {
        0.
    }
    fn footprint() -> Option<[f64; 2]> {
        None
    }
    fn watts() -> f64 {
        0.
    }
}

struct Run {
    session: Session<Fake>,
    db: Archive,
    idx: Indexer,
    diag: Value,
}
impl Run {
    fn open(config: Rig) -> Res<Self> {
        rig(|r| *r = config);
        let mut diag = json!({});
        let session = Session::<Fake>::open(&mut diag, &mut (), ())?;
        Ok(Self {
            session,
            db: Archive::open(Path::new(":memory:"))?,
            idx: Indexer::new(false),
            diag,
        })
    }
    fn cycle(&mut self, elapsed: u64) -> Res<()> {
        rig(|r| r.elapsed = elapsed);
        self.session
            .cycle(&mut self.db, &mut self.idx, &mut self.diag, false)
    }
    fn finish(&mut self, elapsed: u64) -> Res<()> {
        rig(|r| r.elapsed = elapsed);
        self.session.finish(&self.db, &mut self.diag)
    }
}

#[test]
fn resident_keeps_memory_samples_without_opening_gpu_counters() {
    let mut run = Run::open(Rig::default()).unwrap();
    for tick in 0..6 {
        run.cycle(tick * 2000).unwrap();
    }
    rig(|r| assert_eq!(r.probes, [(0, false), (1, false), (0, false), (1, false)]));
    assert_eq!(run.session.samples, 6);
    assert_eq!(run.diag["工作集 / 显存峰值"], "12.0 MiB / 7.0 MiB");
    assert_eq!(run.diag["编码引擎采样峰值"], "仅在「双屏采集对比」中采样");
    assert_eq!(run.session.peak[4], -1.);
}

#[test]
fn lab_uses_one_process_wide_gpu_query_per_tick_across_adapters() {
    let mut run = Run::open(Rig::default()).unwrap();
    for tick in 0..2 {
        rig(|r| r.elapsed = tick * 2000);
        run.session
            .cycle(&mut run.db, &mut run.idx, &mut run.diag, true)
            .unwrap();
    }
    run.finish(4000).unwrap();
    rig(|r| assert_eq!(r.probes, [(0, true), (1, false), (0, true), (1, false)]));
    assert_eq!(run.diag["工作集 / 显存峰值"], "12.0 MiB / 7.0 MiB");
    assert_eq!(run.diag["编码引擎采样峰值"], "7.50%");
    assert_eq!(run.session.metrics()["peaks"][4], 7.5);
}

#[test]
fn pair_rebuild_releases_first_encoder_and_fails_closed() {
    use Format::*;
    assert!(Run::open(Rig {
        fail_both: true,
        ..Default::default()
    })
    .is_err());
    rig(|r| {
        assert_eq!(r.live, 0);
        assert_eq!(r.opens, [(0, Hevc), (1, Hevc), (0, Avc), (1, Avc)]);
    });
    let mut run = Run::open(Rig {
        fail_hevc: true,
        active: [false, true],
        ..Default::default()
    })
    .unwrap();
    assert_eq!(run.diag["HEVC 不可用"], "encoder");
    run.cycle(0).unwrap();
    assert!(run.session.has_video());
    assert_eq!(run.session.wait(), Duration::from_secs(1));
    run.cycle(2000).unwrap();
    run.finish(3100).unwrap();
    assert_eq!(run.session.metrics()["reuse"], 1);
    for m in 0..2 {
        let c = run.db.clip(m, 4099).unwrap();
        assert!(!c.hevc);
        assert!(run.db.clip(m, 4100).is_err());
        run.db
            .packets(m, &c, |p, last| {
                assert_eq!(&p[4..], &[m as u8, 1 + m as u8]);
                assert!(last);
                Ok(())
            })
            .unwrap();
    }
}
#[test]
fn quiet_lane_drains_once_and_restarts_without_blocking_peer() {
    let mut run = Run::open(Rig {
        delayed: [true, false],
        active: [false, true],
        ..Default::default()
    })
    .unwrap();
    run.cycle(0).unwrap();
    assert_eq!(run.session.wait(), Duration::from_millis(60));
    assert!(!run.session.has_video());
    assert_eq!(run.session.pending_labels().len(), 1);
    run.cycle(2000).unwrap();
    run.cycle(4000).unwrap();
    assert!(run.session.has_video());
    assert_eq!(run.db.clip(0, 6999).unwrap().t, 1000);
    assert_eq!(rig(|r| r.drains), [2, 0]);
    rig(|r| r.active[0] = true);
    run.cycle(6000).unwrap();
    run.finish(7000).unwrap();
    assert_eq!(rig(|r| r.restarts), [1, 0]);
    assert_eq!(run.db.clip(0, 7999).unwrap().key, 7000);
    assert_eq!(run.session.counts(), (6, 0));
}
#[test]
fn revocation_discards_both_lanes_and_pending_output() {
    let mut run = Run::open(Rig {
        delayed: [true, true],
        ..Default::default()
    })
    .unwrap();
    run.cycle(0).unwrap();
    run.idx.enabled = true;
    rig(|r| r.guards.extend([Ok(1), Err("denied".into())]));
    assert_eq!(run.cycle(2000).unwrap_err(), crate::privacy::BLOCKED);
    assert_eq!(run.finish(2000).unwrap_err(), crate::privacy::BLOCKED);
    assert_eq!(
        rig(|r| (r.drains, r.labels, r.submits)),
        ([0, 0], 2, [1, 1])
    );
    assert_eq!(run.db.last_coverage().unwrap(), 0);
}
#[test]
fn push_pump_checks_ownership_even_between_samples() {
    let mut run = Run::open(Rig {
        push: true,
        ..Default::default()
    })
    .unwrap();
    assert_eq!(run.session.wait(), Duration::ZERO);
    run.cycle(0).unwrap();
    run.cycle(100).unwrap();
    rig(|r| r.guards.push_back(Ok(2)));
    assert_eq!(run.cycle(150).unwrap_err(), crate::privacy::BLOCKED);
    assert_eq!(
        rig(|r| r.pumps.clone()),
        [Duration::ZERO, Duration::from_millis(35)]
    );
    run.session.privacy_cut(&run.db, 1150).unwrap();
    assert!(run.db.clip(0, 1150).is_err());
}
#[test]
fn finish_isolates_broken_lane_and_drains_peer() {
    for phase in ["drain", "submit", "poll"] {
        let mut run = Run::open(Rig {
            delayed: [true, true],
            ..Default::default()
        })
        .unwrap();
        run.cycle(0).unwrap();
        match phase {
            "drain" => rig(|r| r.drain_error = Some(0)),
            "submit" => {
                rig(|r| {
                    r.submit_error = Some(0);
                    r.active[0] = true;
                });
                assert_eq!(run.cycle(2000).unwrap_err(), "submit");
            }
            _ => {
                rig(|r| r.poll_error = Some(0));
                assert_eq!(run.cycle(100).unwrap_err(), "poll");
            }
        }
        assert!(run.finish(2300).is_err());
        assert!(run.db.clip(0, 1000).is_err());
        assert!(run.db.clip(1, 1000).is_ok());
        assert_eq!(run.session.counts().0, 1);
        assert_eq!(rig(|r| r.drains[1]), 2);
    }
}
#[test]
fn failed_pair_take_or_cancellation_never_submits_a_partial_sample() {
    let mut run = Run::open(Rig {
        cancelled: true,
        ..Default::default()
    })
    .unwrap();
    run.cycle(0).unwrap();
    rig(|r| {
        r.cancelled = false;
        r.take_error = true;
    });
    assert_eq!(run.cycle(2000).unwrap_err(), "take");
    assert_eq!(rig(|r| (r.labels, r.submits)), (0, [0, 0]));
    assert_eq!(run.session.samples, 0);
}

#[test]
fn failed_insert_never_bridges_missing_picture_or_commits_dependents() {
    let src = crate::fixtures::stress_packets(0).unwrap();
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
            stored.packet(&db, src[0], Instant::now).unwrap();
            if lane == 0 {
                let err = stored.packet(&db, rejected, Instant::now).unwrap_err();
                assert!(err.contains("injected write failure"));
                assert!(stored.packet(&db, src[2], Instant::now).is_err());
                assert_eq!(stored.key, Some(1000));
                assert_eq!(stored.pending.front().unwrap().t, 3000);
                assert_eq!(stored.committed, 1);
            } else {
                stored.packet(&db, src[1], Instant::now).unwrap();
                stored.packet(&db, src[2], Instant::now).unwrap();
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
        crate::fixtures::stress_packets(0).unwrap(),
        crate::fixtures::stress_packets(1).unwrap(),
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
                queues[lane].packet(&db, &packet, Instant::now).unwrap();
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
        assert!(stored.packet(&db, expected[0], Instant::now).is_err());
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
#[test]
fn guard_rejects_mutation_or_unknown_identity() {
    assert!(verify_state(42, Ok(42)).is_ok());
    assert!(verify_state(42, Ok(43)).is_err());
    assert!(verify_state(42, Err("unavailable".into())).is_err());
}

#[test]
fn slow_window_lookup_never_splits_the_pair_or_backdates_capture() {
    let mut run = Run::open(Rig {
        active: [true; 2],
        take_ms: [2, 4],
        lookup_ms: [40, 55],
        ..Default::default()
    })
    .unwrap();
    run.cycle(0).unwrap();
    assert_eq!(rig(|r| r.take_start), [0, 2]);
    assert_eq!(run.session.metrics()["skew"], 2.);
    assert_eq!(run.session.metrics()["p95"], 101.);
    for m in 0..2 {
        assert!(run.db.clip(m, 1100).is_err());
        assert_eq!(run.db.clip(m, 1101).unwrap().t, 1101);
    }
    rig(|r| r.pause_after_take = true);
    run.cycle(2000).unwrap();
    assert_eq!(rig(|r| (r.labels, r.submits)), (2, [1, 1]));
    assert_eq!(run.session.samples, 1);
    run.finish(2010).unwrap();
}

#[test]
fn jitter_does_not_accumulate_or_synthesize_late_samples() {
    let mut run = Run::open(Rig {
        active: [true; 2],
        ..Default::default()
    })
    .unwrap();
    run.cycle(0).unwrap();
    run.cycle(2007).unwrap();
    run.cycle(4000).unwrap();
    assert_eq!(run.session.samples, 3);
    assert_eq!(run.db.clip(0, 3007).unwrap().t, 3007);
    assert_eq!(run.db.clip(1, 5000).unwrap().t, 5000);
    run.cycle(6400).unwrap();
    run.cycle(8000).unwrap();
    assert_eq!(run.session.samples, 4);
    run.cycle(8400).unwrap();
    assert_eq!(run.session.samples, 5);
    assert_eq!(run.session.metrics()["lag"], 400.);
    run.finish(8600).unwrap();
    assert_eq!(run.db.dual_trial_rows().unwrap(), 10);
}

#[test]
fn quiet_pair_extends_distinct_frames_atomically_and_preserves_single_screen() {
    for single in [true, false] {
        let mut run = Run::open(Rig {
            single,
            ..Default::default()
        })
        .unwrap();
        run.cycle(0).unwrap();
        rig(|r| r.active[0] = true);
        run.cycle(2000).unwrap();
        rig(|r| r.active[0] = false);
        run.cycle(4000).unwrap();
        assert_eq!(run.db.clip(0, 2999).unwrap().t, 1000);
        assert_eq!(run.db.clip(0, 6999).unwrap().t, 3000);
        assert_eq!(run.session.pair_extensions, u64::from(!single));
        if single {
            assert!(run.db.clip(1, 6999).is_err());
            run.finish(5500).unwrap();
            assert!(run.db.clip(0, 6500).is_err());
            continue;
        }
        assert_eq!(run.db.clip(1, 6999).unwrap().t, 1000);
        assert_eq!(run.db.dual_trial_rows().unwrap(), 3);
        run.db
            .db
            .exec(
                "CREATE TRIGGER fail_extend BEFORE UPDATE OF stop ON frames WHEN NEW.m=1
              BEGIN SELECT RAISE(ABORT, 'injected extension failure'); END",
                &[],
            )
            .unwrap();
        assert!(run
            .cycle(6000)
            .unwrap_err()
            .contains("injected extension failure"));
        for m in 0..2 {
            assert!(run.db.clip(m, 7000).is_err());
            assert_eq!(run.session.streams[m as usize].stored.covered, 7000);
        }
        assert_eq!(run.session.pair_extensions, 1);
    }
}

#[test]
fn approved_pair_keeps_the_healthy_screen_on_a_sibling_failure() {
    for failed in 0..2 {
        for phase in ["submit", "poll", "write"] {
            let mut run = Run::open(Rig {
                active: [true; 2],
                delayed: [
                    failed == 0 && phase == "poll",
                    failed == 1 && phase == "poll",
                ],
                ..Default::default()
            })
            .unwrap();
            run.cycle(0).unwrap();
            match phase {
                "submit" => rig(|r| r.submit_error = Some(failed)),
                "poll" => rig(|r| r.poll_error = Some(failed)),
                _ => run.db.db.exec(&format!(
                    "CREATE TRIGGER fail_lane BEFORE INSERT ON frames WHEN NEW.m={failed} AND NEW.t=3000
                    BEGIN SELECT RAISE(ABORT, 'write'); END"), &[]).unwrap(),
            }
            assert!(run.cycle(2000).unwrap_err().contains(phase));
            assert!(run.finish(2400).is_err());
            let other = (1 - failed) as i64;
            assert!(run.db.clip(failed as i64, 3000).is_err());
            let good = run.db.clip(other, 3399).unwrap();
            assert_eq!(good.t, 3000);
            run.db
                .packets(other, &good, |p, last| {
                    assert!(last);
                    assert_eq!(&p[4..], &[other as u8, 2]);
                    Ok(())
                })
                .unwrap();
            assert!(run.db.clip(other, 3400).is_err());
        }
    }
}

#[test]
fn pending_tail_cannot_cover_a_failed_new_image_after_jitter() {
    let mut run = Run::open(Rig {
        active: [true; 2],
        delayed: [true, false],
        ..Default::default()
    })
    .unwrap();
    run.cycle(16).unwrap();
    rig(|r| r.label_error = Some(0));
    assert_eq!(run.cycle(2000).unwrap_err(), "label");
    // The previous packet is only written now, after the failed sample.
    assert!(run.finish(2050).is_err());
    assert_eq!(run.db.clip(0, 2999).unwrap().t, 1016);
    assert!(run.db.clip(0, 3000).is_err());
    assert_eq!(run.db.clip(1, 3000).unwrap().t, 3000);
}

#[test]
fn missing_tail_fails_quiet_pair_without_advancing_other_lane() {
    let mut run = Run::open(Rig::default()).unwrap();
    run.cycle(0).unwrap();
    run.db.db.exec("DELETE FROM frames WHERE m=1", &[]).unwrap();
    assert!(run.cycle(2000).unwrap_err().contains("缺少对应画面"));
    assert_eq!(run.session.streams[0].stored.covered, 3000);
    assert_eq!(run.session.pair_extensions, 0);
    assert!(run.db.clip(0, 3000).is_err());
}
