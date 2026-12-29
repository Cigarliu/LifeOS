//! Per-output online HEVC policy. No future frames or raw pixel buffers.
//! Damage describes the compositor's invalidated area, not pixel differences.
//! Only repeated large updates can reduce quality; a small, stale, or
//! unmeasured update immediately requests the default at an IDR.
pub const NORMAL: u32 = 82;
pub const MOTION: u32 = 70;
pub const LARGE: u32 = 240; // per mille of the desktop

pub struct Adaptive {
    pub enabled: bool,
    pub blocked: bool,
    pub quality: u32,
    pub switches: u64,
    pub at_motion: u64,
    run: u8,
}
impl Adaptive {
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            blocked: false,
            quality: NORMAL,
            switches: 0,
            at_motion: 0,
            run: 0,
        }
    }

    // Eight consecutive large invalidations at the 2 s cadence prevent
    // occasional window switches and single full refreshes from downshifting.
    // An IDR boundary also has to be due and the encoder backlog empty.
    pub fn observe(&mut self, damage: Option<u32>, boundary: bool, idle: bool) -> Option<u32> {
        if !self.enabled || self.blocked {
            return None;
        }
        if matches!(damage, Some(LARGE..=1000)) {
            self.run = self.run.saturating_add(1);
        } else {
            self.run = 0;
        }
        if self.quality == NORMAL && self.run >= 8 && boundary && idle {
            Some(MOTION)
        } else if self.quality == MOTION && self.run < 8 {
            Some(NORMAL)
        } else {
            None
        }
    }
    pub fn changed(&mut self, q: u32) {
        if self.quality != q {
            self.quality = q;
            self.switches += 1;
        }
    }
    pub fn reset(&mut self, blocked: bool) {
        self.changed(NORMAL);
        self.run = 0;
        self.blocked |= blocked;
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_at_boundaries_no_future_frames_or_backlog() {
        let mut p = Adaptive::new(true);
        for _ in 0..7 {
            assert_eq!(p.observe(Some(240), true, true), None);
        }
        assert_eq!(p.observe(Some(1000), false, true), None);
        assert_eq!(p.observe(Some(750), true, false), None);
        assert_eq!(p.observe(Some(300), true, true), Some(70));
        p.changed(70);
        for _ in 0..80 {
            assert_eq!(p.observe(Some(1000), true, true), None);
        }
        assert_eq!(p.observe(Some(239), false, false), Some(82));
        p.changed(82);
        assert_eq!(p.switches, 2);
    }
    #[test]
    fn sparse_or_unknown_damage_never_triggers_motion() {
        for sparse in [None, Some(1001), Some(0), Some(239)] {
            let mut p = Adaptive::new(true);
            for _ in 0..60 {
                for _ in 0..7 {
                    assert_eq!(p.observe(Some(1000), true, true), None);
                }
                assert_eq!(p.observe(sparse, true, true), None);
            }
            p.changed(70);
            assert_eq!(p.observe(sparse, true, true), Some(82));
        }
    }
    #[test]
    fn stale_then_large_resets_on_next_submitted_picture() {
        let mut p = Adaptive::new(true);
        for _ in 0..8 {
            p.observe(Some(300), true, true);
        }
        p.changed(70);
        p.observe(None, false, false);
        assert_eq!(p.observe(Some(850), false, true), Some(82));
    }
    #[test]
    fn no_cross_monitor_or_h264_switches() {
        let mut p = [
            Adaptive::new(false),
            Adaptive::new(true),
            Adaptive::new(true),
        ];
        p[1].reset(true);
        for _ in 0..300 {
            assert_eq!(p[0].observe(Some(900), true, true), None);
            assert_eq!(p[1].observe(Some(900), true, true), None);
            assert_eq!(p[2].observe(Some(1), true, true), None);
        }
    }
}
