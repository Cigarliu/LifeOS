//! The UI owns the displayed pair. Worker messages contain only metadata,
// and matching cache entries stay pinned until both screens can be swapped.
use super::*;
pub use playback::{Picture, ThumbKey};

#[derive(Clone)]
pub struct Display {
    pub frontAt: i64,
    pub target: i64,
    pub pending: i64,
    pub front: Option<Picture>,
    pub next: Option<Picture>,
    pub bitmap: Option<ID2D1Bitmap1>,
    pub mapped: Option<Picture>,
    pub failure: String,
}
// The sink independently checks codec, GOP, ordinal, decoder budget and PTS.
// This hint permits the same ordered path as playback for short forward scrubs.
fn forwardScrub(from: i64, at: i64, entered: bool, playing: bool) -> bool {
    entered && !playing && from >= 0 && at > from && at - from <= 8_000
}

impl Default for Display {
    fn default() -> Self {
        Self {
            frontAt: -1,
            target: -1,
            pending: 0,
            front: None,
            next: None,
            bitmap: None,
            mapped: None,
            failure: String::new(),
        }
    }
}

#[derive(Default)]
pub struct ThumbnailWindow {
    pub keys: [ThumbKey; 12],
    pub attempted: [bool; 12],
    pub count: usize,
}
impl ThumbnailWindow {
    fn include(&mut self, model: &Model, lane: i32, time: i64) {
        if !(0..=1).contains(&lane) || self.count >= self.keys.len() {
            return;
        }
        let key = ThumbKey {
            lane,
            at: model.thumbAt(lane, time),
        };
        if key.at < 0 || self.keys[..self.count].contains(&key) {
            return;
        }
        self.keys[self.count] = key;
        self.count += 1;
    }
    fn visible(model: &Model) -> Self {
        let mut next = Self::default();
        if model.onSearch() {
            for result in model
                .resultsView
                .results
                .iter()
                .skip(model.resultsView.resultOffset.max(0) as usize)
                .take(model.resultsView.visibleResults.clamp(0, 12) as usize)
            {
                next.include(model, result.thumbLane, result.t);
            }
        } else {
            if model.pointer.hoverTime >= 0 {
                next.include(model, model.pointer.hoverLane, model.pointer.hoverTime);
            }
            if model.ask.chatOpen
                && !model.player.large
                && model.sheet == "-"
                && model.turn().is_some()
            {
                for &(lane, at) in &model.ask.chatThumbs {
                    next.include(model, lane, at);
                }
            }
        }
        next
    }
}

pub struct Slot {
    pub at: i64,
    pub id: i64,
    pub image: Option<Picture>,
}
impl Default for Slot {
    fn default() -> Self {
        Self {
            at: -1,
            id: 0,
            image: None,
        }
    }
}

// One speculative pair, never a queue. The completion callback can fill it
// but only the presentation clock may make it visible.
pub struct Ahead {
    pub lane: i32,
    pub run: u64,
    pub from: i64,
    pub due: i64,
    pub slots: [Slot; 2],
    pub failed: bool,
}
impl Default for Ahead {
    fn default() -> Self {
        Self {
            lane: -1,
            run: 0,
            from: 0,
            due: 0,
            slots: Default::default(),
            failed: false,
        }
    }
}
impl Ahead {
    pub fn active(&self) -> bool {
        self.lane >= 0
    }
    pub fn ready(&self) -> bool {
        self.slots.iter().all(|slot| slot.id == 0)
    }
    pub fn cancel(&mut self) {
        for (i, slot) in self.slots.iter().enumerate() {
            if slot.id != 0 {
                unsafe {
                    playback::pb_ui_expect(i as i32, 0);
                }
            }
        }
        *self = Self::default();
    }
}

#[cfg(feature = "acceptance")]
#[derive(Default, Clone, Copy)]
pub struct PlaybackTrace {
    pub issued: u64,
    pub published: u64,
    pub late: u64,
    pub skipped: u64,
}

