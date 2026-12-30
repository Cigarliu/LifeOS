use super::*;
use crate::rich_text::{self, Kind, Span, Style};
use windows::core::{IUnknown, Ref, BOOL};

#[derive(Default)]
pub struct RichState {
    // Owned by this Surface only. Contains no text, pixels or user data.
    pub(super) panel: RefCell<Option<ID2D1LinearGradientBrush>>,
    #[cfg(feature = "acceptance")]
    pub(super) panelBuilds: Cell<usize>,
    thread: Option<(i64, u32)>,
    pub visibleMarkdown: HashMap<i64, AskMarkdown>,
    pub(super) bubbles: RefCell<VecDeque<AskBubble>>,
    #[cfg(feature = "acceptance")]
    counters: RichStats,
}

#[cfg(feature = "acceptance")]
#[derive(Clone, Copy, Default, Debug)]
pub struct RichStats {
    pub panelBuilds: usize,
    pub parses: usize,
    pub layouts: usize,
    pub visited: usize,
    pub blocks: usize,
    pub cached: usize,
}

#[cfg(feature = "acceptance")]
impl RichState {
    pub fn stats(&self) -> RichStats {
        let mut stats = self.counters;
        stats.panelBuilds = self.panelBuilds.get();
        for reply in self.visibleMarkdown.values() {
            stats.blocks += reply.blocks.len();
            stats.cached += reply.cached.len();
        }
        stats
    }
}

impl RichState {
    pub(super) fn beginRows(&mut self, cid: i64, scale: f32) {
        let key = (cid, scale.to_bits());
        if self.thread != Some(key) {
            self.visibleMarkdown.clear();
            self.bubbles.get_mut().clear();
            self.thread = Some(key);
        }
    }

    // Only a single short reply either side of the visible window may
    // survive a scroll reversal. Never retain an offscreen long answer,
    // stale content, an in-flight reply, or a row absent from this thread.
    pub(super) fn retainRows(&mut self, rows: &[AskTurn], visible: std::ops::Range<usize>) {
        let first = visible.start.saturating_sub(1);
        let last = (visible.end + 1).min(rows.len());
        self.visibleMarkdown.retain(|id, md| {
            !visible.is_empty()
                && rows[first..last].iter().enumerate().any(|(offset, row)| {
                    row.mid == *id
                        && (visible.contains(&(offset + first))
                            || (row.done
                                && !row.remeasure
                                && md.blocks.len() <= 6
                                && md.cached.len() <= 12
                                && md.source.len() <= 2048
                                && md.source == row.answer
                                && md.anchors == row.anchors))
                })
        });
    }
}

const REPLY_LAYOUTS: usize = 128;
#[derive(Default)]
pub struct AskMarkdown {
    source: String,
    anchors: Vec<(usize, i32)>,
    width: f32,
    height: f32,
    blocks: Vec<ShapedBlock>,
    // Only track cells holding a DirectWrite layout. Eviction never walks
    // thousands of offscreen blocks or discards their measured heights.
    cached: VecDeque<(usize, usize)>,
}
impl AskMarkdown {
    fn push(&mut self, block: ShapedBlock) {
        let i = self.blocks.len();
        for (j, cell) in block.cells.iter().enumerate() {
            if cell.run.is_some() {
                self.cached.push_back((i, j));
            }
        }
        self.blocks.push(block);
        self.trim(0..0);
    }

    fn trim(&mut self, visible: std::ops::Range<usize>) {
        // Reclaim older offscreen entries first, then cap even unusually
        // tall viewports. The current frame has already submitted its draws.
        let mut protected = 0;
        while self.cached.len() > REPLY_LAYOUTS {
            let (i, j) = self.cached.pop_front().unwrap();
            if visible.contains(&i) && protected < REPLY_LAYOUTS {
                self.cached.push_back((i, j));
                protected += 1;
            } else {
                self.blocks[i].cells[j].run = None;
            }
        }
    }

    fn viewport(&self, y: f32, top: f32, bottom: f32) -> std::ops::Range<usize> {
        let first = self.blocks.partition_point(|b| y + b.y + b.h <= top);
        let count = self.blocks[first..].partition_point(|b| y + b.y < bottom);
        first..first + count
    }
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
    h: f32,
    run: Option<ShapedRun>,
}
struct ShapedRun {
    layout: IDWriteTextLayout,
    // Relative positions survive scrolling. Hover, selection and source
    // labels are deliberately evaluated against the live turn at draw time.
    decorations: Option<Vec<Decoration>>,
}
enum Decoration {
    Mono(DWRITE_HIT_TEST_METRICS),
    Source(i32, DWRITE_HIT_TEST_METRICS),
}

