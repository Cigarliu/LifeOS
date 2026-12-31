//! A streaming, inert subset of Markdown. Chars are UTF-16 code units:
//! DirectWrite and the host's verified source offsets use the same indices.
type Text = Vec<u16>;
const REF: u16 = 0xfdd0;
pub const SOURCE_WIDTH: f32 = 24.;
const fn mark(c: u16) -> bool {
    c >= REF && c < REF + 8
}
fn trim(mut s: &[u16]) -> &[u16] {
    while matches!(s.first(), Some(9 | 13 | 32)) {
        s = &s[1..]
    }
    while matches!(s.last(), Some(9 | 13 | 32)) {
        s = &s[..s.len() - 1]
    }
    s
}
fn space(c: u16) -> bool {
    matches!(c, 9 | 32)
}
#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Body,
    Heading,
    Bullet,
    Quote,
    Code,
    Head,
    Row,
    Rule,
}
#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    Strong,
    Emphasis,
    Strike,
    Mono,
    Source,
}
#[repr(C)]
#[derive(Debug, PartialEq, Eq)]
pub struct Span {
    pub style: Style,
    pub start: u32,
    pub len: u32,
    pub source: i32,
}
#[derive(Debug, Default)]
pub struct Cell {
    pub value: Text,
    pub spans: Vec<Span>,
}
#[derive(Debug)]
pub struct Block {
    pub kind: Kind,
    pub key: Text,
    pub label: Text,
    pub cells: Vec<Cell>,
    pub gap: u32,
    pub indent: u32,
}
/// Balance the columns of a whole Markdown table. Preserve generous whitespace
/// for simple two-column tables, but give narrow indices' spare room to prose.
/// Use a bounded estimate here. DirectWrite still performs final word wrapping.
pub fn table_widths(blocks: &[Block], width: f32) -> Vec<Vec<f32>> {
    let mut result = vec![Vec::new(); blocks.len()];
    for (start, header) in blocks
        .iter()
        .enumerate()
        .filter(|(_, b)| b.kind == Kind::Head)
    {
        let n = header.cells.len();
        if n == 0 {
            continue;
        }
        let stop = start
            + 1
            + blocks[start + 1..]
                .iter()
                .take_while(|b| b.kind == Kind::Row && b.cells.len() == n)
                .count();
        let equal = width / n as f32;
        let mut floor = vec![44_f32.min(equal); n];
        let mut want = floor.clone();
        for row in &blocks[start..stop] {
            for (i, cell) in row.cells.iter().enumerate() {
                let mut size = 16.0_f32;
                for &c in cell.value.iter().take(64) {
                    size += match c {
                        0xfffc => SOURCE_WIDTH,
                        32 => 4.,
                        0..=127 => 7.6,
                        0xdc00..=0xdfff => 0.,
                        _ => 13.6,
                    };
                }
                if cell.value.windows(8).any(|v| {
                    v[2] == 58
                        && v[5] == 58
                        && [0, 1, 3, 4, 6, 7]
                            .into_iter()
                            .all(|j| (48..=57).contains(&v[j]))
                }) {
                    floor[i] = floor[i].max(82_f32.min(equal));
                }
                want[i] = want[i].max(size.min(242.));
            }
        }
        let sum = want.iter().sum::<f32>();
        let mut widths = if want.iter().all(|&v| v <= equal) {
            vec![equal; n]
        } else if sum <= width {
            let excess = (width - sum) / n as f32;
            want.iter().map(|v| v + excess).collect()
        } else {
            // Reserve a fair minimum for names and other prose too, so
            // timestamp priority does not orphan the last CJK character.
            for (min, preferred) in floor.iter_mut().zip(&want) {
                *min = min.max((preferred * 0.55).min(equal * 0.69));
            }
            let remaining = (width - floor.iter().sum::<f32>()).max(0.);
            let weights: Vec<_> = want
                .iter()
                .zip(&floor)
                .map(|(v, m)| (v - m).max(0.).sqrt())
                .collect();
            let total = weights.iter().sum::<f32>().max(0.001);
            floor
                .iter()
                .zip(weights)
                .map(|(m, w)| m + remaining * w / total)
                .collect()
        };
        let mut right = 0.;
        for w in &mut widths[..n - 1] {
            *w = w.round();
            right += *w;
        }
        widths[n - 1] = width - right;
        for w in &mut result[start..stop] {
            *w = widths.clone();
        }
    }
    result
}

