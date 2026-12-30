//! Authoritative recording eligibility, independent of OS events and storage.
#[derive(Default, Clone, Copy)]
pub struct Lifecycle {
    pub started: bool,
    pub paused: bool,
    pub locked: bool,
    pub shown: bool,
}
impl Lifecycle {
    pub fn ready(self) -> bool {
        self.started && !self.paused && !self.locked && !self.shown
    }
    pub fn active(self, configured: bool, awaiting_choice: bool) -> bool {
        self.ready() && configured && !awaiting_choice
    }
    pub fn wait_reason(self) -> i64 {
        if self.locked {
            3
        } else if self.paused {
            2
        } else if self.shown {
            1
        } else {
            7
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_started_unblocked_confirmed_session_records() {
        for bits in 0..64 {
            let state = Lifecycle {
                started: bits & 1 != 0,
                paused: bits & 2 != 0,
                locked: bits & 4 != 0,
                shown: bits & 8 != 0,
            };
            assert_eq!(state.active(bits & 16 != 0, bits & 32 != 0), bits == 17);
            if state.locked {
                assert_eq!(state.wait_reason(), 3)
            } else if state.paused {
                assert_eq!(state.wait_reason(), 2)
            }
        }
    }
}
