use super::*;

pub const INK: u32 = 0x19294aff;
pub const MUTED: u32 = 0x637698ff;
pub const INDIGO: u32 = 0x4268deff;

// Leave the supplement/queue actions through x + 231 and send at x + 398.
const USAGE_LEFT: f32 = 235.;

#[derive(Default)]
pub struct AskEdit {
    pub lines: Option<IDWriteTextLayout>,
    pub x: f32,
    pub y: f32,
    pub offset: f32,
    pub extra: f32,
}

// The chat pane has a fixed logical width at every desktop scale. Only
// waiting previews and the original input affect question wrapping.
pub(super) struct AskBubble {
    source: String,
    waiting: bool,
    width: f32,
    height: f32,
    layout: IDWriteTextLayout,
}

impl Ui {
    pub fn sparkle(&self, x: f32, y: f32, size: f32) {
        let star = |cx: f32, cy: f32, radius: f32, fill: u32| unsafe {
            let path = self
                .surface
                .factory
                .as_ref()
                .unwrap()
                .CreatePathGeometry()
                .unwrap();
            let sink = path.Open().unwrap();
            sink.BeginFigure(pt(cx, cy - radius), D2D1_FIGURE_BEGIN_FILLED);
            let k = radius * 0.21;
            for (a, b, c, d) in [
                (k, -k, radius, 0.),
                (k, k, 0., radius),
                (-k, k, -radius, 0.),
                (-k, -k, 0., -radius),
            ] {
                let p = pt(cx + a, cy + b);
                sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                    point1: p,
                    point2: p,
                    point3: pt(cx + c, cy + d),
                });
            }
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            sink.Close().unwrap();
            self.dc().FillGeometry(&path, self.brush(fill), None);
        };
        star(x - size * 0.13, y + size * 0.09, size * 0.46, 0x4c62ffff);
        star(x + size * 0.24, y - size * 0.27, size * 0.24, 0x8357ffff);
    }

    pub fn askIcon(&self, x: f32, y: f32, glyph: &str, c: u32) {
        let stroke = |a: f32, b: f32, d: f32, e: f32| self.line(x + a, y + b, x + d, y + e, c, 1.3);
        match glyph {
            "history" | "clock" | "retry" => {
                self.round(rect(x - 6.5, y - 6.5, 13., 13.), 6.5, c, 1.15);
                if glyph != "retry" {
                    stroke(0., -4., 0., 0.);
                    stroke(0., 0., 3., 2.);
                }
                if glyph != "clock" {
                    stroke(-7., -7., -7., -3.);
                    stroke(-7., -3., -3., -3.);
                }
            }
            "toggle" => {
                self.round(rect(x - 7., y - 6., 14., 12.), 1.6, c, 1.2);
                stroke(1., -6., 1., 6.);
                stroke(-4., -3., -1., 0.);
                stroke(-1., 0., -4., 3.);
            }
            "latest" => {
                stroke(0., -6., 0., 6.);
                stroke(0., 6., -5., 1.);
                stroke(0., 6., 5., 1.);
            }
            "trash" => {
                stroke(-6., -4., 6., -4.);
                stroke(-2., -6., 2., -6.);
                stroke(-4., -2., -3.5, 6.);
                stroke(4., -2., 3.5, 6.);
                stroke(-3.5, 6., 3.5, 6.);
            }
            "new" | "edit" => {
                stroke(-6., -5., 0., -5.);
                stroke(-6., -5., -6., 7.);
                stroke(-6., 7., 6., 7.);
                stroke(6., 7., 6., 0.);
                stroke(-2., 2., 6., -6.);
                stroke(0., 3., 8., -5.);
                stroke(6., -6., 8., -5.);
                stroke(-2., 2., 0., 3.);
            }
            "copy" => {
                self.round(rect(x - 3., y - 3., 9., 10.), 1., c, 1.2);
                stroke(-6., 4., -6., -6.);
                stroke(-6., -6., 2., -6.);
            }
            "check" => {
                self.round(rect(x - 5.5, y - 5.5, 11., 11.), 5.5, c, 1.15);
                stroke(-2., 0., 0., 2.);
                stroke(0., 2., 6., -5.);
            }
            "attach" => {
                stroke(-6., 0., 6., 0.);
                stroke(0., -6., 0., 6.);
            }
            "photo" => {
                self.round(rect(x - 7., y - 6., 14., 12.), 2., c, 1.2);
                self.round(rect(x + 1., y - 4., 3., 3.), 1.5, c, 0.);
                stroke(-6., 3., -2., -1.);
                stroke(-2., -1., 2., 3.);
                stroke(2., 3., 4., 1.);
                stroke(4., 1., 7., 4.);
            }
            "remove" => {
                stroke(-3.5, -3.5, 3.5, 3.5);
                stroke(-3.5, 3.5, 3.5, -3.5);
            }
            "chevron" => {
                stroke(-3., -1.5, 0., 1.5);
                stroke(0., 1.5, 3., -1.5);
            }
            "scan" => {
                for i in [-1., 1.] {
                    for j in [-1., 1.] {
                        stroke(i * 6., j * 5., i * 3., j * 5.);
                        stroke(i * 6., j * 5., i * 6., j * 2.);
                    }
                }
                stroke(-3., -1., 3., -1.);
                stroke(-3., 1., 1., 1.);
            }
            "bell" => {
                self.round(rect(x - 4., y - 6., 8., 9.), 4., c, 1.15);
                stroke(-4., 0., -6., 4.);
                stroke(4., 0., 6., 4.);
                stroke(-6., 4., 6., 4.);
                stroke(-1., 6., 1., 6.);
            }
            "send" => {
                stroke(0., -7., 0., 7.);
                stroke(0., -7., 6., -1.);
                stroke(0., -7., -6., -1.);
            }
            _ => (),
        }
    }
    pub fn askTag(&mut self, r: Rect, id: &str, label: &str, selected: bool) {
        let id = format!("ask/{id}");
        let hot = self.surface.hover == id;
        let radius = (r.bottom - r.top) / 2.;
        self.round(
            r,
            radius,
            if hot {
                0xffffffff
            } else if selected {
                0xe8eeffff
            } else {
                0xffffffb0
            },
            0.,
        );
        self.round(
            r,
            radius,
            if selected { 0x97adffff } else { 0xdce5faff },
            1.,
        );
        self.text(
            r,
            label,
            12.5,
            500,
            if selected { INDIGO } else { 0x3d5890ff },
            1,
        );
        self.hit(r, &id, false);
    }
    pub fn askButton(&mut self, x: f32, y: f32, action: &str) {
        let r = rect(x - 15., y - 15., 30., 30.);
        let id = format!("ask/{action}");
        let hot = self.surface.hover == id;
        if hot || self.model.ask.chatPop == action {
            self.round(r, 9., 0x4268de12, 0.);
        }
        self.askIcon(x, y, action, if hot { INDIGO } else { 0x566e96ff });
        self.hit(r, &id, false);
    }
    fn askFollowSwitch(&mut self, x: f32, y: f32) {
        if !self.model.cfg.historyTools {
            return;
        }
        let nav = &self.model.ask.nav;
        let on = nav.enabled;
        let resume = on && !nav.replay && self.model.canResumeFollow();
        // Use the existing title-bar gap. While paused the label resumes
        // this view, and the switch can still turn following off entirely.
        let row = rect(x + 163., y + 13., 104., 30.);
        let label = rect(row.left, row.top, 61., 30.);
        let switch = if resume {
            Rect {
                left: label.right,
                ..row
            }
        } else {
            row
        };
        let hot = |id: &str| self.surface.hover == id || self.model.focus == id;
        if hot("ask/track") {
            self.round(switch, 9., 0x4268de12, 0.);
        } else if resume && hot("ask/trackResume") {
            self.round(label, 9., 0x4268de12, 0.);
        }
        self.text(
            label,
            if resume {
                "恢复跟随"
            } else {
                "跟随画面"
            },
            12.5,
            500,
            if on { INDIGO } else { MUTED },
            1,
        );
        self.round(
            rect(x + 230., y + 20., 29., 16.),
            8.,
            if !on {
                0xa0aec8ff
            } else if resume {
                0x8397c8ff
            } else {
                INDIGO
            },
            0.,
        );
        self.round(
            rect(x + if on { 245. } else { 232. }, y + 22., 12., 12.),
            6.,
            0xffffffff,
            0.,
        );
        if resume {
            self.hit(label, "ask/trackResume", false);
        }
        self.hit(switch, "ask/track", false);
    }
    pub fn askLaunch(&mut self) {
        let open = self.model.ask.chatOpen;
        let w = if open { 38. } else { 120. };
        let r = rect(1185. - w, 23., w, 38.);
        self.round(
            r,
            19.,
            if self.surface.hover == "ask/toggle" || open {
                0xfffffff8
            } else {
                0xffffffb0
            },
            0.,
        );
        self.round(r, 19., if open { 0xafa6ff8f } else { 0xffffffe0 }, 1.);
        self.sparkle(r.left + 20., 42., 20.);
        if !open {
            self.text(
                rect(r.left + 36., 23., w - 38., 38.),
                "Ask LifeOS",
                14.,
                600,
                0x354f87ff,
                0,
            );
        }
        self.hit(r, "ask/toggle", false);
    }
    pub fn askReveal(&self) -> f32 {
        if !self.model.askRevealing() {
            return 1.;
        }
        let r = ((ms() - self.model.ask.chatStart) as f32 / 185.).clamp(0., 1.);
        1. - (1. - r) * (1. - r) * (1. - r)
    }
    pub fn askMonitors(&mut self) {
        let (x, limit) = (
            self.surface.left + 48.,
            W - self.surface.left - 48. - 486. * self.askReveal(),
        );
        self.followBar(x, self.surface.top + 91., limit);
        let (y0, y1) = (self.surface.top + 135., H - self.surface.top - 191.);
        for m in 0..2 {
            if self.model.player.lane != 2 && self.model.player.lane != m {
                continue;
            }
            let (mut a, mut b) = (y0, y1);
            if self.model.player.lane == 2 {
                if m == 0 {
                    b = (a + b) / 2. - 24.;
                } else {
                    a = (a + b) / 2. + 24.;
                }
            }
            let frame = self.followMonitor(
                Rect {
                    left: x,
                    top: a,
                    right: limit,
                    bottom: b,
                },
                m,
            );
            let r = self.video(frame, m, self.model.player.pos, 15., false, None);
            self.followArrival(r, m);
            self.followOutline(r, m);
            self.regionOverlay(r, m);
            let y = r.bottom + 11.;
            if let Some(app) = self
                .model
                .segment(m, self.model.player.pos)
                .map(|s| s.app.clone())
            {
                self.icon(rect(r.left + 2., y + 7., 18., 18.), &app);
                self.text(
                    rect(r.left + 31., y, (r.right - r.left - 260.).max(80.), 32.),
                    &(Model::title(&app)
                        + if m != 0 {
                            "    ·    副屏"
                        } else {
                            "    ·    主屏"
                        }),
                    13.,
                    450,
                    0x304861ff,
                    0,
                );
                if r.right - r.left > 420. {
                    let a = rect(r.right - 205., y, 98., 32.);
                    let b = rect(r.right - 98., y, 98., 32.);
                    for button in [a, b] {
                        self.round(button, 16., 0xffffff99, 0.);
                        self.round(button, 16., 0xffffffd0, 1.);
                    }
                    self.hit(a, &format!("ask/ocr{m}"), true);
                    self.hit(b, &format!("ask/here{m}"), true);
                    self.askIcon(a.left + 20., y + 16., "scan", 0x50678fff);
                    self.sparkle(b.left + 20., y + 16., 15.);
                    self.text(
                        rect(a.left + 34., y, 60., 32.),
                        "画面文字",
                        12.5,
                        500,
                        INK,
                        0,
                    );
                    self.text(
                        rect(b.left + 34., y, 60., 32.),
                        "问此画面",
                        12.5,
                        500,
                        INK,
                        0,
                    );
                }
            }
        }
    }
    pub fn askBackdrop(&self, bounds: Rect) {
        for i in 0..8 {
            let d = i as f32 * 2.;
            self.round(
                Rect {
                    left: bounds.left - d,
                    top: bounds.top - d + 5.,
                    right: bounds.right + d,
                    bottom: bounds.bottom + d + 6.,
                },
                22. + d,
                0x29386700 + 16 - i * 2,
                4.,
            );
        }
        unsafe {
            let target: &ID2D1RenderTarget = self.dc();
            let mut panel = self.surface.rich.panel.borrow_mut();
            let brush = panel.get_or_insert_with(|| {
                let stops =
                    [(0., 0xfffffff9), (0.5, 0xfafafffa), (1., 0xeff2fffa)].map(|(position, c)| {
                        D2D1_GRADIENT_STOP {
                            position,
                            color: color(c),
                        }
                    });
                let collection = target
                    .CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
                    .unwrap();
                let spec = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                    startPoint: pt(bounds.left, bounds.top),
                    endPoint: pt(bounds.right, bounds.bottom),
                };
                #[cfg(feature = "acceptance")]
                {
                    let n = &self.surface.rich.panelBuilds;
                    n.set(n.get() + 1);
                }
                target
                    .CreateLinearGradientBrush(&spec, None, &collection)
                    .unwrap()
            });
            brush.SetStartPoint(pt(bounds.left, bounds.top));
            brush.SetEndPoint(pt(bounds.right, bounds.bottom));
            target.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: bounds,
                    radiusX: 22.,
                    radiusY: 22.,
                },
                &*brush,
            );
        }
        self.round(bounds, 22., 0xffffffdb, 1.);
    }

    // Caret drawing, pointer hit testing and the IME candidate window must
    // all use the same wrapped DirectWrite layout and UTF-16 units.
    pub fn askEdit(&self) -> AskEdit {
        let mut edit = AskEdit::default();
        let mut value = self.model.ask.chatDraft.clone();
        let mut at = self.model.caret.min(utf16_len(&value));
        if self.model.chatEditing() {
            value.insert_str(byte_at(&value, at), &self.model.composition);
            at += utf16_len(&self.model.composition);
        }
        if value.is_empty() {
            return edit;
        }
        let lines = self.layout(&value, 14., 400, 396., 18000., true);
        unsafe {
            let (mut method, mut spacing, mut baseline) =
                (DWRITE_LINE_SPACING_METHOD::default(), 0., 0.);
            let _ = lines.GetLineSpacing(&mut method, &mut spacing, &mut baseline);
            if method != DWRITE_LINE_SPACING_METHOD_UNIFORM || spacing != 21. || baseline != 16. {
                let _ = lines.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, 21., 16.);
            }
            let bounds = self.textMetrics(&lines);
            let mut cursor = DWRITE_HIT_TEST_METRICS::default();
            let _ =
                lines.HitTestTextPosition(at as u32, false, &mut edit.x, &mut edit.y, &mut cursor);
            edit.extra = (bounds.height - 21.).clamp(0., 63.);
            edit.offset = (edit.y - edit.extra).max(0.);
        }
        edit.lines = Some(lines);
        edit
    }
    pub fn askHasPin(&self) -> bool {
        self.model.ask.chatImage
            || self.model.ask.chatReference.is_some()
            || (self.model.ask.chatAttached && self.model.cfg.historyTools)
    }
    pub fn askCarry(row: &AskTurn) -> String {
        if row.contextTurns < 0 {
            return String::new();
        }
        let mut value = if row.contextTurns == 0 && row.contextQuestions == 0 {
            "本次未带入此前问答".to_owned()
        } else if row.contextTurns == 0 {
            format!("只带入了 {} 轮问题，未带入对应回答", row.contextQuestions)
        } else {
            format!("本次带入 {} 轮问答", row.contextTurns)
        };
        if row.contextTurns > 0 && row.contextQuestions > 0 {
            value += &format!("，另有 {} 轮只带入问题", row.contextQuestions);
        }
        if row.compacted {
            value += "  ·  已压缩";
        }
        value
    }
    fn askOutput(model: &Model) -> Option<&AskTurn> {
        if model.ask.chatNewer || model.ask.chatEdit != 0 || model.restoringChat() {
            return None;
        }
        model.turn().filter(|t| t.outputTokens > 0)
    }
    fn compactOutput(n: f64, estimated: bool) -> String {
        let prefix = if estimated { "≈" } else { "" };
        if n < 99_999.5 {
            format!("{prefix}{n:.0}")
        } else if n < 999_500. {
            format!("≈{:.0}k", n / 1_000.)
        } else if n < 999_500_000. {
            format!("≈{:.0}M", n / 1_000_000.)
        } else {
            ">999M".into()
        }
    }
    fn outputRate(t: &AskTurn, compact: bool) -> String {
        let Some(rate) = t.tokensPerSecond else {
            return "—".into();
        };
        let prefix = if t.outputEstimated { "≈" } else { "" };
        if rate < 0.1 {
            format!("{prefix}<0.1")
        } else if rate < 999.95 {
            format!("{prefix}{rate:.1}")
        } else if compact {
            Self::compactOutput(rate, t.outputEstimated)
        } else {
            format!("{prefix}{rate:.0}")
        }
    }
    fn askOutputMeter(&self, x: f32, y: f32, output: Option<&AskTurn>) {
        // Fixed columns keep both units stationary across digit changes.
        // The full count remains available in the context popover.
        let count = output.map_or_else(
            || "—".into(),
            |t| Self::compactOutput(t.outputTokens as f64, t.outputEstimated),
        );
        let speed = output.map_or_else(|| "—".into(), |t| Self::outputRate(t, true));
        // Mean generation speed excludes waits for tools and approval.
        // Do not suggest that the previous burst is still arriving.
        let waiting = output.is_some_and(|t| !t.done && ms() - t.lastOutputAt > 1500.);
        for (value, unit, top) in [
            (speed.as_str(), "tok/s", y - 15.),
            (count.as_str(), "tokens", y),
        ] {
            self.text(
                rect(x + 236., top, 44., 15.),
                value,
                11.5,
                500,
                if waiting && unit == "tok/s" {
                    MUTED
                } else {
                    0x52698fff
                },
                2,
            );
            self.text(rect(x + 284., top, 37., 15.), unit, 11.5, 400, MUTED, 0);
        }
        self.round(rect(x + 324., y - 9., 1., 18.), 0., 0x4567a22a, 0.);
    }
    pub fn askUsage(&mut self, x: f32, y: f32) {
        let meter = self.model.completedMeter();
        let output = Self::askOutput(&self.model);
        let showOutput = output.is_some() || self.model.ask.chatState == "working";
        if !showOutput
            && meter.is_none()
            && !self.model.asking()
            && self.model.chatMeter().is_none()
        {
            return;
        }
        let previous =
            meter.is_some_and(|t| !self.model.turn().is_some_and(|a| std::ptr::eq(t, a)));
        let limited = meter.is_some_and(|t| !t.contextNotice.is_empty() || t.contextQuestions > 0);
        let caption = if previous {
            if self.model.ask.chatEdit != 0 {
                "分支前"
            } else {
                "上次"
            }
            .to_string()
        } else if limited {
            if let Some(t) = meter.filter(|t| t.contextQuestions > 0) {
                format!("{} 轮仅提问", t.contextQuestions)
            } else {
                "部分前文".to_string()
            }
        } else if let Some(t) = meter.filter(|t| t.contextTurns > 0) {
            format!("前文 {} 轮", t.contextTurns)
        } else if meter.is_some_and(|t| t.compacted) {
            "已压缩".to_string()
        } else {
            String::new()
        };
        let ring = if showOutput {
            rect(x + USAGE_LEFT, y - 16., 392. - USAGE_LEFT, 32.)
        } else {
            let width = self.measure(&caption, 11.5, 450).min(76.);
            rect(x + 319. - width, y - 14., 73. + width, 28.)
        };
        if self.surface.hover == "ask/context"
            || self.model.ask.chatPop == "context"
            || self.model.focus == "ask/context"
        {
            self.round(ring, 10., 0x4268de12, 0.);
        }
        if showOutput {
            self.askOutputMeter(x, y, output);
        }
        // The percentage always belongs to the last completed request.
        // Place its caption over the ring, never above the live counters.
        let stacked = showOutput && !caption.is_empty();
        if !caption.is_empty() {
            let (label, align) = if stacked {
                (rect(x + 326., y - 15., 65., 15.), 1)
            } else {
                (rect(ring.left + 4., y - 14., x + 321. - ring.left, 28.), 2)
            };
            self.text(
                label,
                &self.fitLabel(&caption, label.right - label.left, 11.5, 450),
                11.5,
                450,
                if limited && !previous {
                    0xab612aff
                } else {
                    MUTED
                },
                align,
            );
        }
        let y = if stacked { y + 7. } else { y };
        self.round(rect(x + 333., y - 6., 12., 12.), 6., 0xdce4faff, 2.);
        let point = |percent: f32| {
            let theta = percent * 0.06283185;
            pt(x + 339. + 6. * theta.sin(), y - 6. * theta.cos())
        };
        let used = meter.map_or(0., AskTurn::percent) as f32;
        let mut i = 0.;
        while i < used {
            unsafe {
                self.dc().DrawLine(
                    point(i),
                    point((i + 4.).min(used)),
                    self.brush(if used >= 90. { 0xc2753aff } else { INDIGO }),
                    2.,
                    None,
                );
            }
            i += 4.;
        }
        self.text(
            rect(x + 348., y - 14., 44., 28.),
            &meter.map_or_else(|| "上下文".into(), AskTurn::usageLabel),
            11.5,
            450,
            MUTED,
            0,
        );
        self.hit(ring, "ask/context", false);
    }
}

