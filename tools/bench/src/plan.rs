pub const N: usize = 72;
pub const CASES: [(usize, usize, usize); 3] = [(1280, 720, 1), (3840, 2160, 1), (1920, 1080, 2)];
// Synthetic 2 s ticks. A repaint may be pixel-identical, while a missing
// present means the exact previous scene is reused.
pub fn scene(t: usize, screen: usize) -> (usize, usize, bool) {
    let j = t % 12;
    let phase = if screen == 1 {
        if t < 36 {
            0
        } else {
            [1, 3, 2][t / 12 - 3]
        }
    } else {
        t / 12
    };
    let step = match phase {
        0 => 0,
        1 | 3 => [0, 1, 1, 2, 3, 3, 4, 4, 5, 6, 6, 7][j],
        _ => j,
    };
    let present = match phase {
        0 => t == 0 || j == 4 || j == 9,
        1 | 3 => j != 2 && j != 7,
        _ => true,
    };
    (phase, step, present)
}
pub fn idr(buf: &[u8], hevc: bool) -> bool {
    buf.windows(4).any(|p| {
        p[..3] == [0, 0, 1]
            && if hevc {
                matches!((p[3] >> 1) & 63, 19 | 20)
            } else {
                p[3] & 31 == 5
            }
    })
}
pub fn percentile(xs: &[f64], pct: usize) -> Option<f64> {
    let mut v = xs.to_vec();
    v.sort_by(f64::total_cmp);
    v.get((v.len() * pct).div_ceil(100).saturating_sub(1))
        .copied()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn damage_never_skips_an_edit() {
        for s in 0..2 {
            let mut last = None;
            let mut dup = 0;
            for t in 0..N {
                let (p, j, d) = scene(t, s);
                if !d {
                    assert_eq!(last, Some((p, j)))
                }
                if d && last == Some((p, j)) {
                    dup += 1
                }
                last = Some((p, j));
            }
            assert!(dup > 0)
        }
    }
    #[test]
    fn scan_headers() {
        assert!(idr(&[0, 0, 0, 1, 0x67, 0, 0, 1, 0x65], false));
        assert!(idr(&[0, 0, 1, 40, 1], true));
        assert!(!idr(&[0, 0, 0, 1, 2, 1], true));
        assert!(!idr(&[], false))
    }
    #[test]
    fn nearest_rank() {
        assert_eq!(percentile(&[], 95), None);
        assert_eq!(percentile(&[2., 7., 1., 3.], 95), Some(7.));
    }
}
