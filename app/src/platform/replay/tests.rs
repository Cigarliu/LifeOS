//! The fake sink sees only compressed packets. A temporary archive exercises
//! the same packet cache and bounded lookahead as the live player.
use super::*;
use crate::{archive::Sample, capture::Viewer};
use std::path::Path;
const SIZE: Size = (128, 96);
fn archive(seed: u8, n: i64) -> Archive {
    let mut db = Archive::open(Path::new(":memory:")).unwrap();
    let app = db.label("fake".into(), String::new).unwrap();
    for m in 0..2 {
        for j in 0..n {
            let t = 1 + j * 2000;
            db.store(
                &Sample {
                    m,
                    t,
                    until: t + 2000,
                    app,
                    size: SIZE,
                    hevc: false,
                },
                1,
                None,
                &[
                    0,
                    0,
                    1,
                    if j == 0 { 101 } else { 65 },
                    seed,
                    m as u8,
                    j as u8,
                ],
            )
            .unwrap();
        }
    }
    db
}
#[derive(Default)]
struct Fake {
    unbound: bool,
    invalid: bool,
    fail_decoder: bool,
    fail_ordered: bool,
    cancel_next: bool,
    delay: bool,
    cache_hit: bool,
    epoch: u64,
    opens: usize,
    cancels: usize,
    commits: usize,
    ordered: Vec<(u32, u32)>,
    seeks: Vec<(u8, u8, u8)>,
    accounts: Vec<(u64, u64, bool, bool)>,
}
impl Sink for Fake {
    type Decoder = u64;
    fn open() -> Res<Self> {
        Ok(Self::default())
    }
    fn bound(&self) -> bool {
        !self.unbound
    }
    fn valid(&self) -> bool {
        !self.invalid
    }
    fn dual(&self) -> bool {
        true
    }
    fn archive_changed(&mut self) {
        self.epoch += 1
    }
    fn epoch(&self) -> u64 {
        self.epoch
    }
    fn begin(&mut self, _: i64, _: &Clip, _: i64, _: bool, _: Size) -> Begin {
        self.invalid = false;
        if self.cache_hit {
            Begin::Hit
        } else {
            Begin::Decode
        }
    }
    fn cancel(&mut self) {
        self.cancels += 1
    }
    fn account(&mut self, a: u64, b: u64, c: bool, d: bool) {
        self.accounts.push((a, b, c, d));
    }
    fn stats() -> Report {
        Report::default()
    }
    fn decoder(&mut self, _: &Clip) -> Res<u64> {
        self.opens += 1;
        if self.fail_decoder {
            Err("unavailable".into())
        } else {
            Ok(0)
        }
    }
    fn format(_: &u64) -> (Size, bool) {
        (SIZE, false)
    }
    fn inputs(d: &u64) -> u64 {
        *d
    }
    fn reset(_: &mut u64) -> bool {
        true
    }
    fn read(_: &mut u64, _: &Archive, _: i64, _: &Clip) -> Res<Vec<u8>> {
        panic!("unexpected readback")
    }
    fn prepare_ordered(&mut self, _: Size, _: bool) -> Res<()> {
        Ok(())
    }
    fn step(&mut self, d: &mut u64, packet: &[u8], ordinal: u32, target: u32) -> Res<Step> {
        self.ordered.push((ordinal, target));
        *d += 1;
        if self.cancel_next {
            self.invalid = true;
        }
        if self.fail_ordered {
            return Err("ordering".into());
        }
        if !packet.is_empty() {
            assert_eq!(packet[6] as u32 + 1, ordinal);
        }
        Ok(if target == 0 || self.delay {
            Step::Delayed
        } else {
            Step::Direct
        })
    }
    fn ordered_label(_: bool) -> &'static str {
        "ordered"
    }
    fn seek_packet(
        &mut self,
        d: &mut u64,
        p: &[u8],
        last: bool,
        _: Size,
    ) -> Res<Option<(String, bool)>> {
        self.seeks.push((p[4], p[5], p[6]));
        *d += 1;
        Ok(last.then(|| ("seek".into(), true)))
    }
    fn commit(&mut self, direct: bool, _: Size, _: Size, _: Instant) -> Res<()> {
        assert!(direct && self.valid());
        self.commits += 1;
        Ok(())
    }
}
fn show(p: &mut Playback<Fake>, db: &Archive, lane: i64, t: i64) -> Res<Option<String>> {
    p.frame_fast(db, lane, &db.clip(lane, t)?, 7, Instant::now())
}
#[test]
fn ordered_failure_retries_from_idr_without_disturbing_peer() {
    let db = archive(4, 4);
    let mut p = Playback::<Fake>::new().unwrap();
    for m in 0..2 {
        assert_eq!(show(&mut p, &db, m, 1).unwrap().unwrap(), "seek");
        assert_eq!(show(&mut p, &db, m, 2001).unwrap().unwrap(), "ordered");
    }
    p.sink.fail_ordered = true;
    assert_eq!(show(&mut p, &db, 0, 4001).unwrap().unwrap(), "seek");
    assert_eq!(p.sink.accounts.last(), Some(&(4, 3, false, true)));
    assert_eq!(p.sink.seeks[2..], [(4, 0, 0), (4, 0, 1), (4, 0, 2)]);
    p.sink.fail_ordered = false;
    assert_eq!(show(&mut p, &db, 0, 6001).unwrap().unwrap(), "seek");
    assert_eq!(show(&mut p, &db, 1, 4001).unwrap().unwrap(), "ordered");
    assert_eq!(p.sink.accounts.last(), Some(&(1, 3, true, false)));
    assert_eq!(p.sink.commits, 7);
}
#[test]
fn cancelled_target_never_commits_and_archive_change_discards_prefix() {
    let a = archive(1, 3);
    let b = archive(2, 3);
    let mut p = Playback::<Fake>::new().unwrap();
    show(&mut p, &a, 0, 1).unwrap();
    p.sink.cancel_next = true;
    assert!(show(&mut p, &a, 0, 2001).is_err());
    assert_eq!((p.sink.cancels, p.sink.commits), (1, 1));
    assert!(p.tracks[0].previous.is_none());
    p.sink.cancel_next = false;
    show(&mut p, &b, 0, 2001).unwrap();
    assert_eq!(p.sink.seeks[1..], [(2, 0, 0), (2, 0, 1)]);
    assert_eq!(p.sink.epoch, 1);
    p.sink.cache_hit = true;
    assert_eq!(show(&mut p, &b, 0, 2001).unwrap(), None);
    assert_eq!(p.sink.commits, 2);
}
#[test]
fn delayed_decoder_cannot_read_past_lookahead_limit() {
    let db = archive(5, 20);
    let mut p = Playback::<Fake>::new().unwrap();
    show(&mut p, &db, 0, 1).unwrap();
    p.sink.delay = true;
    assert_eq!(show(&mut p, &db, 0, 2001).unwrap().unwrap(), "seek");
    assert_eq!(p.sink.ordered.last(), Some(&(18, 2)));
    assert_eq!(p.sink.commits, 2);
    assert_eq!(p.sink.accounts.last(), Some(&(20, 2, false, true)));
}
#[test]
fn removed_device_is_replaced_and_decoder_open_failure_is_retryable() {
    let db = archive(1, 1);
    let mut player = Viewer::<Fake>::new().unwrap();
    assert!(player.frame(&db, 0, 1, false, 1, true).is_ok());
    player.worker().unwrap().sink.unbound = true;
    let sink = &mut player.worker().unwrap().sink;
    assert_eq!(sink.opens, 0);
    sink.fail_decoder = true;
    assert!(player.frame(&db, 0, 1, false, 2, true).is_err());
    let sink = &mut player.worker().unwrap().sink;
    assert_eq!((sink.cancels, sink.commits), (1, 0));
    sink.fail_decoder = false;
    assert!(player.frame(&db, 0, 1, false, 3, true).is_ok());
}
