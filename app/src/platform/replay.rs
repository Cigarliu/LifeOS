//! The player owns the two decoder tracks and bounded compressed prefixes.
//! The sink owns device handles and all rendering and staging memory. Present
//! nothing until the target is verified and the request still current.
use crate::archive::{Archive, Clip, Size};
use lifeos::Res;
use std::time::Instant;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Begin {
    Decode,
    Hit,
    Cancelled,
    Unavailable,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Delayed,
    Direct,
    Staged,
}

#[derive(Default)]
pub struct Report {
    pub direct: u64,
    pub staged: u64,
    pub hits: u64,
    pub bytes: u64,
    pub cancelled: u64,
    pub warps: u64,
    pub decode_ms: f64,
    pub failure: i32,
    pub sequential: u64,
    pub avoided: u64,
    pub retries: u64,
    pub budget: u64,
}

pub trait Sink: Sized {
    type Decoder;
    fn open() -> Res<Self>;
    fn bound(&self) -> bool;
    fn valid(&self) -> bool;
    fn dual(&self) -> bool;
    fn archive_changed(&mut self);
    fn epoch(&self) -> u64;
    fn begin(&mut self, lane: i64, c: &Clip, id: i64, thumb: bool, output: Size) -> Begin;
    fn cancel(&mut self);
    fn account(&mut self, inputs: u64, baseline: u64, resumed: bool, retried: bool);
    fn stats() -> Report;
    fn decoder(&mut self, c: &Clip) -> Res<Self::Decoder>;
    fn format(decoder: &Self::Decoder) -> (Size, bool);
    fn inputs(decoder: &Self::Decoder) -> u64;
    fn reset(decoder: &mut Self::Decoder) -> bool;
    fn read(decoder: &mut Self::Decoder, db: &Archive, lane: i64, c: &Clip) -> Res<Vec<u8>>;
    fn prepare_ordered(&mut self, size: Size, allow_staging: bool) -> Res<()>;
    fn step(
        &mut self,
        decoder: &mut Self::Decoder,
        packet: &[u8],
        ordinal: u32,
        target: u32,
    ) -> Res<Step>;
    fn ordered_label(direct: bool) -> &'static str;
    fn retry(_decoder: &Self::Decoder, _lane: usize, _reason: &str) {}
    fn seek_packet(
        &mut self,
        decoder: &mut Self::Decoder,
        packet: &[u8],
        last: bool,
        size: Size,
    ) -> Res<Option<(String, bool)>>;
    fn commit(&mut self, direct: bool, source: Size, output: Size, start: Instant) -> Res<()>;
}

use lifeos_core::replay::{output_size, Position, RetryWindow};

#[derive(Clone, Copy, PartialEq)]
enum FrameKind {
    Normal,
    Fast,
    Thumbnail,
}

pub(crate) struct Track<S: Sink> {
    pub(crate) decoder: Option<S::Decoder>,
    pub(crate) previous: Option<Position>,
    // Failure to allocate the second MFT is independent of a bad sample.
    pool_limited: Option<(Size, bool, i64)>,
    retry: RetryWindow,
}
impl<S: Sink> Default for Track<S> {
    fn default() -> Self {
        Self {
            decoder: None,
            previous: None,
            pool_limited: None,
            retry: RetryWindow::default(),
        }
    }
}
impl<S: Sink> Track<S> {
    fn active(&self) -> bool {
        self.previous.is_some_and(|p| p.ordinal > 0)
    }
    fn flush(&mut self) {
        self.previous = None;
        if self.decoder.as_mut().is_some_and(|d| !S::reset(d)) {
            self.decoder = None;
        }
    }
}

#[derive(Default)]
struct Work {
    inputs: u64,
    baseline: u64,
    resumed: bool,
    retried: bool,
}

