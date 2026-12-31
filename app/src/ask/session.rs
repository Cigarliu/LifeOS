//! Session boundary. Only the UI projection crosses requests. No live tool,
//! credentials, screenshot, call arguments or provider state goes into SQLite.
use super::*;
use crate::model_config::Config;
pub(super) fn grant(ep: &Config) -> String {
    grant_for(ep, ep.tools, ep.vision, &ep.visual, ep.memories)
}
fn grant_for(ep: &Config, tools: bool, vision: bool, visual: &str, memories: bool) -> String {
    use sha2::{Digest, Sha256};
    // Stable 0.6.5+ signature, kept inside the protected turn.
    let mut h = Sha256::new();
    for part in [ep.base.as_str(), &ep.model, &ep.key, visual] {
        h.update((part.len() as u64).to_le_bytes());
        h.update(part.as_bytes());
    }
    h.update([tools as u8, vision as u8, memories as u8]);
    h.finalize().iter().map(|x| format!("{x:02x}")).collect()
}

// A change of capabilities is not a change of account. Older rows stored
// tools and vision but only bound the two other settings inside the grant.
// Validate that record against the *current* endpoint, model and credential.
// No alternate user identity or credential is ever accepted.
pub(super) struct Grants<'a> {
    profile: &'a Config,
    verified: Vec<(String, bool, bool, &'a str, bool)>,
}
impl<'a> Grants<'a> {
    pub fn new(p: &'a Config) -> Self {
        Self {
            profile: p,
            verified: vec![(grant(p), p.tools, p.vision, &p.visual, p.memories)],
        }
    }
    pub fn previous(&mut self, row: &Value) -> Option<(&'a str, bool)> {
        if row["base"] != self.profile.base || row["model"] != self.profile.model {
            return None;
        }
        let tools = row["tools"].as_bool()?;
        let vision = row["vision"].as_bool()?;
        let saved = row["grant"].as_str()?;
        if let Some((_, _, _, visual, memories)) = self
            .verified
            .iter()
            .find(|(id, t, v, _, _)| *t == tools && *v == vision && saved == id)
        {
            return Some((*visual, *memories));
        }
        for visual in ["off", "ask", "always"] {
            for memories in [false, true] {
                let id = grant_for(self.profile, tools, vision, visual, memories);
                if id == saved {
                    self.verified.push((id, tools, vision, visual, memories));
                    return Some((visual, memories));
                }
            }
        }
        None
    }
}

pub(super) fn window(ep: &Config) -> u32 {
    ep.context
        .saturating_sub(ep.output.min(ep.context.saturating_sub(2048)))
}

struct Live {
    events: Option<crate::events::Hub>,
    ticket: u64,
    direct: bool,
    state: Value,
    queued: Vec<Value>,
    sent: Vec<Value>,
    count: usize,
}
static LIVE: Mutex<Option<Live>> = Mutex::new(None);
// Only serializes final snapshot + enqueue. Never held across a DB read.
pub(super) static DELIVERY: Mutex<()> = Mutex::new(());
pub(super) static BARRIER: Mutex<()> = Mutex::new(());
pub(super) fn reset() {
    if let Ok(mut live) = LIVE.lock() {
        if let Some(bus) = live.take().and_then(|s| s.events) {
            bus.boundary(0, Some(crate::events::diagnostics::Phase::Cancelled));
        }
    }
}
// Mark the old generation stale while holding the same lock that owns
// accepted input. The caller enqueues the result after the lock command.
// No archive or crypto work runs on the native input thread.
pub(crate) fn detach_on_lock(
    epoch: &AtomicU64,
) -> (u64, Option<Box<crate::events::background::LockDraft>>) {
    let mut guard = LIVE.lock().unwrap_or_else(|e| e.into_inner());
    let ticket = epoch.fetch_add(1, Ordering::AcqRel);
    let old = guard.take();
    drop(guard);
    let pending = old.and_then(|mut live| {
        if let Some(bus) = live.events.take() {
            bus.boundary(0, Some(crate::events::diagnostics::Phase::Cancelled));
        }
        if live.ticket != ticket
            || !live.direct
            || crate::chat_store::learning::opt_out(&string(&live.state, "q"))
        {
            return None;
        }
        // advance() moves consumed follow-ups and corrections out of sent.
        // Recover that turn as a unit, independent of any later queued text.
        let mut current = recover(&live.state, &json!({"state":"error"}), &[]);
        live.sent.append(&mut live.queued);
        for inputs in [&mut current, &mut live.sent] {
            inputs.retain_mut(|item| {
                let text = string(item, "q");
                if text.is_empty() || crate::chat_store::learning::opt_out(&text) {
                    return false;
                }
                *item = json!({"inputId":item["inputId"],"q":text});
                true
            });
        }
        if current.is_empty() && live.sent.is_empty() {
            return None;
        }
        let mut thread = json!({});
        for k in ["cid", "mid", "parentCid", "parentMid"] {
            thread[k] = live.state[k].take();
        }
        Some(Box::new(crate::events::background::LockDraft {
            thread,
            current,
            pending: live.sent,
        }))
    });
    (ticket + 1, pending)
}

