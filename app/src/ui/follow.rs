//! Optional local navigation. Only host-issued frame keys can drive the
//! playhead. UI animation never requests intermediate video frames.
use super::*;
use crate::events::{
    diagnostics::{Phase, Recorder},
    Stamp,
};

const HOLD_MS: f64 = 640.;
// Allow a cold frame to arrive without letting a failed decode pin the rail.
const COLD_MS: f64 = 1600.;
const REPLAY_MS: f64 = 1700.;
const ZOOM_MS: f64 = 460.;

pub(super) use crate::events::{Focus, Visit};
impl Focus {
    pub fn label(self) -> &'static str {
        match self.kind {
            Visit::Match => "检索命中",
            Visit::Sample => "时间轴抽样",
            Visit::Text => "核对文字",
            Visit::Compare => "对比画面",
            Visit::Inspect if self.cropped() => "放大细节",
            Visit::Inspect => "查看画面",
        }
    }
    pub fn cropped(self) -> bool {
        self.bounds != [0, 0, 10000, 10000]
    }
    pub fn selection(self) -> Value {
        json!({"lane":self.lane, "at":self.at, "start":self.start, "bounds":self.bounds})
    }
    fn camera(self) -> Camera {
        let [x, y, u, v] = self.bounds.map(|f| f as f32 / 10000.);
        let scale = (0.70 / (u - x).max(v - y)).clamp(1., 2.6);
        let offset = |center: f32| (center * scale - 0.5).clamp(0., scale - 1.);
        Camera {
            scale,
            x: offset((x + u) * 0.5),
            y: offset((y + v) * 0.5),
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Camera {
    scale: f32,
    x: f32,
    y: f32,
}
impl Camera {
    const WIDE: Self = Self {
        scale: 1.,
        x: 0.,
        y: 0.,
    };
    fn approach(self, target: Self, t: f32) -> Self {
        let blend = |a, b| a + (b - a) * t;
        Self {
            scale: blend(self.scale, target.scale),
            x: blend(self.x, target.x),
            y: blend(self.y, target.y),
        }
    }
    fn image(self, r: Rect) -> Rect {
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        rect(
            r.left - self.x * w,
            r.top - self.y * h,
            w * self.scale,
            h * self.scale,
        )
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Step {
    pub mid: i64,
    pub i: usize,
    pub focus: Focus,
}

#[derive(Clone, Debug)]
struct ReturnPoint {
    lane: i32,
    at: i64,
    pins: Vec<Mark>,
}

#[derive(Clone, Debug, Default)]
pub(super) struct Navigation {
    pub enabled: bool,
    pub paused: bool,
    manual: bool,
    pub replay: bool,
    preview: bool,
    pub current: Option<Step>,
    pub(super) retryFrame: Option<(i32, i64)>,
    origin: Option<ReturnPoint>,
    queued: Option<Step>,
    pub merged: usize,
    pub wide: bool,
    deadline: Option<f64>,
    since: f64,
    displayed: Option<f64>,
    previous: Option<Camera>,
    observation: Option<(Stamp, std::sync::Arc<Recorder>, Focus)>,
    fromLane: i32,
    fromTime: i64,
    #[cfg(feature = "acceptance")]
    pub sample: Option<f64>,
}

impl Navigation {
    pub(super) fn new() -> Self {
        Self {
            enabled: true,
            ..Self::default()
        }
    }
    fn readyForNext(&self) -> f64 {
        self.displayed
            .map_or(self.since + COLD_MS, |at| at + HOLD_MS)
    }

    // The terminal payload can contain reads coalesced by the progress channel.
    // Re-index both cursors without restarting a zoom or taking control back.
    pub(super) fn reconcile(&mut self, turn: &AskTurn) {
        for step in [&mut self.current, &mut self.queued].into_iter().flatten() {
            if step.mid == turn.mid {
                if let Some(i) = turn.trail.iter().rposition(|f| *f == step.focus) {
                    step.i = i;
                }
            }
        }
    }

    pub fn now(&self) -> f64 {
        #[cfg(feature = "acceptance")]
        if let Some(t) = self.sample {
            return t;
        }
        ms()
    }
    fn motion(&self) -> bool {
        #[cfg(feature = "acceptance")]
        if self.sample.is_some() {
            return true;
        }
        intro::motion()
    }
    fn progress(&self, start: f64, duration: f64) -> f32 {
        if !self.motion() {
            return 1.;
        }
        let u = ((self.now() - start) / duration).clamp(0., 1.) as f32;
        1. - (1. - u).powi(3)
    }
    pub fn active(&self) -> bool {
        !self.paused && (self.enabled || self.replay || self.preview)
    }
    pub fn hasReturn(&self) -> bool {
        self.origin.is_some()
    }
    pub fn reset(&mut self) {
        *self = Self {
            enabled: self.enabled,
            #[cfg(feature = "acceptance")]
            sample: self.sample,
            ..Self::default()
        };
    }
    // A queued question keeps the user's controls and return point, but
    // never the previous question's pending seek, zoom, retry or audit stamp.
    pub(super) fn nextTurn(&mut self) {
        let origin = self.origin.take();
        let (paused, manual) = (self.paused, self.manual);
        self.reset();
        self.origin = origin;
        self.paused = paused;
        self.manual = manual;
    }
    fn camera(&self) -> Camera {
        let Some(step) = self.current.filter(|_| self.active()) else {
            return Camera::WIDE;
        };
        let Some(t) = self.displayed else {
            return Camera::WIDE;
        };
        let end = if self.wide {
            Camera::WIDE
        } else {
            step.focus.camera()
        };
        self.previous
            .unwrap_or(Camera::WIDE)
            .approach(end, self.progress(t, ZOOM_MS))
    }
    fn mark(&self, phase: Phase) {
        if let Some((stamp, recorder, _)) = &self.observation {
            recorder.record(*stamp, phase);
        }
    }
    pub(super) fn markFrame(&self, lane: i32, start: i64, phase: Phase) {
        if let Some((stamp, _, f)) = &self.observation {
            if f.lane == lane
                && f.start == start
                && self.active()
                && self
                    .current
                    .is_some_and(|s| s.mid == stamp.key.mid && s.focus == *f)
            {
                self.mark(phase);
            }
        }
    }
    pub fn pause(&mut self) {
        self.manual = false;
        if self.active() {
            self.mark(Phase::Paused);
        }
        if self.enabled || self.replay {
            self.paused = true;
        }
        self.preview = false;
        self.queued = None;
        self.deadline = None;
    }
}

impl AskTurn {
    pub(super) fn canFollow(&self, revision: i64) -> bool {
        self.resumedViewRevision.unwrap_or(self.revision) == revision
    }
    pub(super) fn readStages(&mut self, j: &Value) {
        if let Some(stages) = j["stages"].as_array() {
            if stages.len() == self.stages.len()
                && stages
                    .iter()
                    .zip(&self.stages)
                    .all(|(value, s)| value.as_str() == Some(s.as_str()))
            {
                return;
            }
            let mut next = Vec::new();
            let mut remaining = 4320;
            for line in stages
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .take(12)
            {
                if next.last().is_some_and(|s: &String| s == line) {
                    continue;
                }
                let text: String = line.chars().take(remaining).collect();
                remaining -= text.chars().count();
                next.push(text);
                if remaining == 0 {
                    break;
                }
            }
            if !next.is_empty() {
                self.stages = next;
            }
        }
    }
    fn appendFocus(&mut self, f: Focus) -> Option<Step> {
        if self.trail.last() == Some(&f) {
            return None;
        }
        if self.trail.len() == 32 {
            self.trail.remove(0);
        }
        self.trail.push(f);
        self.lastStep()
    }
    pub(super) fn readTrail(&mut self, j: &Value) -> Option<Step> {
        let prior = self.trail.last().copied();
        if let Some(trail) = j["trail"].as_array() {
            let mut route: Vec<_> = trail
                .iter()
                .rev()
                .filter_map(Focus::read)
                .take(32)
                .collect();
            route.reverse();
            route.dedup();
            if !route.is_empty() {
                self.trail = route;
            }
        }
        if let Some(f) = Focus::read(&j["focus"]) {
            self.appendFocus(f);
        }
        let item = self.lastStep()?;
        (Some(item.focus) != prior).then_some(item)
    }
    pub(super) fn fallbackTrail(&mut self, j: &Value) {
        if !self.trail.is_empty() || !self.searched {
            return;
        }
        self.trail = j["views"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Focus::read)
            .take(24)
            .collect();
        if self.trail.is_empty() {
            self.trail = j["refs"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Focus::read)
                .take(8)
                .map(|f| Focus {
                    kind: Visit::Text,
                    ..f
                })
                .collect();
        }
        self.trail.dedup();
    }
    pub(super) fn visibleStep(&self) -> Option<Step> {
        self.pendingView
            .map(|focus| Step {
                mid: self.mid,
                i: self.trail.len(),
                focus,
            })
            .or_else(|| self.lastStep())
    }
    pub(super) fn lastStep(&self) -> Option<Step> {
        Some(Step {
            mid: self.mid,
            i: self.trail.len().checked_sub(1)?,
            focus: *self.trail.last()?,
        })
    }
}

impl Model {
    // This handler owns no producer lock. A late frame cannot overtake a
    // confirmed receipt, resurrect a failed request, or undo a manual pause.
    pub(super) fn consumeSignals(&mut self, subscription: crate::events::Subscription) {
        let key = subscription.key();
        let a = &self.ask;
        if a.chatId != key.request || a.chatCid != key.cid || a.chatState != "working" {
            return;
        }
        let recorder = subscription.recorder.clone();
        let Some(snapshot) = subscription.read() else {
            return;
        };
        let Some(t) = self.turnMut().filter(|t| t.mid == key.mid) else {
            return;
        };
        let data = t.events.accept(key, snapshot);
        if let Some(chat) = data.chat {
            self.readAsk(&chat.value);
        }
        let revision = self.cfg.configRevision;
        let Some(t) = self.turnMut().filter(|t| t.mid == key.mid) else {
            return;
        };
        if let Some(update) = data.meter {
            let m = update.value;
            t.readOutput(m.tokens, m.estimated, m.per_second);
            repaint();
        }
        let Some(update) = data.camera else { return };
        if !t.canFollow(revision) {
            return;
        }
        let camera = update.value;
        let old = t.pendingView;
        if camera.confirmed_seq > t.focusSeq {
            t.focusSeq = camera.confirmed_seq;
            if let Some(f) = camera.committed {
                t.appendFocus(f);
            }
        }
        if camera.preview_seq >= t.previewSeq {
            t.previewSeq = camera.preview_seq;
            t.pendingView = camera.candidate;
        }
        let target = t.visibleStep();
        if let Some(r) = &recorder {
            r.record(update.stamp, Phase::UiReceived);
        }
        if let Some(step) = target {
            let n = &mut self.ask.nav;
            if !n
                .observation
                .as_ref()
                .is_some_and(|(s, _, f)| s.key == key && *f == step.focus)
            {
                n.observation = recorder.map(|r| (update.stamp, r, step.focus));
            }
            // A selected picture supersedes an in-flight search animation.
            // A burst of text hits should leave the current zoom readable.
            let immediate = camera.candidate.is_some()
                || old.is_some()
                || matches!(step.focus.kind, Visit::Inspect | Visit::Compare);
            self.routeFollow(step, immediate);
        } else if old.is_some() {
            let n = &mut self.ask.nav;
            if n.current
                .is_some_and(|s| s.mid == key.mid && Some(s.focus) == old)
            {
                n.current = None;
            }
            if n.queued
                .is_some_and(|s| s.mid == key.mid && Some(s.focus) == old)
            {
                n.queued = None;
                n.deadline = None;
            }
            n.observation = None;
        }
        repaint();
    }
    // A single UI snapshot can cover multiple completed tools. Sequence
    // numbers make repeated text deltas free of duplicate camera movements.
    pub(super) fn liveSteps(&mut self, turn: &mut AskTurn, j: &Value) {
        let seq = j["focusSeq"].as_u64().unwrap_or(0);
        let eligible = turn.canFollow(self.cfg.configRevision);
        if seq == 0 || seq > turn.focusSeq {
            if seq != 0 {
                turn.pendingView = None;
                let behind = seq.saturating_sub(turn.focusSeq + 1).min(3) as usize;
                if let Some(lead) = j["focusLead"].as_array() {
                    for item in &lead[lead.len().saturating_sub(behind)..] {
                        if let Some(step) = Focus::read(item).and_then(|f| turn.appendFocus(f)) {
                            if eligible {
                                self.offerFollow(step);
                            }
                        }
                    }
                }
                turn.focusSeq = seq;
            }
            if let Some(step) = turn.readTrail(j).filter(|_| eligible) {
                self.offerFollow(step);
            }
        }
        // An approved selection can move the camera while the provider
        // is answering. It is not a receipt and never enters the replay.
        let preview = j["previewSeq"].as_u64().unwrap_or(0);
        if preview > turn.previewSeq {
            turn.previewSeq = preview;
            turn.pendingView = j["focusPreview"]
                .as_array()
                .and_then(|items| items.iter().rev().find_map(Focus::read));
            if eligible && turn.pendingView.is_some() {
                if let Some(step) = turn.visibleStep() {
                    // An approved picture is what the model is processing now.
                    // Do not wait for an earlier search animation or cold frame.
                    self.routeFollow(step, true);
                }
            }
        }
    }
    fn followVisible(&self) -> bool {
        self.ask.chatOpen
            && self.sheet == "-"
            && !self.player.large
            && !self.pointer.dragging
            && self.ask.chatPop.is_empty()
            && self.ask.chatState != "confirm"
    }
    pub(super) fn pauseFollow(&mut self) {
        if self.ask.chatOpen && (self.asking() || self.ask.nav.current.is_some()) {
            self.ask.nav.pause();
            self.ask.nav.manual = true;
        }
    }
    pub(super) fn canResumeFollow(&self) -> bool {
        let n = &self.ask.nav;
        n.paused
            && if n.replay {
                n.current.is_some()
            } else {
                n.enabled
                    && self.cfg.historyTools
                    && self.turn().is_some_and(|t| {
                        t.canFollow(self.cfg.configRevision)
                            && (self.asking()
                                || (self.ask.chatState == "done" && t.visibleStep().is_some()))
                    })
            }
    }
    pub(super) fn followStep(&self) -> Option<Step> {
        let n = &self.ask.nav;
        n.current.filter(|s| {
            n.active()
                && self.ask.chatOpen
                && !self.player.large
                && self.player.pos == s.focus.at
                && self.player.lane == s.focus.lane
        })
    }
    fn modelFrameFailed(&self, f: Focus) -> bool {
        !self.player.frameError[f.lane as usize].is_empty() && self.frameAt(f.lane, f.at) == f.start
    }
    pub(super) fn followAnimating(&self) -> bool {
        let n = &self.ask.nav;
        self.followVisible()
            && self.followStep().is_some()
            && n.motion()
            && (n.now() - n.since < 300. || n.displayed.is_some_and(|t| n.now() - t < ZOOM_MS))
    }
    pub(super) fn followDelay(&self) -> Option<u32> {
        let n = &self.ask.nav;
        if !self.followVisible() || !n.active() {
            return None;
        }
        Some((n.deadline? - n.now()).ceil().max(0.) as u32)
    }
    pub(super) fn followRail(&self) -> i64 {
        let Some(step) = self.followStep() else {
            return self.player.pos;
        };
        let n = &self.ask.nav;
        let limit = self.span() / 3;
        let offset = (n.fromTime - step.focus.at).clamp(-limit, limit);
        step.focus.at + (offset as f64 * (1. - n.progress(n.since, 270.)) as f64) as i64
    }
    fn displayStep(&mut self, step: Step) {
        let f = step.focus;
        if self.referenceKnownMissing(f.lane, f.at, f.start) {
            self.ask.nav.pause();
            self.tell("这一步的原画面已不可用");
            return;
        }
        let n = &mut self.ask.nav;
        if !n.active() {
            return;
        }
        let same = n.current.is_some_and(|prev| {
            prev.focus.lane == f.lane
                && prev.focus.start == f.start
                && self.player.lane == f.lane
                && self.player.pos == prev.focus.at
        });
        n.previous = same.then(|| n.camera());
        n.origin.get_or_insert_with(|| ReturnPoint {
            lane: self.player.lane,
            at: self.player.pos,
            pins: self.player.pinned.clone(),
        });
        n.fromLane = self.player.lane;
        n.fromTime = self.player.pos;
        n.since = n.now();
        n.displayed = None;
        n.wide = false;
        n.current = Some(step);
        n.retryFrame = Some((f.lane, f.start));
        n.queued = None;
        n.deadline = n.replay.then_some(n.since + REPLAY_MS);
        self.player.lane = f.lane;
        self.seekWithoutInput(f.at);
        repaint();
    }
    pub(super) fn commitReveal(&mut self, t: &AskTurn, target: &SearchResult, start: i64) {
        let n = &mut self.ask.nav;
        n.queued = None;
        n.deadline = None;
        if let Some((i, &focus)) = t
            .trail
            .iter()
            .enumerate()
            .rev()
            .find(|(_, f)| f.lane == target.lane && f.at == target.t && f.start == start)
        {
            if !n
                .current
                .is_some_and(|s| s.mid == t.mid && s.focus == focus)
            {
                self.displayStep(Step {
                    mid: t.mid,
                    i,
                    focus,
                });
            }
        } else {
            n.current = None;
            self.player.lane = target.lane;
            self.seekWithoutInput(target.t);
        }
    }
    pub(super) fn offerFollow(&mut self, step: Step) {
        self.routeFollow(step, false);
    }
    fn routeFollow(&mut self, step: Step, preview: bool) {
        if !self.ask.nav.enabled
            || self.ask.nav.paused
            || self.ask.nav.replay
            || !self.cfg.historyTools
        {
            return;
        }
        if !self.ask.chatOpen
            || self.player.playing
            || self.player.gliding
            || self.pointer.dragging
            || self.player.large
        {
            self.ask.nav.pause();
            return;
        }
        let visible = self.followVisible();
        let n = &mut self.ask.nav;
        // A successful receipt replaces its pending preview in place.
        if let Some(s) = n.queued.as_mut().or(n.current.as_mut()) {
            if s.mid == step.mid && s.focus == step.focus {
                s.i = step.i;
                return;
            }
        }
        let next = if !preview && n.current.is_some() {
            n.readyForNext()
        } else {
            n.now()
        };
        if !visible || n.now() < next {
            if n.queued.replace(step).is_some() {
                n.merged += 1;
            }
            n.deadline = Some(next);
            return;
        }
        self.displayStep(step);
    }
    pub(super) fn advanceFollow(&mut self) {
        if self.followDelay() != Some(0) {
            return;
        }
        let n = &mut self.ask.nav;
        n.deadline = None;
        if let Some(step) = n.queued.take() {
            if self.cfg.historyTools
                && !self.player.playing
                && !self.player.gliding
                && self
                    .turn()
                    .is_some_and(|t| t.mid == step.mid && t.canFollow(self.cfg.configRevision))
            {
                self.displayStep(step);
            }
            return;
        }
        let Some(prev) = n.current.filter(|_| n.replay) else {
            return;
        };
        let i = prev.i + 1;
        if let Some(&focus) = self.chatTurn(prev.mid).and_then(|t| t.trail.get(i)) {
            self.displayStep(Step {
                mid: prev.mid,
                i,
                focus,
            });
        }
    }
    pub(super) fn previewReceipt(&mut self, step: Step) {
        let n = &mut self.ask.nav;
        n.preview = true;
        n.replay = false;
        n.paused = false;
        self.displayStep(step);
    }

    pub(super) fn followAction(&mut self, op: &str, mid: Option<i64>) -> bool {
        match op {
            "track" => {
                let n = &mut self.ask.nav;
                if n.enabled {
                    n.enabled = false;
                    n.pause();
                    n.replay = false;
                    n.current = None;
                } else if self.cfg.historyTools {
                    n.enabled = true;
                    n.paused = false;
                    n.replay = false;
                    if self.ask.chatState == "working" {
                        if let Some(step) = self
                            .turn()
                            .filter(|t| t.canFollow(self.cfg.configRevision))
                            .and_then(AskTurn::visibleStep)
                        {
                            self.displayStep(step);
                        }
                    }
                }
            }
            "trackPause" => self.ask.nav.pause(),
            "trackRetry" => {
                if let Some(step) = self.followStep() {
                    if self.modelFrameFailed(step.focus) {
                        self.ask.nav.retryFrame = Some((step.focus.lane, step.focus.start));
                        repaint();
                    }
                }
            }
            "trackResume" => {
                if !self.canResumeFollow() {
                    return true;
                }
                let n = &mut self.ask.nav;
                if n.paused {
                    n.mark(Phase::Resumed);
                }
                n.paused = false;
                if n.replay {
                    if let Some(step) = n.current {
                        self.displayStep(step);
                    }
                } else if n.enabled && self.cfg.historyTools {
                    if let Some(step) = self
                        .turn()
                        .filter(|t| t.canFollow(self.cfg.configRevision))
                        .and_then(AskTurn::visibleStep)
                    {
                        self.displayStep(step);
                    }
                }
            }
            "trackReturn" => {
                let n = &mut self.ask.nav;
                let Some(point) = n.origin.take() else {
                    return true;
                };
                n.reset();
                if self.asking() {
                    self.ask.nav.pause();
                }
                self.player.lane = point.lane;
                self.seekWithoutInput(point.at);
                if self.player.pos == point.at {
                    self.player.pinned = point.pins;
                }
            }
            "trackZoom" => {
                let n = &mut self.ask.nav;
                n.previous = Some(n.camera());
                n.displayed = Some(n.now());
                n.fromLane = self.player.lane;
                n.wide = !n.wide;
            }
            "replay" => {
                if self.asking() {
                    self.tell("回答完成后可以回放");
                    return true;
                }
                let Some(t) = mid.and_then(|mid| self.chatTurn(mid)).filter(|t| t.done) else {
                    return true;
                };
                let Some(&focus) = t.trail.first() else {
                    return true;
                };
                let step = Step {
                    mid: t.mid,
                    i: 0,
                    focus,
                };
                let n = &mut self.ask.nav;
                n.preview = false;
                n.replay = true;
                n.paused = false;
                n.merged = 0;
                self.displayStep(step);
            }
            _ => return false,
        }
        true
    }
}

impl Ui {
    pub(super) fn followDisplayReady(&self, focus: Focus) -> bool {
        let d = &self.presenter.displays[focus.lane as usize];
        d.front.is_some()
            && d.frontAt == focus.start
            && d.pending == 0
            && self.model.frameAt(focus.lane, focus.at) == focus.start
    }

    // Start the zoom after publication, even if a cold seek outlasts the
    // original movement. A stale front buffer never gets the next crop.
    pub(super) fn followMonitor(&mut self, mut r: Rect, lane: i32) -> Rect {
        let Some(s) = self.model.followStep().filter(|s| s.focus.lane == lane) else {
            return r;
        };
        if !self.followDisplayReady(s.focus) {
            if self
                .model
                .referenceKnownMissing(lane, s.focus.at, s.focus.start)
            {
                self.model.ask.nav.pause();
                self.model.tell("原画面已不可用，已暂停跟随");
            }
            return r;
        }
        let n = &mut self.model.ask.nav;
        let now = n.now();
        if n.displayed.is_none() {
            if !n.replay {
                n.markFrame(lane, s.focus.start, Phase::Presented);
            }
            if n.replay {
                n.deadline = Some(now + REPLAY_MS);
            } else if n.queued.is_some() {
                n.deadline = Some(now + HOLD_MS);
            }
        }
        let first = *n.displayed.get_or_insert(now);
        if n.fromLane != lane {
            let k = 1. - n.progress(first, 300.);
            let dx = if lane == 0 { -26. * k } else { 26. * k };
            let inset = 8. * k;
            r.left += dx + inset;
            r.right += dx - inset;
            r.top += inset;
            r.bottom -= inset;
        }
        r
    }

    pub(super) fn followImage(&self, r: Rect, lane: i32, at: i64) -> Rect {
        if self.model.followStep().is_some_and(|s| {
            s.focus.lane == lane && s.focus.start == at && self.followDisplayReady(s.focus)
        }) {
            self.model.ask.nav.camera().image(r)
        } else {
            r
        }
    }
    // A brief focus cue uses the published frame only. It never invents
    // a crop or implies that a text lookup was sent to a vision model.
    pub(super) fn followArrival(&self, r: Rect, lane: i32) {
        let n = &self.model.ask.nav;
        let Some(start) = n.displayed else { return };
        if n.replay
            || n.preview
            || !self
                .model
                .followStep()
                .is_some_and(|s| s.focus.lane == lane && self.followDisplayReady(s.focus))
        {
            return;
        }
        let t = n.progress(start, ZOOM_MS);
        if t >= 1. {
            return;
        }
        let d = 5. + (1. - t) * 10.;
        let length = 18. + 14. * (1. - t);
        for (x, dx) in [(r.left + d, 1.), (r.right - d, -1.)] {
            for (y, dy) in [(r.top + d, 1.), (r.bottom - d, -1.)] {
                for (ink, w) in [(0xffffff00, 4.), (0x416bff00, 2.)] {
                    let color = ink | (215. * (1. - t * t)) as u32;
                    self.line(x + dx * length, y, x, y, color, w);
                    self.line(x, y, x, y + dy * length, color, w);
                }
            }
        }
    }
    pub(super) fn followPlayhead(&self, y: f32) {
        let n = &self.model.ask.nav;
        if n.replay
            || n.preview
            || self.model.followStep().is_none()
            || (!self.model.asking() && n.now() - n.since >= 290.)
        {
            return;
        }
        let x = W * 0.5;
        let t = n.progress(n.since, 290.);
        let r = 5. + 10. * t;
        self.round(
            rect(x - r, y - r, 2. * r, 2. * r),
            r,
            0x425dff00 | (110. * (1. - t)) as u32,
            0.,
        );
        self.round(rect(x - 3., y - 3., 6., 6.), 3., INDIGO, 0.);
    }
    pub(super) fn followOutline(&self, r: Rect, lane: i32) {
        let Some(step) = self.model.followStep().filter(|s| {
            s.focus.lane == lane && s.focus.cropped() && self.followDisplayReady(s.focus)
        }) else {
            return;
        };
        let n = &self.model.ask.nav;
        let image = n.camera().image(r);
        self.frameOutline(r, image, step.focus.bounds);
    }
    pub(super) fn frameOutline(&self, frame: Rect, image: Rect, bounds: [i64; 4]) {
        let [x, y, u, v] = bounds.map(|i| i as f32 / 10000.);
        let (w, h) = (image.right - image.left, image.bottom - image.top);
        let part = Rect {
            left: image.left + x * w,
            top: image.top + y * h,
            right: image.left + u * w,
            bottom: image.top + v * h,
        };
        self.clip(frame);
        for r in [
            Rect {
                bottom: part.top,
                ..frame
            },
            Rect {
                top: part.bottom,
                ..frame
            },
            Rect {
                top: part.top,
                bottom: part.bottom,
                right: part.left,
                ..frame
            },
            Rect {
                top: part.top,
                bottom: part.bottom,
                left: part.right,
                ..frame
            },
        ] {
            if r.right > r.left && r.bottom > r.top {
                self.round(r, 0., 0x0e1c3735, 0.);
            }
        }
        self.round(part, 5., 0xffffffdc, 4.);
        self.round(part, 5., 0x396bf5ff, 2.);
        self.unclip();
    }

    pub(super) fn followBar(&mut self, x: f32, y: f32, right: f32) {
        let n = &self.model.ask.nav;
        let (on, paused, replay, wide, origin, current) = (
            n.enabled,
            n.paused,
            n.replay,
            n.wide,
            n.hasReturn(),
            n.current,
        );
        let active = n.active();
        let resumable = self.model.canResumeFollow();
        let manual = n.manual;
        let left = x;
        let mut edge = right;
        let mut action = |ui: &mut Ui, id: &str, title: &str, active: bool| {
            edge -= 86.;
            ui.askTag(rect(edge, y, 78., 31.), id, title, active);
        };
        if self.model.canMarkRegion() {
            let armed = self.model.ask.region.armed;
            action(
                self,
                "region",
                if armed {
                    "取消圈选"
                } else if self.model.asking() {
                    "圈选纠正"
                } else {
                    "圈选提问"
                },
                armed,
            );
        }
        if origin {
            action(self, "trackReturn", "返回原处", false);
        }
        let failed = self.model.followStep().is_some_and(|s| {
            let d = &self.presenter.displays[s.focus.lane as usize];
            d.target == s.focus.start && d.pending == 0 && !d.failure.is_empty()
        });
        if failed {
            action(self, "trackRetry", "重新定位", true);
        } else if resumable {
            action(
                self,
                "trackResume",
                if replay {
                    "继续回放"
                } else {
                    "恢复跟随"
                },
                true,
            );
        } else if active && (current.is_some() || self.model.asking()) {
            if let Some(s) = current {
                if s.focus.cropped() {
                    action(
                        self,
                        "trackZoom",
                        if wide { "放大局部" } else { "查看全图" },
                        false,
                    );
                }
            }
            let playing = replay
                && current.is_some_and(|s| {
                    self.model
                        .chatTurn(s.mid)
                        .is_some_and(|t| s.i + 1 < t.trail.len())
                });
            if self.model.asking() || playing {
                action(
                    self,
                    "trackPause",
                    if replay {
                        "暂停回放"
                    } else {
                        "暂停跟随"
                    },
                    false,
                );
            }
        }
        let status = if self.model.ask.region.armed {
            if self.model.ask.region.export.is_some() {
                "拖动框选，松开即复制。Esc 取消"
            } else if self.model.asking() || !self.model.cfg.visionEnabled {
                "在画面上拖动框选，位置将写入文字草稿"
            } else {
                "拖动框选局部，发送前可核对附件"
            }
            .to_owned()
        } else if resumable {
            if replay {
                "回放已暂停"
            } else if manual {
                "已手动接管"
            } else {
                "跟随已暂停"
            }
            .to_owned()
        } else if let Some(s) = current.filter(|_| active) {
            let screen = if s.focus.lane == 0 {
                "主屏"
            } else {
                "副屏"
            };
            let count = if failed {
                "画面读取失败".to_owned()
            } else if replay {
                let count = self.model.chatTurn(s.mid).map_or(0, |t| t.trail.len());
                if count == s.i + 1 {
                    format!("回放结束  ·  {count} 步")
                } else {
                    format!("回放  {}/{count}", s.i + 1)
                }
            } else if !self.followDisplayReady(s.focus) {
                "正在定位".to_string()
            } else {
                if self
                    .model
                    .chatTurn(s.mid)
                    .is_some_and(|t| t.pendingView == Some(s.focus))
                {
                    "准备看图".to_owned()
                } else {
                    s.focus.label().to_owned()
                }
            };
            format!(
                "{count}   ·   {screen}    {}  {}",
                dayLabel(s.focus.at),
                clockLabel(s.focus.at, true)
            )
        } else if on && paused && self.model.ask.chatState == "error" {
            "下次提问时恢复跟随".to_owned()
        } else if on && self.model.cfg.historyTools && self.model.asking() {
            "检索命中后同步画面".to_string()
        } else if on && self.model.cfg.historyTools {
            "拖动时间轴可接管".to_string()
        } else {
            String::new()
        };
        if !status.is_empty() {
            self.text(
                rect(left, y, edge - left - 5., 32.),
                &status,
                12.5,
                450,
                0x425d81ff,
                0,
            );
        }
    }

    pub(super) fn followReceipt(&mut self, t: &AskTurn, l: f32, a: f32, live: bool) {
        let n = &self.model.ask.nav;
        let showing = n.current.filter(|s| s.mid == t.mid && n.active());
        let (i, f) = showing.map(|s| (s.i, s.focus)).unwrap_or_else(|| {
            let s = t.visibleStep().unwrap();
            (s.i, s.focus)
        });
        let mut text = if live && t.pendingView == Some(f) {
            format!(
                "准备看图   ·   {}   {}",
                if f.lane == 0 { "主屏" } else { "副屏" },
                clockLabel(f.at, true)
            )
        } else if !live && showing.is_none() {
            format!("查找过程   ·   {} 步", t.trail.len())
        } else {
            let prefix = if n.replay && showing.is_some() {
                "回放"
            } else {
                f.label()
            };
            format!(
                "{prefix}   ·   {}   {}    {} / {}",
                if f.lane == 0 { "主屏" } else { "副屏" },
                clockLabel(f.at, true),
                (i + 1).min(t.trail.len()),
                t.trail.len()
            )
        };
        if live && n.merged > 0 {
            text += &format!("   ·   合并 {} 步", n.merged);
        }
        self.round(
            rect(l + 5., a + 9., 6., 6.),
            3.,
            if showing.is_some() {
                INDIGO
            } else {
                0xa3b6d6ff
            },
            0.,
        );
        self.text(
            rect(l + 24., a, 303., 24.),
            &text,
            12.,
            450,
            if showing.is_some() { INDIGO } else { MUTED },
            0,
        );
        if t.done && !self.model.asking() {
            self.askTag(
                rect(l + 330., a - 2., 86., 27.),
                "replay",
                if n.replay && showing.is_some() {
                    "重新回放"
                } else {
                    "回放过程"
                },
                false,
            );
        }
    }
}

#[cfg(test)]
mod navigation_tests {
    use super::*;
    #[test]
    fn final_trace_reindexes_coalesced_reads_without_replaying_them() {
        let mut t = AskTurn::default();
        let first = json!({"lane":0,"at":7,"start":7,"kind":"text"});
        let last = json!({"lane":1,"at":10,"start":10,"kind":"text"});
        let current = t.readTrail(&json!({"focus":last})).unwrap();
        let mut n = Navigation {
            current: Some(current),
            paused: true,
            ..Default::default()
        };
        assert!(t.readTrail(&json!({"trail":[first,last]})).is_none());
        n.reconcile(&t);
        assert!(n.paused && n.current.unwrap().i == 1 && n.deadline.is_none());
    }
    #[test]
    fn zoom_respects_screen_edges_and_keeps_crop_visible() {
        for bounds in [
            [0, 0, 160, 200],
            [9200, 9100, 10000, 10000],
            [500, 200, 9700, 8600],
            [1300, 4200, 6700, 7400],
        ] {
            let f = Focus {
                lane: 0,
                at: 12,
                start: 10,
                bounds,
                kind: Visit::Inspect,
            };
            let end = f.camera();
            assert!((1.0..=2.6).contains(&end.scale));
            for i in 0..=10 {
                let camera = Camera::WIDE.approach(end, i as f32 / 10.);
                let [x, y, u, v] = bounds.map(|v| v as f32 / 10000.);
                assert!(
                    x * camera.scale >= camera.x - 0.00001
                        && y * camera.scale >= camera.y - 0.00001
                );
                assert!(
                    u * camera.scale - camera.x <= 1.00001
                        && v * camera.scale - camera.y <= 1.00001
                );
            }
        }
    }
}
