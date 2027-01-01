//! Volatile, explicitly enabled enrichment of *already authorized* intervals.
//! No desktop polling, persistence, timer, text capture, or decoding here.
use crate::{health, platform::Signals};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
};
const AGE: i64 = 30 * 60 * 1000;
const TICKS: usize = 900;
const EVENTS: usize = 512;
const RETURN: usize = 16;

// An explicit, local command at the start of the active question. Do not
// trigger on conversational text, memory, older questions or provider output.
pub(crate) fn operation_request(text: &str) -> Option<bool> {
    match text.split_whitespace().next()? {
        "/经过" => Some(false),
        "/经过+" => Some(true),
        _ => None,
    }
}

struct Tick {
    from: i64,
    until: i64,
    regions: [Option<u64>; 2],
    foreground: Box<[(i64, usize, String)]>,
    complete: bool,
}
#[derive(Default)]
pub(crate) struct Collector {
    enabled: bool,
    ticks: VecDeque<Tick>,
    events: usize,
}
fn valid_name(name: &str) -> bool {
    name.len() <= 96
        && name.len() > 4
        && name
            .get(name.len() - 4..)
            .is_some_and(|s| s.eq_ignore_ascii_case(".exe"))
        && !name.chars().any(|c| {
            c.is_control()
                || matches!(c, '/'|'\\'|':'|'<'|'>'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        })
}
impl Collector {
    pub(crate) fn configure(&mut self, enabled: bool) {
        self.clear();
        self.enabled = enabled;
    }
    pub(crate) fn clear(&mut self) {
        self.ticks = VecDeque::new();
        self.events = 0;
    }
    #[cfg(test)]
    pub(crate) fn sizes(&self) -> (usize, usize) {
        (self.ticks.len(), self.events)
    }
    fn pop(&mut self) {
        if let Some(q) = self.ticks.pop_front() {
            self.events -= q.foreground.len();
        }
    }
    fn expire(&mut self, now: i64) {
        while self
            .ticks
            .front()
            .is_some_and(|q| q.from < now.saturating_sub(AGE))
        {
            self.pop()
        }
    }
    pub(crate) fn push(&mut self, from: i64, until: i64, mut signals: Signals) {
        if !self.enabled {
            return;
        }
        if from <= 0
            || !health::contiguous(from, until)
            || self.ticks.back().is_some_and(|q| q.until > from)
        {
            self.clear();
            return;
        }
        self.expire(until);
        let mut last = None;
        let complete = signals.complete
            && signals.foreground.len() <= 64
            && signals.foreground.iter().all(|(at, lane, name)| {
                let valid = (from..until).contains(at)
                    && *lane < 2
                    && valid_name(name)
                    && last.is_none_or(|prior| prior < *at);
                last = Some(*at);
                valid
            });
        if !complete {
            signals.foreground.clear()
        }
        for (_, _, app) in &mut signals.foreground {
            app.shrink_to_fit();
        }
        let foreground = signals.foreground.into_boxed_slice();
        while self.ticks.len() >= TICKS || self.events + foreground.len() > EVENTS {
            self.pop()
        }
        self.events += foreground.len();
        self.ticks.push_back(Tick {
            from,
            until,
            regions: signals.regions,
            foreground,
            complete,
        });
    }
    // A caller must have separately checked source IDs, the entire time range,
    // both displays, app policy, and (for MCP) the per-request confirmation.
    pub(crate) fn clues(&self, lane: i64, from: i64, until: i64, _external: bool) -> Option<Value> {
        if !self.enabled || !(0..2).contains(&lane) || from < 0 || until <= from {
            return None;
        }
        let lane = lane as usize;
        let mut foreground = Vec::new();
        let mut regions = Vec::new();
        let mut cursor = from;
        let mut partial = false;
        let mut found = false;
        let mut prior = None;
        for tick in self
            .ticks
            .iter()
            .filter(|q| q.until >= from && q.from < until)
        {
            // An update belongs to the destination frame. Never include a
            // transition whose source is outside the authorized sequence.
            if tick.from >= from && tick.until < until {
                if let Some(mask) = tick.regions[lane].filter(|m| *m != 0 && *m != u64::MAX) {
                    if regions.len() < RETURN {
                        regions.push(region(tick.until, mask))
                    } else {
                        partial = true
                    }
                }
            }
            if tick.until <= from {
                continue;
            }
            if let Some(prev) = prior {
                if prev != tick.from {
                    return None;
                }
            }
            prior = Some(tick.until);
            found = true;
            partial |= tick.from > cursor || !tick.complete;
            cursor = tick.until;
            for (t, screen, app) in &tick.foreground {
                if *screen == lane && (from..until).contains(t) {
                    if foreground.len() == RETURN {
                        partial = true;
                        break;
                    }
                    foreground.push(json!({"at":t,"app":app}));
                }
            }
        }
        if !found {
            return None;
        }
        Some(
            json!({"screen":lane+1,"foreground":foreground,"regions":regions,
            "partial":partial||cursor<until,
            "meaning":"前台变化与画面重绘仅供定位，不能推断用户点击、命令、意图或因果。空列表不代表无操作。region 为归一化 [x,y,w,h]。"}),
        )
    }
}
fn region(at: i64, mut mask: u64) -> Value {
    let cells = mask.count_ones();
    let (mut x, mut y, mut right, mut bottom) = (8, 8, 0, 0);
    while mask != 0 {
        let i = mask.trailing_zeros();
        mask &= mask - 1;
        x = x.min(i % 8);
        y = y.min(i / 8);
        right = right.max(i % 8 + 1);
        bottom = bottom.max(i / 8 + 1);
    }
    json!({"at":at,"cells":cells,"region":([x,y,right-x,bottom-y].map(|n| n as f64/8.))})
}

// An even generation disables collection. It is the sole default-path check.
// Discard late work rather than waiting on a reader on the capture path.
static GENERATION: AtomicU64 = AtomicU64::new(0);
static CACHE: Mutex<Collector> = Mutex::new(Collector {
    enabled: false,
    ticks: VecDeque::new(),
    events: 0,
});
pub(crate) fn generation() -> u64 {
    GENERATION.load(Ordering::Acquire)
}
pub(crate) fn enabled() -> bool {
    generation() % 2 == 1
}
pub(crate) fn enable_if(expected: u64) -> bool {
    let mut cache = CACHE.lock().unwrap_or_else(|p| p.into_inner());
    if expected % 2 == 1 || generation() != expected {
        return false;
    }
    cache.configure(true);
    GENERATION.store(expected.wrapping_add(1), Ordering::Release);
    true
}
pub(crate) fn configure(on: bool) {
    let mut cache = CACHE.lock().unwrap_or_else(|p| p.into_inner());
    cache.configure(on);
    let next = (generation() | 1).wrapping_add(1);
    GENERATION.store(next | u64::from(on), Ordering::Release);
}
pub(crate) fn clear() {
    let mut cache = CACHE.lock().unwrap_or_else(|p| p.into_inner());
    cache.clear();
    GENERATION.fetch_add(2, Ordering::AcqRel);
}
pub(crate) fn record(ticket: u64, from: i64, until: i64, signals: Signals) {
    if let Ok(mut cache) = CACHE.try_lock() {
        if ticket % 2 == 1 && generation() == ticket {
            cache.push(from, until, signals)
        }
    }
}
// Reuse the existing owner wait while Rewind is visible. Coalesce
// expirations up to one minute early, with no timer when the cache is empty.
#[cfg(windows)]
pub(crate) fn expire_wait(now: i64, delay: std::time::Duration) -> std::time::Duration {
    let Ok(mut buf) = CACHE.lock() else {
        return delay;
    };
    if buf.ticks.back().is_some_and(|q| q.until > now) {
        buf.clear()
    }
    if buf
        .ticks
        .front()
        .is_some_and(|q| q.from <= now.saturating_sub(AGE))
    {
        buf.expire(now.saturating_add(60_000));
    }
    buf.ticks.front().map_or(delay, |q| {
        let ms = q.from.saturating_add(AGE).saturating_sub(now).max(1);
        delay.min(std::time::Duration::from_millis(ms as u64))
    })
}
pub(crate) fn clues(lane: i64, from: i64, until: i64, external: bool) -> Option<Value> {
    let ticket = generation();
    if ticket % 2 == 0 || !crate::privacy::rules().ok()?.is_empty() {
        return None;
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_millis() as i64;
    let mut c = CACHE.lock().ok()?;
    if generation() != ticket || c.ticks.back().is_some_and(|q| q.until > now) {
        return None;
    }
    c.expire(now);
    c.clues(lane, from, until, external)
}
