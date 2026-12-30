use super::*;

fn open_chat(turns: Value, has_newer: bool, confirm_text: bool) -> Model {
    let mut m = Model {
        timeline: TimelineState {
            first: 1,
            last: 500,
            ..Default::default()
        },
        player: PlaybackState {
            pos: 140,
            lane: 0,
            ..Default::default()
        },
        ..Default::default()
    };
    m.update(&json!({
        "type":"modelConfig", "enabled":true, "model":"fixture", "tools":true,
        "confirmText":confirm_text, "vision":true, "visual":"always"
    }));
    m.act("ask/toggle", 0);
    if has_newer {
        m.chatFetch(50, 100, 0);
    }
    m.update(&json!({
        "type":"chatStore", "op":"load", "request":m.ask.chatLoad,
        "cid":50, "hasNewer":has_newer, "turns":turns
    }));
    assert_eq!(m.ask.chatCid, 50);
    m
}

// Inspect the exact command the UI would submit, without running the host.
fn submit(m: &mut Model) -> Value {
    COMMANDS.with_borrow_mut(VecDeque::clear);
    m.act("ask/send", 0);
    let Some(Effect::Send(command)) = COMMANDS.with_borrow_mut(VecDeque::pop_back) else {
        panic!("expected a question");
    };
    let request: Value = serde_json::from_str(&command).unwrap();
    assert_eq!(request["cmd"], "ask");
    request
}

fn search_result() -> Model {
    let mut m = open_chat(
        json!([{"mid":100,"scope":"all","lane":2,"q":"first","text":"old"}]),
        true,
        false,
    );
    assert!(m.ask.chatNewer);
    m.chatFetch(50, 0, 1);
    m
}

fn finish_paging(m: &mut Model) {
    m.update(&json!({
        "type":"chatStore", "op":"load", "request":m.ask.chatLoad,
        "cid":50, "after":100, "hasNewer":false,
        "turns":[{"mid":101,"scope":"here","at":66,"lane":1,"textOnly":true,
                  "q":"second","text":"latest"}]
    }));
    assert!(!m.ask.chatNewer);
    assert_eq!(m.turn().unwrap().mid, 101);
    m.setDraft("follow up");
}

#[test]
fn paging_from_search_restores_the_latest_text_only_pin() {
    let mut m = search_result();
    finish_paging(&mut m);
    let request = submit(&mut m);
    assert_eq!(request["cid"], 50);
    assert_eq!(request["scope"], "here");
    assert_eq!(request["lane"], 1);
    assert_eq!(request["at"], 66);
    assert_eq!(request["textOnly"], true);
    assert_eq!(request["image"], false);
}

#[test]
fn paging_preserves_a_scope_chosen_while_reading_an_older_page() {
    let mut m = search_result();
    m.act("ask/scope", 0);
    m.act("ask/setScope2", 0);
    assert_eq!(m.ask.chatScope, 2);
    finish_paging(&mut m);
    let request = submit(&mut m);
    assert_eq!(request["scope"], "week");
    assert_eq!(request["lane"], 2);
    assert_eq!(request["at"], 140);
    assert_eq!(request["image"], false);
}

#[test]
fn closing_while_editing_the_page_boundary_keeps_a_precise_draft_anchor() {
    let mut m = open_chat(
        json!([{"mid":100,"scope":"all","q":"a","text":"b"}]),
        false,
        false,
    );
    m.ask.chatMore = true;
    m.act("ask/edit", 0);
    m.setDraft("revised");
    COMMANDS.with_borrow_mut(VecDeque::clear);
    m.suspendAsk();
    let Some(Effect::Send(body)) = COMMANDS.with_borrow_mut(VecDeque::pop_back) else {
        panic!("expected a draft");
    };
    let save: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(save["draft"], "revised");
    assert_eq!(save["parentCid"], 50);
    assert_eq!(save["beforeMid"], 100);
}

#[test]
fn review_waits_for_the_latest_scope_before_preparing_a_draft() {
    for scroll in [false, true] {
        let mut m = open_chat(
            json!([{"mid":100,"scope":"today","q":"first","text":"old"}]),
            true,
            false,
        );
        assert!(m.ask.chatNewer && m.ask.restoreScopeAtTail);
        assert_eq!(m.ask.chatScope, 0);
        m.act("ask/attach", 0);
        COMMANDS.with_borrow_mut(VecDeque::clear);
        m.act("ask/review", 0);
        assert!(m.message.contains("回到最新"));
        assert!(m.ask.chatDraft.is_empty() && !m.asking());
        assert_eq!(m.ask.chatScope, 0);
        assert!(COMMANDS.with_borrow(VecDeque::is_empty));
        if scroll {
            m.chatFetch(50, 0, 1);
        } else {
            m.act("ask/latest", 0);
        }
        m.update(&json!({
            "type":"chatStore", "op":"load", "request":m.ask.chatLoad, "cid":50,
            "after":if scroll {100} else {0}, "hasNewer":false,
            "turns":[{"mid":120,"scope":"all","q":"last","text":"latest"}]
        }));
        assert!(!m.ask.chatNewer && m.ask.chatDraft.is_empty());
        assert_eq!(m.ask.chatScope, 3);
        m.act("ask/scope", 0);
        m.act("ask/setScope0", 0);
        m.act("ask/attach", 0);
        COMMANDS.with_borrow_mut(VecDeque::clear);
        m.act("ask/review", 0);
        assert!(m.ask.chatDraft.contains("回顾"));
        assert!(COMMANDS.with_borrow(VecDeque::is_empty));
        assert_eq!(submit(&mut m)["scope"], "today");
    }
}

