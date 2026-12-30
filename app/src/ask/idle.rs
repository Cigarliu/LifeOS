//! One monotonic inactivity timer per request, shared by the runtime and tools.
use super::{Duration, Instant, Mutex};

pub(super) const TIMED_OUT: &str = "长时间未收到模型或工具的新进展，本次请求已超时。请重试。";

pub(super) struct Idle {
    limit: Duration,
    // None only while the serialized visual tool waits for a local decision.
    last: Mutex<Option<Instant>>,
    #[cfg(test)]
    skipped_secs: super::AtomicU64,
}

impl Default for Idle {
    fn default() -> Self {
        Self::new(Duration::from_secs(5 * 60))
    }
}

impl Idle {
    pub(super) fn new(limit: Duration) -> Self {
        Self {
            limit,
            last: Mutex::new(Some(Instant::now())),
            #[cfg(test)]
            skipped_secs: Default::default(),
        }
    }

    #[cfg(test)]
    pub(super) fn advance(&self, secs: u64) {
        self.skipped_secs.fetch_add(secs, super::Ordering::Relaxed);
    }

    fn now(&self) -> Instant {
        let now = Instant::now();
        #[cfg(test)]
        let now = now + Duration::from_secs(self.skipped_secs.load(super::Ordering::Relaxed));
        now
    }

    fn last(&self) -> std::sync::MutexGuard<'_, Option<Instant>> {
        self.last.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(super) fn expired(&self) -> bool {
        self.last()
            .is_some_and(|last| self.now().duration_since(last) >= self.limit)
    }

    pub(super) fn progress(&self) {
        let mut last = self.last();
        let now = self.now();
        // A late event must not revive a timed-out request or end a pending decision.
        if last.is_some_and(|at| now.duration_since(at) < self.limit) {
            *last = Some(now);
        }
    }

    pub(super) fn wait_for_user(&self) -> Result<Waiting<'_>, &'static str> {
        let mut last = self.last();
        if last.is_none_or(|at| self.now().duration_since(at) >= self.limit) {
            return Err(TIMED_OUT);
        }
        *last = None;
        Ok(Waiting(self))
    }
}

// No lock crosses an await. Resume even if the executor drops the tool future.
pub(super) struct Waiting<'a>(&'a Idle);
impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        *self.0.last() = Some(self.0.now());
    }
}
