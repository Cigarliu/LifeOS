use super::*;
use crate::rich_text::{self, Kind, Span, Style};
use windows::core::{IUnknown, Ref, BOOL};

#[derive(Default)]
pub struct RichState {
    pub visibleMarkdown: HashMap<i64, AskMarkdown>,
}
#[derive(Default)]
pub struct AskMarkdown {
    source: String,
    anchors: Vec<(usize, i32)>,
    width: f32,
    height: f32,
    blocks: Vec<ShapedBlock>,
}
struct ShapedBlock {
    kind: Kind,
    key: Vec<u16>,
    label: String,
    cells: Vec<ShapedCell>,
    y: f32,
    h: f32,
    indent: f32,
}
struct ShapedCell {
    value: Vec<u16>,
    spans: Vec<Span>,
    x: f32,
    w: f32,
    run: Option<IDWriteTextLayout>,
}

// Let DirectWrite reserve an indivisible advance for each verified source
// offset, even beside CJK punctuation or at a wrap boundary. The tag is
// painted and hit-tested separately from the glyphs.
#[windows::core::implement(IDWriteInlineObject)]
struct AskToken {
    width: f32,
}
impl IDWriteInlineObject_Impl for AskToken_Impl {
    fn Draw(
        &self,
        _ctx: *const std::ffi::c_void,
        _renderer: Ref<'_, IDWriteTextRenderer>,
        _x: f32,
        _y: f32,
        _sideways: BOOL,
        _rtl: BOOL,
        _effect: Ref<'_, IUnknown>,
    ) -> WinResult<()> {
        // mdCell draws the tag using the current hover and selection state.
        Ok(())
    }
    fn GetMetrics(&self) -> WinResult<DWRITE_INLINE_OBJECT_METRICS> {
        Ok(DWRITE_INLINE_OBJECT_METRICS {
            width: self.width,
            height: 18.,
            baseline: 13.,
            supportsSideways: false.into(),
        })
    }
    fn GetOverhangMetrics(&self) -> WinResult<DWRITE_OVERHANG_METRICS> {
        Ok(Default::default())
    }
    fn GetBreakConditions(
        &self,
        before: *mut DWRITE_BREAK_CONDITION,
        after: *mut DWRITE_BREAK_CONDITION,
    ) -> WinResult<()> {
        if before.is_null() || after.is_null() {
            return Err(E_POINTER.into());
        }
        unsafe {
            *before = DWRITE_BREAK_CONDITION_CAN_BREAK;
            *after = DWRITE_BREAK_CONDITION_CAN_BREAK;
        }
        Ok(())
    }
}

pub fn renderedAskCode(t: &AskTurn, index: usize) -> String {
    // Resolve against the selected reply rather than the last rendered block.
    let text = t.answer.encode_utf16().collect::<Vec<_>>();
    rich_text::parse(&text, &t.anchors)
        .get(index)
        .filter(|b| b.kind == Kind::Code)
        .map_or_else(String::new, |b| String::from_utf16_lossy(&b.key))
}

impl Ui {
    pub fn clearAskMarkdown(&mut self) {
        self.surface.rich.visibleMarkdown.clear();
    }

    fn mdLayout(&self, c: &mut ShapedCell, kind: Kind) -> f32 {
        let (size, line, weight) = match kind {
            Kind::Heading => (16.5, 26., 600),
            Kind::Code => (13., 20., 400),
            Kind::Head => (13.5, 21., 600),
            Kind::Row => (13.5, 21., 400),
            Kind::Quote => (14., 24., 400),
            _ => (14.5, 24., 400),
        };
        if c.value.is_empty() {
            return line;
        }
        // Reply-specific spans and inline objects must never modify a
        // shared layout. Reuse only the font format.
        let key = ((size * 10.) as i32, weight);
        if !self.surface.formats.borrow().contains_key(&key) {
            let _ = self.layout("", size, weight, 1., 1., false);
        }
        let formats = self.surface.formats.borrow();
        let format = &formats[&key];
        unsafe {
            let run = self
                .surface
                .write
                .as_ref()
                .expect("text factory")
                .CreateTextLayout(&c.value, format, c.w, line * (1 + c.value.len()) as f32)
                .expect("reply text layout");
            let _ = run.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
            let _ = run.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
            let _ = run.SetLineSpacing(
                DWRITE_LINE_SPACING_METHOD_UNIFORM,
                line,
                line * 0.5 + size * 0.38,
            );
            if kind == Kind::Code {
                let _ = run.SetFontFamilyName(
                    w!("Consolas"),
                    DWRITE_TEXT_RANGE {
                        startPosition: 0,
                        length: c.value.len() as u32,
                    },
                );
            }
            for span in &c.spans {
                let r = DWRITE_TEXT_RANGE {
                    startPosition: span.start,
                    length: span.len,
                };
                match span.style {
                    Style::Strong => {
                        let _ = run.SetFontWeight(DWRITE_FONT_WEIGHT_SEMI_BOLD, r);
                    }
                    Style::Strike => {
                        let _ = run.SetStrikethrough(true, r);
                    }
                    Style::Emphasis => {
                        let _ = run.SetFontStyle(DWRITE_FONT_STYLE_ITALIC, r);
                    }
                    Style::Mono => {
                        let _ = run.SetFontFamilyName(w!("Consolas"), r);
                        let _ = run.SetFontSize(13.5, r);
                    }
                    Style::Source => {
                        let token: IDWriteInlineObject = AskToken {
                            width: if c.w < 78. { 24. } else { 74. },
                        }
                        .into();
                        run.SetInlineObject(&token, r).expect("inline citation");
                    }
                }
            }
            let h = self.textMetrics(&run).height;
            c.run = Some(run);
            line.max(h)
        }
    }

