//! Screen OCR. Only tile fingerprints and positioned text survive a scan.
//! All coordinates are half-open in original screen pixels.
use crate::inference::Session;
use lifeos::Res;
use qppocr::{Engine, ModelSource, Tier};
use std::time::Instant;

#[cfg(not(all(windows, target_env = "msvc")))]
const DET: &[u8; 2712312] = include_bytes!("../model/det.bin");
#[cfg(not(all(windows, target_env = "msvc")))]
const REC: &[u8; 1254199] = include_bytes!("../model/rec.bin");
#[cfg(all(windows, target_env = "msvc"))]
const DET: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/det.bin"));
#[cfg(all(windows, target_env = "msvc"))]
const REC: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/rec.bin"));
const DICT: &str = include_str!("../model/dict.txt");
const WEAK: f32 = 0.85;
const TILE: usize = 48;

fn unpack(mut bytes: &[u8], size: usize) -> Res<Vec<u8>> {
    // Trusted, embedded files only. Raw ranges alternate with blocks of 64
    // signed values and one f32 scale. No model or screenshot touches TEMP.
    let mut out = Vec::with_capacity(size);
    let err = "内置 OCR 权重异常";
    while !bytes.is_empty() {
        let header = bytes.get(..8).ok_or(err)?;
        let n = u32::from_le_bytes(header[..4].try_into().unwrap()) as usize;
        let blocks = u32::from_le_bytes(header[4..].try_into().unwrap()) as usize;
        if out.len() + n + blocks * 256 > size || 8 + n + blocks * 68 > bytes.len() {
            return Err(err.into());
        }
        out.extend_from_slice(&bytes[8..8 + n]);
        for b in bytes[8 + n..8 + n + blocks * 68].chunks_exact(68) {
            let scale = f32::from_le_bytes(b[..4].try_into().unwrap());
            for &x in &b[4..] {
                out.extend_from_slice(&(scale * (x as i8 as f32)).to_le_bytes())
            }
        }
        bytes = &bytes[8 + n + blocks * 68..];
    }
    if out.len() != size {
        return Err(err.into());
    }
    Ok(out)
}
fn weights(input: &[u8], len: usize, size: usize) -> Res<Vec<u8>> {
    if input.len() == len {
        return unpack(input, size);
    }
    #[cfg(all(windows, target_env = "msvc"))]
    {
        #[link(name = "cabinet")]
        extern "system" {
            fn CreateDecompressor(algorithm: u32, allocator: usize, result: *mut usize) -> i32;
            fn Decompress(
                h: usize,
                src: *const u8,
                n: usize,
                dst: *mut u8,
                capacity: usize,
                written: *mut usize,
            ) -> i32;
            fn CloseDecompressor(h: usize) -> i32;
        }
        // One model at a time, once per recognition session. Preserve the
        // exact quantized bytes, using the inbox MSZIP decoder in memory.
        let (mut h, mut n) = (0, 0);
        let mut buf = vec![0u8; len];
        unsafe {
            if CreateDecompressor(2, 0, &mut h) == 0 {
                return Err("无法启动本地解压".into());
            }
            let ok = Decompress(
                h,
                input.as_ptr(),
                input.len(),
                buf.as_mut_ptr(),
                len,
                &mut n,
            );
            CloseDecompressor(h);
            if ok != 0 && n == len {
                return unpack(&buf, size);
            }
        }
    }
    Err("内置识别模型长度不符".into())
}
pub(crate) fn load() -> Res<Engine> {
    Engine::builder()
        .tier(Tier::Tiny)
        .threads(1)
        .detect_orientation(false)
        .advanced(|a| {
            a.det_max_side = 960;
            a.det_limit_side_len = 128;
            a.rec_shards = 1;
            a.retry_conf = 0.; // bounded spatially matched retries below
        })
        .build_with(ModelSource::Bytes {
            det: weights(DET, 2712312, 9880512)?,
            rec: weights(REC, 1254199, 4462639)?,
            cls: None,
            dict: Some(DICT.to_owned()),
        })
        .map_err(|e| format!("本地文字模型加载失败 · {e}"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
struct Rect {
    l: usize,
    t: usize,
    r: usize,
    b: usize,
}
impl Rect {
    fn project(self, points: [[f32; 2]; 4]) -> Option<Self> {
        let mut r = Self {
            l: self.r,
            t: self.b,
            ..Default::default()
        };
        for [x, y] in points {
            if !x.is_finite() || !y.is_finite() {
                return None;
            }
            let x = x.clamp(0., (self.r - self.l) as f32);
            let y = y.clamp(0., (self.b - self.t) as f32);
            r.l = r.l.min(self.l + x as usize);
            r.r = r.r.max(self.l + x.ceil() as usize);
            r.t = r.t.min(self.t + y as usize);
            r.b = r.b.max(self.t + y.ceil() as usize);
        }
        (r.area() > 0).then_some(r)
    }
    // Quantize outwards so even a one-pixel line on an ultrawide display
    // keeps its full extent. These are detector bounds, not character boxes.
    fn normalized(self, all: Rect) -> [u16; 4] {
        [
            (self.l * 10000 / all.r) as u16,
            (self.t * 10000 / all.b) as u16,
            (self.r * 10000).div_ceil(all.r) as u16,
            (self.b * 10000).div_ceil(all.b) as u16,
        ]
    }
    fn area(self) -> usize {
        self.r.saturating_sub(self.l) * self.b.saturating_sub(self.t)
    }
    fn union(self, x: Self) -> Self {
        if self.area() == 0 {
            return x;
        }
        Self {
            l: self.l.min(x.l),
            t: self.t.min(x.t),
            r: self.r.max(x.r),
            b: self.b.max(x.b),
        }
    }
    fn overlap(self, x: Self) -> usize {
        Self {
            l: self.l.max(x.l),
            t: self.t.max(x.t),
            r: self.r.min(x.r),
            b: self.b.min(x.b),
        }
        .area()
    }
    fn expand(self, dx: usize, dy: usize, bounds: Self) -> Self {
        Self {
            l: self.l.saturating_sub(dx).max(bounds.l),
            t: self.t.saturating_sub(dy).max(bounds.t),
            r: (self.r + dx).min(bounds.r),
            b: (self.b + dy).min(bounds.b),
        }
    }
    fn matches(self, x: Self) -> bool {
        let common = self.overlap(x);
        common > 0 && common * 2 >= self.area().max(x.area())
    }
}
#[derive(Clone, Debug)]
struct Line {
    rect: Rect,
    text: String,
    chars: Vec<[u16; 4]>,
    score: f32,
    signature: u64,
}

struct Frame<'a> {
    all: Rect,
    pixels: &'a [u8],
}
impl<'a> Frame<'a> {
    fn new((w, h): (i32, i32), pixels: &'a [u8]) -> Res<Self> {
        if !(8..=16384).contains(&w)
            || !(8..=16384).contains(&h)
            || w * h > 36_000_000
            || pixels.len() != (w * h * 4) as usize
        {
            return Err("OCR 画面尺寸无效".into());
        }
        Ok(Self {
            all: Rect {
                l: 0,
                t: 0,
                r: w as usize,
                b: h as usize,
            },
            pixels,
        })
    }
    fn rows(&self, rect: Rect) -> impl Iterator<Item = &[u8]> {
        let stride = self.all.r * 4;
        self.pixels[rect.t * stride..rect.b * stride]
            .chunks_exact(stride)
            .map(move |s| &s[rect.l * 4..rect.r * 4])
    }
    fn signature(&self, tile: Rect) -> u64 {
        let mut sig = 0x9e3779b97f4a7c15u64;
        for row in self.rows(tile) {
            // Two BGR pixels at once. Some desktops vary only the alpha byte.
            let mut pairs = row.chunks_exact(8);
            for p in &mut pairs {
                sig = (sig.rotate_left(17)
                    ^ (u64::from_le_bytes(p.try_into().unwrap()) & 0x00ffffff00ffffff))
                    .wrapping_mul(0x9e3779b185ebca87);
            }
            if let Ok(p) = pairs.remainder().try_into() {
                sig = sig.rotate_left(17) ^ u64::from(u32::from_le_bytes(p) & 0xffffff);
            }
        }
        sig
    }
    fn tiles(&self, old: &[u64]) -> (Vec<u64>, Rect) {
        let mut hashes = Vec::with_capacity(self.all.r.div_ceil(TILE) * self.all.b.div_ceil(TILE));
        let mut dirty = Rect::default();
        for y in (0..self.all.b).step_by(TILE) {
            for x in (0..self.all.r).step_by(TILE) {
                let tile = Rect {
                    l: x,
                    t: y,
                    r: (x + TILE).min(self.all.r),
                    b: (y + TILE).min(self.all.b),
                };
                let sig = self.signature(tile);
                if old.get(hashes.len()) != Some(&sig) {
                    dirty = dirty.union(tile)
                }
                hashes.push(sig);
            }
        }
        (hashes, dirty)
    }
    // A CTC boundary can cross the first glyph, especially at low DPI.
    // Snap only high-contrast, horizontal CJK rows where the source pixels
    // independently separate every scalar and agree with the model order.
    // There is no extra readback, recognition pass or saved pixel data.
    fn refine_gaps(&self, r: Rect, text: &str, chars: &mut [[u16; 4]]) {
        let (w, h) = (r.r - r.l, r.b - r.t);
        if chars.len() < 2
            || !(8..=100).contains(&h)
            || w > 4096
            || w < h
            || !text.chars().all(|c| {
                matches!(
                    c,
                    '一'
                        ..='鿿'
                            | '。'
                            | '、'
                            | '，'
                            | '！'
                            | '？'
                            | '：'
                            | '；'
                            | ','
                            | '.'
                            | '!'
                            | ':'
                            | ';'
                            | '?'
                )
            })
            || !chars
                .windows(2)
                .all(|p| p[0][2] == p[1][0] && p[0][1] == p[1][1] && p[0][3] == p[1][3])
        {
            return;
        }
        let mut columns = vec![(255u8, 0u8); w];
        for row in self.rows(r) {
            for ((lo, hi), px) in columns.iter_mut().zip(row.chunks_exact(4)) {
                let v = ((u16::from(px[0]) + 2 * u16::from(px[1]) + u16::from(px[2])) / 4) as u8;
                *lo = (*lo).min(v);
                *hi = (*hi).max(v);
            }
        }
        let contrast = columns.iter().map(|&(lo, hi)| hi - lo).max().unwrap_or(0);
        if contrast < 96 {
            return;
        }
        let mut spans: Vec<(usize, usize)> = Vec::with_capacity(chars.len());
        for (i, (lo, hi)) in columns.into_iter().enumerate() {
            if (hi - lo) < 64 {
                continue;
            }
            let x = r.l + i;
            if let Some(pair) = spans.last_mut().filter(|p| p.1 == x) {
                pair.1 += 1;
            } else if spans.len() < chars.len() {
                spans.push((x, x + 1));
            } else {
                return;
            }
        }
        if spans.len() != chars.len() {
            return;
        }
        let scale = |x: usize| ((x * 10000 + self.all.r / 2) / self.all.r) as u16;
        for (c, (&(left, right), b)) in text.chars().zip(spans.iter().zip(chars.iter())) {
            // Punctuation can sit at one side of a wide CTC cell.
            // Compare centers so its trailing space does not count as ink.
            let drift = (usize::from(scale(left)) + usize::from(scale(right)))
                .abs_diff(usize::from(b[0]) + usize::from(b[2]));
            if drift * self.all.r > h * 15_000
                || scale(left) >= scale(right)
                || (('一'..='鿿').contains(&c)
                    && ((right - left) * 3 < h || (right - left) * 2 > 3 * h))
            {
                return;
            }
        }
        for (i, b) in chars.iter_mut().enumerate() {
            b[0] = scale(if i == 0 {
                spans[0].0
            } else {
                (spans[i - 1].1 + spans[i].0) / 2
            });
            b[2] = scale(if i + 1 == spans.len() {
                spans[i].1
            } else {
                (spans[i].1 + spans[i + 1].0) / 2
            });
        }
    }
    fn read(&self, engine: &mut Session, roi: Rect) -> Res<Vec<Line>> {
        let mut data = Vec::with_capacity(roi.area() * 3);
        for row in self.rows(roi) {
            for p in row.chunks_exact(4) {
                data.extend_from_slice(&[p[2], p[1], p[0]])
            }
        }
        let result = engine.run((roi.r - roi.l) as u32, (roi.b - roi.t) as u32, data)?;
        Ok(result
            .into_iter()
            .filter_map(|line| {
                let r = roi.project(line.pts)?;
                let text = line.text;
                let mut chars = Vec::with_capacity(line.chars.len());
                for (c, span) in text.chars().zip(&line.chars) {
                    if !span.text.starts_with(c) || span.text.len() != c.len_utf8() {
                        break;
                    }
                    let Some(rect) = roi.project(span.pts) else {
                        break;
                    };
                    let mut bounds = rect.normalized(self.all);
                    // Shared CTC boundaries must quantize identically, not
                    // overlap by a pixel through separate floor and ceil.
                    let xs = span.pts.map(|[x, _]| {
                        let absolute = roi.l as f32 + x.clamp(0., (roi.r - roi.l) as f32);
                        (absolute * 10000. / self.all.r as f32).round() as u16
                    });
                    let (a, b) = (*xs.iter().min().unwrap(), *xs.iter().max().unwrap());
                    if a < b {
                        bounds[0] = a;
                        bounds[2] = b;
                    }
                    chars.push(bounds);
                }
                if chars.len() != line.chars.len() || chars.len() != text.chars().count() {
                    chars.clear();
                }
                self.refine_gaps(r, &text, &mut chars);
                Some(Line {
                    rect: r,
                    chars,
                    signature: self.signature(r),
                    // A record separator means a distinct detected region.
                    text: if text.contains(['\n', '\r']) {
                        text.replace(['\n', '\r'], " ")
                    } else {
                        text
                    },
                    score: line.confidence,
                })
            })
            .collect())
    }
}
#[derive(Default)]
struct Cache {
    all: Rect,
    hashes: Vec<u64>,
    lines: Vec<Line>,
    edits: u8,
}
impl Cache {
    fn plan(&self, dirty: Rect, bounds: Rect) -> (Rect, Rect) {
        if self.all != bounds || self.edits >= 12 || dirty.area() * 2 >= bounds.area() {
            return (bounds, bounds);
        }
        // Invalidate whole old lines crossing the changed tiles. Keep surrounding
        // text as inference context only, never splice two partial transcriptions.
        let core = dirty.expand(12, 4, bounds);
        let mut affected = core;
        for l in &self.lines {
            if core.overlap(l.rect) > 0 {
                affected = affected.union(l.rect)
            }
        }
        let roi = affected.expand(96, 24, bounds);
        if roi.area() * 5 >= bounds.area() * 3 {
            (bounds, bounds)
        } else {
            (core, roi)
        }
    }
    fn merge(&mut self, core: Rect, mut found: Vec<Line>, unchanged: impl Fn(&Line) -> bool) {
        // Overlapping the tile margin does not prove a neighbouring line changed.
        // Keep that line on an exact pixel match when the second detector misses it.
        found.retain(|l| l.rect.overlap(core) > 0);
        self.lines.retain(|old| {
            (old.rect.overlap(core) == 0 || unchanged(old))
                && !found.iter().any(|l| l.rect.matches(old.rect))
        });
        self.lines.extend(found);
        self.lines.sort_by_key(|l| (l.rect.t, l.rect.l));
    }
    fn contents(&self) -> (String, Vec<[u16; 4]>) {
        let mut text = String::with_capacity(self.lines.iter().map(|l| l.text.len() + 1).sum());
        let mut boxes = Vec::with_capacity(self.lines.len());
        for line in &self.lines {
            if !boxes.is_empty() {
                text.push('\n');
            }
            text.push_str(&line.text);
            boxes.push(line.rect.normalized(self.all));
        }
        (text, boxes)
    }
}
#[derive(Default)]
pub struct Scanner {
    engine: Option<Session>,
    screens: [Cache; 2],
}
#[derive(Debug)]
pub struct Output {
    pub text: String,
    /// One original-screen box per detected line in text order, in 1/10000.
    pub boxes: Vec<[u16; 4]>,
    /// Model-aligned character bounds per line. Empty means only a line
    /// box is available. No equal-width interpolation is performed here.
    pub chars: Vec<Vec<[u16; 4]>>,
    pub kind: &'static str,
    pub retried: usize,
    pub improved: usize,
    pub ms: u128,
}
fn improve(line: &mut Line, options: Vec<Line>) -> bool {
    // A different, clearer neighbouring line must never replace this one.
    if let Some(best) = options
        .into_iter()
        .filter(|p| {
            p.rect.matches(line.rect)
                && p.score > line.score + 0.025
                && p.text.chars().count() * 2 >= line.text.chars().count()
        })
        .max_by(|a, b| a.score.total_cmp(&b.score))
    {
        line.score = best.score;
        line.text = best.text;
        line.chars = best.chars;
        line.rect = best.rect;
        line.signature = best.signature;
        return true;
    }
    false
}
impl Scanner {
    pub fn idle(&mut self) {
        self.engine = None
    }
    pub fn scan(
        &mut self,
        lane: usize,
        size: (i32, i32),
        pixels: &[u8],
        manual: bool,
    ) -> Res<Output> {
        let start = Instant::now();
        let frame = Frame::new(size, pixels)?;
        let mut scratch = Cache::default();
        let cache = if manual {
            &mut scratch
        } else {
            self.screens.get_mut(lane).ok_or("屏幕编号无效")?
        };
        let (hashes, dirty) = if manual {
            (Vec::new(), frame.all)
        } else {
            frame.tiles(&cache.hashes)
        };
        let mut result = Output {
            text: String::new(),
            boxes: Vec::new(),
            chars: Vec::new(),
            kind: "复用",
            retried: 0,
            improved: 0,
            ms: 0,
        };
        if dirty.area() != 0 || cache.all != frame.all {
            let (core, roi) = cache.plan(dirty, frame.all);
            if self.engine.is_none() {
                self.engine = Some(Session::open()?)
            }
            let engine = self.engine.as_mut().unwrap();
            let mut found = frame.read(engine, roi)?;
            let mut weak = found
                .iter_mut()
                .filter(|l| l.rect.overlap(core) > 0 && l.score < WEAK)
                .collect::<Vec<_>>();
            weak.sort_by(|a, b| a.score.total_cmp(&b.score));
            for line in weak.into_iter().take(if manual { 3 } else { 1 }) {
                let crop = line.rect.expand(14, 10, frame.all);
                if crop.area() > 180_000 || crop == roi {
                    continue;
                }
                result.retried += 1;
                if let Ok(options) = frame.read(engine, crop) {
                    result.improved += usize::from(improve(line, options));
                }
            }
            if roi == frame.all {
                cache.lines = found;
                cache.edits = 0;
                result.kind = "全屏";
            } else {
                cache.merge(core, found, |l| frame.signature(l.rect) == l.signature);
                cache.edits += 1;
                result.kind = "增量";
            }
            cache.hashes = hashes;
            cache.all = frame.all;
        }
        (result.text, result.boxes) = cache.contents();
        result.chars = cache.lines.iter().map(|l| l.chars.clone()).collect();
        result.ms = start.elapsed().as_millis();
        Ok(result)
    }
}

// Explicit health check for the distributed binary. It never enters the
// resident UI, opens the archive, or takes a screenshot.
pub fn verify(gray: &[u8], expected: &str) -> Res<()> {
    if gray.len() != 512 * 384 || expected.is_empty() {
        return Err("无效的离线检查输入".into());
    }
    let mut px = Vec::with_capacity(gray.len() * 4);
    for &v in gray {
        px.extend_from_slice(&[v, v, v, 255])
    }
    let mut s = Scanner::default();
    let a = s.scan(0, (512, 384), &px, false)?;
    if !a.text.contains(expected) {
        return Err("未命中检查文字".into());
    }
    let b = s.scan(0, (512, 384), &px, false)?;
    if b.kind != "复用" || b.text != a.text || b.boxes != a.boxes || b.chars != a.chars {
        return Err("复用校验失败".into());
    }
    for row in px.chunks_exact_mut(512 * 4).skip(80).take(48) {
        row[100 * 4..].fill(255)
    }
    s.idle(); // rehydrate the engine without losing lightweight screen state
    let c = s.scan(0, (512, 384), &px, false)?;
    #[cfg(test)]
    for (index, text) in a.text.lines().enumerate() {
        // Undamaged lines outside the changed band retain their original
        // character positions, including after reloading the model.
        if a.boxes[index][1] < 5000 {
            continue;
        }
        let next = c
            .text
            .lines()
            .position(|s| s == text)
            .ok_or("增量识别行丢失")?;
        assert_eq!(a.chars[index], c.chars[next]);
        assert_eq!(a.chars[index].len(), text.chars().count());
    }
    if !a
        .text
        .lines()
        .filter(|l| !l.contains(expected))
        .all(|l| c.text.lines().any(|v| v == l))
    {
        return Err("相邻行丢失".into());
    }
    if c.kind != "增量" || c.text.contains(expected) || c.text.is_empty() {
        return Err("增量校验失败".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn align_only_when_pixels_confirm_character_boundaries() {
        let mut pixels = vec![255; 32 * 16 * 4];
        let mut boxes = [[0, 0, 5400, 10000], [5400, 0, 10000, 10000]];
        let original = boxes;
        let align = |pixels: &[u8], s: &str, boxes: &mut [[u16; 4]]| {
            let f = Frame::new((32, 16), pixels).unwrap();
            f.refine_gaps(f.all, s, boxes);
        };
        align(&pixels, "中文", &mut boxes);
        assert_eq!(boxes, original);
        for row in pixels.chunks_exact_mut(32 * 4).take(12).skip(3) {
            row[4..4 * 12].fill(0);
            row[4 * 16..4 * 29].fill(0);
        }
        align(&pixels, "Aa", &mut boxes);
        assert_eq!(boxes, original);
        align(&pixels, "中文", &mut boxes);
        assert_eq!(boxes[0][2], 4375);
        assert_eq!(boxes[0][2], boxes[1][0]);
        let mut tight = original;
        for row in pixels.chunks_exact_mut(32 * 4).take(12).skip(3) {
            row[4 * 12..4 * 16].fill(0);
        }
        align(&pixels, "中文", &mut tight);
        assert_eq!(tight, original);
    }
    #[test]
    fn hash_covers_last_pixel_and_ignores_alpha() {
        let mut data = vec![0; 49 * 49 * 4];
        let a = Frame::new((49, 49), &data).unwrap().tiles(&[]).0;
        *data.last_mut().unwrap() = 255;
        assert_eq!(Frame::new((49, 49), &data).unwrap().tiles(&a).1.area(), 0);
        data[49 * 49 * 4 - 2] = 1;
        assert_eq!(Frame::new((49, 49), &data).unwrap().tiles(&a).1.area(), 1);
        assert!(Frame::new((49, 50), &data).is_err());
        assert!(unpack(&[255; 8], 64).is_err());
    }
    fn line(x: usize, s: &str, score: f32) -> Line {
        Line {
            signature: 0,
            chars: Vec::new(),
            rect: Rect {
                l: x,
                t: 20,
                r: x + 100,
                b: 40,
            },
            score,
            text: s.into(),
        }
    }
    #[test]
    fn retry_cannot_substitute_neighbor_or_regress() {
        let mut l = line(10, "old", 0.66);
        assert!(!improve(
            &mut l,
            vec![
                line(120, "neighbor", 1.),
                line(11, "bad", 0.62),
                line(10, "x", 0.99)
            ]
        ));
        assert!(improve(
            &mut l,
            vec![line(10, "new", 0.91), line(150, "neighbor", 0.99)]
        ));
        assert_eq!(l.text, "new");
    }
    #[test]
    fn old_line_invalidation_and_context_dedup() {
        let mut c = Cache {
            all: Rect {
                r: 400,
                b: 200,
                ..Default::default()
            },
            lines: vec![line(0, "left", 1.), line(200, "right", 1.)],
            ..Default::default()
        };
        c.merge(
            Rect {
                l: 0,
                r: 10,
                t: 18,
                b: 42,
            },
            vec![line(0, "added", 1.), line(201, "noise", 0.61)],
            |_| false,
        );
        assert_eq!(
            c.contents(),
            (
                "added\nright".into(),
                vec![[0, 1000, 2500, 2000], [5000, 1000, 7500, 2000]]
            )
        );
        c.merge(
            Rect {
                l: 60,
                r: 100,
                t: 19,
                b: 41,
            },
            vec![],
            |_| false,
        );
        assert_eq!(
            c.contents(),
            ("right".into(), vec![[5000, 1000, 7500, 2000]])
        );
    }
    #[test]
    fn margin_cannot_delete_an_unchanged_neighbor() {
        let mut c = Cache {
            all: Rect {
                r: 400,
                b: 200,
                ..Default::default()
            },
            lines: vec![line(0, "title", 1.), line(120, "erased", 1.)],
            ..Default::default()
        };
        c.merge(
            Rect {
                l: 90,
                t: 20,
                r: 220,
                b: 40,
            },
            vec![],
            |l| l.text == "title",
        );
        assert_eq!(c.contents(), ("title".into(), vec![[0, 1000, 2500, 2000]]));
    }
    #[test]
    fn full_geometry_resets_even_if_hash_count_matches() {
        let a = Rect {
            l: 0,
            t: 0,
            r: 1920,
            b: 1080,
        };
        let c = Cache {
            all: a,
            ..Default::default()
        };
        let b = Rect { r: 1919, ..a };
        assert_eq!(c.plan(Rect::default(), b), (b, b));
    }
    #[test]
    #[ignore = "runs actual embedded model in optimized build"]
    fn actual_model() {
        verify(include_bytes!("../qa/samples/desk.gray"), "验收报告").unwrap()
    }
    #[test]
    #[ignore = "local corpus, paths passed explicitly"]
    fn corpus() {
        let mut s = Scanner::default();
        let root = std::path::PathBuf::from(std::env::var_os("LIFEOS_OCR_CORPUS").unwrap());
        let terms: Vec<Vec<String>> =
            serde_json::from_slice(&std::fs::read(root.join("truth.json")).unwrap()).unwrap();
        let mut count = 0;
        for name in [
            "12-dark", "12-light", "14-dark", "14-light", "16-dark", "16-light", "full", "roi",
        ] {
            let raw = std::fs::read(if matches!(name, "roi" | "full") {
                root.join(format!("gap/{name}.rgb"))
            } else {
                root.join(format!("tests/{name}-4.rgb"))
            })
            .unwrap();
            let u = |i| i32::from_le_bytes(raw[i..i + 4].try_into().unwrap());
            let mut px = Vec::with_capacity((raw.len() - 8) / 3 * 4);
            for p in raw[8..].chunks_exact(3) {
                px.extend_from_slice(&[p[2], p[1], p[0], 255])
            }
            let v = s.scan(0, (u(0), u(4)), &px, false).unwrap();
            let normalize = |x: &str| x.to_lowercase().split_whitespace().collect::<String>();
            let text = normalize(&v.text);
            let hits = terms
                .iter()
                .flatten()
                .filter(|x| text.contains(&normalize(x)))
                .count();
            println!(
                "{name} {} {}ms retry {}/{} hits {hits} {}",
                v.kind,
                v.ms,
                v.improved,
                v.retried,
                if name == "full" || name == "roi" {
                    v.text.replace('\n', "|")
                } else {
                    String::new()
                }
            );
            count += hits;
            if name == "12-dark" {
                println!(
                    "warm RSS {}",
                    std::fs::read_to_string("/proc/self/status")
                        .unwrap()
                        .lines()
                        .find(|x| x.starts_with("VmRSS"))
                        .unwrap()
                );
                let v = s.scan(0, (u(0), u(4)), &px, false).unwrap();
                println!("same frame {} {} ms", v.kind, v.ms);
                for row in px.chunks_exact_mut(1920 * 4).skip(90).take(30) {
                    row[116 * 4..490 * 4].fill(28)
                }
                let v = s.scan(0, (u(0), u(4)), &px, false).unwrap();
                println!("partial {} {} ms", v.kind, v.ms);
                assert!(!v.text.contains("验收报告") && v.text.contains("卫通链路"));
            }
        }
        println!("hits {count}");
        s.idle();
        println!(
            "idle RSS {}",
            std::fs::read_to_string("/proc/self/status")
                .unwrap()
                .lines()
                .find(|x| x.starts_with("VmRSS"))
                .unwrap()
        );
    }
}