#[test]
fn latest_button_preserves_a_manually_narrowed_scope() {
    let mut m = open_chat(
        json!([{"mid":100,"scope":"all","q":"first","text":"old"}]),
        true,
        false,
    );
    m.act("ask/scope", 0);
    m.act("ask/setScope0", 0);
    m.act("ask/latest", 0);
    assert_ne!(m.ask.chatLoad, 0);
    m.update(&json!({
        "type":"chatStore", "op":"load", "request":m.ask.chatLoad, "cid":50,
        "turns":[{"mid":120,"scope":"all","q":"other","text":"latest"}]
    }));
    m.setDraft("follow up");
    assert_eq!(submit(&mut m)["scope"], "today");
}

#[test]
fn reopened_branch_keeps_the_parent_when_interrupted_before_first_commit() {
    let mut m = open_chat(json!([]), false, false);
    m.chatFetch(51, 0, 0);
    m.update(&json!({
        "type":"chatStore","op":"load","cid":51,"request":m.ask.chatLoad,
        "parentCid":50,"parentMid":100,
        "turns":[{"mid":100,"scope":"all","q":"a","text":"b"}],
        "active":{"id":200,"mid":200,"cid":51,"state":"working","q":"c","scope":"all"}
    }));
    assert!(m.asking());
    m.act("ask/stop", 0);
    let request = submit(&mut m);
    assert_eq!(request["cid"], 51);
    assert_eq!(request["parentCid"], 50);
    assert_eq!(request["parentMid"], 100);
}

#[test]
fn canceling_consent_recovers_both_unsent_inputs_once() {
    let mut m = open_chat(json!([]), false, true);
    m.setDraft("first");
    let request = submit(&mut m);
    m.setDraft("second");
    m.update(&json!({
        "type":"ask","state":"confirm","id":request["id"],"cid":50,"text":"send?"
    }));
    assert_eq!(m.ask.chatState, "confirm");
    m.act("ask/stop", 0);
    assert!(!m.asking() && m.turn().is_none());
    let mut inputs = m.ask.chatDraft.lines().collect::<Vec<_>>();
    inputs.sort_unstable();
    assert_eq!(inputs, ["first", "second"]);
}

#[test]
fn branch_meter_and_request_skip_an_unsaved_answer() {
    let mut m = open_chat(
        json!([{"mid":100,"contextUsed":5,"contextMax":11,"q":"first","text":"saved"}]),
        false,
        false,
    );
    for unsaved in [true, false] {
        m.setDraft("question");
        let request = submit(&mut m);
        m.update(&json!({
            "type":"ask","state":"done","id":request["id"],"cid":50,"text":"answer",
            "contextUsed":7,"contextMax":11,"unsaved":unsaved
        }));
        assert_eq!(m.chatMeter().unwrap().mid, m.ask.chatId);
    }
    m.act("ask/edit", 0);
    assert_eq!(m.chatMeter().unwrap().mid, 100);
    assert_eq!(submit(&mut m)["parentMid"], 100);
}

#[test]
fn stopped_queue_continues_after_the_committed_branch_answer() {
    let mut m = open_chat(
        json!([{"mid":100,"q":"first","text":"saved"},{"mid":101,"q":"second","text":"old"}]),
        false,
        false,
    );
    m.act("ask/edit", 0);
    m.setDraft("edited");
    let branch = submit(&mut m);
    assert_ne!(branch["cid"], 50);
    assert_eq!(branch["parentCid"], 50);
    assert_eq!(branch["parentMid"], 100);
    m.setDraft("queued");
    m.act("ask/queue", 0);
    let follow = m.ask.chatPending[0].inputId;
    m.update(&json!({
        "type":"ask","state":"working","id":branch["id"],"cid":branch["cid"],
        "mid":follow,"q":"queued","mode":"follow","accepted":[follow],
        "priorTurns":[{"mid":branch["mid"],"q":"edited","text":"committed"}]
    }));
    assert_eq!(m.turn().unwrap().mid, follow);
    m.act("ask/stop", 0);
    assert_eq!(m.turn().unwrap().answer, "committed");
    let retry = submit(&mut m);
    assert_eq!(retry["q"], "queued");
    assert_eq!(retry["cid"], branch["cid"]);
    assert!(retry["parentCid"].is_null() && retry["parentMid"].is_null());
}