pub struct Playback<S: Sink> {
    // Fields drop in declaration order. Release decoders before the sink.
    pub(crate) tracks: [Track<S>; 2],
    pub(crate) sink: S,
    packets: [crate::archive::PacketWindow; 2],
    epoch: u64,
    archive: Option<*const Archive>,
    #[cfg(test)]
    pub(crate) exercise_ordered: bool,
    #[cfg(test)]
    pub(crate) exercise_seek: bool,
}
impl<S: Sink> Playback<S> {
    pub fn new() -> Res<Self> {
        Ok(Self {
            tracks: Default::default(),
            sink: S::open()?,
            packets: Default::default(),
            epoch: 0,
            archive: None,
            #[cfg(test)]
            exercise_ordered: false,
            #[cfg(test)]
            exercise_seek: false,
        })
    }
    pub fn is_bound(&self) -> bool {
        self.sink.bound()
    }
    fn exercise(&self) -> bool {
        #[cfg(test)]
        return self.exercise_ordered;
        #[cfg(not(test))]
        false
    }
    pub(crate) fn ensure_decoder(&mut self, lane: usize, c: &Clip) -> Res<()> {
        let other = lane ^ 1;
        let compatible = |d: &S::Decoder| S::format(d) == (c.size, c.hevc);
        // A single warmed decoder serves both screens for isolated seeks,
        // large pictures, software output and low-memory devices.
        let dual = self.tracks[lane].pool_limited != Some((c.size, c.hevc, c.key))
            && (self.exercise()
                || (self.sink.dual()
                    && c.size.0 * c.size.1 <= 1920 * 1200
                    && self.tracks[other].decoder.as_ref().is_some_and(|d| {
                        let ((w, h), _) = S::format(d);
                        w * h <= 1920 * 1200
                    })));
        if !dual && self.tracks[other].active() {
            self.tracks[other].flush();
        }
        if !self.tracks[lane].decoder.as_ref().is_some_and(compatible) {
            self.tracks[lane].decoder = None;
            if !self.tracks[other].active()
                && self.tracks[other].decoder.as_ref().is_some_and(compatible)
            {
                self.tracks[lane].decoder = self.tracks[other].decoder.take();
            }
        }
        if !dual {
            self.tracks[other].decoder = None;
        }
        if self.tracks[lane].decoder.is_none() {
            let opened = self.sink.decoder(c);
            let d = match opened {
                Ok(d) => d,
                Err(_) if self.tracks[other].decoder.is_some() => {
                    // Some system decoders cannot open a second pool.
                    self.tracks[lane].pool_limited = Some((c.size, c.hevc, c.key));
                    self.tracks[other].flush();
                    return self.ensure_decoder(lane, c);
                }
                Err(e) => return Err(e),
            };
            self.tracks[lane].decoder = Some(d);
        }
        Ok(())
    }
    pub fn read(&mut self, db: &Archive, lane: i64, c: &Clip) -> Res<Vec<u8>> {
        let i = lane as usize;
        if i > 1 {
            return Err("无效屏幕".into());
        }
        if self.tracks[i].active() {
            self.tracks[i].flush()
        }
        self.ensure_decoder(i, c)?;
        let result = S::read(self.tracks[i].decoder.as_mut().unwrap(), db, lane, c);
        if result.is_err() {
            self.tracks[i].decoder = None;
        }
        result
    }
    pub fn frame(
        &mut self,
        db: &Archive,
        lane: i64,
        c: &Clip,
        thumb: bool,
        id: i64,
        start: Instant,
    ) -> Res<Option<String>> {
        let kind = if thumb {
            FrameKind::Thumbnail
        } else {
            FrameKind::Normal
        };
        self.render(db, lane, c, kind, id, start)
    }
    pub fn frame_fast(
        &mut self,
        db: &Archive,
        lane: i64,
        c: &Clip,
        id: i64,
        start: Instant,
    ) -> Res<Option<String>> {
        self.render(db, lane, c, FrameKind::Fast, id, start)
    }
    fn render(
        &mut self,
        db: &Archive,
        lane: i64,
        c: &Clip,
        kind: FrameKind,
        id: i64,
        start: Instant,
    ) -> Res<Option<String>> {
        let thumb = kind == FrameKind::Thumbnail;
        let size = output_size(c.size, thumb)?;
        if !(0..=1).contains(&lane) {
            return Err("无效屏幕".into());
        }
        if self
            .archive
            .replace(db)
            .is_some_and(|last| !std::ptr::eq(last, db))
        {
            self.sink.archive_changed();
            for track in &mut self.tracks {
                track.retry = RetryWindow::default();
                track.pool_limited = None;
            }
        }
        let status = self.sink.begin(lane, c, id, thumb, size);
        let epoch = self.sink.epoch();
        if self.epoch != epoch {
            self.epoch = epoch;
            for track in &mut self.tracks {
                if track.active() {
                    track.flush()
                }
                track.previous = None;
            }
            self.tracks[1].decoder = None;
            self.packets = Default::default();
        }
        match status {
            Begin::Hit => return Ok(None),
            Begin::Decode => {}
            Begin::Cancelled => {
                self.sink.cancel();
                return Err("回放请求已取消".into());
            }
            Begin::Unavailable => return Err("无法创建回放纹理".into()),
        }
        let i = lane as usize;
        let mut work = Work::default();
        let result = self.submit(db, i, c, (size, kind), start, &mut work);
        let success = result.is_ok();
        self.sink.account(
            work.inputs,
            if success { work.baseline } else { 0 },
            success && work.resumed,
            work.retried,
        );
        if !success {
            if !self.sink.valid() {
                self.tracks[i].flush();
            } else {
                self.tracks[i].previous = None;
                self.tracks[i].decoder = None;
            }
            self.sink.cancel();
        }
        result.map(Some)
    }
    fn submit(
        &mut self,
        db: &Archive,
        i: usize,
        c: &Clip,
        (size, kind): (Size, FrameKind),
        start: Instant,
        work: &mut Work,
    ) -> Res<String> {
        let thumb = kind == FrameKind::Thumbnail;
        let fast = kind == FrameKind::Fast
            && (self.exercise() || self.sink.dual())
            && self.tracks[i ^ 1].decoder.as_ref().is_none_or(|d| {
                let ((w, h), _) = S::format(d);
                w * h <= 1920 * 1200
            });
        // Permit a CPU destination only after a successful staged seek on
        // this lane. A single retained decoder also works on WARP. Never
        // override the device's dual-pool decision or grow a 4K reference set.
        let small_fast = kind == FrameKind::Fast && c.size.0 * c.size.1 <= 1920 * 1200;
        let staged = small_fast
            && self.tracks[i].previous.is_some_and(|p| p.staged)
            && (fast || (self.tracks[i].decoder.is_some() && self.tracks[i ^ 1].decoder.is_none()));
        let exercise = self.exercise();
        let lane = &mut self.tracks[i];
        let previous = lane
            .previous
            .filter(|prev| !thumb && (!prev.staged || staged || exercise))
            .and_then(|prev| prev.ordered_from(c, fast || staged))
            .filter(|_| {
                lane.pool_limited != Some((c.size, c.hevc, c.key)) && !lane.retry.suppress(c)
            });
        #[cfg(test)]
        let previous = previous.filter(|_| !self.exercise_seek);
        // Flush delayed samples before starting at ordinal one. Going through
        // seek() here would drain the new GOP's first target, then feed its
        // entire prefix a second time on the following request.
        if previous.unwrap_or(0) == 0 && self.tracks[i].active() {
            self.tracks[i].flush();
        }
        self.ensure_decoder(i, c)?;
        let previous =
            previous.filter(|_| self.tracks[i].pool_limited != Some((c.size, c.hevc, c.key)));
        let mut ordinal = 0;
        let mut ready = None;
        if let Some(prev) = previous {
            let d = self.tracks[i].decoder.as_mut().unwrap();
            let before = S::inputs(d);
            let trial = Self::advance(
                &mut self.sink,
                &mut self.packets[i],
                db,
                i as i64,
                c,
                d,
                (prev, staged || exercise),
            );
            work.inputs += S::inputs(d) - before;
            if !self.sink.valid() {
                return Err("回放请求已取消".into());
            }
            match trial {
                Ok((target, direct)) => {
                    work.baseline = u64::from(target);
                    work.resumed = prev > 0;
                    self.tracks[i].retry = RetryWindow::default();
                    ordinal = target;
                    ready = Some((S::ordered_label(direct).into(), direct));
                }
                Err(reason) => {
                    S::retry(d, i, &reason);
                    // No pixels have been committed. Never continue a decoder
                    // after unexpected timing, unbounded delay or read failure.
                    work.retried = true;
                    self.tracks[i].previous = None;
                    self.tracks[i].decoder = None;
                    self.tracks[i].retry.fail(c);
                    self.ensure_decoder(i, c)?;
                }
            }
        }
        let (info, direct) = if let Some(pair) = ready {
            pair
        } else {
            let d = self.tracks[i].decoder.as_mut().unwrap();
            let before = S::inputs(d);
            let decoded = Self::seek(&mut self.sink, &mut self.packets[i], db, i as i64, c, d);
            work.baseline = S::inputs(d) - before;
            work.inputs += work.baseline;
            decoded?
        };
        self.tracks[i].previous =
            (!thumb && (direct || exercise || small_fast)).then_some(Position {
                key: c.key,
                at: c.t,
                size: c.size,
                hevc: c.hevc,
                ordinal,
                staged: !direct,
            });
        if !self.sink.valid() {
            return Err("回放请求已取消".into());
        }
        self.sink.commit(direct, c.size, size, start)?;
        Ok(info)
    }

