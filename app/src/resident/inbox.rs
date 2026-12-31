//! Assign revisions before enqueueing. Revoke obsolete reads immediately.
use super::*;
pub(super) fn message(command: AppCommand) {
    let mut lock_draft = None;
    let command = match command {
        AppCommand::Propose(_) | AppCommand::LockDraft(_) => return,
        AppCommand::Frame(f, _) => {
            if !(0..=1).contains(&f.lane) {
                return;
            }
            if !f.small {
                DESIRED[f.lane as usize].store(f.id as u64, Ordering::Release);
            }
            AppCommand::Frame(f, VIEW_EPOCH.load(Ordering::Acquire))
        }
        AppCommand::Find(q, _) => AppCommand::Find(q, SEARCH.fetch_add(1, Ordering::AcqRel) + 1),
        AppCommand::Control(action, mut v) => {
            use Action::*;
            match action {
                Consent | Folder | OcrReady => return,
                AskInput => {
                    if v["q"]
                        .as_str()
                        .is_some_and(crate::chat_store::learning::opt_out)
                    {
                        if crate::ask::stop_private_input(&v, ask_epoch().load(Ordering::Acquire)) {
                            ask_epoch().fetch_add(1, Ordering::AcqRel);
                            crate::ask::reset();
                        }
                        post(
                            json!({"type":"askRejected","q":v["q"],"id":v["id"],"inputId":v["inputId"],"privacyStop":true}),
                        );
                        return;
                    }
                    if !crate::ask::interrupt(&v, ask_epoch().load(Ordering::Acquire)) {
                        post(
                            json!({"type":"askRejected","id":v["id"],"q":v["q"],"inputId":v["inputId"]}),
                        );
                    }
                    return;
                }
                VisualDecision => {
                    return crate::ask::visual_decision(ask_epoch().load(Ordering::Acquire), &v)
                }
                _ => (),
            }
            // Invalidate pending reads before the serial worker services the
            // command. A stale confirmation cannot enable a later generation.
            if action == Continuity {
                if v["enabled"] == true {
                    v["generation"] = json!(crate::continuity::generation());
                } else {
                    crate::continuity::configure(false);
                }
            } else if matches!(action, Privacy | MoveApproved | ModelSave | Exit) {
                crate::continuity::configure(false);
            } else if matches!(action, Lock | Erase | DisplayChanged | Retention | Backend)
                || (action == Pause && v["paused"] != false)
            {
                crate::continuity::clear();
            }
            if matches!(
                action,
                Lock | Unlock
                    | Continuity
                    | Exit
                    | Erase
                    | Privacy
                    | Retention
                    | MoveApproved
                    | DisplayChanged
                    | Pause
                    | Backend
                    | Start
                    | Ocr
            ) || (action == Mcp && v["action"] != "status")
            {
                v["mcpEpoch"] = json!(crate::mcp::pending());
            }
            // An explicit resume can arrive after a timed pause has already
            // expired. Do not cancel the newly running session on that path.
            if matches!(action, Show | Lock | Exit | DisplayChanged)
                || (action == Pause && v["paused"] != false)
            {
                INTERRUPT.store(true, Ordering::Release);
                lab::wake();
            }
            if matches!(
                action,
                Show | Lock
                    | Pause
                    | Exit
                    | DisplayChanged
                    | Ocr
                    | Erase
                    | Privacy
                    | Retention
                    | MoveApproved
                    | Watch
            ) {
                memory::revoke();
                crate::watch::revoke();
            }
            let destructive = matches!(action, Lock | Exit | Erase | MoveApproved | Retention);
            if destructive
                || (action == Watch && v["action"] == "save")
                || matches!(action, Ask | CancelAsk | Privacy | ModelSave | Continuity)
                || (action == ChatStore
                    && matches!(
                        v["op"].as_str(),
                        Some(
                            "delete"
                                | "clear"
                                | "forget"
                                | "clearMemories"
                                | "remember"
                                | "acceptCandidate"
                                | "dismissCandidate"
                        )
                    ))
            {
                memory::revoke();
                let generation = if action == Lock {
                    let (generation, draft) = crate::ask::detach_on_lock(ask_epoch());
                    lock_draft = draft;
                    generation
                } else {
                    ask_epoch().fetch_add(1, Ordering::AcqRel) + 1
                };
                if action != Ask {
                    crate::ask::reset();
                } else if v["consent"] != true {
                    crate::ask::revoke();
                }
                if action == CancelAsk {
                    return;
                }
                v["askRevision"] = json!(generation);
            }
            if destructive || matches!(action, Window | Show | Hide) {
                v["windowRevision"] = json!(WINDOW.fetch_add(1, Ordering::AcqRel) + 1)
            }
            if destructive || matches!(action, CancelFind | Hide) {
                SEARCH.fetch_add(1, Ordering::AcqRel);
                if action == CancelFind {
                    return;
                }
            }
            if destructive || matches!(action, Show | Hide) {
                VIEW_EPOCH.fetch_add(1, Ordering::AcqRel);
            }
            AppCommand::Control(action, v)
        }
    };
    if let Some(tx) = TX.get() {
        let _ = tx.send(command);
        if let Some(draft) = lock_draft {
            let _ = tx.send(AppCommand::LockDraft(draft));
        }
    }
}