pub(super) fn begin(v: &Value, ticket: u64, direct: bool) {
    if v["cid"].as_i64().unwrap_or(0) <= 0 {
        return;
    }
    // Publish the same per-turn decision that input() enforces. A saved
    // direct-text preference alone cannot authorize a one-shot review.
    let mut state = json!({"state":"working","status":"准备回答","liveInput":direct});
    for field in [
        "id",
        "mid",
        "cid",
        "q",
        "issued",
        "lane",
        "at",
        "scope",
        "image",
        "textOnly",
        "parentCid",
        "parentMid",
    ] {
        state[field] = v[field].clone();
    }
    if let Ok(mut live) = LIVE.lock() {
        *live = Some(Live {
            events: None,
            ticket,
            state,
            direct,
            queued: vec![],
            sent: vec![],
            count: 0,
        })
    }
}
pub(super) fn connect(ticket: u64, bus: crate::events::Hub) {
    if let Ok(mut current) = LIVE.lock() {
        if let Some(live) = current.as_mut().filter(|s| s.ticket == ticket) {
            live.events = Some(bus);
        }
    }
}
pub(super) fn snapshot(ticket: u64, msg: &mut Value) {
    let Ok(mut guard) = LIVE.lock() else { return };
    let Some(live) = guard.as_mut().filter(|a| a.ticket == ticket) else {
        return;
    };
    // Only resend completed turns at a boundary, on resume or on completion.
    // Copying all historical references on every token causes needless UI churn.
    project_live(&live.state, msg);
    // A parallel text tool may finish during a visual permission prompt.
    // Its progress must not replace the pending decision on re-attach.
    if live.state["visualToken"].is_number() && msg["state"] == "working" {
        return;
    }
    for key in [
        "state",
        "status",
        "stages",
        "focus",
        "focusLead",
        "focusSeq",
        "previewSeq",
        "focusPreview",
        "partial",
        "text",
        "activity",
        "visualToken",
        "model",
        "outputTokens",
        "outputEstimated",
        "tokensPerSecond",
        "contextUsed",
        "contextMax",
        "contextTurns",
        "contextQuestions",
        "contextReported",
        "contextNotice",
        "compacted",
    ] {
        if matches!(key, "outputTokens" | "outputEstimated" | "tokensPerSecond")
            && !msg["outputTokens"].is_number()
        {
            continue;
        }
        if (key.starts_with("context") || key == "compacted") && msg[key].is_null() {
            continue;
        }
        live.state[key] = msg[key].clone();
    }
}
pub(super) fn resolved(ticket: u64, token: u64) {
    if let Ok(mut guard) = LIVE.lock() {
        if let Some(live) = guard
            .as_mut()
            .filter(|a| a.ticket == ticket && a.state["visualToken"] == token)
        {
            live.state["visualToken"] = Value::Null;
            live.state["state"] = json!("working");
            live.state["text"] = json!("继续回答");
        }
    }
}
pub(super) fn current_input(v: &Value, epoch: u64) -> bool {
    LIVE.lock().is_ok_and(|guard| {
        guard.as_ref().is_some_and(|a| {
            a.ticket == epoch
                && a.state["id"] == v["id"]
                && a.state["cid"] == v["cid"]
                && targets_turn(&a.state, v)
        })
    })
}
fn targets_turn(state: &Value, v: &Value) -> bool {
    v["mode"] != "steer" || v.get("expectedMid").is_none() || v["expectedMid"] == state["mid"]
}
pub(super) fn input(v: &Value, epoch: u64) -> bool {
    let Ok(mut guard) = LIVE.lock() else {
        return false;
    };
    let Some(live) = guard.as_mut().filter(|a| {
        a.ticket == epoch && a.direct && a.state["state"] == "working" && a.state["id"] == v["id"]
    }) else {
        return false;
    };
    let q = string(v, "q");
    if !targets_turn(&live.state, v)
        || crate::chat_store::learning::opt_out(&q)
        || q.is_empty()
        || q.chars().count() > 1500
        || live.count >= 4
        || !matches!(v["mode"].as_str(), Some("steer" | "follow"))
    {
        return false;
    }
    let input_id = v["inputId"]
        .as_u64()
        .unwrap_or_else(|| live.state["id"].as_u64().unwrap_or_default() + live.count as u64 + 1);
    if (v["cid"].is_number() && v["cid"] != live.state["cid"])
        || input_id <= live.state["id"].as_u64().unwrap_or_default()
        || input_id > i64::MAX as u64
        || live.state["accepted"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|id| *id == input_id)
        || live
            .queued
            .iter()
            .chain(&live.sent)
            .any(|r| r["inputId"] == input_id)
    {
        return false;
    }
    live.count += 1;
    let mut item = json!({"mode":v["mode"],"q":q,"inputId":input_id});
    if v.get("expectedMid").is_some() {
        item["expectedMid"] = v["expectedMid"].clone();
    }
    live.queued.push(item);
    live.pending();
    true
}
impl Live {
    fn pending(&mut self) {
        self.state["pending"] =
            Value::Array(self.sent.iter().chain(&self.queued).cloned().collect());
    }
}
pub(super) fn drain(v: &Value, ticket: u64) -> Vec<Value> {
    let Ok(mut guard) = LIVE.lock() else {
        return vec![];
    };
    let Some(live) = guard
        .as_mut()
        .filter(|a| a.ticket == ticket && a.state["id"] == v["id"] && a.state["cid"] == v["cid"])
    else {
        return vec![];
    };
    let pending = std::mem::take(&mut live.queued);
    // A correction accepted just before advance() must never steer the
    // successor. Keep rejected inputs in sent for normal draft recovery.
    live.sent.extend(pending.iter().cloned());
    pending
        .into_iter()
        .filter(|v| targets_turn(&live.state, v))
        .collect()
}
pub(super) fn matching(v: &Value, ticket: u64, id: u64, text: &str) -> Option<Value> {
    let guard = LIVE.lock().ok()?;
    let live = guard
        .as_ref()
        .filter(|a| a.ticket == ticket && a.state["id"] == v["id"] && a.state["cid"] == v["cid"])?;
    live.sent
        .iter()
        .find(|r| r["inputId"] == id && r["q"] == text && targets_turn(&live.state, r))
        .cloned()
}
pub(super) fn project(state: &Value, msg: &mut Value) {
    project_live(state, msg);
    if state["priorTurns"].is_array() {
        msg["priorTurns"] = state["priorTurns"].clone();
    }
}
fn project_live(state: &Value, msg: &mut Value) {
    for k in [
        "liveInput",
        "q",
        "mid",
        "mode",
        "issued",
        "supplements",
        "accepted",
        "pending",
        "lane",
        "scope",
        "at",
        "cid",
        "textOnly",
    ] {
        if !state[k].is_null() {
            msg[k] = state[k].clone();
        }
    }
}
// Both live follow-ups and the final answer persist before reaching the UI.
pub(super) fn strip_guards(out: &mut Value) {
    if let Some(obj) = out.as_object_mut() {
        obj.remove("activityGuards");
        obj.remove("sourceGuards");
    }
}
fn push(v: &mut Value, key: &str, item: Value) {
    if !v[key].is_array() {
        v[key] = json!([]);
    }
    v[key].as_array_mut().unwrap().push(item);
}
// Called under the archive barrier. Don't hold LIVE while doing DPAPI or
// SQLite work: user inputs, hide/reopen and revocation stay responsive.
pub(super) fn advance(s: &Search, v: &Value, item: Value, mut done: Option<Value>) -> Res<Value> {
    let id = item["inputId"].clone();
    // Only the completion event may deliver a proposed watch to the owner.
    // The durable transcript and any resumed UI must not redeliver it.
    let draft = done
        .as_mut()
        .and_then(Value::as_object_mut)
        .and_then(|fields| fields.remove("watchDraft"));
    if let Some(out) = done.as_mut() {
        let mut current = v.clone();
        {
            let guard = LIVE.lock().map_err(|_| "会话不可用")?;
            let active = guard
                .as_ref()
                .filter(|x| x.ticket == s.ticket && x.state["id"] == v["id"])
                .ok_or("已停止")?;
            project(&active.state, &mut current);
        }
        if s.expired() {
            return Err("已停止".into());
        }
        crate::chat_store::append(&s.path, &current, out)
            .map_err(|_| "上一条回答未能保存，已停止后续追问")?;
        strip_guards(out);
        for k in [
            "q",
            "mid",
            "mode",
            "issued",
            "cid",
            "supplements",
            "scope",
            "lane",
            "at",
            "textOnly",
        ] {
            out[k] = current[k].clone();
        }
    }
    let mut guard = LIVE.lock().map_err(|_| "会话不可用")?;
    let active = guard
        .as_mut()
        .filter(|a| a.ticket == s.ticket && a.state["id"] == v["id"])
        .ok_or("已停止")?;
    active.sent.retain(|r| r["inputId"] != id);
    active.pending();
    let state = &mut active.state;
    push(state, "accepted", id.clone());
    if let Some(out) = done {
        push(state, "priorTurns", out);
        state["parentCid"] = Value::Null;
        state["parentMid"] = Value::Null;
        // A new queued prompt does not own the preceding request's receipt.
        for key in [
            "outputTokens",
            "outputEstimated",
            "tokensPerSecond",
            "contextUsed",
            "contextMax",
            "contextTurns",
            "contextQuestions",
            "contextNotice",
            "contextReported",
            "compacted",
        ] {
            state[key] = Value::Null;
        }
        state["q"] = item["q"].clone();
        state["mid"] = id;
        state["mode"] = item["mode"].clone();
        state["supplements"] = json!([]);
        state["stages"] = json!([]);
        state["focus"] = Value::Null;
        state["focusLead"] = Value::Null;
        state["focusSeq"] = Value::Null;
        state["previewSeq"] = Value::Null;
        state["focusPreview"] = Value::Null;
        state["partial"] = json!("");
        state["activity"] = json!([]);
    } else {
        // No final assistant text yet (e.g. a tool round). Keep the
        // correction as a separate user message, never invent an answer.
        push(state, "supplements", item);
    }
    let mut event = json!({"state":"working","text":"正在继续回答","partial":"","activity":[],"inputBoundary":true});
    project(state, &mut event);
    if let Some(draft) = draft {
        if let Some(last) = event["priorTurns"]
            .as_array_mut()
            .and_then(|turns| turns.last_mut())
        {
            last["watchDraft"] = draft;
        }
    }
    Ok(event)
}
#[cfg(test)]
pub(super) fn end(ticket: u64, v: &mut Value) -> Vec<Value> {
    finish(ticket, v, || true).0
}
pub(super) fn finish(
    ticket: u64,
    v: &mut Value,
    current: impl FnOnce() -> bool,
) -> (Vec<Value>, bool) {
    let Ok(mut guard) = LIVE.lock() else {
        return (vec![], false);
    };
    if guard
        .as_ref()
        .is_some_and(|x| x.ticket == ticket && x.state["id"] == v["id"])
    {
        if let Some(mut live) = guard.take() {
            live.state["pending"] = json!([]);
            project(&live.state, v);
            live.sent.append(&mut live.queued);
            // A late correction still belongs in the draft. It has no authority to
            // withdraw the next question's reveal, memory or watch proposal.
            for item in &mut live.sent {
                if !targets_turn(&live.state, item) {
                    item["mode"] = Value::Null;
                }
            }
            return (live.sent, current());
        }
    }
    (vec![], current())
}
pub(super) fn resume_target(request: &mut Value, ticket: u64) -> bool {
    LIVE.lock().is_ok_and(|guard| {
        guard
            .as_ref()
            .filter(|a| a.ticket == ticket)
            .is_some_and(|live| target(live, request).is_some())
    })
}
fn target(live: &Live, request: &mut Value) -> Option<()> {
    if request["op"] != "load"
        || ["before", "after", "findMid"]
            .iter()
            .any(|k| request[k].as_i64().unwrap_or(0) > 0)
    {
        return None;
    }
    if request["cid"].as_i64().unwrap_or(0) > 0 && request["cid"] != live.state["cid"] {
        return None;
    }
    request["cid"] = live.state["cid"].clone();
    for key in ["parentCid", "parentMid"] {
        request[key] = live.state[key].clone();
    }
    Some(())
}
pub(super) fn resume(request: &mut Value, ticket: u64) -> Option<Value> {
    let guard = LIVE.lock().ok()?;
    let live = guard.as_ref().filter(|a| a.ticket == ticket)?;
    target(live, request)?;
    let mut state = live.state.clone();
    let bus = live.events.clone();
    drop(guard);
    // Rehydrate only the latest live positions and counts. The completed
    // history is still authoritative for replay and has no live grants.
    if let Some(bus) = bus.filter(|_| state["state"] == "working") {
        let snapshot = bus.latest();
        let mid = state["mid"].as_i64().unwrap_or(0);
        if let Some(update) = snapshot.camera.filter(|u| u.stamp.key.mid == mid) {
            let c = update.value;
            state["focus"] = c.committed.map_or(Value::Null, |f| f.location());
            state["focusSeq"] = json!(c.confirmed_seq);
            if let Some(f) = c.candidate {
                state["focusPreview"] = json!([f.location()]);
                state["previewSeq"] = json!(c.preview_seq);
            }
        }
        if let Some(update) = snapshot.meter.filter(|u| u.stamp.key.mid == mid) {
            let m = update.value;
            state["outputTokens"] = json!(m.tokens);
            state["outputEstimated"] = json!(m.estimated);
            state["tokensPerSecond"] = json!(m.per_second);
        }
    }
    Some(state)
}

