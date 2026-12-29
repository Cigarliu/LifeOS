//! A streaming, inert subset of Markdown. Chars are UTF-16 code units:
//! DirectWrite and the host's verified source offsets use the same indices.
type Text = Vec<u16>;
const REF: u16 = 0xfdd0;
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
                12
            } else if blank {
                9
            } else if kind == Bullet {
                5
            } else {
                4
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
        add(
            kind,
            s.to_vec(),
            label,
            vec![Cell::from(trim(&s[prefix..]))],
            indent,
        );
    }
    out
}

// The legacy layout consumes a block and its cells synchronously. Strings
// and spans borrow this frame only; no Rust object crosses DLL ownership.
#[cfg(windows)]
#[no_mangle]
pub unsafe extern "C" fn rich_read(
    input: *const u16,
    len: usize,
    pins: *const i32,
    n: usize,
    ctx: *mut std::ffi::c_void,
    emit: unsafe extern "C" fn(
        *mut std::ffi::c_void,
        i32,
        *const u16,
        usize,
        *const u16,
        usize,
        u32,
        u32,
        *const Span,
        usize,
    ) -> bool,
) -> bool {
    use std::slice::from_raw_parts;
    if input.is_null() || ctx.is_null() || n > 64 || len > 1024 * 1024 || (n > 0 && pins.is_null())
    {
        return false;
    }
    let refs: Vec<_> = (0..n)
        .map(|i| (*pins.add(2 * i) as usize, *pins.add(2 * i + 1)))
        .collect();
    for b in parse(from_raw_parts(input, len), &refs) {
        if !emit(
            ctx,
            b.kind as i32,
            b.key.as_ptr(),
            b.key.len(),
            b.label.as_ptr(),
            b.label.len(),
            b.gap,
            b.indent,
            std::ptr::null(),
            0,
        ) {
            return false;
        }
        for c in b.cells {
            if !emit(
                ctx,
                -1,
                c.value.as_ptr(),
                c.value.len(),
                std::ptr::null(),
                0,
                0,
                0,
                c.spans.as_ptr(),
                c.spans.len(),
            ) {
                return false;
            }
        }
    }
    true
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