    fn shapeReply(&self, md: &mut AskMarkdown, t: &AskTurn, width: f32) {
        if md.source == t.answer && md.anchors == t.anchors && md.width == width {
            return;
        }
        let input = t.answer.encode_utf16().collect::<Vec<_>>();
        let blocks = rich_text::parse(&input, &t.anchors);
        let mut shaped = Vec::with_capacity(blocks.len());
        let (mut y, mut keep) = (0., 0);
        for (i, b) in blocks.into_iter().enumerate() {
            y += b.gap as f32;
            let label = String::from_utf16_lossy(&b.label);
            let mut indent = b.indent as f32;
            if b.kind == Kind::Bullet {
                indent += if label.is_empty() {
                    17.
                } else {
                    23f32.max(8. + self.measure(&label, 13., 500))
                };
            }
            if b.kind == Kind::Quote {
                indent = 13.;
            }
            // Keep earlier shaped paragraphs when a stream extends its tail.
            if let Some(old) = md.blocks.get_mut(i).filter(|old| {
                md.width == width
                    && old.kind == b.kind
                    && old.key == b.key
                    && old.indent == indent
                    && old.cells.len() == b.cells.len()
            }) {
                keep += old.cells.len();
                shaped.push(ShapedBlock {
                    kind: b.kind,
                    key: b.key,
                    label,
                    cells: std::mem::take(&mut old.cells),
                    y,
                    h: old.h,
                    indent,
                });
                y += old.h;
                continue;
            }
            let table = matches!(b.kind, Kind::Head | Kind::Row);
            let pad = if table {
                7.
            } else if b.kind == Kind::Code {
                11.
            } else {
                0.
            };
            let mut h: f32 = if b.kind == Kind::Rule { 9. } else { 0. };
            let mut cells = Vec::with_capacity(b.cells.len());
            let cell = width / b.cells.len().max(1) as f32;
            for (j, text) in b.cells.into_iter().enumerate() {
                let mut c = ShapedCell {
                    value: text.value,
                    spans: text.spans,
                    x: j as f32 * cell + indent + pad,
                    w: (cell - indent - 2. * pad).max(1.),
                    run: None,
                };
                h = h.max(self.mdLayout(&mut c, b.kind));
                keep += 1;
                if keep > 128 {
                    c.run = None;
                }
                cells.push(c);
            }
            h += if table {
                11.
            } else if b.kind == Kind::Code {
                41.
            } else {
                0.
            };
            shaped.push(ShapedBlock {
                kind: b.kind,
                key: b.key,
                label,
                cells,
                y,
                h,
                indent,
            });
            y += h;
        }
        md.width = width;
        md.height = y;
        md.blocks = shaped;
        md.source.clone_from(&t.answer);
        md.anchors.clone_from(&t.anchors);
    }

