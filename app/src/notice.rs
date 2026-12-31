//! Small value types shared by the serial recorder and the tray. No payload
//! contains application names, policy text, OCR, images, or archive locations.
use std::time::Duration;

pub(crate) const QUIET: i64 = 81;
pub(crate) const HIT_ALERTS: i64 = 82;
pub(crate) const MINUTES: [i64; 4] = [5, 15, 30, 60];

/// Option 1 remains a single atomic write. Older versions treat any nonzero
/// value as paused. 1 is indefinite (also used by restored archives).
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) struct Pause(pub i64);
impl Pause {
    pub fn timed(now: i64, minutes: i64) -> Option<Self> {
        if !MINUTES.contains(&minutes) {
            return None;
        }
        Some(Self(now.checked_add(minutes * 60_000)?))
    }
    pub fn deadline(self) -> Option<i64> {
        (self.0 >= 1_600_000_000_000).then_some(self.0)
    }
    pub fn wait(self, now: i64, delay: Duration) -> Duration {
        self.deadline().map_or(delay, |end| {
            delay.min(Duration::from_millis(end.saturating_sub(now).max(0) as u64))
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Fault {
    Capture,
    Storage,
    Ocr,
    History,
    Watch,
    Pause,
}

pub(crate) const DISK_WARNING: u64 = 1 << 30;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Alert {
    Health(Fault),
    Hit(u64),
}
impl Alert {
    pub fn text(self) -> &'static str {
        match self {
            Self::Health(Fault::Capture) => "采集异常。点击查看本机诊断。",
            Self::Health(Fault::Storage) => "历史库所在磁盘可用空间不足 1 GiB。点击查看本机诊断。",
            Self::Health(Fault::Ocr) => "本地文字识别出现异常。点击查看本机诊断。",
            Self::Health(Fault::History) => "历史库维护或索引出现异常。点击查看本机诊断。",
            Self::Health(Fault::Watch) => "后台关注检查出现异常。点击查看本机诊断。",
            Self::Health(Fault::Pause) => "记录状态未能保存。已暂停，请检查本机诊断。",
            Self::Hit(_) => "有新的关注命中。点击核对原画面。",
        }
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) struct Status {
    pub pause: Pause,
    pub unread: usize,
    pub quiet: bool,
    pub alerts: bool,
}
#[derive(Default)]
pub(crate) struct Inbox {
    pub status: Status,
    pub opening: Option<Alert>,
    pub balloon: Option<Alert>,
    pub until: u64,
    last_hit: u64,
    next_hit: u64,
    next_health: u64,
}
impl Inbox {
    pub fn offer(&mut self, alert: Alert, now: u64, permitted: bool) -> bool {
        let next = match alert {
            Alert::Hit(id) => {
                if id <= self.last_hit {
                    return false;
                }
                self.last_hit = id;
                if !self.status.alerts || self.status.unread == 0 || self.status.pause.0 != 0 {
                    return false;
                }
                &mut self.next_hit
            }
            Alert::Health(_) => &mut self.next_health,
        };
        if !permitted || self.status.quiet || now < *next {
            return false;
        }
        // Do not replace an actionable balloon with a different target.
        if self.balloon.is_some() && now < self.until {
            return false;
        }
        *next = now.saturating_add(match alert {
            Alert::Hit(_) => 60_000,
            Alert::Health(_) => 300_000,
        });
        self.until = now.saturating_add(60_000);
        self.balloon = Some(alert);
        true
    }
    pub fn click(&mut self, now: u64) -> Option<Alert> {
        self.balloon.take().filter(|a| {
            now < self.until
                && !self.status.quiet
                && (!matches!(a, Alert::Hit(_)) || self.status.alerts)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pause_is_atomic_and_legacy_pauses_never_expire() {
        let now = 1_800_000_000_000;
        let hour = Duration::from_secs(3600);
        for minutes in MINUTES {
            let saved = Pause::timed(now, minutes).unwrap();
            assert_eq!(saved.wait(now, hour).as_secs(), minutes as u64 * 60);
            assert_eq!(saved.wait(saved.0 - 1, hour), Duration::from_millis(1));
            assert_eq!(saved.wait(saved.0, hour), Duration::ZERO);
            assert_eq!(saved.wait(now - 1, Duration::from_secs(2)).as_secs(), 2);
        }
        for bad in [0, 1, 2, 6, -1, i64::MAX] {
            assert!(Pause::timed(now, bad).is_none());
        }
        for legacy in [0, 1, -1, 99] {
            assert_eq!(Pause(legacy).wait(now, hour), hour);
        }
        assert!(Pause::timed(i64::MAX, 60).is_none());
    }
    #[test]
    fn quiet_privacy_dedup_and_delayed_clicks_do_not_redirect() {
        let mut i = Inbox::default();
        i.status.unread = 5;
        assert!(!i.offer(Alert::Hit(1), 1, true));
        i.status.alerts = true;
        assert!(!i.offer(Alert::Hit(2), 2, false));
        assert!(!i.offer(Alert::Hit(2), 3, true));
        i.status.quiet = true;
        assert!(!i.offer(Alert::Health(Fault::Capture), 4, true));
        assert!(!i.offer(Alert::Hit(3), 4, true));
        i.status.quiet = false;
        assert!(i.offer(Alert::Hit(4), 5, true));
        assert!(!i.offer(Alert::Hit(5), 6, true));
        assert_eq!(i.click(8), Some(Alert::Hit(4)));
        assert_eq!(i.click(9), None);
        assert!(!i.offer(Alert::Hit(6), 10, true));
        assert!(i.offer(Alert::Health(Fault::Capture), 11, true));
        assert_eq!(i.click(60_011), None);
        assert!(!i.offer(Alert::Health(Fault::Capture), 240_011, true));
        assert!(i.offer(Alert::Health(Fault::Capture), 300_011, true));
        i.status.quiet = true;
        assert_eq!(i.click(300_012), None);
        assert_eq!(Alert::Hit(u64::MAX).text(), Alert::Hit(1).text());
    }
}