impl Ui {
    pub fn drawAskLayout(&self, x: f32, y: f32, lines: &IDWriteTextLayout, fill: u32) {
        unsafe {
            self.dc().DrawTextLayout(
                pt(x, y),
                lines,
                self.brush(fill),
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
        }
    }
    fn askComposer(&mut self, x: f32, bottom: f32, composerTop: f32, edit: &AskEdit) {
        let confirm = self.model.ask.chatState == "confirm" && self.model.turn().is_some();
        let pinned = self.askHasPin() && !confirm;
        let active = self.model.chatEditing();
        let bounds = Rect {
            left: x + 16.,
            top: composerTop,
            right: x + 442.,
            bottom: bottom - 16.,
        };
        self.round(bounds, 17., 0xffffffff, 0.);
        self.round(
            bounds,
            17.,
            if active { 0xadc2ffff } else { 0xdce3f3ff },
            1.,
        );
        if self.model.ask.chatEdit != 0 {
            self.text(
                rect(x + 33., bounds.top + 7., 305., 26.),
                "编辑问题  ·  发送后将创建新对话",
                12.5,
                450,
                INDIGO,
                0,
            );
            self.askTag(
                rect(x + 369., bounds.top + 8., 56., 24.),
                "editCancel",
                "取消",
                false,
            );
        }
        if pinned {
            let a = &self.model.ask;
            let label = format!(
                "{}{}{}  {}",
                match a.imageLane {
                    2 => "双屏",
                    0 => "主屏",
                    _ => "副屏",
                },
                if a.chatReference.is_some() && !self.model.cfg.historyTools {
                    " · 引用失效 "
                } else if a.chatReference.is_some() && a.chatNearbyText {
                    " · 引用仅文字 "
                } else if a.chatReference.is_some() {
                    " · 引用 "
                } else if a.chatImage && a.region.crop.is_some() {
                    " · 圈选局部  "
                } else if a.chatImage {
                    "截图  "
                } else if a.chatNearbyText {
                    " · 仅文字  "
                } else {
                    "画面  "
                },
                dayLabel(a.imageAt),
                clockLabel(a.imageAt, true)
            );
            let chip = rect(
                x + 28.,
                bounds.top + 10. + if a.chatEdit != 0 { 31. } else { 0. },
                self.measure(&label, 12., 450) + 55.,
                27.,
            );
            let hot = self.surface.hover == "ask/detach" || self.model.focus == "ask/detach";
            self.round(chip, 10., if hot { 0xe4ecffff } else { 0xeff3ffff }, 0.);
            self.askIcon(
                chip.left + 15.,
                chip.top + 13.5,
                if a.chatImage { "photo" } else { "scan" },
                INDIGO,
            );
            self.text(
                rect(chip.left + 29., chip.top, chip.right - chip.left - 52., 27.),
                &label,
                12.,
                450,
                0x355798ff,
                0,
            );
            self.askIcon(
                chip.right - 13.,
                chip.top + 13.5,
                "remove",
                if hot { INDIGO } else { MUTED },
            );
            self.hit(chip, "ask/detach", false);
            let a = &self.model.ask;
            if self.model.canChangePinMode() {
                let limited = a.chatNearbyText;
                let action = if !limited {
                    "改为仅文字"
                } else if a.chatVisualPolicy == "always" {
                    if a.chatReference.is_some() {
                        "看图 · 可直接发送"
                    } else {
                        "同范围看图 · 可直接发送"
                    }
                } else {
                    if a.chatReference.is_some() {
                        "看图 · 每轮询问"
                    } else {
                        "同范围看图 · 每轮询问"
                    }
                };
                let width = self.measure(action, 12.5, 500) + 21.;
                self.askTag(
                    rect(x + 430. - width, chip.top, width, 27.),
                    if limited { "pinVision" } else { "pinText" },
                    action,
                    limited,
                );
            } else if !a.chatImage
                && a.chatNearbyText
                && !self.model.asking()
                && self.model.cfg.visionEnabled
                && a.chatVisualPolicy == "off"
            {
                self.text(
                    Rect {
                        left: chip.right + 8.,
                        top: chip.top,
                        right: x + 428.,
                        bottom: chip.bottom,
                    },
                    "已禁止自主查看画面",
                    12.,
                    400,
                    MUTED,
                    2,
                );
            }
        }
        let field = rect(x + 31., bottom - 99. - edit.extra, 398., 41. + edit.extra);
        if !confirm {
            self.hit(field, "ask/input", false);
        }
        self.clip(Rect {
            top: field.top + 9.,
            bottom: field.bottom - 9.,
            ..field
        });
        let origin = field.top + 10. - edit.offset;
        if let Some(lines) = &edit.lines {
            if active && (self.model.selecting || !self.model.composition.is_empty()) {
                let select = self.model.selecting;
                let mut ranges = [DWRITE_HIT_TEST_METRICS::default(); 16];
                let mut count = 0;
                let len = utf16_len(if select {
                    &self.model.ask.chatDraft
                } else {
                    &self.model.composition
                });
                unsafe {
                    let _ = lines.HitTestTextRange(
                        if select { 0 } else { self.model.caret as u32 },
                        len as u32,
                        field.left,
                        origin,
                        Some(&mut ranges),
                        &mut count,
                    );
                }
                for part in ranges.iter().take(count as usize) {
                    self.round(
                        rect(
                            part.left,
                            part.top + if select { 0. } else { 20. },
                            part.width,
                            if select { 21. } else { 1. },
                        ),
                        1.,
                        if select { 0x2176f729 } else { INDIGO },
                        0.,
                    );
                }
            }
            self.drawAskLayout(field.left, origin, lines, INK);
        } else {
            self.text(
                field,
                if self.model.needsModel() {
                    "写下问题，配置模型后再发送…"
                } else if self.model.turn().is_some() {
                    "继续追问…"
                } else {
                    "向 LifeOS 提问…"
                },
                14.,
                400,
                0x8294bbff,
                0,
            );
        }
        if active && (self.model.focus.is_empty() || self.model.focus == "ask/input") {
            self.round(
                rect(field.left + edit.x, origin + edit.y + 1., 1.3, 19.),
                0.5,
                INDIGO,
                0.,
            );
        }
        self.unclip();
        let y = bottom - 42.;
        if self.model.restoringChat() {
            self.text(
                rect(x + 31., y - 15., 260., 30.),
                if self.model.ask.chatLoad != 0 {
                    "正在恢复对话…"
                } else {
                    "请先重新读取对话"
                },
                12.,
                450,
                MUTED,
                0,
            );
        } else if confirm {
            let pending = self.model.turn().unwrap();
            let scope = format!(
                "{}{}",
                SCOPE_LABELS[pending.scope as usize],
                match pending.lane {
                    2 => "  ·  全部屏幕",
                    0 => "  ·  主屏",
                    _ => "  ·  副屏",
                }
            );
            self.text(
                rect(x + 31., y - 15., 336., 30.),
                if self.model.cfg.historyTools {
                    &scope
                } else if pending.image {
                    "仅附加本次截图"
                } else {
                    "已关闭历史检索"
                },
                12.5,
                450,
                MUTED,
                0,
            );
        } else if self.model.ask.chatState == "working" && !self.model.ask.chatDraft.is_empty() {
            if self.model.canSupplement() {
                self.askTag(rect(x + 29., y - 14., 94., 28.), "steer", "立即补充", true);
                self.askTag(
                    rect(x + 131., y - 14., 100., 28.),
                    "queue",
                    "答完再问",
                    false,
                );
            } else {
                self.text(
                    rect(x + 31., y - 15., 292., 30.),
                    "暂不能中途补充  ·  回答后可发送草稿",
                    12.,
                    400,
                    MUTED,
                    0,
                );
            }
        } else if self.model.cfg.historyTools || self.model.cfg.visionEnabled {
            if !self.model.asking() {
                self.askButton(x + 43., y, "attach");
            }
            let left = x + if self.model.asking() { 30. } else { 65. };
            if self.model.cfg.historyTools {
                let adjustable = !self.model.asking() && !pinned;
                let scope_index = if let Some(pin) = self.model.ask.chatReference {
                    pin.scope as usize
                } else if pinned {
                    1
                } else {
                    self.model.ask.chatScope as usize
                };
                let label = if scope_index == 1 && adjustable {
                    "±15 分钟"
                } else {
                    SCOPE_LABELS[scope_index]
                };
                let lane = if pinned { self.model.ask.imageLane } else { 2 };
                let scope_name = format!(
                    "{label} · {}",
                    match lane {
                        0 => "主屏",
                        1 => "副屏",
                        _ => "全部屏幕",
                    }
                );
                let label = scope_name.as_str();
                let padding = if adjustable { 49. } else { 31. };
                let width =
                    (self.measure(label, 12.5, 450).ceil() + padding).min(x + USAGE_LEFT - left);
                let scope = rect(left - 4., y - 15., width, 30.);
                let hot = adjustable
                    && (self.surface.hover == "ask/scope" || self.model.ask.chatPop == "scope");
                if hot {
                    self.round(scope, 10., 0x4268de12, 0.);
                }
                let color = if hot { INDIGO } else { 0x52698fff };
                self.askIcon(left + 10., y, "clock", color);
                self.text(
                    rect(left + 23., y - 15., width - padding, 30.),
                    &self.fitLabel(label, width - padding, 12.5, 450),
                    12.5,
                    450,
                    color,
                    0,
                );
                if adjustable {
                    self.askIcon(scope.right - 12., y, "chevron", color);
                    self.hit(scope, "ask/scope", false);
                }
            } else {
                self.text(
                    rect(left, y - 15., 256., 30.),
                    if pinned {
                        "仅附加本次截图"
                    } else {
                        "已关闭历史检索"
                    },
                    12.,
                    400,
                    MUTED,
                    0,
                );
            }
        } else if self.model.cfg.providerLoaded {
            self.text(
                rect(x + 31., y - 15., 260., 30.),
                if self.model.needsModel() {
                    "尚未启用模型"
                } else {
                    "仅对话 · 历史检索与图片输入已关闭"
                },
                12.,
                400,
                MUTED,
                0,
            );
        }
        self.askUsage(x, y);
        let stop = self.model.asking();
        let enabled = !self.model.needsModel() && !self.model.restoringChat();
        let ready = stop
            || (enabled
                && self.model.composition.is_empty()
                && !self
                    .model
                    .ask
                    .chatDraft
                    .trim_matches([' ', '\n', '\r', '\t'])
                    .is_empty());
        let action = if stop { "ask/stop" } else { "ask/send" };
        let send = rect(x + 398., y - 16., 32., 32.);
        self.round(
            send,
            16.,
            if !ready {
                0xa5b4ffff
            } else if self.surface.hover == action {
                0x405de7ff
            } else {
                0x5b74faff
            },
            0.,
        );
        if stop {
            self.round(rect(x + 409., y - 5., 10., 10.), 2., 0xffffffff, 0.);
        } else {
            self.askIcon(x + 414., y, "send", 0xffffffff);
        }
        if stop || enabled {
            self.hit(send, action, false);
        }
    }

    pub(super) fn askContextDetails(model: &Model) -> Option<(&'static str, String)> {
        let latest = model.chatMeter();
        let output = Self::askOutput(model);
        let running = model.asking();
        let unfinished = latest.is_some_and(|t| !t.done);
        let title = if model.ask.chatEdit != 0 {
            "分支前的上下文"
        } else if running {
            "本次回答的上下文"
        } else if unfinished {
            "未完成请求的上下文"
        } else if model.turn().is_some_and(|t| !t.done) {
            "上次回答的上下文"
        } else {
            "最近一次回答的上下文"
        };
        let mut summary = if running && !unfinished {
            "正在等待本次请求的用量。".to_string()
        } else if latest.is_none() && output.is_some() {
            "暂无上下文用量。".to_string()
        } else {
            let t = latest?;
            let source = if t.contextReported {
                "最近一次模型上报"
            } else if t.contextTurns < 0 {
                "历史记录"
            } else {
                "本机估算"
            };
            let mut summary = format!(
                "{source}    {}\n{} / {} tokens",
                t.usageLabel(),
                t.used,
                t.budget
            );
            if t.contextTurns >= 0 {
                summary.push('\n');
                summary += &Self::askCarry(t);
            } else if t.compacted {
                summary += "\n已压缩上下文";
            }
            if !t.contextNotice.is_empty() {
                summary.push('\n');
                summary += &t.contextNotice;
            }
            summary
        };
        if let Some(t) = output {
            summary += &format!(
                "\n本轮接收 {}{} tokens  ·  生成均速 {} tok/s",
                if t.outputEstimated { "≈" } else { "" },
                t.outputTokens,
                Self::outputRate(t, false)
            );
        }
        if running || unfinished {
            if let Some(last) = model.completedMeter() {
                summary += &format!(
                    "\n上次回答    {}（{} / {} tokens）",
                    last.usageLabel(),
                    last.used,
                    last.budget
                );
            }
            if running {
                summary += "\n回答完成后，右下角的占比会更新。";
            }
        }
        summary += "\n\n占比只计算最近一次请求。图片、工具结果或带入的前文减少时，占比也会下降。";
        Some((title, summary))
    }
    fn askContextMenu(&mut self, x: f32, y: f32, composerTop: f32, proposal: bool) {
        let details = if self.model.ask.chatPop == "memory" {
            self.model.chatTurn(self.model.ask.memoryMid).map(|t| {
                let mut note = t.memoryHints.join("\n\n");
                let missing = t.memoryUsed.saturating_sub(t.memoryHints.len());
                if missing != 0 {
                    if !note.is_empty() {
                        note += "\n\n";
                    }
                    note += &format!("{missing} 条记忆没有保留摘录。");
                }
                note += "\n\n可在模型设置的隐私页管理记忆。";
                ("这次回答参考的记忆", note)
            })
        } else if proposal {
            self.model.chatTurn(self.model.ask.chatProposal).map(|t| {
                (
                    if t.proposal.starts_with("【项目·") {
                        "保存为项目备忘？"
                    } else {
                        "保存为模型偏好？"
                    },
                    t.proposal.clone(),
                )
            })
        } else {
            Self::askContextDetails(&self.model)
        };
        let Some((title, summary)) = details else {
            self.model.ask.chatPop.clear();
            return;
        };
        // Source excerpts do not belong in the ordinary persistent label cache.
        let note = if self.model.ask.chatPop == "memory" {
            let layout = self.privateLayout(summary.encode_utf16().collect(), 13.5, 332., 16384.);
            unsafe {
                let _ = layout.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
                let _ = layout.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
            }
            layout
        } else {
            self.layout(&summary, 13.5, 400, 332., 16384., true)
        };
        unsafe {
            let _ = note.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, 21., 16.);
        }
        let metrics = self.textMetrics(&note);
        let edge = composerTop - 14.;
        let chrome = if proposal { 124. } else { 79. };
        let view = metrics.height.min(252.).min(edge - y - 12. - chrome);
        let size = view + chrome;
        let menu = rect(x + 44., edge - size, 370., size);
        self.shadow(menu, 15.);
        self.round(menu, 15., 0xffffffff, 0.);
        self.round(menu, 15., 0xdce5faff, 1.);
        self.hit(menu, "ask/inert", false);
        self.text(
            rect(menu.left + 19., menu.top + 13., 326., 28.),
            title,
            15.,
            600,
            INK,
            0,
        );
        self.model.ask.chatMenuLimit = ((metrics.height - view).ceil() as i32).max(0);
        self.model.ask.chatMenuScroll = self
            .model
            .ask
            .chatMenuScroll
            .min(self.model.ask.chatMenuLimit);
        let scroll = self.model.ask.chatMenuScroll as f32;
        self.clip(rect(menu.left + 18., menu.top + 48., 335., view));
        self.drawAskLayout(menu.left + 19., menu.top + 48. - scroll, &note, INK);
        self.unclip();
        if self.model.ask.chatMenuLimit != 0 {
            let ratio = view / metrics.height;
            self.round(
                rect(
                    menu.right - 10.,
                    menu.top + 48. + ratio * scroll,
                    3.,
                    ratio * view,
                ),
                1.5,
                0x637ba565,
                0.,
            );
        }
        if proposal {
            self.askTag(
                rect(menu.left + 19., menu.bottom - 49., 76., 32.),
                "dismiss",
                "取消",
                false,
            );
            self.askTag(
                rect(menu.right - 159., menu.bottom - 49., 140., 32.),
                "saveProposal",
                if summary.starts_with("【项目·") {
                    "保存项目备忘"
                } else {
                    "保存到模型偏好"
                },
                true,
            );
        }
    }

