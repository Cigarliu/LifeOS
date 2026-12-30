//! Memory and recovery limits for ordered playback and thumbnail requests.
pub type Size = (i32, i32);
pub struct Clip {
    pub key: i64,
    pub t: i64,
    pub size: Size,
    pub hevc: bool,
}

// An ordinal is one-based inside a single IDR group. Zero means a completed
// conventional seek, with no reference pictures retained in the decoder.
#[derive(Clone, Copy)]
pub struct Position {
    pub key: i64,
    pub at: i64,
    pub size: Size,
    pub hevc: bool,
    pub ordinal: u32,
    pub staged: bool,
}
impl Position {
    // A forward IDR starts a new ordered stream, never a cross-GOP reference.
    pub fn ordered_from(&self, c: &Clip, fast: bool) -> Option<u32> {
        if self.size != c.size
            || self.hevc != c.hevc
            || c.t <= self.at
            || c.t.saturating_sub(self.at) > 8_000
        {
            return None;
        }
        if self.key == c.key {
            return Some(self.ordinal);
        }
        (fast
            && self.at < c.key
            && c.key <= c.t
            && i64::from(c.size.0) * i64::from(c.size.1) <= 1920 * 1200)
            .then_some(0)
    }
}

// An invalid output poisons this decoder and its GOP, never every future
// picture of that size. After repeated failures skip 1, 3, then at most 7
// *additional* groups between probes. A new format starts without a penalty.
#[derive(Default)]
pub struct RetryWindow {
    failed: Option<(Size, bool, i64)>,
    level: u8,
    skip: u8,
}
impl RetryWindow {
    pub fn suppress(&mut self, c: &Clip) -> bool {
        let Some((size, hevc, key)) = &mut self.failed else {
            return false;
        };
        if (*size, *hevc) != (c.size, c.hevc) {
            *self = Self::default();
            return false;
        }
        if *key == c.key {
            return true;
        }
        if self.skip == 0 {
            return false;
        }
        *key = c.key;
        self.skip -= 1;
        true
    }
    pub fn fail(&mut self, c: &Clip) {
        self.failed = Some((c.size, c.hevc, c.key));
        self.skip = (1 << self.level) - 1;
        self.level = (self.level + 1).min(3);
    }
}

// A full 4096 x 2304 dual-screen pair fits in the bounded GPU cache.
// Keep thumbnails small even when the underlying packets are 4K.
pub fn output_size((w, h): Size, thumb: bool) -> Result<Size, String> {
    if !(2..=8192).contains(&w) || !(2..=8192).contains(&h) || (w | h) & 1 != 0 {
        return Err("画面尺寸无效".into());
    }
    let max_edge = if thumb { 384 } else { 4096 };
    let max_area = if thumb { 384 * 384 } else { 4096 * 2304 };
    let scale = (max_edge as f64 / w.max(h) as f64)
        .min((max_area as f64 / f64::from(w * h)).sqrt())
        .min(1.);
    let dim = |x| ((f64::from(x) * scale) as i32 & !1).max(2);
    Ok((dim(w), dim(h)))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retry_only_after_a_new_group_and_at_bounded_intervals() {
        let mut r = RetryWindow::default();
        let mut c = Clip {
            key: 1,
            t: 1,
            size: (1920, 1080),
            hevc: false,
        };
        for delay in [0, 1, 3, 7, 7, 7] {
            assert!(!r.suppress(&c));
            r.fail(&c);
            for _ in 0..=delay {
                assert!(r.suppress(&c));
                c.t += 2000;
                assert!(r.suppress(&c));
                c.key = c.t;
            }
        }
        r.fail(&c);
        c.hevc = true;
        assert!(!r.suppress(&c));
        c.hevc = false;
        assert!(!r.suppress(&c));
    }

    #[test]
    fn fast_idr_requires_recent_direct_position_and_compatible_format() {
        for hevc in [false, true] {
            let mut prev = Position {
                key: 1,
                at: 4001,
                size: (1920, 1080),
                hevc,
                ordinal: 3,
                staged: false,
            };
            let mut c = Clip {
                key: 1,
                t: 6001,
                size: prev.size,
                hevc,
            };
            assert_eq!(prev.ordered_from(&c, false), Some(3));
            c.key = 6001;
            assert_eq!(prev.ordered_from(&c, false), None);
            assert_eq!(prev.ordered_from(&c, true), Some(0));
            c.t = 12001;
            assert_eq!(prev.ordered_from(&c, true), Some(0));
            c.t += 1;
            assert_eq!(prev.ordered_from(&c, true), None);
            c.t = 1;
            assert_eq!(prev.ordered_from(&c, true), None);
            c.t = 6001;
            c.hevc = !hevc;
            assert_eq!(prev.ordered_from(&c, true), None);
            c.hevc = hevc;
            c.size = (3840, 2160);
            assert_eq!(prev.ordered_from(&c, true), None);
            prev.size = c.size;
            assert_eq!(prev.ordered_from(&c, true), None);
        }
    }
}