fn anchored(input: &[u16], anchors: &[(usize, i32)]) -> Text {
    let mut refs = anchors.to_vec();
    refs.sort_by_key(|r| r.0);
    let mut out = Vec::with_capacity(input.len() + refs.len());
    let mut read = 0;
    for (idx, id) in refs {
        if idx > input.len()
            || !(0..8).contains(&id)
            || (idx > 0 && idx < input.len() && (0xd800..0xdc00).contains(&input[idx - 1]))
        {
            continue;
        }
        out.extend(
            input[read..idx]
                .iter()
                .map(|&c| if mark(c) { 0xfffd } else { c }),
        );
        out.push(REF + id as u16);
        read = idx;
    }
    out.extend(
        input[read..]
            .iter()
            .map(|&c| if mark(c) { 0xfffd } else { c }),
    );
    out
}
impl Cell {
    // The sidebar fits about 27 CJK characters per line. Break dense prose
    // at sentence boundaries, after any closing quotes and source markers.
    // This runs on display cells only. Keep the original Markdown for export.
    fn wrap_sentences(&mut self) {
        if self.value.len() < 108 {
            return;
        }
        let mut cuts = Vec::new();
        let mut start = 0;
        let mut i = 0;
        while i + 24 < self.value.len() {
            let c = self.value[i];
            i += 1;
            if i - start < 55 || !matches!(c, 0x3002 | 0xff1b | 0xff01 | 0xff1f) {
                continue;
            }
            while self
                .value
                .get(i)
                .is_some_and(|c| matches!(c, 0xfffc | 0x201d | 0x2019 | 0x300d | 0xff09 | 32))
            {
                i += 1;
            }
            if i + 24 > self.value.len() {
                break;
            }
            cuts.push(i);
            start = i;
        }
        if cuts.is_empty() {
            return;
        }
        for span in &self.spans {
            if span.style == Style::Mono {
                let lo = cuts.partition_point(|&i| i <= span.start as usize);
                let hi = cuts.partition_point(|&i| i < (span.start + span.len) as usize);
                // Leave mixed code/prose intact when a cut would divide code.
                if lo < hi {
                    return;
                }
            }
        }
        let mut text = Vec::with_capacity(self.value.len() + cuts.len());
        let mut prev = 0;
        for &i in &cuts {
            text.extend_from_slice(&self.value[prev..i]);
            text.push(10);
            prev = i;
        }
        text.extend_from_slice(&self.value[prev..]);
        self.value = text;
        for span in &mut self.spans {
            let before = cuts.partition_point(|&i| i <= span.start as usize);
            let through = cuts.partition_point(|&i| i < (span.start + span.len) as usize);
            span.start += before as u32;
            span.len += (through - before) as u32;
        }
    }