pub struct Presenter {
    pub displays: [Display; 2],
    pub thumbId: i64,
    pub thumbScreen: i32,
    pub thumbAt: i64,
    pub decoder: String,
    pub thumbnails: ThumbnailWindow,
    pub pendingSince: f64,
    pub pairedPosition: i64,
    pub ahead: Ahead,
    #[cfg(feature = "acceptance")]
    pub playbackTrace: PlaybackTrace,
    #[cfg(feature = "acceptance")]
    pub parityRendering: bool,
}
impl Default for Presenter {
    fn default() -> Self {
        Self {
            displays: Default::default(),
            thumbId: 0,
            thumbScreen: -1,
            thumbAt: -1,
            decoder: String::new(),
            thumbnails: Default::default(),
            pendingSince: -1.,
            pairedPosition: -1,
            ahead: Default::default(),
            #[cfg(feature = "acceptance")]
            playbackTrace: Default::default(),
            #[cfg(feature = "acceptance")]
            parityRendering: false,
        }
    }
}
impl Presenter {
    fn syncThumbs(&mut self, model: &Model) {
        let next = ThumbnailWindow::visible(model);
        if next.count == self.thumbnails.count && next.keys == self.thumbnails.keys {
            return;
        }
        self.thumbnails = next;
        let window = &mut self.thumbnails;
        unsafe {
            playback::pb_ui_prune(window.keys.as_ptr(), window.count);
        }
        if self.thumbId != 0 {
            let key = ThumbKey {
                lane: self.thumbScreen,
                at: self.thumbAt,
            };
            if let Some(index) = window.keys[..window.count].iter().position(|&k| k == key) {
                window.attempted[index] = true;
            } else {
                self.thumbId = 0;
            }
        }
    }
}

impl Ui {
    pub fn forgetFrames(&mut self) {
        let p = &mut self.presenter;
        p.ahead.cancel();
        p.displays = Default::default();
        p.thumbnails = Default::default();
        p.thumbId = 0;
        p.thumbAt = -1;
        p.thumbScreen = -1;
        p.decoder.clear();
        p.pendingSince = -1.;
        self.coalesceUntil = -1.;
        self.lastPairReady = -1.;
        p.pairedPosition = -1;
        setComplete(true);
        unsafe {
            playback::pb_ui_clear();
        }
    }
    pub fn picture(&self, m: i32, at: i64, thumb: bool) -> Option<Picture> {
        if at < 0 {
            return None;
        }
        let display = self.presenter.displays.get(m as usize)?;
        #[cfg(feature = "acceptance")]
        if thumb && self.presenter.parityRendering {
            return display.next.clone();
        }
        if thumb {
            playback::picture(m, at, true)
        } else {
            display.front.clone()
        }
    }
    pub fn complete(&self) -> bool {
        self.presenter.displays.iter().all(|d| d.pending == 0)
    }

    pub fn publish(&mut self) {
        let complete = self.complete();
        setComplete(complete);
        if !complete {
            return;
        }
        let p = &mut self.presenter;
        let mut changed = p.pendingSince >= 0. || p.pairedPosition != self.model.player.pos;
        for (m, d) in p.displays.iter_mut().enumerate() {
            changed |= d.frontAt != d.target;
            if d.front.as_deref() != d.next.as_deref() {
                d.bitmap = None;
                d.mapped = None;
            }
            d.front = d.next.clone();
            d.frontAt = d.target;
            self.model.player.frameError[m].clone_from(&d.failure);
        }
        if changed {
            self.lastPairReady = ms();
            p.pairedPosition = self.model.player.pos;
            if !self.entered
                && self.opening.decoded < 0.
                && p.displays.iter().any(|d| d.front.is_some())
            {
                self.opening.decoded = intro::elapsed();
            }
        }
        p.pendingSince = -1.;
        self.coalesceUntil = -1.;
    }

