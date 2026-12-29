//! One live framework instance at most. No background polling. The host
//! remains the authority for the branch, messages, source scope and tools.
use super::*;
use yo_transport::Transport;
use yoagent::{agent::QueueMode, provider::ModelConfig, Agent};
const IDLE: Duration = Duration::from_secs(180);
static ID: AtomicU64 = AtomicU64::new(1);
static GENERATION: AtomicU64 = AtomicU64::new(0);
static PARKED: Mutex<Option<Slot>> = Mutex::new(None);

pub(super) struct Slot {
    pub agent: Agent,
    pub provider: Transport,
    pub focus: yo_context::Focus,
    id: u64,
    key: Value,
    generation: u64,
    expires: Instant,
}
pub(super) fn acquire(key: Value, cfg: ModelConfig) -> Slot {
    let generation = GENERATION.load(Ordering::Acquire);
    if let Some(old) = PARKED.lock().unwrap_or_else(|e| e.into_inner()).take() {
        if old.key == key && old.generation == generation && old.expires > Instant::now() {
            return old;
        }
    }
    let focus = yo_context::Focus::default();
    let provider = focus.transport.clone();
    let mut agent = Agent::from_provider(provider.clone(), cfg).with_turn_hook(focus.clone());
    agent.set_follow_up_mode(QueueMode::OneAtATime);
    agent.set_steering_mode(QueueMode::OneAtATime);
    Slot {
        agent,
        provider,
        focus,
        id: ID.fetch_add(1, Ordering::Relaxed),
        key,
        generation,
        expires: Instant::now(),
    }
}
pub(super) fn park(mut slot: Slot) {
    slot.provider.bind(None);
    slot.agent.clear_all_queues();
    slot.agent.set_tools(vec![]);
    slot.agent.clear_messages();
    slot.agent.api_key = String::new();
    slot.agent.system_prompt = String::new();
    slot.expires = Instant::now() + IDLE;
    let mut guard = PARKED.lock().unwrap_or_else(|e| e.into_inner());
    if slot.generation != GENERATION.load(Ordering::Acquire) {
        return;
    }
    let start_timer = guard.is_none();
    *guard = Some(slot);
    if start_timer {
        // Bound the number of timers to one, even under rapid follow-ups.
        use std::sync::atomic::AtomicBool;
        static TIMER: AtomicBool = AtomicBool::new(false);
        if !TIMER.swap(true, Ordering::AcqRel) {
            tokio::spawn(async move {
                loop {
                    let next = {
                        let mut cached = PARKED.lock().unwrap_or_else(|e| e.into_inner());
                        if let Some(deadline) = cached
                            .as_ref()
                            .map(|c| c.expires)
                            .filter(|d| *d > Instant::now())
                        {
                            deadline
                        } else {
                            *cached = None;
                            yo_context::clear_summary();
                            TIMER.store(false, Ordering::Release);
                            break;
                        }
                    };
                    tokio::time::sleep_until(next.into()).await;
                }
            });
        }
    }
}
pub(super) fn revoke() {
    GENERATION.fetch_add(1, Ordering::AcqRel);
    *PARKED.lock().unwrap_or_else(|e| e.into_inner()) = None;
    yo_context::clear_summary();
}
impl Slot {
    pub fn identity(&self) -> u64 {
        self.id
    }
}

#[cfg(test)]
pub(super) fn expire_for_test() {
    PARKED.lock().unwrap().as_mut().unwrap().expires = Instant::now();
}
