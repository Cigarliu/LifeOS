//! Platform-independent time navigator. The film strip indexes saved moments,
//! never implies continuous video across a recording gap.
pub fn canonical(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect()
}
pub fn matching(query: &str, haystack: &str) -> bool {
    query
        .split_whitespace()
        .all(|q| haystack.contains(&canonical(q)))
}
pub fn seek(n: usize, x: f32) -> usize {
    (x.clamp(0., 1.) * n.saturating_sub(1) as f32).round() as usize
}
pub fn step(n: usize, pos: usize, delta: isize) -> usize {
    pos.saturating_add_signed(delta).min(n.saturating_sub(1))
}
pub fn span(n: usize, pos: usize, width: usize) -> std::ops::Range<usize> {
    let left = pos.saturating_sub(width / 2).min(n.saturating_sub(width));
    left..(left + width).min(n)
}
pub fn smooth(from: f32, to: f32, dt: f32) -> f32 {
    if (to - from).abs() < 0.006 {
        to
    } else {
        to + (from - to) * (-dt.min(0.1) * 30.0).exp()
    }
}
pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn terms() {
        let h = canonical("ZhiHeng.exe\n知 衡 · --max-model-len 1024");
        assert!(matching("知衡 MAX-model 1024", &h));
        assert!(!matching("知衡 512", &h));
        assert!(matching("  ", &h));
    }
    #[test]
    fn bounds() {
        for n in 0..300 {
            for p in 0..=n {
                let r = span(n, p, 9);
                assert!(r.end <= n && r.len() <= 9);
                assert_eq!(step(n, p, -999), 0);
                assert_eq!(step(n, p, 999), n.saturating_sub(1));
            }
        }
        assert_eq!(seek(700, -1.), 0);
        assert_eq!(seek(0, 1.), 0);
        assert_eq!(seek(10, 0.5), 5);
        assert_eq!(seek(10, 2.), 9);
    }
    #[test]
    fn motion() {
        let mut x = 0.;
        for _ in 0..60 {
            let y = smooth(x, 8., 1. / 120.);
            assert!(y >= x && y <= 8.);
            x = y;
        }
        assert_eq!(x, 8.);
    }
}