    fn mdCell(
        &mut self,
        c: &mut ShapedCell,
        kind: Kind,
        t: &AskTurn,
        x: f32,
        y: f32,
        top: f32,
        bottom: f32,
    ) {
        if c.value.is_empty() {
            return;
        }
        if c.run.is_none() {
            self.mdLayout(c, kind);
        }
        let Some(p) = c.run.as_ref() else { return };
        unsafe {
            for span in c.spans.iter().filter(|s| s.style == Style::Mono) {
                let mut boxes = [DWRITE_HIT_TEST_METRICS::default(); 16];
                let mut n = 0;
                if p.HitTestTextRange(span.start, span.len, x, y, Some(&mut boxes), &mut n)
                    .is_ok()
                {
                    for m in boxes.iter().take(n as usize) {
                        if m.top < bottom && m.top + m.height > top {
                            self.round(
                                rect(
                                    m.left - 1.,
                                    m.top + (m.height - 18.) * 0.5,
                                    m.width + 2.,
                                    18.,
                                ),
                                4.,
                                0x466cc012,
                                0.,
                            );
                        }
                    }
                }
            }
            let fill = match kind {
                Kind::Quote => 0x556984ff,
                Kind::Code => 0x354a6fff,
                _ => 0x1e3050ff,
            };
            self.dc()
                .DrawTextLayout(pt(x, y), p, self.brush(fill), D2D1_DRAW_TEXT_OPTIONS_NONE);
            for span in c.spans.iter().filter(|s| s.style == Style::Source) {
                let Some(r) = t.refs.get(span.source as usize) else {
                    continue;
                };
                let mut m = DWRITE_HIT_TEST_METRICS::default();
                let (mut left, mut baseline) = (0., 0.);
                if p.HitTestTextPosition(span.start, false, &mut left, &mut baseline, &mut m)
                    .is_err()
                {
                    continue;
                }
                if y + m.top >= bottom || y + m.top + m.height <= top {
                    continue;
                }
                let id = format!("ask/ref{}", span.source);
                let picked = span.source == t.pick
                    && r.t == self.model.player.pos
                    && r.lane == self.model.player.lane;
                let tag = rect(
                    x + m.left + 2.,
                    y + m.top + (m.height - 18.) * 0.5,
                    m.width - 4.,
                    18.,
                );
                let hover = self.surface.hover == id;
                self.round(
                    tag,
                    6.,
                    if hover {
                        0xd7e4ffff
                    } else if picked {
                        0xdfe9ffff
                    } else {
                        0xeaf0fcff
                    },
                    0.,
                );
                let label = if c.w < 78. {
                    (span.source + 1).to_string()
                } else {
                    clockLabel(r.t, true)
                };
                self.text(
                    tag,
                    &label,
                    11.5,
                    500,
                    if hover { 0x234cc5ff } else { 0x4264a8ff },
                    1,
                );
                self.hit(tag, &id, false);
            }
        }
    }

    pub fn askMarkdown(
        &mut self,
        t: &AskTurn,
        x: f32,
        y: f32,
        width: f32,
        top: f32,
        bottom: f32,
        measureOnly: bool,
    ) -> f32 {
        let mut md = self
            .surface
            .rich
            .visibleMarkdown
            .remove(&t.mid)
            .unwrap_or_default();
        self.shapeReply(&mut md, t, width);
        if !measureOnly {
            let mut keep = 0;
            for (i, b) in md.blocks.iter_mut().enumerate() {
                let a = y + b.y;
                if a >= bottom || a + b.h <= top {
                    for c in &mut b.cells {
                        keep += 1;
                        if keep > 128 {
                            c.run = None;
                        }
                    }
                    continue;
                }
                let table = matches!(b.kind, Kind::Head | Kind::Row);
                match b.kind {
                    Kind::Head | Kind::Row => {
                        if b.kind == Kind::Head {
                            self.round(rect(x, a, width, b.h), 5., 0x526cbe0e, 0.);
                        }
                        self.round(rect(x, a + b.h - 1., width, 1.), 0., 0x5970a11c, 0.);
                    }
                    Kind::Rule => self.round(rect(x, a + 4., width, 1.), 0., 0x5970a124, 0.),
                    Kind::Bullet if b.label.is_empty() => self.round(
                        rect(x + b.indent - 14., a + 9.5, 5., 5.),
                        2.5,
                        0x7f9bd7ff,
                        0.,
                    ),
                    Kind::Bullet => self.text(
                        rect(x, a, b.indent - 7., 24.),
                        &b.label,
                        13.,
                        500,
                        0x546b9cff,
                        2,
                    ),
                    Kind::Quote => self.round(rect(x, a + 2., 2., b.h - 4.), 1., 0xbbcaedff, 0.),
                    Kind::Code => {
                        self.round(rect(x, a, width, b.h), 11., 0xedf2fbff, 0.);
                        self.round(rect(x, a + 29., width, 1.), 0., 0x5970a11b, 0.);
                        self.text(
                            rect(x + 12., a, width - 66., 29.),
                            if b.label.is_empty() {
                                "代码"
                            } else {
                                &b.label
                            },
                            12.,
                            500,
                            0x5a7194ff,
                            0,
                        );
                        let id = format!("ask/code/{i}");
                        let r = rect(x + width - 34., a + 2., 26., 25.);
                        if self.surface.hover == id {
                            self.round(r, 7., 0xdde7fcff, 0.);
                        }
                        self.askIcon(x + width - 21., a + 14.5, "copy", 0x526e9aff);
                        self.hit(r, &id, false);
                    }
                    Kind::Body | Kind::Heading => (),
                }
                let baseline = a + if table {
                    5.
                } else if b.kind == Kind::Code {
                    34.
                } else {
                    0.
                };
                for c in &mut b.cells {
                    self.mdCell(c, b.kind, t, x + c.x, baseline, top, bottom);
                }
                keep += b.cells.len();
            }
        }
        let h = md.height;
        self.surface.rich.visibleMarkdown.insert(t.mid, md);
        h
    }
}