fn decorations(run: &IDWriteTextLayout, spans: &[Span]) -> Vec<Decoration> {
    let mut items = Vec::new();
    for span in spans {
        match span.style {
            Style::Mono => {
                let mut boxes = [DWRITE_HIT_TEST_METRICS::default(); 16];
                let mut n = 0;
                if unsafe {
                    run.HitTestTextRange(span.start, span.len, 0., 0., Some(&mut boxes), &mut n)
                }
                .is_ok()
                {
                    items.extend(boxes.into_iter().take(n as usize).map(Decoration::Mono));
                }
            }
            Style::Source => {
                let mut m = DWRITE_HIT_TEST_METRICS::default();
                let (mut left, mut baseline) = (0., 0.);
                if unsafe {
                    run.HitTestTextPosition(span.start, false, &mut left, &mut baseline, &mut m)
                }
                .is_ok()
                {
                    items.push(Decoration::Source(span.source, m));
                }
            }
            _ => (),
        }
    }
    items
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
        self.surface.rich.thread = None;
        self.surface.rich.visibleMarkdown.clear();
        self.surface.rich.bubbles.get_mut().clear();
    }

    fn mdLayout(&mut self, c: &mut ShapedCell, kind: Kind) -> f32 {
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
        #[cfg(feature = "acceptance")]
        {
            self.surface.rich.counters.layouts += 1;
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
            c.run = Some(ShapedRun {
                layout: run,
                decorations: None,
            });
            line.max(h)
        }
    }

    fn shapeReply(&mut self, md: &mut AskMarkdown, t: &AskTurn, width: f32) {
        if md.source == t.answer && md.anchors == t.anchors && md.width == width {
            return;
        }
        #[cfg(feature = "acceptance")]
        {
            self.surface.rich.counters.parses += 1;
        }
        let input = t.answer.encode_utf16().collect::<Vec<_>>();
        let blocks = rich_text::parse(&input, &t.anchors);
        let widths = rich_text::table_widths(&blocks, width);
        let mut previous = std::mem::replace(&mut md.blocks, Vec::with_capacity(blocks.len()));
        md.cached.clear();
        let mut y = 0.;
        for (i, b) in blocks.into_iter().enumerate() {
            let columns: &[f32] = &widths[i];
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
            if let Some(old) = previous.get_mut(i).filter(|old| {
                md.width == width
                    && old.kind == b.kind
                    && old.key == b.key
                    && old.indent == indent
                    && old.cells.len() == b.cells.len()
                    && (columns.is_empty()
                        || (old.cells.len() == columns.len()
                            && old
                                .cells
                                .iter()
                                .zip(columns)
                                .all(|(c, w)| c.w == (w - 14.).max(1.))))
            }) {
                md.push(ShapedBlock {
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
            let mut left = 0.;
            for (j, text) in b.cells.into_iter().enumerate() {
                let cell = columns.get(j).copied().unwrap_or(width);
                let mut c = ShapedCell {
                    value: text.value,
                    spans: text.spans,
                    x: left + indent + pad,
                    w: (cell - indent - 2. * pad).max(1.),
                    h: 0.,
                    run: None,
                };
                c.h = self.mdLayout(&mut c, b.kind);
                h = h.max(c.h);
                left += cell;
                cells.push(c);
            }
            h += if table {
                11.
            } else if b.kind == Kind::Code {
                41.
            } else {
                0.
            };
            md.push(ShapedBlock {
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
        let Some(run) = c.run.as_mut() else { return };
        let p = &run.layout;
        let marks = run
            .decorations
            .get_or_insert_with(|| decorations(p, &c.spans));
        unsafe {
            for mark in marks.iter() {
                let Decoration::Mono(m) = mark else { continue };
                if y + m.top < bottom && y + m.top + m.height > top {
                    self.round(
                        rect(
                            x + m.left - 1.,
                            y + m.top + (m.height - 18.) * 0.5,
                            m.width + 2.,
                            18.,
                        ),
                        4.,
                        0x466cc012,
                        0.,
                    );
                }
            }
            let fill = match kind {
                Kind::Quote => 0x556984ff,
                Kind::Code => 0x354a6fff,
                _ => 0x1e3050ff,
            };
            self.dc()
                .DrawTextLayout(pt(x, y), p, self.brush(fill), D2D1_DRAW_TEXT_OPTIONS_NONE);
            for mark in marks.iter() {
                let &Decoration::Source(source, m) = mark else {
                    continue;
                };
                let Some(r) = t.refs.get(source as usize) else {
                    continue;
                };
                if y + m.top >= bottom || y + m.top + m.height <= top {
                    continue;
                }
                let id = format!("ask/ref{source}");
                let picked = source == t.pick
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
                    (source + 1).to_string()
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
        if !measureOnly && y < bottom && y + md.height > top {
            let visible = md.viewport(y, top, bottom);
            #[cfg(feature = "acceptance")]
            {
                self.surface.rich.counters.visited += visible.len();
            }
            for i in visible.clone() {
                let b = &mut md.blocks[i];
                let a = y + b.y;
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
                for (j, c) in b.cells.iter_mut().enumerate() {
                    if c.value.is_empty() || baseline >= bottom || baseline + c.h <= top {
                        continue;
                    }
                    if c.run.is_none() {
                        self.mdLayout(c, b.kind);
                        md.cached.push_back((i, j));
                    }
                    self.mdCell(c, b.kind, t, x + c.x, baseline, top, bottom);
                }
            }
            md.trim(visible);
        }
        let h = md.height;
        self.surface.rich.visibleMarkdown.insert(t.mid, md);
        h
    }
}

#[test]
fn reply_viewport_matches_clipped_blocks_across_gaps_and_scroll_boundaries() {
    let mut reply = AskMarkdown::default();
    assert!(reply.viewport(0., 0., 900.).is_empty());
    for i in 0..512 {
        let y = reply.height + [0., 4., 5., 9., 12.][i % 5];
        let h = [9., 21., 24., 26., 48., 120., 990.][i % 7];
        reply.push(ShapedBlock {
            kind: Kind::Body,
            key: vec![],
            label: String::new(),
            cells: vec![],
            y,
            h,
            indent: 0.,
        });
        reply.height = y + h;
    }
    for b in reply.blocks.iter().step_by(17) {
        for offset in [b.y - 0.5, b.y, b.y + b.h, b.y + b.h + 0.5] {
            for height in [1., 384., 768., 900.] {
                let (y, top, bottom) = (17. - offset, 17., 17. + height);
                let visible = reply.blocks.iter().enumerate().filter_map(|(i, block)| {
                    (y + block.y < bottom && y + block.y + block.h > top).then_some(i)
                });
                assert!(reply.viewport(y, top, bottom).eq(visible));
            }
        }
    }
}

#[test]
fn short_neighbours_are_bounded_and_cleared_on_context_changes() {
    let mut state = RichState::default();
    state.beginRows(5, 1.);
    let mut rows: Vec<AskTurn> = (0..8)
        .map(|mid| AskTurn {
            mid,
            done: true,
            remeasure: false,
            answer: format!("row-{mid}"),
            ..Default::default()
        })
        .collect();
    let fill = |rich: &mut RichState, rows: &[AskTurn]| {
        for r in rows {
            rich.visibleMarkdown.insert(
                r.mid,
                AskMarkdown {
                    source: r.answer.clone(),
                    anchors: r.anchors.clone(),
                    ..Default::default()
                },
            );
        }
    };
    fill(&mut state, &rows);
    state.retainRows(&rows, 3..5);
    assert_eq!(state.visibleMarkdown.len(), 4);
    assert!((2..=5).all(|mid| state.visibleMarkdown.contains_key(&mid)));
    rows[2].answer.push('!');
    rows[5].anchors.push((3, 0));
    state.retainRows(&rows, 3..5);
    assert_eq!(state.visibleMarkdown.len(), 2);
    rows[2].answer = "x".repeat(2049);
    rows[5].done = false;
    fill(&mut state, &rows);
    state.retainRows(&rows, 3..5);
    assert_eq!(state.visibleMarkdown.len(), 2);
    state.beginRows(5, 1.25);
    assert!(state.visibleMarkdown.is_empty());
    fill(&mut state, &rows);
    state.beginRows(6, 1.25);
    assert!(state.visibleMarkdown.is_empty());
    fill(&mut state, &rows);
    state.retainRows(&[], 0..0);
    assert!(state.visibleMarkdown.is_empty());
}