    fn askAttachMenu(&mut self, x: f32, bottom: f32) {
        let screens = if self.model.player.lane == 2 || !self.model.timeline.runs[1].is_empty() {
            2
        } else {
            1
        };
        let count = 2 * i32::from(self.model.cfg.historyTools)
            + if self.model.cfg.visionEnabled {
                screens
            } else {
                0
            };
        let height = (12 + count * 37 + 31) as f32;
        let menu = rect(x + 23., bottom - 63. - height, 259., height);
        self.shadow(menu, 14.);
        self.round(menu, 14., 0xffffffff, 0.);
        self.round(menu, 14., 0xdce5faff, 1.);
        self.hit(menu, "ask/inert", false);
        let mut row = menu.top + 6.;
        let mut item =
            |ui: &mut Self, id: &str, glyph: &str, label: &str, hint: &str, enabled: bool| {
                let r = rect(menu.left + 6., row, 247., 36.);
                let hot = enabled && (ui.surface.hover == id || ui.model.focus == id);
                if hot {
                    ui.round(r, 9., 0x4268de12, 0.);
                }
                let color = if !enabled {
                    0x8997afff
                } else if hot {
                    INDIGO
                } else {
                    INK
                };
                ui.askIcon(
                    r.left + 18.,
                    row + 18.,
                    glyph,
                    if hot { INDIGO } else { MUTED },
                );
                ui.text(
                    rect(r.left + 36., row, 119., 36.),
                    label,
                    13.,
                    450,
                    color,
                    0,
                );
                ui.text(rect(r.right - 96., row, 85., 36.), hint, 12., 400, MUTED, 2);
                if enabled {
                    ui.hit(r, id, false);
                }
                row += 37.;
            };
        if self.model.cfg.historyTools {
            item(
                self,
                "ask/review",
                "clock",
                "工作回顾",
                "当前范围",
                !self.model.asking(),
            );
            item(self, "ask/pin", "scan", "附近的文字", "前后 15 分钟", true);
        }
        if self.model.cfg.visionEnabled {
            let stamp = clockLabel(self.model.player.pos, true);
            for m in 0..screens {
                let valid = self.model.frameAt(m, self.model.player.pos) >= 0;
                item(
                    self,
                    &format!("ask/image{m}"),
                    "photo",
                    if m != 0 {
                        "附加副屏截图"
                    } else {
                        "附加主屏截图"
                    },
                    if valid { &stamp } else { "此刻无画面" },
                    valid,
                );
            }
        }
        self.round(
            rect(menu.left + 14., row + 2., 231., 1.),
            0.,
            0x4567a21a,
            0.,
        );
        self.text(
            rect(menu.left + 16., row + 6., 231., 25.),
            if self.model.cfg.visionEnabled {
                "截图仅限本轮，发送前需确认"
            } else {
                "如需附图，请在模型配置中开启图片输入"
            },
            11.5,
            400,
            MUTED,
            0,
        );
    }
}