    // A retained lane consumes only new access units. For delayed decoders,
    // feed only as many future packets as needed within this one GOP. The
    // Windows AVC decoder can hold more than six inputs before frame one.
    // Keep the compressed prefix cache bounded and validate each ordinal
    // and synthetic PTS before conversion, including delayed tail samples.
    fn advance(
        sink: &mut S,
        packets: &mut crate::archive::PacketWindow,
        db: &Archive,
        lane: i64,
        c: &Clip,
        d: &mut S::Decoder,
        (previous, allow_staging): (u32, bool),
    ) -> Res<(u32, bool)> {
        let mut index = 0u32;
        let mut status = Step::Delayed;
        sink.prepare_ordered(c.size, allow_staging)?;
        let mut step = |data: &[u8], ordinal, target| sink.step(d, data, ordinal, target);
        packets.stream(db, lane, c, |data, last| {
            index += 1;
            if index <= previous {
                return Ok(());
            }
            status = step(data, index, if last { index } else { 0 })?;
            Ok(())
        })?;
        if index <= previous {
            return Err("视频段时间不连续".into());
        }
        if status == Step::Delayed {
            // One extra timestamp distinguishes hitting the bounded lookahead
            // limit from reaching the last packet, where draining is safe.
            let limit = if c.hevc { 4usize } else { 16 };
            let following = db.following_in_group(lane, c, limit)?;
            for (n, at) in following.iter().take(limit).enumerate() {
                let next = Clip { t: *at, ..*c };
                let mut seen = 0;
                packets.stream(db, lane, &next, |data, last| {
                    seen += 1;
                    if last {
                        if seen != index + n as u32 + 1 {
                            return Err("预读帧序号不连续".into());
                        }
                        status = step(data, seen, index)?;
                    }
                    Ok(())
                })?;
                if status != Step::Delayed {
                    break;
                }
            }
            if status == Step::Delayed {
                if following.len() > limit {
                    return Err("视频解码器延迟过大".into());
                }
                status = step(&[], 0, index)?;
                if status == Step::Delayed {
                    return Err("缺少目标画面".into());
                }
            }
        }
        Ok((index, status == Step::Direct))
    }
    fn seek(
        sink: &mut S,
        packets: &mut crate::archive::PacketWindow,
        db: &Archive,
        lane: i64,
        c: &Clip,
        decoder: &mut S::Decoder,
    ) -> Res<(String, bool)> {
        let mut target = None;
        packets.stream(db, lane, c, |packet, last| {
            if !sink.valid() {
                return Err("回放请求已取消".into());
            }
            target = sink.seek_packet(decoder, packet, last, c.size)?;
            Ok(())
        })?;
        target.ok_or_else(|| "视频段没有目标帧".into())
    }
}

#[cfg(test)]
mod tests;
