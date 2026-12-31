//! User-specified coordinates are pinned to a displayed, decoded frame.
//! Live corrections are editable text and never grant image access.
use super::*;
use follow::{Focus, Visit};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetCapture, ReleaseCapture, SetCapture};

#[derive(Clone, Default)]
pub(super) struct Region {
    pub armed: bool,
    pub(super) export: Option<Focus>,
    drag: Option<Drag>,
    pub crop: Option<Focus>,
}
#[derive(Clone, Copy)]
struct Drag {
    frame: Rect,
    source: Focus,
    origin: [i64; 2],
    live: bool,
}
impl Drag {
    fn point(frame: Rect, x: f32, y: f32) -> [i64; 2] {
        let units =
            |v: f32, a: f32, b: f32| (((v - a) / (b - a)).clamp(0., 1.) * 10000.).round() as i64;
        [
            units(x, frame.left, frame.right),
            units(y, frame.top, frame.bottom),
        ]
    }
    fn extend(&mut self, x: f32, y: f32) {
        let [x, y] = Self::point(self.frame, x, y);
        let [a, b] = self.origin;
        self.source.bounds = [x.min(a), y.min(b), x.max(a), y.max(b)];
    }
}

impl Model {
    pub(super) fn canMarkRegion(&self) -> bool {
        self.ask.chatOpen
            && !self.player.large
            && self.sheet == "-"
            && !self.restoringChat()
            && self.ask.chatState != "confirm"
            && !self.needsModel()
            && (self.cfg.historyTools || self.cfg.visionEnabled)
    }
    pub(super) fn toggleRegion(&mut self) {
        if !self.canMarkRegion() {
            return;
        }
        if !self.composition.is_empty() {
            self.tell("请先完成输入法选字");
            return;
        }
        if !self.asking()
            && (self.ask.chatReference.is_some()
                || self.ask.chatImage && self.ask.region.crop.is_none())
        {
            self.tell("请先移除现有附件");
            return;
        }
        self.pauseFollow();
        self.player.playing = false;
        self.player.gliding = false;
        self.ask.region.armed = !self.ask.region.armed;
    }

    pub(super) fn applyRegion(&mut self, source: Focus, live: bool) {
        if !self.canMarkRegion()
            || self.referenceKnownMissing(source.lane, source.at, source.start)
            || source.at != self.player.pos
            || !self.composition.is_empty()
        {
            self.tell("画面或输入已变化，请重新圈选");
            return;
        }
        if live || self.asking() || !self.cfg.visionEnabled {
            let [x, y, u, v] = source.bounds.map(|i| i as f32 / 100.);
            let label = if source.lane == 0 { "主屏" } else { "副屏" };
            let line = format!(
                "请核对{} {} {label}的框选区域（左上 {x:.1}%、{y:.1}%，右下 {u:.1}%、{v:.1}%）。",
                dateLabel(source.at),
                clockLabel(source.at, true)
            );
            let draft = if self.ask.chatDraft.is_empty() {
                line
            } else {
                format!("{}\n{line}", self.ask.chatDraft)
            };
            if utf16_len(&draft) > 400 {
                self.tell("草稿空间不足，请先缩短文字再圈选");
                return;
            }
            self.setDraft(draft);
            self.tell("已将位置写入草稿，仅补充文字");
        } else {
            self.ask.chatReference = None;
            self.ask.chatAttached = false;
            self.ask.chatImage = true;
            self.ask.imageAt = source.at;
            self.ask.imageLane = source.lane;
            self.ask.region.crop = Some(source);
            if self.ask.chatDraft.is_empty() {
                self.setDraft("请帮我看一下圈选的部分。");
            }
        }
        self.focus = "ask/input".into();
    }
}
impl Ui {
    pub(super) fn regionOverlay(&self, r: Rect, lane: i32) {
        let region = &self.model.ask.region;
        if region.export.is_some_and(|f| f.lane != lane) {
            return;
        }
        let source = if let Some(drag) = region.drag {
            Some(drag.source)
        } else if self.model.ask.chatImage && !region.armed {
            region.crop
        } else {
            None
        };
        if let Some(f) = source.filter(|f| {
            f.lane == lane && f.at == self.model.player.pos && self.followDisplayReady(*f)
        }) {
            let [x, y, u, v] = f.bounds;
            if u > x && v > y {
                self.frameOutline(r, r, f.bounds);
            }
        } else if region.armed && region.drag.is_none() {
            self.round(r, 15., 0x4268ded0, 2.);
        }
    }
    pub(super) fn cancelRegion(&mut self, w: HWND, release: bool) {
        let s = &mut self.model.ask.region;
        s.armed = false;
        s.export = None;
        if s.drag.take().is_some() && release && !w.is_invalid() && unsafe { GetCapture() } == w {
            unsafe {
                let _ = ReleaseCapture();
            }
        }
        repaint();
    }
    pub(super) fn regionPointer(&mut self, w: HWND, msg: u32, x: f32, y: f32) -> bool {
        if !self.model.ask.region.armed {
            return false;
        }
        let output = self.model.ask.region.export;
        if msg == WM_RBUTTONUP
            || output.map_or_else(
                || !self.model.canMarkRegion(),
                |f| self.model.sheet != "-" || !self.exportReady(f),
            )
        {
            self.cancelRegion(w, true);
            return true;
        }
        if let Some(drag) = self.model.ask.region.drag.as_mut() {
            drag.extend(x, y);
            if msg == WM_LBUTTONUP {
                let end = *drag;
                self.cancelRegion(w, true);
                let [l, t, r, b] = end.source.bounds;
                if (r - l) as f32 * (end.frame.right - end.frame.left) < 55000.
                    || (b - t) as f32 * (end.frame.bottom - end.frame.top) < 55000.
                {
                    self.model.tell("请拖动鼠标选中要查看的区域");
                } else if output.is_some() && self.exportReady(end.source) {
                    export::request(export::Job::Copy(end.source));
                } else if output.is_none() && self.followDisplayReady(end.source) {
                    self.model.applyRegion(end.source, end.live);
                } else {
                    self.model.tell("画面已变化，请重新圈选");
                }
            }
            repaint();
            return true;
        }
        if msg != WM_LBUTTONDOWN {
            return false;
        }
        let id = self.controlAt(x, y);
        if id == "ask/region" {
            if output.is_some() {
                self.cancelRegion(w, true);
                return true;
            }
            return false;
        }
        if !matches!(id.as_str(), "video0" | "video1") {
            self.cancelRegion(w, true);
            return false;
        }
        let lane = i32::from(id == "video1");
        if output.is_some_and(|f| f.lane != lane) {
            self.model.tell("请在指定的屏幕上框选");
            repaint();
            return true;
        }
        let at = self.model.player.pos;
        let start = self.model.frameAt(lane, at);
        let source = Focus {
            lane,
            at,
            start,
            bounds: [0; 4],
            kind: Visit::Inspect,
        };
        if start <= 0 || !self.followDisplayReady(source) {
            self.model.tell("画面尚未就绪");
            repaint();
            return true;
        }
        let Some(frame) = self
            .surface
            .hits
            .iter()
            .rev()
            .find(|h| h.id == id)
            .map(|h| h.r)
        else {
            return true;
        };
        self.model.pointer.pressed.clear();
        self.model.ask.region.drag = Some(Drag {
            frame,
            source,
            origin: Drag::point(frame, x, y),
            live: self.model.asking(),
        });
        if !w.is_invalid() {
            unsafe {
                SetCapture(w);
            }
            if unsafe { GetCapture() } != w {
                self.cancelRegion(w, false);
            }
        }
        true
    }
}