impl Ui {
    fn askMenu(&mut self, x: f32, y: f32, bottom: f32, composerTop: f32) {
        let pop = self.model.ask.chatPop.clone();
        if pop.is_empty() {
            return;
        }
        let curtain = rect(x + 1., y, 456., bottom - y - 1.);
        self.hit(curtain, "ask/dismiss", false);
        match pop.as_str() {
            "context" | "proposal" | "memory" => {
                return self.askContextMenu(x, y, composerTop, pop == "proposal")
            }
            "attach" => return self.askAttachMenu(x, bottom),
            "scope" => {
                let menu = rect(x + 59., bottom - 213., 174., 155.);
                self.shadow(menu, 14.);
                self.round(menu, 14., 0xffffffff, 0.);
                self.hit(menu, "ask/inert", false);
                for (i, label) in SCOPE_LABELS.iter().enumerate() {
                    let r = rect(menu.left + 6., menu.top + 6. + 36. * i as f32, 162., 34.);
                    let id = format!("ask/setScope{i}");
                    let active = self.model.ask.chatScope == i as i32;
                    if self.surface.hover == id || active {
                        self.round(r, 9., 0x537dfb16, 0.);
                    }
                    self.text(
                        rect(r.left + 12., r.top, 144., 34.),
                        label,
                        13.,
                        450,
                        if active { INDIGO } else { INK },
                        0,
                    );
                    if active {
                        self.askIcon(r.right - 17., r.top + 17., "check", INDIGO);
                    }
                    self.hit(r, &id, false);
                }
                return;
            }
            _ => (),
        }
        self.round(curtain, 20., 0xf7f9ffff, 0.);
        let (help, tasks) = (pop == "help", pop == "tasks");
        let (clipTop, clipBottom) = (y + if help { 68. } else { 111. }, bottom - 69.);
        let mut row = clipTop - self.model.ask.chatMenuScroll as f32;
        if help {
            self.text(
                rect(x + 24., y + 18., 394., 34.),
                "检索与隐私",
                17.,
                600,
                INK,
                0,
            );
        } else {
            self.askTag(
                rect(x + 20., y + 17., 104., 33.),
                "history",
                "最近对话",
                !tasks,
            );
            self.askTag(
                rect(x + 132., y + 17., 102., 33.),
                "tasks",
                "跟进事项",
                tasks,
            );
            if !tasks
                && !self.model.ask.chatTitles.is_empty()
                && self.model.ask.chatFind.is_empty()
                && !self.model.asking()
            {
                let clear = rect(x + 292., y + 17., 139., 33.);
                let warn = self.model.ask.chatRemove == -1;
                self.text(
                    clear,
                    if warn {
                        "确认清空所有对话"
                    } else {
                        "清空对话"
                    },
                    12.5,
                    450,
                    if warn || self.surface.hover == "ask/clear" {
                        0xbc404bff
                    } else {
                        MUTED
                    },
                    2,
                );
                self.hit(clear, "ask/clear", false);
            }
            let field = rect(x + 20., y + 62., 418., 36.);
            self.round(field, 12., 0xffffffff, 0.);
            self.round(field, 12., 0xcddcffff, 1.);
            let mut value = self.model.ask.chatFind.clone();
            let pos = byte_at(&value, self.model.caret.min(utf16_len(&value)));
            value.insert_str(pos, &self.model.composition);
            let prefix = self.measure(&value[..pos + self.model.composition.len()], 14., 400);
            let origin = x + 33. - (prefix - 357.).max(0.);
            self.clip(rect(x + 32., y + 63., 360., 34.));
            if self.model.selecting {
                self.round(
                    rect(origin, y + 69., self.measure(&value, 14., 400), 22.),
                    3.,
                    0x2176f729,
                    0.,
                );
            }
            if value.is_empty() {
                self.text(
                    rect(origin + 2., y + 62., 358., 36.),
                    "搜索本机对话…",
                    14.,
                    400,
                    0x8294bbff,
                    0,
                );
            } else {
                self.text(rect(origin, y + 62., 4000., 36.), &value, 14., 400, INK, 0);
            }
            self.round(rect(origin + prefix, y + 71., 1.2, 18.), 0.5, INDIGO, 0.);
            self.unclip();
            self.hit(rect(x + 33., y + 62., 372., 36.), "ask/find", false);
            if !value.is_empty() {
                self.askIcon(x + 418., y + 80., "remove", 0x50678fff);
                self.hit(rect(x + 402., y + 64., 32., 32.), "ask/findClear", false);
            }
        }
        self.clip(Rect {
            left: x + 3.,
            top: clipTop,
            right: x + 454.,
            bottom: clipBottom,
        });
        if help {
            for (title,note) in [
                ("本机搜索与对话","Ctrl + K 在本机搜索。Ctrl + J 呼出或收起对话。历史与草稿保存在本机，可搜索、跟进或删除。"),
                ("查找历史","启用工具后可在所选范围内检索。点正文编号回看画面。检索时左侧同步定位。拖动时间轴可接管，也可关闭标题栏的「跟随画面」。"),
                ("文字发送","模型可能收到问题、授权范围内的相关上下文、匹配的文字与应用名。可在设置里的模型配置中恢复逐次确认。"),
                ("画面权限","模型可按设置请求查看历史画面和局部。展开活动可核对来源。加号里的手动截图仍逐次确认，附近文字只查文字。")
            ]{
                self.text(rect(x+25.,row,395.,23.),title,13.5,600,INK,0);
                let body=self.layout(note,13.5,400,400.,800.,true);
                unsafe{let _=body.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM,22.,16.);}
                self.drawAskLayout(x+25.,row+29.,&body,0x465979ff);
                row+=self.textMetrics(&body).height+47.;
            }
        } else {
            let link = |ui: &mut Self, mut area: Rect, key: &str| {
                area.top = area.top.max(clipTop);
                area.bottom = area.bottom.min(clipBottom);
                if area.top < area.bottom {
                    ui.hit(area, key, false);
                }
            };
            for i in 0..self.model.ask.chatTitles.len() {
                let item = &self.model.ask.chatTitles[i];
                let r = rect(x + 19., row, 420., 53.);
                if row < clipBottom && r.bottom > clipTop {
                    let id = format!("ask/{}/{i}", if tasks { "task" } else { "history" });
                    let remove = format!("ask/remove/{i}");
                    let confirm = self.model.ask.chatRemove == item.cid;
                    self.round(
                        r,
                        12.,
                        if self.surface.hover == id || item.cid == self.model.ask.chatCid {
                            0xe5edffff
                        } else {
                            0xffffffcb
                        },
                        0.,
                    );
                    self.text(
                        rect(r.left + 13., row + 4., 305., 25.),
                        &self.fitLabel(&item.title, 304., 13.5, 500),
                        13.5,
                        500,
                        INK,
                        0,
                    );
                    self.text(
                        rect(r.left + 13., row + 28., 300., 21.),
                        &format!(
                            "{}   {}{}",
                            dayLabel(item.issued),
                            clockLabel(item.issued, false),
                            if item.follow { "   ·   已跟进" } else { "" }
                        ),
                        11.5,
                        400,
                        MUTED,
                        0,
                    );
                    link(
                        self,
                        rect(r.left, row, if confirm { 323. } else { 373. }, 53.),
                        &id,
                    );
                    if !self.model.asking() {
                        let action = rect(
                            r.right - if confirm { 87. } else { 41. },
                            row + 10.,
                            if confirm { 78. } else { 33. },
                            33.,
                        );
                        if self.surface.hover == remove || confirm {
                            self.round(action, 10., 0xffe9ebff, 0.);
                        }
                        if confirm {
                            self.text(action, "确认删除", 12., 450, 0xbb484aff, 1);
                        } else {
                            self.askIcon(
                                r.right - 24.,
                                row + 26.,
                                "trash",
                                if self.surface.hover == remove {
                                    0xbb484aff
                                } else {
                                    MUTED
                                },
                            );
                        }
                        link(self, action, &remove);
                    }
                }
                row += 59.;
            }
            let busy = self.model.ask.chatList != 0;
            if busy || self.model.ask.chatListedMore {
                let area = rect(x + 146., row, 166., 35.);
                self.text(
                    area,
                    if busy {
                        "正在读取本机对话…"
                    } else {
                        "继续查找"
                    },
                    13.,
                    450,
                    INDIGO,
                    1,
                );
                if !busy && area.top >= clipTop && area.bottom <= clipBottom {
                    self.hit(area, "ask/more", false);
                }
                row += 40.;
            } else if self.model.ask.chatTitles.is_empty() && !self.model.ask.chatDebounce {
                self.text(
                    rect(x + 30., (clipTop + clipBottom) * 0.5 - 15., 398., 30.),
                    if !self.model.ask.chatFind.is_empty() {
                        "没有匹配的对话"
                    } else if tasks {
                        "还没有跟进事项"
                    } else {
                        "还没有对话"
                    },
                    14.,
                    400,
                    MUTED,
                    1,
                );
            }
        }
        self.unclip();
        let visible = clipBottom - clipTop;
        let a = &mut self.model.ask;
        a.chatMenuLimit = ((row + a.chatMenuScroll as f32 - clipBottom).ceil() as i32).max(0);
        if a.chatMenuScroll > a.chatMenuLimit {
            a.chatMenuScroll = a.chatMenuLimit;
            repaint();
        }
        if a.chatMenuLimit != 0 {
            let ratio = visible / (visible + a.chatMenuLimit as f32);
            let top = clipTop + a.chatMenuScroll as f32 * ratio;
            self.round(
                rect(x + 449., top, 3., visible * ratio),
                1.5,
                0x637ba553,
                0.,
            );
        }
        self.askTag(
            rect(x + 159., bottom - 56., 140., 35.),
            "dismiss",
            "返回对话",
            false,
        );
    }
}