    fn push(&mut self, c: u16) {
        if mark(c) {
            self.spans.push(Span {
                style: Style::Source,
                start: self.value.len() as u32,
                len: 1,
                source: (c - REF) as i32,
            });
            self.value.push(0xfffc);
        } else {
            self.value.push(c)
        }
    }
    fn rich(&mut self, s: &[u16], depth: u8) {
        let mut i = 0;
        let last = s.iter().rposition(|&c| c == 41).unwrap_or(0);
        while i < s.len() {
            let c = s[i];
            if c == 92 && matches!(s.get(i + 1), Some(42 | 96 | 95 | 124 | 91 | 93 | 126)) {
                self.push(s[i + 1]);
                i += 2;
                continue;
            }
            if depth < 3
                && (matches!(c, 96 | 42)
                    || c == 126 && s.get(i + 1) == Some(&126)
                    || c == 95 && (i == 0 || space(s[i - 1])))
            {
                let n = s[i..].iter().take(3).take_while(|&&q| q == c).count();
                let first = i + n;
                let end = s[first..]
                    .windows(n)
                    .position(|v| v == &s[i..first])
                    .map(|p| first + p);
                if (c == 96 || n > 1 || end.is_some())
                    && (c == 96 || first == s.len() || !space(s[first]))
                {
                    let start = self.value.len() as u32;
                    let inner = &s[first..end.unwrap_or(s.len())];
                    let style = match c {
                        96 => Style::Mono,
                        126 => Style::Strike,
                        _ if n == 1 => Style::Emphasis,
                        _ => Style::Strong,
                    };
                    if c == 96 {
                        for &v in inner {
                            self.push(v)
                        }
                    } else {
                        self.rich(inner, depth + 1)
                    }
                    let len = self.value.len() as u32 - start;
                    if len > 0 {
                        self.spans.push(Span {
                            style,
                            start,
                            len,
                            source: -1,
                        })
                    }
                    i = end.map_or(s.len(), |v| v + n);
                    continue;
                }
            }
            if c == 91 && depth < 3 && i < last {
                let mut sep = i + 1;
                while sep < last && !matches!(s[sep], 91 | 93) {
                    sep += 1
                }
                if sep + 1 < last && s[sep] == 93 && s[sep + 1] == 40 {
                    let end = sep + 2 + s[sep + 2..=last].iter().position(|&c| c == 41).unwrap();
                    self.rich(&s[i + 1..sep], depth + 1);
                    self.value.extend([32, 40]);
                    self.rich(&s[sep + 2..end], 3);
                    self.value.push(41);
                    i = end + 1;
                    continue;
                }
            }
            self.push(c);
            i += 1;
        }
    }
    fn from(s: &[u16]) -> Self {
        let mut c = Self::default();
        c.rich(s, 0);
        c
    }
}
fn columns(s: &[u16]) -> Vec<&[u16]> {
    let mut v = vec![];
    let mut code = false;
    let mut start = 0;
    let mut skip = false;
    for (i, &c) in s.iter().enumerate() {
        if skip {
            skip = false;
            continue;
        }
        match c {
            92 => skip = true,
            96 => code = !code,
            124 if !code => {
                if i > 0 {
                    v.push(trim(&s[start..i]))
                }
                start = i + 1
            }
            _ => {}
        }
    }
    if start < s.len() {
        v.push(trim(&s[start..]))
    }
    v
}
pub fn parse(input: &[u16], anchors: &[(usize, i32)]) -> Vec<Block> {
    use Kind::*;
    let raw = anchored(input, anchors);
    let lines: Vec<_> = raw
        .split(|&c| c == 10)
        .map(|s| s.strip_suffix(&[13]).unwrap_or(s))
        .collect();
    let mut out = Vec::new();
    let mut blank = false;
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let s = trim(line);
        i += 1;
        if s.is_empty() {
            blank = true;
            continue;
        }
        let mut add = |kind: Kind, key: Text, label: Text, cells: Vec<Cell>, indent: u32| {
            let gap = if out.is_empty() || kind == Row {
                0
            } else if kind == Heading {
                16
            } else if blank {
                12
            } else if kind == Bullet {
                9
            } else {
                6
            };
            out.push(Block {
                kind,
                key,
                label,
                cells,
                gap,
                indent,
            });
            blank = false;
        };
        if s.starts_with(&[96; 3]) || s.starts_with(&[126; 3]) {
            let mut key = vec![];
            let mut refs = vec![];
            let first = i;
            while i < lines.len() {
                let l = lines[i];
                let closing = trim(l).starts_with(&s[..3]);
                if i != first && !closing && !(i == lines.len() - 1 && l.is_empty()) {
                    key.push(10)
                }
                for &c in l {
                    if mark(c) {
                        refs.push(c)
                    } else if !closing {
                        key.push(c)
                    }
                }
                i += 1;
                if closing {
                    break;
                }
            }
            let cell = Cell {
                value: key.clone(),
                spans: vec![],
            };
            add(Code, key, trim(&s[3..]).to_vec(), vec![cell], 0);
            if !refs.is_empty() {
                let c = Cell::from(&refs);
                add(Body, refs, vec![], vec![c], 0)
            }
            continue;
        }
        if s.contains(&124) && i < lines.len() {
            let divider = columns(trim(lines[i]));
            let n = divider.len();
            if n > 1
                && divider.iter().all(|c| {
                    c.iter().all(|v| matches!(*v, 58 | 45)) && c.windows(2).any(|p| p == [45, 45])
                })
                && columns(s).len() == n
            {
                let mut row = |kind, key: &[u16]| {
                    let n = n.min(5);
                    let mut vals: Vec<Text> =
                        columns(key).into_iter().map(|s| s.to_vec()).collect();
                    if vals.len() < n {
                        vals.resize(n, vec![])
                    }
                    for v in vals.split_off(n) {
                        vals[n - 1].extend([32, 183, 32]);
                        vals[n - 1].extend(v)
                    }
                    add(
                        kind,
                        key.to_vec(),
                        vec![],
                        vals.iter().map(|v| Cell::from(v)).collect(),
                        0,
                    );
                };
                row(Head, s);
                i += 1;
                while i < lines.len() && lines[i].contains(&124) {
                    row(Row, trim(lines[i]));
                    i += 1
                }
                continue;
            }
        }
        if s == [45; 3] || s == [42; 3] || s == [95; 3] {
            add(Rule, s.to_vec(), vec![], vec![], 0);
            continue;
        }
        let (mut kind, mut prefix, mut label) = (Body, 0, vec![]);
        if s[0] == 35 {
            let n = s.iter().take_while(|&&c| c == 35).count();
            if n <= 6 && s.get(n).is_some_and(|c| space(*c)) {
                kind = Heading;
                prefix = n + 1
            }
        } else if s[0] == 62 {
            kind = Quote;
            prefix = 1
        } else if s.len() > 1 && matches!(s[0], 45 | 43 | 42) && space(s[1]) {
            kind = Bullet;
            prefix = 2
        } else {
            let n = s.iter().take_while(|&&c| (48..=57).contains(&c)).count();
            if (1..8).contains(&n) && s.len() > n + 1 && matches!(s[n], 46 | 41) && space(s[n + 1])
            {
                kind = Bullet;
                label = s[..=n].to_vec();
                prefix = n + 2;
            }
        }
        let indent = if kind == Bullet {
            ((line.iter().take_while(|&&c| space(c)).count() / 2).min(3) * 13) as u32
        } else {
            0
        };
        let mut cell = Cell::from(trim(&s[prefix..]));
        if matches!(kind, Body | Bullet) {
            cell.wrap_sentences();
        }
        add(kind, s.to_vec(), label, vec![cell], indent);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn read(s: &str, refs: &[(usize, i32)]) -> Vec<Block> {
        parse(&s.encode_utf16().collect::<Text>(), refs)
    }
    fn value(s: &[u16]) -> String {
        String::from_utf16(s).unwrap()
    }
    #[test]
    fn long_cjk_bullets_keep_adjacent_sources_and_utf16_styles() {
        let first = format!("- {}。", "证据".repeat(34));
        let i = first.encode_utf16().count();
        let text = format!("{first}**副屏**{}", "核对".repeat(22));
        let rows = read(&text, &[(i, 0), (i, 1), (i + 6, 2)]);
        let c = &rows[0].cells[0];
        assert!(value(&c.value).contains("。\u{fffc}\u{fffc}\n副屏\u{fffc}"));
        for span in &c.spans {
            let p = span.start as usize;
            if span.style == Style::Source {
                assert_eq!(c.value[p], 0xfffc);
            }
            if span.style == Style::Strong {
                assert_eq!(value(&c.value[p..p + span.len as usize]), "副屏");
            }
        }
        let code = format!("`{}。{}`", "甲".repeat(65), "乙".repeat(65));
        assert!(!read(&code, &[])[0].cells[0].value.contains(&10));
    }
    #[test]
    fn native_markup_and_partial_stream() {
        let sample="## **能确认的**\r\n\r\n- 打开 **Chrome** 和 `BACKGROUND.cmd`。\n  2. 下一轮\n> 对话内容无法核实。\n\n---\n\n| 来源 | 状态 |\n|:---|---:|\n| `a|b` | \\| |\n\n```rust\nlet n = arr[1];\n    **literal**\n```\n";
        use Kind::*;
        let r = read(sample, &[]);
        assert_eq!(
            r.iter().map(|b| b.kind).collect::<Vec<_>>(),
            [Heading, Bullet, Bullet, Quote, Rule, Head, Row, Code]
        );
        assert_eq!(value(&r[0].cells[0].value), "能确认的");
        assert_eq!(
            value(&r[1].cells[0].value),
            "打开 Chrome 和 BACKGROUND.cmd。"
        );
        assert_eq!(r[1].cells[0].spans[1].style, Style::Mono);
        assert_eq!(value(&r[2].label), "2.");
        assert_eq!(r[2].indent, 13);
        assert_eq!(r[6].cells.len(), 2);
        assert_eq!(value(&r[6].cells[0].value), "a|b");
        assert_eq!(value(&r[6].cells[1].value), "|");
        assert_eq!(value(&r[7].label), "rust");
        assert_eq!(value(&r[7].key), "let n = arr[1];\n    **literal**");
        assert_eq!(
            value(&read("```rust\nfn main() {", &[])[0].key),
            "fn main() {"
        );
        assert!(read("\n\t", &[]).is_empty());
        assert_eq!(
            read(&"字".repeat(12000), &[])[0].cells[0].value.len(),
            12000
        );
        let s: Text = sample.encode_utf16().collect();
        for i in 0..=s.len() {
            for b in parse(&s[..i], &[(i, 1)]) {
                for c in b.cells {
                    for span in c.spans {
                        assert!(span.len > 0 && (span.start + span.len) as usize <= c.value.len());
                    }
                }
            }
        }
    }
    #[test]
    fn offsets_and_untrusted_content() {
        let r = read("**查找** [1] \u{fdd0}", &[(6, 0), (6, 2), (22, 1)]);
        let c = &r[0].cells[0];
        assert_eq!(value(&c.value), "查找\u{fffc}\u{fffc} [1] \u{fffd}");
        assert_eq!(c.spans.len(), 3);
        assert_eq!(c.spans[1].source, 0);
        assert_eq!(c.spans[2].source, 2);
        let r = read("- 第一处。\n- 第二处。", &[(13, 1), (6, 0)]);
        assert_eq!(r[0].cells[0].spans[0].source, 0);
        assert_eq!(r[1].cells[0].spans[0].source, 1);
        assert_eq!(
            read("~~旧版~~", &[])[0].cells[0].spans[0].style,
            Style::Strike
        );
        assert_eq!(
            value(&read("标题 **未闭合", &[])[0].cells[0].value),
            "标题 未闭合"
        );
        assert_eq!(
            value(&read("[参考](https://example.invalid/)", &[])[0].cells[0].value),
            "参考 (https://example.invalid/)"
        );
        assert_eq!(
            value(&read("🎈图", &[(1, 2), (2, 1)])[0].cells[0].value),
            "🎈\u{fffc}图"
        );
    }
}