    pub fn acceptFrame(&mut self, j: &Value) {
        let id = j["id"].num(0);
        if id <= 0 {
            return;
        }
        let lane = j["m"].num(-1);
        let at = j["at"].num(-1);
        let p = &mut self.presenter;
        if p.ahead.active() {
            for (i, slot) in p.ahead.slots.iter_mut().enumerate() {
                if slot.id != id {
                    continue;
                }
                slot.id = 0;
                if lane == i as i64 && at == slot.at {
                    slot.image = playback::picture(i as i32, slot.at, false);
                    p.decoder = j["decoder"].str();
                }
                p.ahead.failed |= slot.image.is_none();
                return;
            }
        }
        if id == p.thumbId {
            if lane == p.thumbScreen as i64 && j["error"].str().is_empty() {
                self.model.resolveThumb(p.thumbScreen, p.thumbAt, at);
            }
            p.thumbId = 0;
            repaint();
            return;
        }
        let Some(m) = p.displays.iter().position(|d| d.pending == id) else {
            return;
        };
        let display = &mut p.displays[m];
        display.pending = 0;
        if lane == m as i64 && at == display.target {
            display.next = playback::picture(m as i32, display.target, false);
            if display.next.is_some() {
                self.model.ask.nav.markFrame(
                    m as i32,
                    display.target,
                    crate::events::diagnostics::Phase::Decoded,
                );
            }
            p.decoder = j["decoder"].str();
        }
        if display.next.is_none() {
            display.failure = j["error"].str();
            if display.failure.is_empty() {
                display.failure = "画面未能就绪，重新定位可重试".into();
            }
        }
        self.publish();
        if self.complete() {
            repaint();
        }
    }

    pub fn fastPlay(&self) -> bool {
        self.entered
            && self.model.player.playing
            && self.model.player.rate == 60
            && self.model.sheet == "-"
            && !self.model.probe.measuring
            && self.model.timeline.timelineReady
            && self.complete()
    }
    pub fn selectedLane(&self, i: i32) -> bool {
        self.model.player.lane == 2 || self.model.player.lane == i
    }
    pub fn continuous(&self, i: i32, mut from: i64, to: i64) -> bool {
        while from < to {
            let Some(run) = self.model.segment(i, from) else {
                return false;
            };
            if run.b <= from {
                return false;
            }
            from = run.b;
        }
        self.model.frameAt(i, to) >= 0
    }
    pub fn useAhead(&mut self) -> bool {
        let ahead = &self.presenter.ahead;
        if !ahead.active() {
            return false;
        }
        let valid = self.fastPlay()
            && self.model.player.playRun == ahead.run
            && self.model.player.lane == ahead.lane
            && self.model.player.pos >= ahead.from
            && !ahead.failed
            && (0..2).all(|i| {
                !self.selectedLane(i) || self.continuous(i, ahead.from, self.model.player.pos)
            });
        if !valid {
            self.presenter.ahead.cancel();
            return false;
        }
        if self.model.player.pos < ahead.due || !ahead.ready() {
            return true;
        }
        let mut pair = std::mem::take(&mut self.presenter.ahead);
        for (i, slot) in pair.slots.iter_mut().enumerate() {
            if !self.selectedLane(i as i32) {
                continue;
            }
            let d = &mut self.presenter.displays[i];
            d.target = slot.at;
            d.next = slot.image.take();
            d.failure.clear();
        }
        #[cfg(feature = "acceptance")]
        {
            self.presenter.playbackTrace.published += 1;
            if self.model.player.pos - pair.due > 2000 {
                self.presenter.playbackTrace.late += 1;
            }
        }
        self.publish();
        self.presenter.pairedPosition = pair.due;
        true
    }

    // Queue after Present. The worker runs while the swap chain waits,
    // without competing with new D2D work on the shared immediate context.
    pub fn queueAhead(&mut self) {
        if !self.fastPlay() || self.presenter.ahead.active() || self.presenter.thumbId != 0 {
            return;
        }
        let mut due = self.model.timeline.last + 1;
        for (i, d) in self.presenter.displays.iter().enumerate() {
            if !self.selectedLane(i as i32) {
                continue;
            }
            if d.front.is_none() || d.frontAt < 0 || d.frontAt > self.model.player.pos {
                return;
            }
            let times = &self.model.timeline.times[i];
            let next = times.partition_point(|&time| time <= d.frontAt);
            if let Some(&at) = times.get(next) {
                due = due.min(at);
            }
        }
        if due > self.model.timeline.last || due > self.model.player.pos + 2500 {
            return;
        }
        let target = due.max(self.model.player.pos);
        let mut plan = Ahead {
            lane: self.model.player.lane,
            run: self.model.player.playRun,
            from: self.model.player.pos,
            due: target,
            ..Default::default()
        };
        for (i, slot) in plan.slots.iter_mut().enumerate() {
            let lane = i as i32;
            if !self.selectedLane(lane) {
                continue;
            }
            let d = &self.presenter.displays[i];
            if !self.continuous(lane, d.frontAt, target) {
                return;
            }
            slot.at = self.model.frameAt(lane, target);
            slot.image = if slot.at == d.frontAt {
                d.front.clone()
            } else {
                playback::picture(lane, slot.at, false)
            };
        }
        for (i, slot) in plan.slots.iter_mut().enumerate() {
            if self.selectedLane(i as i32) && slot.image.is_none() {
                slot.id = requestFrame(i as i32, slot.at, false, true);
            }
        }
        self.presenter.ahead = plan;
        #[cfg(feature = "acceptance")]
        {
            self.presenter.playbackTrace.issued += 1;
            if due < self.model.player.pos
                && (0..2)
                    .any(|lane| self.model.frameAt(lane, due) != self.model.frameAt(lane, target))
            {
                self.presenter.playbackTrace.skipped += 1;
            }
        }
    }