impl Ui {
    fn askBody(&mut self, x: f32, y: f32, end: f32) {
        let empty = self.model.turn().is_none();
        self.model.ask.chatThumbs.clear();
        if empty {
            self.model.ask.chatLimit = 0;
            self.model.ask.chatScroll = 0;
            self.clearAskMarkdown();
            self.model.ask.chatGlide = -999.;
        }
        if self.model.restoringChat() {
            let a = (y + end) / 2.;
            self.sparkle(x + 229., a - 40., 33.);
            let busy = self.model.ask.chatLoad != 0;
            self.text(
                rect(x + 10., a - 10., 438., 30.),
                if busy {
                    "正在恢复对话…"
                } else {
                    "暂时无法读取对话"
                },
                16.,
                550,
                INK,
                1,
            );
            if !busy {
                self.button(
                    rect(x + 169., a + 36., 120., 36.),
                    "ask/reload",
                    "重新读取",
                    true,
                );
            }
            return;
        }
        if self.model.needsModel() && empty {
            let a = y + (end - y - 208.) / 2.;
            let failed = self.model.cfg.providerReadFailed;
            self.sparkle(x + 229., a + 24., 40.);
            self.text(
                rect(x + 10., a + 58., 438., 32.),
                if failed {
                    "无法读取模型配置"
                } else {
                    "模型尚未启用"
                },
                20.,
                600,
                INK,
                1,
            );
            self.text(
                rect(x + 10., a + 96., 438., 24.),
                if failed {
                    "请前往「设置 → 模型配置」检查后重试。"
                } else {
                    "在「设置 → 模型配置」中启用模型，即可开始对话。"
                },
                13.,
                400,
                MUTED,
                1,
            );
            self.button(
                rect(x + 157., a + 138., 144., 38.),
                "prefs",
                "打开设置",
                true,
            );
            let local = rect(x + 142., a + 183., 174., 31.);
            self.text(
                local,
                "本机搜索    Ctrl + K",
                13.,
                450,
                if self.surface.hover == "ask/local" {
                    INDIGO
                } else {
                    MUTED
                },
                1,
            );
            self.hit(local, "ask/local", false);
            return;
        }
        if empty {
            let choices = self.model.suggestions();
            let a = y + ((end - y - if choices.is_empty() { 120. } else { 337. }) / 2.).max(10.);
            self.sparkle(x + 229., a + 21., 37.);
            self.text(
                rect(x + 10., a + 52., 438., 31.),
                "想聊点什么？",
                20.,
                600,
                INK,
                1,
            );
            self.text(
                rect(x + 10., a + 89., 438., 23.),
                if !self.model.cfg.providerLoaded {
                    "正在读取模型配置…"
                } else if self.model.cfg.historyTools {
                    "可以直接提问，也可以请我帮你找回屏幕上的线索。"
                } else {
                    "当前可以对话。启用工具调用后，模型也能查找历史。"
                },
                13.,
                400,
                MUTED,
                1,
            );
            for (i, choice) in choices.iter().enumerate() {
                let r = rect(x + 42., a + 134. + 49. * i as f32, 374., 43.);
                let id = format!("ask/suggest{i}");
                self.round(
                    r,
                    13.,
                    if self.surface.hover == id {
                        0xffffffff
                    } else {
                        0xffffffaf
                    },
                    0.,
                );
                self.round(
                    r,
                    13.,
                    if self.surface.hover == id {
                        0xbacdffff
                    } else {
                        0xdce5fabe
                    },
                    1.,
                );
                if i == 2 && !self.model.timeline.apps.is_empty() {
                    self.icon(
                        rect(r.left + 14., r.top + 12., 18., 18.),
                        &self.model.timeline.apps[0].clone(),
                    );
                } else {
                    self.askIcon(
                        r.left + 23.,
                        r.top + 22.,
                        match i {
                            1 => "scan",
                            3 => "clock",
                            _ => "history",
                        },
                        0x50678fff,
                    );
                }
                self.text(
                    rect(r.left + 44., r.top, 287., 43.),
                    choice,
                    13.5,
                    450,
                    INK,
                    0,
                );
                self.text(
                    rect(r.right - 34., r.top, 21., 43.),
                    "↗",
                    16.,
                    400,
                    MUTED,
                    1,
                );
                self.hit(r, &id, false);
            }
            return;
        }

        // Move the Vec handle, not the transcript. Restore it before the
        // frame-level error handler runs if the drawing device is lost.
        let index = self.model.ask.chatIndex as usize;
        let mut current = std::mem::take(&mut self.model.ask.chats[index]);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.askRows(x, y, end, &mut current)
        }));
        self.model.ask.chats[index] = current;
        if let Err(e) = result {
            std::panic::resume_unwind(e);
        }
        let a = &self.model.ask;
        if a.chatGrab.is_none()
            && a.chatLoad == 0
            && a.chatPop.is_empty()
            && !self.model.asking()
            && a.chatEdit == 0
        {
            if a.chatMore && a.chatScroll < 150 {
                self.model.chatFetch(a.chatCid, 0, -1);
            } else if a.chatNewer && a.chatLimit - a.chatScroll < 150 {
                self.model.chatFetch(a.chatCid, 0, 1);
            }
        }
    }

    fn askRows(&mut self, x: f32, y: f32, end: f32, current: &mut [AskTurn]) {
        let a = &mut self.model.ask;
        if a.chatGlide >= 0. {
            a.advanceChatScroll(ms(), intro::motion());
        }
        self.surface.rich.beginRows(a.chatCid, self.surface.scale);
        let visible = ((end - y - 23.) as i32).max(1);
        let height = |row: &AskTurn| {
            if row.height != 0. {
                row.height as i32
            } else {
                200
            }
        };
        let last = current.len() - 1;
        let measureRow = |ui: &mut Self, row: &mut AskTurn, i: usize| {
            if !row.remeasure && row.height > 0. {
                return;
            }
            // An empty clip and a negative viewport exclude thumbnail work.
            ui.clip(rect(x, y, 0., 0.));
            ui.askRow(x, -2., -1., 0., row, true, i == last);
            ui.unclip();
        };
        if a.chatTail {
            let mut remaining = visible + 80;
            for (i, row) in current.iter_mut().enumerate().rev() {
                if remaining <= 0 {
                    break;
                }
                measureRow(self, row, i);
                remaining -= height(row);
            }
        }
        let mut total = 0;
        for (i, row) in current.iter_mut().enumerate() {
            let a = &mut self.model.ask;
            if a.chatSeek != 0 && row.mid == a.chatSeek {
                a.chatSeek = 0;
                a.chatTail = false;
                a.chatScroll = total;
            }
            if !a.chatTail
                && row.remeasure
                && total <= a.chatScroll + visible + 80
                && total + height(row) + 80 >= a.chatScroll
            {
                let prior = height(row);
                measureRow(self, row, i);
                let a = &mut self.model.ask;
                if total + prior <= a.chatScroll {
                    let shift = height(row) - prior;
                    a.chatScroll += shift;
                    a.chatOrigin += shift;
                    a.chatTarget += shift;
                }
            }
            total += height(row);
        }
        let a = &mut self.model.ask;
        a.chatLimit = (total - visible).max(0);
        a.chatScroll = if a.chatTail {
            a.chatLimit
        } else {
            a.chatScroll.clamp(0, a.chatLimit)
        };
        let track = rect(x + 439., y, 19., end - y);
        a.alignScrollDrag(track);
        let start = self.surface.hits.len();
        let mut rowTop = y + 17. - a.chatScroll as f32;
        self.clip(Rect {
            left: x + 1.,
            top: y,
            right: x + 457.,
            bottom: end,
        });
        let mut visibleRows = current.len()..current.len();
        for (i, row) in current.iter_mut().enumerate() {
            if rowTop >= end {
                break;
            }
            if rowTop + height(row) as f32 > y {
                visibleRows.start = visibleRows.start.min(i);
                visibleRows.end = i + 1;
                self.askRow(x, y, end, rowTop, row, false, i == last);
            }
            rowTop += height(row) as f32;
        }
        self.surface.rich.retainRows(current, visibleRows);
        self.unclip();
        let mut i = 0;
        self.surface.hits.retain_mut(|h| {
            i += 1;
            if i <= start {
                return true;
            }
            h.r.top = h.r.top.max(y);
            h.r.bottom = h.r.bottom.min(end);
            h.r.top < h.r.bottom
        });
        let a = &self.model.ask;
        if let Some(bar) = AskScrollbar::new(track, a.chatScroll, a.chatLimit) {
            let active = a.chatPop.is_empty() && self.model.sheet == "-";
            let held = active && a.chatGrab.is_some();
            let hot = held || (active && self.surface.hover == ASK_SCROLLBAR);
            let thumb = bar.thumb();
            let mid = (thumb.left + thumb.right) / 2.;
            let width = if held {
                9.
            } else if hot {
                7.
            } else {
                3.
            };
            if hot {
                self.round(
                    rect(mid - 5., track.top, 10., track.bottom - track.top),
                    5.,
                    0x4268de12,
                    0.,
                );
            }
            self.round(
                rect(mid - width / 2., thumb.top, width, thumb.bottom - thumb.top),
                width / 2.,
                if held {
                    0x4268ded9
                } else if hot {
                    0x5775b8ac
                } else {
                    0x697eb34c
                },
                0.,
            );
            if active {
                self.hit(track, ASK_SCROLLBAR, false);
            }
        }
        let a = &self.model.ask;
        if a.chatEdit == 0 && (a.chatNewer || a.chatScroll + 65 < a.chatLimit) {
            // Keep the action out of the text viewport, including the last
            // visible line and its inline source chips.
            // Reserve a separate slot beside Follow. Never put a second
            // clickable label over the switch while viewing older answers.
            let jump = rect(x + 259., y - 44., 30., 31.);
            let hot = self.surface.hover == "ask/latest" || self.model.focus == "ask/latest";
            self.round(
                rect(x + 262., y - 40.5, 24., 24.),
                12.,
                if hot { 0xdce8ffff } else { 0x4376e91f },
                0.,
            );
            self.round(rect(x + 262., y - 40.5, 24., 24.), 12., INDIGO, 1.3);
            self.askIcon(x + 274., y - 28.5, "latest", INDIGO);
            self.hit(jump, "ask/latest", false);
        }
    }

    fn shapeBubble(&self, value: &str, waiting: bool) -> AskBubble {
        let mut prompt = String::with_capacity(value.len());
        for c in value.chars() {
            if c == '\r' || (c == '\n' && prompt.ends_with("\n\n")) {
                continue;
            }
            prompt.push(if waiting && c == '\n' { ' ' } else { c });
        }
        // While waiting, limit each queued message to a one-line preview.
        if waiting {
            prompt = self.fitLabel(&prompt, 328., 14., 450);
        }
        let w = (self.measure(&prompt, 14., 450) + 30.).min(360.);
        let question = self.layout(&prompt, 14., 450, (w - 24.).max(20.), 36000., true);
        unsafe {
            let _ = question.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, 23., 17.);
        }
        AskBubble {
            source: value.to_owned(),
            waiting,
            width: w,
            height: self.textMetrics(&question).height + 18.,
            layout: question,
        }
    }

    fn askBubble(
        &self,
        r: f32,
        mut a: f32,
        value: &str,
        mode: &str,
        waiting: bool,
        top: f32,
        bottom: f32,
    ) -> f32 {
        let mut cache = self.surface.rich.bubbles.borrow_mut();
        let question = if let Some(index) = cache
            .iter()
            .position(|q| q.waiting == waiting && q.source == value)
        {
            &cache[index]
        } else {
            if cache.len() == 24 {
                cache.pop_front();
            }
            cache.push_back(self.shapeBubble(value, waiting));
            cache.back().unwrap()
        };
        let bubble = rect(r - question.width, a, question.width, question.height);
        let detail = matches!(mode, "steer" | "follow");
        let next = bubble.bottom + 14. + if detail { 18. } else { 0. };
        if a >= bottom || next <= top {
            return next;
        }
        let fill = if waiting { 0xeef2ffff } else { 0xe5ebffff };
        self.round(bubble, 16., fill, 0.);
        self.round(rect(r - 16., bubble.bottom - 15., 16., 15.), 4., fill, 0.);
        self.drawAskLayout(
            bubble.left + 13.,
            a + 9.,
            &question.layout,
            if waiting { 0x425e9eff } else { 0x213767ff },
        );
        a = bubble.bottom + 14.;
        if detail {
            let label = match (mode, waiting) {
                ("follow", true) => "等待上一条回答",
                ("follow", false) => "追问",
                (_, true) => "等待补充",
                _ => "补充",
            };
            if waiting {
                self.askIcon(
                    r - 13. - self.measure(label, 11.5, 450),
                    a - 1.,
                    "clock",
                    MUTED,
                );
            }
            self.text(
                rect(r - 166., a - 11., 164., 20.),
                label,
                11.5,
                450,
                MUTED,
                2,
            );
        }
        next
    }
}