#[test]
fn chat_tables_share_columns_and_leave_room_for_prose_and_times() {
    let input:Vec<_>="|序号|会话|时间|说明|\n|--|--|--|--|\n|3|项目群|09:36:39（屏 1）|当前列表显示的名称，尚不能确认是对话对象。|\n|4|**跨平台技术交流群**|14:32:43|搜索结果|\n\n正文\n\n|A|B|\n|--|--|\n|C|D|".encode_utf16().collect();
    let blocks = parse(&input, &[]);
    let sizes = table_widths(&blocks, 416.);
    let row = &sizes[0];
    assert_eq!(row, &sizes[1]);
    assert_eq!(row, &sizes[2]);
    assert!(row[0] <= 48. && row[2] >= 82. && row[3] > row[1] && row[1] > row[0]);
    assert_eq!(row.iter().sum::<f32>(), 416.);
    assert!(sizes[3].is_empty());
    assert_eq!(sizes[4], vec![208., 208.]);
}

#[test]
fn compact_chat_table_balances_short_names_and_clock_labels() {
    let text="| 序号 | 会话 | 时间 | 屏幕线索 |\n| --- | --- | --- | --- |\n| 3 | **桌面工具交流群** | 11:41:23（屏 1）| 在搜索结果中出现了群名。 |\n| 4 | **跨平台应用开发小组** | 14:32:43（屏 1）| 讨论多屏环境下的窗口位置和滚动体验。 |";
    let rows = parse(&text.encode_utf16().collect::<Vec<_>>(), &[]);
    let w = table_widths(&rows, 416.);
    assert!(w[0][1] >= 112. && w[0][2] >= 110., "{w:?}");
    assert_eq!(w[0], w[2]);
}