    pub fn scheduleFrames(&mut self) {
        if self.model.probe.measuring || !self.model.timeline.timelineReady {
            return;
        }
        self.presenter.syncThumbs(&self.model);
        if self.useAhead() {
            return;
        }
        // Never flash an old end frame when playback wraps back to the start.
        if self.model.player.playing
            && self
                .presenter
                .displays
                .iter()
                .any(|d| d.frontAt > self.model.player.pos)
        {
            for (i, d) in self.presenter.displays.iter_mut().enumerate() {
                if d.pending != 0 {
                    unsafe {
                        playback::pb_ui_expect(i as i32, 0);
                    }
                }
                *d = Display::default();
            }
        }
        // Play completes the current pair. Scrubs supersede stale GOPs.
        let playing_pair = self.model.player.playing && !self.complete();
        // A new navigation (including explicit retry) may retry one failed
        // decode. Timer ticks and ordinary repaints must not retry it again.
        let retry = self.model.ask.nav.retryFrame.take();
        for i in 0..2 {
            let lane = i as i32;
            let at = if self.selectedLane(lane) {
                self.model.frameAt(lane, self.model.player.pos)
            } else {
                -1
            };
            let d = &mut self.presenter.displays[i];
            if at < 0 {
                if d.pending != 0 {
                    unsafe {
                        playback::pb_ui_expect(lane, 0);
                    }
                }
                *d = Display::default();
                self.model.player.frameError[i].clear();
                continue;
            }
            let retry_failed = retry == Some((lane, at)) && d.pending == 0 && !d.failure.is_empty();
            if playing_pair || (d.target == at && !retry_failed) {
                continue;
            }
            if d.pending != 0 {
                unsafe {
                    playback::pb_ui_expect(lane, 0);
                }
            }
            d.target = at;
            d.pending = 0;
            d.failure.clear();
            d.next = if d.frontAt == at && d.front.is_some() {
                d.front.clone()
            } else {
                playback::picture(lane, at, false)
            };
            if d.next.is_none() {
                if !self.entered && self.opening.requested < 0. {
                    self.opening.requested = intro::elapsed();
                }
                let ordered = d.front.is_some()
                    && !retry_failed
                    && forwardScrub(d.frontAt, at, self.entered, self.model.player.playing);
                d.pending = requestFrame(lane, at, false, ordered);
                self.model.ask.nav.markFrame(
                    lane,
                    at,
                    crate::events::diagnostics::Phase::DecodeRequested,
                );
            }
        }
        if !self.complete() {
            setComplete(false);
            if self.presenter.pendingSince < 0. {
                self.presenter.pendingSince = ms();
            }
            return;
        }
        self.publish();
        let p = &mut self.presenter;
        if p.thumbId != 0 {
            return;
        }
        // Limit work even when a frame fails, exceeds the texture budget or
        // is shared by multiple search hits in the current window.
        for index in 0..p.thumbnails.count {
            if p.thumbnails.attempted[index] {
                continue;
            }
            p.thumbnails.attempted[index] = true;
            let key = p.thumbnails.keys[index];
            if playback::picture(key.lane, key.at, true).is_some() {
                continue;
            }
            p.thumbAt = key.at;
            p.thumbScreen = key.lane;
            p.thumbId = request(key.lane, key.at, true);
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_nearby_forward_scrubs_can_retain_a_decoder() {
        for (from, at, eligible) in [
            (-1, 1, false),
            (1, 1, false),
            (9, 1, false),
            (1, 6001, true),
            (1, 8001, true),
            (1, 8002, false),
            (1, i64::MAX, false),
        ] {
            assert_eq!(forwardScrub(from, at, true, false), eligible);
            assert!(!forwardScrub(from, at, false, false));
            assert!(!forwardScrub(from, at, true, true));
        }
    }

    #[test]
    fn receipts_match_the_request_and_publish_the_pair_together() {
        let mut ui = Ui::default();
        ui.model.player.pos = 110;
        for (i, d) in ui.presenter.displays.iter_mut().enumerate() {
            d.pending = 10 + i as i64;
            d.frontAt = 40;
            d.target = 100;
        }
        ui.publish();
        assert!(!complete());
        ui.acceptFrame(&json!({"type":"frame","id":9,"m":0,"at":100}));
        assert_eq!(ui.presenter.displays[0].pending, 10);
        ui.acceptFrame(&json!({"type":"frame","id":10,"m":1,"at":100}));
        assert!(!ui.complete());
        assert_eq!(ui.presenter.displays[0].frontAt, 40);
        assert!(ui.model.player.frameError[0].is_empty());
        ui.acceptFrame(&json!({"type":"frame","id":11,"error":"读取失败"}));
        assert!(ui.complete() && complete());
        assert!(ui.model.player.frameError[0].contains("重新定位"));
        assert_eq!(ui.model.player.frameError[1], "读取失败");
        assert_eq!(ui.presenter.pairedPosition, 110);
        assert!(ui
            .presenter
            .displays
            .iter()
            .all(|d| d.frontAt == 100 && d.front.is_none()));
    }

    #[test]
    fn thumbnail_requests_are_deduplicated_per_lane_and_bounded_by_viewport() {
        let mut m = Model {
            sheet: "search".into(),
            timeline: TimelineState {
                earlier: true,
                windowStart: 200,
                ..Default::default()
            },
            resultsView: ResultsState {
                visibleResults: 4,
                resultOffset: 1,
                ..Default::default()
            },
            ..Default::default()
        };
        m.resultsView.results = [(0, 20), (0, 40), (0, 40), (1, 40), (0, 60), (0, 80)]
            .map(|(thumbLane, t)| SearchResult {
                thumbLane,
                t,
                ..Default::default()
            })
            .to_vec();
        let mut window = ThumbnailWindow::visible(&m);
        assert_eq!(window.count, 3);
        assert_eq!(
            window.keys[..3]
                .iter()
                .map(|k| (k.lane, k.at))
                .collect::<Vec<_>>(),
            [(0, 40), (1, 40), (0, 60)]
        );
        window.include(&m, 2, 100);
        assert_eq!(window.count, 3);
        for at in 100..150 {
            window.include(&m, 0, at)
        }
        assert_eq!(window.count, 12);
    }

    #[test]
    fn speculative_pair_requires_continuous_coverage_and_same_play_run() {
        let mut ui = Ui::default();
        ui.model
            .readTimeline(&json!({"runs":[[10,20,0,"a"],[20,30,0,"b"],[35,60,0,"c"],
                                 [10,60,1,"d"]],"times":[[10,20,35],[10]]}));
        assert!(ui.continuous(0, 10, 25));
        assert!(!ui.continuous(0, 10, 30));
        assert!(!ui.continuous(0, 10, 40));
        assert!(ui.continuous(1, 10, 40));
        ui.entered = true;
        ui.model.player.rate = 60;
        ui.model.player.lane = 2;
        ui.model.moveTo(15);
        ui.model.act("space", 0);
        ui.presenter.ahead = Ahead {
            lane: 2,
            run: ui.model.player.playRun,
            from: 10,
            due: 20,
            ..Default::default()
        };
        assert!(ui.useAhead());
        assert!(ui.presenter.ahead.active());
        assert_eq!(ui.presenter.pairedPosition, -1);
        ui.model.act("space", 0);
        ui.model.act("space", 0);
        assert!(!ui.useAhead());
        assert!(!ui.presenter.ahead.active());
        ui.presenter.ahead = Ahead {
            lane: 2,
            run: ui.model.player.playRun,
            from: 10,
            due: 20,
            ..Default::default()
        };
        ui.model.player.pos = 40;
        assert!(!ui.useAhead());
        assert!(!ui.presenter.ahead.active());
    }
}