impl Ui {
    fn askActivity(
        &mut self,
        t: &AskTurn,
        l: f32,
        mut a: f32,
        y: f32,
        end: f32,
        live: bool,
    ) -> f32 {
        let r = l + 418.;
        let inspect = t.searched || !t.activity.is_empty() || !t.trail.is_empty();
        if inspect && self.surface.hover == "ask/trace" {
            self.round(rect(l - 5., a - 1., 425., 26.), 9., 0x416ce60c, 0.);
        }
        let label = if live {
            let elapsed = (ms() - t.started).max(0.);
            let wave = if self.model.askPulsing() {
                (0.5 + 0.5 * (elapsed * 0.0048).sin()) as f32
            } else {
                0.5
            };
            self.round(
                rect(l - 3., a + 1., 23., 23.),
                11.5,
                0x665cff00 + (wave * 21.) as u32,
                0.,
            );
            self.sparkle(l + 8., a + 12., 14. + wave * 5.);
            if elapsed >= 3000. {
                self.text(
                    rect(r - 63., a, 63., 24.),
                    &format!("{} 秒", (elapsed / 1000.) as i32),
                    12.,
                    400,
                    MUTED,
                    2,
                );
            }
            if !t.status.is_empty() {
                t.status.clone()
            } else if t.answer.is_empty() {
                "正在连接模型".into()
            } else {
                "正在回答".into()
            }
        } else {
            self.askIcon(
                l + 8.,
                a + 12.,
                if t.done { "check" } else { "history" },
                INDIGO,
            );
            if t.searched {
                let mut label = "已检索历史".to_owned();
                // A history read, a tool step and a delivered image are different
                // units. Avoid an ambiguous count beside a mixed or partial trail.
                if t.searches > 0
                    && t.views.is_empty()
                    && (t.activity.is_empty() || t.activity.len() == t.searches as usize)
                {
                    label += &format!("  ·  {} 次", t.searches);
                }
                if !t.views.is_empty() {
                    label += &format!("   ·   {} 张图", t.views.len());
                }
                if !t.refs.is_empty() {
                    label += &format!("   ·   {} 个引用", t.refs.len());
                }
                label
            } else if t.done {
                "查看活动".into()
            } else {
                "查看已执行的操作".into()
            }
        };
        let label = self.fitLabel(&label, 310., 12.5, 450);
        self.text(
            rect(l + 24., a, 313., 24.),
            &label,
            12.5,
            450,
            if live { INDIGO } else { MUTED },
            0,
        );
        if inspect {
            self.chevron(
                l + 36. + self.measure(&label, 12.5, 450),
                a + 13.,
                t.expanded,
                MUTED,
            );
            self.hit(
                rect(
                    l - 4.,
                    a,
                    420.,
                    if !t.expanded && t.trail.is_empty() && !t.traceSummary.is_empty() {
                        50.
                    } else {
                        24.
                    },
                ),
                "ask/trace",
                false,
            );
        }
        a += 32.;
        if !t.trail.is_empty() || (live && t.pendingView.is_some()) {
            if a < end && a + 27. > y {
                self.followReceipt(t, l, a, live);
            }
            a += 33.;
        }
        if !t.expanded && !t.traceSummary.is_empty() {
            self.text(
                rect(l + 24., a - 7., 390., 23.),
                &t.traceSummary,
                12.,
                400,
                MUTED,
                0,
            );
            a += 25.;
        }
        if t.expanded && inspect {
            let mut item = |line: &str| {
                let row = self.layout(line, 12.5, 400, 383., 1024., true);
                unsafe {
                    let _ = row.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, 20., 15.);
                }
                let info = self.textMetrics(&row);
                if a <= end && a + info.height + 8. >= y {
                    self.round(rect(l + 7., a, 1., info.height + 8.), 0.5, 0x7893ce45, 0.);
                    self.round(rect(l + 4.5, a + 7., 6., 6.), 3., 0x98afe9ff, 0.);
                    self.drawAskLayout(l + 24., a, &row, 0x526a8eff);
                }
                a += info.height + 8.;
            };
            if t.contextTurns > 0 || t.contextQuestions > 0 {
                item(&Self::askCarry(t));
            }
            if !t.contextNotice.is_empty() {
                item(&t.contextNotice);
            }
            if t.searched || self.model.cfg.historyTools {
                let mut range = format!(
                    "{}{}",
                    SCOPE_LABELS[t.scope as usize],
                    match t.lane {
                        2 => "  ·  全部屏幕",
                        0 => "  ·  主屏",
                        _ => "  ·  副屏",
                    }
                );
                if t.activity.is_empty() && !t.keyword.is_empty() {
                    range += "  ·  ";
                    range += &t.keyword;
                }
                item(&range);
            }
            for step in &t.activity {
                item(step);
            }
            for (i, f) in t.views.iter().enumerate() {
                let left = l + 22. + (i % 3) as f32 * 133.;
                if a < end && a + 98. > y {
                    let id = format!("ask/seen/{i}");
                    let target = rect(left, a, 125., 96.);
                    self.round(
                        target,
                        11.,
                        if self.surface.hover == id {
                            0xe7edffff
                        } else {
                            0xffffffba
                        },
                        0.,
                    );
                    self.round(
                        target,
                        11.,
                        if self.surface.hover == id {
                            0xadc3ffff
                        } else {
                            0xe6ecf8ee
                        },
                        1.,
                    );
                    self.model.ask.chatThumbs.push((f.lane, f.at));
                    let area = self.video(
                        rect(left + 6., a + 5., 113., 63.),
                        f.lane,
                        f.at,
                        6.,
                        true,
                        None,
                    );
                    if f.crop {
                        let b = f.area;
                        let (w, h) = (area.right - area.left, area.bottom - area.top);
                        let part = Rect {
                            left: area.left + w * b.x,
                            top: area.top + h * b.y,
                            right: area.left + w * b.right,
                            bottom: area.top + h * b.bottom,
                        };
                        self.round(part, 1., 0xffffffff, 2.8);
                        self.round(part, 1., INDIGO, 1.4);
                    }
                    let tag = format!(
                        "{}  {}",
                        if f.crop {
                            "局部"
                        } else if f.lane != 0 {
                            "副屏"
                        } else {
                            "主屏"
                        },
                        clockLabel(f.at, true)
                    );
                    self.text(
                        rect(left + 3., a + 68., 119., 26.),
                        &tag,
                        11.5,
                        450,
                        if f.crop { INDIGO } else { MUTED },
                        1,
                    );
                    self.hit(target, &id, false);
                }
                if i % 3 == 2 || i + 1 == t.views.len() {
                    a += 104.;
                }
            }
            a += 7.;
        }
        a
    }

    fn askReferences(&mut self, t: &AskTurn, l: f32, mut a: f32, y: f32, end: f32) -> f32 {
        let r = l + 418.;
        self.text(
            rect(l, a, 154., 26.),
            &format!("相关时刻   ·  {}", t.refs.len()),
            12.5,
            450,
            MUTED,
            0,
        );
        if !t.keyword.is_empty() {
            self.text(
                rect(r - 110., a, 106., 26.),
                "展开搜索  ›",
                12.5,
                450,
                if self.surface.hover == "ask/expand" {
                    INDIGO
                } else {
                    0x506997ff
                },
                2,
            );
            self.hit(rect(r - 110., a, 110., 26.), "ask/expand", false);
        }
        a += 30.;
        for (i, item) in t.refs.iter().enumerate() {
            let card = rect(l, a, 418., 60.);
            if card.top < end && card.bottom > y {
                let id = format!("ask/ref{i}");
                let selected = t.pick == i as i32
                    && item.t == self.model.player.pos
                    && self.model.player.lane == item.lane;
                let hot = self.surface.hover == id;
                self.round(
                    card,
                    13.,
                    if selected {
                        0xebf1ffff
                    } else if hot {
                        0xffffffff
                    } else {
                        0xffffffad
                    },
                    0.,
                );
                self.round(
                    card,
                    13.,
                    if selected || hot {
                        0x9bb5ffff
                    } else {
                        0xe8edf6ff
                    },
                    1.,
                );
                self.model.ask.chatThumbs.push((item.lane, item.t));
                self.video(
                    rect(l + 8., a + 7.5, 80., 45.),
                    item.lane,
                    item.t,
                    6.,
                    true,
                    Some(item),
                );
                let badge = rect(l + 6., a + 5., 20., 19.);
                self.round(badge, 9., 0xffffffff, 2.);
                self.round(badge, 9., INDIGO, 0.);
                self.text(badge, &(i + 1).to_string(), 11.5, 600, 0xffffffff, 1);
                let app = Model::title(&item.app);
                let when = clockLabel(item.t, true);
                let today = dateLabel(item.t) == dateLabel(now_ms());
                let screen = if item.lane != 0 { "副屏" } else { "主屏" };
                let date = if today {
                    "今天".to_owned()
                } else {
                    dayLabel(item.t)
                };
                let title = if item.text.is_empty() {
                    format!("{date} · {screen}画面")
                } else {
                    item.text.replace(['\r', '\n', '\t'], " ")
                };
                self.text(
                    rect(l + 99., a + 7., 222., 24.),
                    &self.fitLabel(&title, 215., 13.5, 600),
                    13.5,
                    600,
                    INK,
                    0,
                );
                if !item.app.is_empty() {
                    self.icon(rect(l + 99., a + 36., 14., 14.), &item.app);
                }
                let left = if item.app.is_empty() {
                    l + 99.
                } else {
                    l + 119.
                };
                let detail = if item.text.is_empty() {
                    if app.is_empty() {
                        "本机记录".into()
                    } else {
                        app
                    }
                } else {
                    let suffix = if today {
                        screen.into()
                    } else {
                        format!("{screen} · {date}")
                    };
                    if app.is_empty() {
                        suffix
                    } else {
                        format!("{} · {suffix}", self.fitLabel(&app, 105., 12., 450))
                    }
                };
                self.text(
                    rect(left, a + 32., 203., 21.),
                    &self.fitLabel(&detail, 199., 12., 450),
                    12.,
                    450,
                    MUTED,
                    0,
                );
                let canAsk =
                    t.referenceAvailable(i) && self.model.cfg.historyTools && !self.model.asking();
                self.text(
                    rect(
                        r - 92.,
                        a + if canAsk { 5. } else { 0. },
                        79.,
                        if canAsk { 24. } else { 60. },
                    ),
                    &when,
                    12.5,
                    450,
                    if canAsk { MUTED } else { INDIGO },
                    2,
                );
                // Hit testing runs in reverse. The nested action wins over
                // the card without creating duplicate keyboard targets.
                self.hit(card, &id, false);
                if canAsk {
                    let action = format!("ask/continue/{i}");
                    let link = rect(r - 90., a + 29., 85., 26.);
                    if self.surface.hover == action {
                        self.round(link, 8., 0xe9f0ffff, 0.);
                    }
                    self.text(
                        rect(link.left, link.top, 77., 26.),
                        "从这里追问",
                        12.5,
                        500,
                        INDIGO,
                        2,
                    );
                    self.hit(link, &action, false);
                }
            }
            a += 66.;
        }
        a
    }

    fn askRow(
        &mut self,
        x: f32,
        y: f32,
        end: f32,
        mut a: f32,
        t: &mut AskTurn,
        measureOnly: bool,
        latest: bool,
    ) {
        let pending = latest && self.model.asking();
        let confirm = latest && self.model.ask.chatState == "confirm";
        let (l, r) = (x + 20., x + 438.);
        let start = self.surface.hits.len();
        let origin = a;
        let saved = self.surface.hover.clone();
        let prefix = format!("ask/at/{}/", t.mid);
        if !latest {
            self.surface.hover = saved
                .strip_prefix(&prefix)
                .map_or_else(String::new, |key| format!("ask/{key}"));
        }
        a = self.askBubble(r, a, &t.q, &t.mode, false, y, end);
        for input in &t.supplements {
            a = self.askBubble(r, a, &input.q, &input.mode, false, y, end);
        }
        if t.image || t.reference.is_some() {
            let label = format!(
                "{} · {}   {}  {}",
                if t.selection.is_some() {
                    "圈选局部"
                } else if t.image {
                    "附图"
                } else {
                    "引用"
                },
                if t.lane != 0 { "副屏" } else { "主屏" },
                dayLabel(t.at),
                clockLabel(t.at, true)
            );
            self.text(rect(l, a - 6., 418., 24.), &label, 12., 450, INDIGO, 2);
            a += 24.;
        }
        let live = latest && self.model.ask.chatState == "working";
        if !confirm && (live || t.searched || !t.activity.is_empty() || !t.trail.is_empty()) {
            let collapsed = if t.traceSummary.is_empty() { 32. } else { 57. }
                + if t.trail.is_empty() && t.pendingView.is_none() {
                    0.
                } else {
                    33.
                };
            if !t.expanded && (a >= end || a + collapsed <= y) {
                a += collapsed;
            } else {
                a = self.askActivity(t, l, a, y, end, live);
            }
        }
        if t.done && t.memoryUsed > 0 {
            if a < end && a + 28. > y {
                let r = rect(l - 4., a - 2., 166., 28.);
                if self.surface.hover == "ask/usedMemory" {
                    self.round(r, 8., 0x4268de0e, 0.);
                }
                let label = format!("参考了 {} 条记忆", t.memoryUsed);
                self.text(rect(l + 4., a, 132., 24.), &label, 12.5, 450, MUTED, 0);
                self.chevron(
                    l + 16. + self.measure(&label, 12.5, 450),
                    a + 13.,
                    self.model.ask.chatPop == "memory" && self.model.ask.memoryMid == t.mid,
                    MUTED,
                );
                self.hit(r, "ask/usedMemory", false);
            }
            a += 32.;
        }
        if !confirm {
            // Public tool preambles have their own layout. The final Markdown
            // and its UTF-16 citation offsets must remain untouched.
            for text in &t.stages {
                if text.trim() == t.answer.trim() {
                    continue;
                }
                let line = self.layout(text, 13.5, 400, 393., 32768., true);
                unsafe {
                    let _ = line.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, 21., 16.);
                }
                let height = self.textMetrics(&line).height;
                if a < end && a + height > y {
                    self.round(
                        rect(l + 7., a + 2., 2., (height - 3.).max(2.)),
                        1.,
                        0x88a6dd85,
                        0.,
                    );
                    self.drawAskLayout(l + 21., a, &line, 0x455d83ff);
                }
                a += height + 11.;
            }
        }
        if let Some(target) = t.refs.get(t.reveal as usize) {
            let screen = target.lane;
            let display = &self.presenter.displays[screen as usize];
            let actual = self.model.frameAt(screen, target.t);
            let here = self.model.player.lane == screen && self.model.player.pos == target.t;
            let ready = here
                && actual >= 0
                && display.front.is_some()
                && display.frontAt == actual
                && display.pending == 0;
            let failed = here
                && (self.model.timeline.failedWindowAt == target.t
                    || (!self.model.outside(target.t)
                        && (actual < 0 || (display.pending == 0 && !display.failure.is_empty()))));
            let id = format!("ask/ref{}", t.reveal);
            let link = rect(l, a, 418., 36.);
            self.round(
                link,
                10.,
                if self.surface.hover == id {
                    0xdde9ffff
                } else {
                    0xeaf1ffed
                },
                0.,
            );
            self.askIcon(
                l + 17.,
                a + 18.,
                if ready { "check" } else { "clock" },
                INDIGO,
            );
            let state = if ready {
                "已显示"
            } else if failed {
                "未能显示"
            } else if here {
                "正在定位"
            } else {
                "查看画面"
            };
            let label = format!(
                "{state}  ·  {}    {}  {}",
                if screen != 0 { "副屏" } else { "主屏" },
                dayLabel(target.t),
                clockLabel(target.t, true)
            );
            self.text(rect(l + 35., a, 303., 36.), &label, 13., 500, INK, 0);
            self.text(
                rect(r - 73., a, 60., 36.),
                if ready { "重新定位" } else { "定位  ›" },
                12.,
                450,
                INDIGO,
                2,
            );
            self.hit(link, &id, false);
            a += 47.;
        }
        if confirm || (!t.done && !live) {
            self.sparkle(l + 10., a + 12., 18.);
            self.text(
                rect(l + 27., a, 358., 24.),
                if !confirm {
                    "未能完成回答"
                } else if t.visualToken != 0 {
                    "允许查看历史画面？"
                } else {
                    "发送前确认"
                },
                14.,
                550,
                INDIGO,
                0,
            );
            a += 33.;
            // Provider names, permission prompts and errors are plain text.
            let noteText = if !confirm && t.retryUntil.is_some() {
                "模型服务限流或暂时繁忙。可以稍后重试，或编辑问题。".into()
            } else if confirm && !t.provider.is_empty() {
                let scope = if self.model.cfg.historyTools && t.visualToken == 0 {
                    format!(
                        "可查范围  ·  {}  ·  {}\n",
                        SCOPE_LABELS[t.scope as usize],
                        match t.lane {
                            0 => "主屏",
                            1 => "副屏",
                            _ => "全部屏幕",
                        }
                    )
                } else {
                    String::new()
                };
                format!("模型  ·  {}\n{scope}{}", t.provider, t.answer)
            } else {
                t.answer.clone()
            };
            let note = self.layout(&noteText, 14., 400, 412., 4096., true);
            unsafe {
                let _ = note.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, 23., 17.);
            }
            self.drawAskLayout(l, a, &note, INK);
            a += self.textMetrics(&note).height + 16.;
        } else if !t.answer.is_empty() {
            a += self.askMarkdown(t, l, a, 416., y, end, measureOnly) + 12.;
        }
        if confirm && t.visualToken != 0 {
            self.button(rect(l, a, 125., 36.), "ask/skipVision", "只用文字", false);
            self.button(rect(r - 142., a, 142., 36.), "ask/see", "仅允许本轮", true);
            a += 52.;
        } else if confirm {
            self.askTag(rect(l, a, 78., 34.), "stop", "取消", false);
            if t.canRemember {
                self.button(
                    rect(r - 276., a, 140., 34.),
                    "ask/remember",
                    "以后直接发送",
                    false,
                );
                self.button(
                    rect(r - 126., a, 126., 34.),
                    "ask/allow",
                    "仅本次发送",
                    true,
                );
                self.text(
                    rect(l, a + 42., 418., 23.),
                    "“以后直接发送”仅限当前模型的文字，可在设置中撤回。",
                    12.,
                    400,
                    MUTED,
                    0,
                );
                a += 76.;
            } else {
                self.button(
                    rect(r - 144., a, 144., 34.),
                    "ask/allow",
                    "仅本次发送",
                    true,
                );
                a += 48.;
            }
        }
        if !t.refs.is_empty() {
            let next = a + 30. + 66. * t.refs.len() as f32;
            a = if a >= end || next <= y {
                next
            } else {
                self.askReferences(t, l, a, y, end)
            };
        }
        if live {
            for input in &self.model.ask.chatPending {
                a = self.askBubble(r, a, &input.q, &input.mode, true, y, end);
            }
        }
        let actions = if t.unsaved { 68. } else { 40. };
        if !pending && (a >= end || a + actions <= y) {
            a += actions;
        } else if !pending {
            if t.unsaved {
                self.text(
                    rect(l, a, 418., 24.),
                    if t.privateTurn {
                        "临时问答  ·  不写入聊天历史或记忆"
                    } else {
                        "未完整保存，下次可能缺少本轮内容。请先复制。"
                    },
                    12.5,
                    500,
                    if t.privateTurn { MUTED } else { 0xb14134ff },
                    0,
                );
                a += 28.;
            }
            self.askButton(l + 10., a + 17., "copy");
            if !self.model.asking() {
                if t.retryUntil.is_some() && !t.done {
                    self.askButton(l + 42., a + 17., "edit");
                    let seconds = t.retrySeconds(ms());
                    if seconds == 0 {
                        self.askTag(rect(r - 94., a + 2., 94., 30.), "retry", "重新尝试", true);
                    } else {
                        self.text(
                            rect(r - 177., a + 2., 175., 30.),
                            &format!("{seconds} 秒后可重试"),
                            12.5,
                            450,
                            MUTED,
                            2,
                        );
                    }
                } else {
                    self.askButton(l + 42., a + 17., "retry");
                    self.askButton(l + 74., a + 17., "edit");
                }
            }
            if t.exportable() {
                self.askTag(rect(l + 96., a + 3., 75., 28.), "export", "导出 MD", false);
            }
            if t.issued > 0 && !(t.exportable() && !t.proposal.is_empty()) {
                self.text(
                    rect(
                        l + if t.exportable() { 180. } else { 96. },
                        a + 2.,
                        130.,
                        30.,
                    ),
                    &format!("{}  {}", dayLabel(t.issued), clockLabel(t.issued, false)),
                    11.5,
                    400,
                    MUTED,
                    0,
                );
            }
            if !t.proposal.is_empty() {
                self.askTag(
                    rect(r - 176., a + 3., 84., 28.),
                    "proposal",
                    if t.proposal.starts_with("【项目·") {
                        "项目备忘"
                    } else {
                        "记住偏好"
                    },
                    false,
                );
            }
            if t.done {
                let color = if t.follow { INDIGO } else { MUTED };
                self.askIcon(r - 64., a + 17., "bell", color);
                self.text(
                    rect(r - 52., a + 2., 54., 30.),
                    if t.follow {
                        "已跟进"
                    } else {
                        "添加跟进"
                    },
                    12.5,
                    450,
                    color,
                    0,
                );
                self.hit(rect(r - 80., a + 2., 80., 31.), "ask/follow", false);
            }
            a += 40.;
        }
        if !latest && a + 5. < end && a + 6. > y {
            self.round(rect(l, a + 5., 418., 1.), 0., 0x637ba51a, 0.);
        }
        t.height = (a - origin).ceil() + 20.;
        t.remeasure = false;
        if measureOnly {
            self.surface.hits.truncate(start);
        } else if !latest {
            for hit in &mut self.surface.hits[start..] {
                if let Some(action) = hit.id.strip_prefix("ask/") {
                    hit.id = format!("{prefix}{action}");
                }
            }
        }
        self.surface.hover = saved;
    }
    pub fn askPane(&mut self) {
        let x = W - self.surface.left - 506. + (1. - self.askReveal()) * 60.;
        let y = self.surface.top + 84.;
        let bottom = H - self.surface.top - 142.;
        self.model.ask.chatLeft = x;
        self.model.ask.chatTop = y;
        self.model.ask.chatBottom = bottom;
        self.askBackdrop(Rect {
            left: x,
            top: y,
            right: x + 458.,
            bottom,
        });
        self.sparkle(x + 33., y + 28., 22.);
        self.text(
            rect(x + 53., y + 9., 106., 38.),
            "Ask LifeOS",
            17.5,
            600,
            INK,
            0,
        );
        self.askFollowSwitch(x - 12., y);
        let help = rect(x + 293., y + 13., 28., 30.);
        if self.surface.hover == "ask/help" || self.model.ask.chatPop == "help" {
            self.round(help, 9., 0x4268de12, 0.);
        }
        self.round(rect(x + 300., y + 21., 14., 14.), 7., MUTED, 1.15);
        self.text(rect(x + 300., y + 20., 14., 16.), "i", 11., 600, MUTED, 1);
        self.hit(help, "ask/help", false);
        self.askButton(x + 348., y + 28., "new");
        self.askButton(x + 381., y + 28., "history");
        self.round(rect(x + 404., y + 20., 1., 16.), 0., 0x4567a221, 0.);
        self.askButton(x + 428., y + 28., "toggle");
        self.round(rect(x + 1., y + 56., 456., 1.), 0., 0x5472aa20, 0.);
        let edit = self.askEdit();
        let composerTop = bottom
            - 102.
            - edit.extra
            - if self.model.ask.chatEdit != 0 {
                31.
            } else {
                0.
            }
            - if self.askHasPin() && self.model.ask.chatState != "confirm" {
                35.
            } else {
                0.
            };
        self.askBody(x, y + 57., composerTop - 7.);
        self.askComposer(x, bottom, composerTop, &edit);
        self.askMenu(x, y + 57., bottom, composerTop);
    }
}