pub(super) fn recover(v: &Value, out: &Value, unsent: &[Value]) -> Vec<Value> {
    let mut inputs = vec![];
    if (out["state"] == "error" || out["unsaved"] == true)
        && v["accepted"].as_array().is_some_and(|v| !v.is_empty())
    {
        inputs.push(json!({"inputId":v["mid"],"q":v["q"]}));
        inputs.extend(v["supplements"].as_array().into_iter().flatten().cloned());
    }
    inputs.extend_from_slice(unsent);
    inputs
}

#[test]
fn privacy_steer_cannot_queue_or_switch_another_session() {
    let _guard = super::tests::CONSENT_TEST
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let v = json!({"id":193,"cid":109,"inputId":194,"mode":"steer","q":"这次请不要使用记忆"});
    begin(&v, 94, true);
    assert!(current_input(&v, 94));
    assert!(!current_input(&v, 93));
    assert!(!input(&v, 94));
    assert!(drain(&v, 94).is_empty());
    reset();
}

#[test]
fn locking_takes_only_current_unconsumed_inputs_and_never_private_text() {
    let _guard = super::tests::CONSENT_TEST
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let epoch = AtomicU64::new(17);
    let mut v =
        json!({"id":5,"mid":5,"cid":3,"q":"原始问题","image":false,"parentMid":4,"parentCid":2});
    let item = json!({"id":5,"inputId":6,"cid":3,"q":"追问","mode":"follow"});
    begin(&v, 17, true);
    assert!(input(&item, 17));
    assert_eq!(drain(&v, 17).len(), 1);
    assert!(input(
        &json!({"id":5,"inputId":7,"cid":3,"q":"补充","mode":"follow"}),
        17
    ));
    let (next, draft) = detach_on_lock(&epoch);
    let draft = draft.unwrap();
    assert_eq!(next, 18);
    assert_eq!(
        draft.thread,
        json!({"cid":3,"mid":5,"parentMid":4,"parentCid":2})
    );
    assert!(draft.current.is_empty());
    assert_eq!(
        draft.pending,
        vec![
            json!({"inputId":6,"q":"追问"}),
            json!({"inputId":7,"q":"补充"})
        ]
    );
    assert!(!format!("{draft:?}").contains("追问"));
    assert_eq!(
        finish(17, &mut v, || epoch.load(Ordering::Acquire) == 17),
        (vec![], false)
    );
    assert!(detach_on_lock(&epoch).1.is_none());
    begin(&v, 19, false);
    assert!(!input(&item, 19));
    assert!(detach_on_lock(&epoch).1.is_none());
    begin(&v, 19, true);
    assert!(input(&item, 19));
    assert!(detach_on_lock(&epoch).1.is_none());
    v["q"] = json!("这次请不要使用记忆");
    begin(&v, 21, true);
    assert!(input(&item, 21));
    assert!(detach_on_lock(&epoch).1.is_none());
}

#[test]
fn lock_does_not_create_a_draft_without_a_follow_up_or_correction() {
    let _guard = super::tests::CONSENT_TEST
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let v = json!({"id":5,"mid":5,"cid":3,"q":"原问题"});
    begin(&v, 22, true);
    assert!(detach_on_lock(&AtomicU64::new(22)).1.is_none());
}
