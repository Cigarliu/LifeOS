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
    ask_command(m, "ask/send")
}

fn ask_command(m: &mut Model, action: &str) -> Value {
    COMMANDS.with_borrow_mut(VecDeque::clear);
    m.act(action, 0);
    let request = last_command();
    assert_eq!(request["cmd"], "ask");
    request
}

fn last_command() -> Value {
    let Some(Effect::Send(command)) = COMMANDS.with_borrow_mut(VecDeque::pop_back) else {
        panic!("expected a host command");
    };
    serde_json::from_str(&command).unwrap()
}

fn finish_turn(m: &mut Model, request: &Value, state: &str, unsaved: bool) {
    m.update(&json!({
        "type":"ask", "id":request["id"], "cid":request["cid"], "state":state,
        "text":if state == "done" { "answer" } else { "API unavailable" },
        "unsaved":unsaved
    }));
}

#[test]
fn repeated_failed_retries_replace_only_the_failed_tail_and_ignore_late_events() {
    let mut m = open_chat(
        json!([{"mid":100,"scope":"today","q":"original","text":"saved","follow":true}]),
        false,
        false,
    );
    m.setDraft("question");
    let mut request = submit(&mut m);
    for _ in 0..12 {
        finish_turn(&mut m, &request, "error", false);
        assert!(!m.asking());
        let retry = format!("ask/at/{}/retry", request["mid"]);
        let next = ask_command(&mut m, &retry);
        assert_eq!(next["cid"], 50);
        assert!(next["parentCid"].is_null() && next["parentMid"].is_null());
        assert_ne!(next["id"], request["id"]);
        assert_eq!(next["q"], "question");
        assert_eq!(m.conversation().unwrap().len(), 2);
        assert!(m.chatTurn(100).unwrap().follow);
        COMMANDS.with_borrow_mut(VecDeque::clear);
        m.act(&retry, 0);
        m.act("ask/retry", 0);
        finish_turn(&mut m, &request, "done", false);
        assert!(COMMANDS.with_borrow(VecDeque::is_empty));
        assert!(m.asking());
        assert_eq!(m.turn().unwrap().mid, next["mid"].as_i64().unwrap());
        request = next;
    }
    finish_turn(&mut m, &request, "done", false);
    assert_eq!(m.turn().unwrap().answer, "answer");
    m.setDraft("after recovery");
    let follow = submit(&mut m);
    assert_eq!(follow["cid"], 50);
    assert!(follow["parentMid"].is_null());
}

#[test]
fn operation_retry_checks_the_selected_screen_and_time_even_under_a_wide_grant() {
    for (question, state) in [("/经过 前后变化", "done"), ("/经过+ 中途切换", "error")]
    {
        for (lane, at) in [(0, 190), (1, 140), (0, 140)] {
            let mut m = open_chat(json!([]), false, false);
            m.setDraft(question);
            let first = submit(&mut m);
            assert_eq!(first["lane"], 2);
            assert_eq!(first["cursorLane"], 0);
            assert_eq!(first["at"], 140);
            finish_turn(&mut m, &first, state, false);
            m.player.lane = lane;
            m.player.pos = at;
            let retry = format!("ask/at/{}/retry", first["mid"]);
            let next = if (lane, at) == (0, 140) {
                ask_command(&mut m, &retry)
            } else {
                COMMANDS.with_borrow_mut(VecDeque::clear);
                m.act(&retry, 0);
                assert!(!m.asking() && COMMANDS.with_borrow(VecDeque::is_empty));
                assert_eq!(m.ask.chatDraft, question);
                assert!(m.message.contains("屏幕和时刻"));
                submit(&mut m)
            };
            assert_eq!(next["q"], question);
            assert_eq!(next["cursorLane"], lane);
            assert_eq!(next["at"], at);
            assert_ne!(next["mid"], first["mid"]);
        }
    }
    // A pin keeps its own target even if the camera was already elsewhere.
    let mut pinned = open_chat(json!([]), false, false);
    pinned.act("ask/attach", 0);
    pinned.act("ask/pin", 0);
    pinned.player.lane = 1;
    pinned.player.pos = 210;
    pinned.setDraft("/经过 前后变化");
    let first = submit(&mut pinned);
    finish_turn(&mut pinned, &first, "error", false);
    let next = ask_command(&mut pinned, "ask/retry");
    assert_eq!(next["cursorLane"], 0);
    assert_eq!(next["at"], 140);

    // A sentence mentioning the command remains an ordinary question.
    let mut m = open_chat(json!([]), false, false);
    m.setDraft("解释一下 /经过+");
    let first = submit(&mut m);
    finish_turn(&mut m, &first, "error", false);
    m.player.lane = 1;
    m.player.pos = 190;
    let next = ask_command(&mut m, "ask/retry");
    assert_eq!(next["q"], first["q"]);
    assert_eq!(next["cursorLane"], 1);
    assert_eq!(next["at"], 190);
}

#[test]
fn queued_operation_text_cannot_turn_the_follow_camera_into_a_retry_target() {
    let mut m = open_chat(json!([]), false, false);
    m.setDraft("先查主屏");
    let first = submit(&mut m);
    m.update(&json!({"type":"ask","id":first["id"],"state":"working","liveInput":true}));
    m.setDraft("/经过+ 刚才切换了什么");
    m.act("ask/queue", 0);
    let next = m.ask.chatPending[0].inputId;
    m.player.lane = 1;
    m.update(&json!({
        "type":"ask","state":"working","id":first["id"],"cid":first["cid"],
        "mid":next,"q":"/经过+ 刚才切换了什么","mode":"follow","accepted":[next],
        "priorTurns":[{"mid":first["mid"],"q":"先查主屏","text":"已查"}]
    }));
    assert_eq!(m.turn().unwrap().startLane, 1);
    finish_turn(&mut m, &first, "done", false);
    COMMANDS.with_borrow_mut(VecDeque::clear);
    m.act("ask/retry", 0);
    assert!(!m.asking() && COMMANDS.with_borrow(VecDeque::is_empty));
    assert_eq!(m.ask.chatDraft, "/经过+ 刚才切换了什么");
}

#[test]
fn retry_a_saved_answer_forks_once_and_keeps_its_prefix_until_commit() {
    let mut m = open_chat(
        json!([{"mid":100,"scope":"today","q":"first","text":"saved"}]),
        false,
        false,
    );
    m.setDraft("saved question");
    let saved = submit(&mut m);
    finish_turn(&mut m, &saved, "done", false);
    let mut request = ask_command(&mut m, "ask/retry");
    let child = request["cid"].clone();
    assert_ne!(child, 50);
    for (state, unsaved) in [("error", false), ("done", true), ("error", false)] {
        assert_eq!(request["cid"], child);
        assert_eq!(request["parentCid"], 50);
        assert_eq!(request["parentMid"], 100);
        finish_turn(&mut m, &request, state, unsaved);
        request = ask_command(&mut m, "ask/retry");
    }
    assert_eq!(request["cid"], child);
    assert_eq!(request["parentCid"], 50);
    assert_eq!(request["parentMid"], 100);
    finish_turn(&mut m, &request, "done", false);
    m.setDraft("after recovery");
    let follow = submit(&mut m);
    assert_eq!(follow["cid"], child);
    assert!(follow["parentCid"].is_null() && follow["parentMid"].is_null());
}

#[test]
fn editing_a_pending_branch_uses_the_persisted_prefix_for_pages_draft_and_send() {
    let mut m = open_chat(
        json!([
            {"mid":100,"q":"first","text":"saved"},
            {"mid":101,"q":"second","text":"saved"},
            {"mid":102,"q":"third","text":"saved"}
        ]),
        false,
        false,
    );
    m.act("ask/edit", 0);
    m.setDraft("rewrite third");
    let branch = submit(&mut m);
    finish_turn(&mut m, &branch, "error", false);
    m.chatFetch(m.ask.chatCid, 0, -1);
    let page = last_command();
    assert_eq!(page["before"], 100);
    assert_eq!(page["parentCid"], 50);
    assert_eq!(page["parentMid"], 101);
    m.act("ask/at/101/edit", 0);
    m.setDraft("rewrite second");
    m.saveDraft(false);
    let draft = last_command();
    assert_eq!(draft["op"], "draft");
    assert_ne!(draft["cid"], branch["cid"]);
    assert_eq!(draft["parentCid"], 50);
    assert_eq!(draft["parentMid"], 100);
    let request = submit(&mut m);
    assert_eq!(request["cid"], draft["cid"]);
    assert_eq!(request["parentCid"], 50);
    assert_eq!(request["parentMid"], 100);
    m.update(&json!({
        "type":"chatStore","op":"load","cid":branch["cid"],"request":page["request"],
        "before":100,"turns":[{"mid":90,"q":"late","text":"stale"}]
    }));
    assert!(m.asking() && m.chatTurn(90).is_none());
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
fn composer_usage_updates_once_per_answer_while_details_follow_each_request() {
    let mut m = open_chat(
        json!([{"mid":100,"q":"first","text":"answer","contextUsed":4096,
                "contextMax":8192,"contextReported":true,"contextTurns":0}]),
        false,
        false,
    );
    m.setDraft("follow up");
    let request = submit(&mut m);
    assert_eq!(m.completedMeter().unwrap().mid, 100);
    let (_, waiting) = Ui::askContextDetails(&m).unwrap();
    assert!(waiting.contains("等待") && waiting.contains("50%"));
    for (used, reported, label) in [
        (512, false, "≈6.3%"),
        (6144, true, "75%"),
        (2048, true, "25%"),
    ] {
        m.update(&json!({
            "type":"ask","id":request["id"],"state":"working","contextUsed":used,
            "contextMax":8192,"contextReported":reported,"contextTurns":1
        }));
        assert_eq!(m.completedMeter().unwrap().usageLabel(), "50%");
        assert_eq!(m.chatMeter().unwrap().usageLabel(), label);
        let (title, details) = Ui::askContextDetails(&m).unwrap();
        assert!(title.contains("本次") && details.contains(label));
        assert!(details.contains("上次") && details.contains("50%"));
    }
    m.update(&json!({
        "type":"ask","id":request["id"],"state":"done","text":"answer",
        "contextUsed":1024,"contextMax":8192,"contextReported":true,"contextTurns":1
    }));
    assert_eq!(m.completedMeter().unwrap().usageLabel(), "12.5%");
    let (_, details) = Ui::askContextDetails(&m).unwrap();
    assert!(details.contains("12.5%") && !details.contains("50%"));
}

#[test]
fn first_request_and_failed_followup_keep_interim_usage_in_details_only() {
    let mut m = open_chat(json!([]), false, false);
    m.setDraft("first");
    let first = submit(&mut m);
    assert!(m.completedMeter().is_none());
    assert!(Ui::askContextDetails(&m).unwrap().1.contains("等待"));
    m.update(&json!({
        "type":"ask","id":first["id"],"state":"working",
        "contextUsed":300,"contextMax":1000,"contextTurns":0
    }));
    assert!(m.completedMeter().is_none());
    assert!(Ui::askContextDetails(&m).unwrap().1.contains("≈30%"));
    m.update(&json!({
        "type":"ask","id":first["id"],"state":"done","text":"answer",
        "contextUsed":400,"contextMax":1000,"contextReported":true,"contextTurns":0
    }));
    m.setDraft("follow up");
    let next = submit(&mut m);
    m.update(&json!({
        "type":"ask","id":next["id"],"state":"working","contextUsed":800,
        "contextMax":1000,"contextReported":true,"contextTurns":1
    }));
    finish_turn(&mut m, &next, "error", false);
    assert_eq!(m.completedMeter().unwrap().usageLabel(), "40%");
    let (title, details) = Ui::askContextDetails(&m).unwrap();
    assert!(title.contains("未完成") && details.contains("80%") && details.contains("40%"));
    ask_command(&mut m, "ask/retry");
    assert!(!Ui::askContextDetails(&m).unwrap().1.contains("80%"));
    m.act("ask/stop", 0);
    assert_eq!(m.completedMeter().unwrap().usageLabel(), "40%");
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
    assert_eq!(m.completedMeter().unwrap().mid, 100);
    assert_eq!(submit(&mut m)["parentMid"], 100);
    assert_eq!(m.completedMeter().unwrap().mid, 100);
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
    m.update(&json!({"type":"ask","id":branch["id"],"state":"working","liveInput":true}));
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

#[test]
fn restored_failure_needs_confirmation_and_uses_same_path_for_draft_and_resend() {
    let mut m = open_chat(json!([]), false, false);
    m.chatFetch(51, 0, 0);
    m.update(&json!({
        "type":"chatStore","op":"load","cid":51,"request":m.ask.chatLoad,
        "parentCid":50,"parentMid":100,
        "turns":[{"mid":100,"scope":"today","q":"a","text":"b"}],
        "active":{"id":200,"mid":200,"cid":51,"state":"working","q":"retry me","scope":"today"}
    }));
    m.update(&json!({"type":"ask","id":200,"cid":51,"state":"error","text":"expired"}));
    COMMANDS.with_borrow_mut(VecDeque::clear);
    m.act("ask/retry", 0);
    assert!(!m.asking() && COMMANDS.with_borrow(VecDeque::is_empty));
    assert_eq!(m.ask.chatDraft, "retry me");
    assert_eq!(m.ask.chatEdit, 0);
    m.saveDraft(false);
    let draft = last_command();
    assert_eq!(draft["op"], "draft");
    let request = submit(&mut m);
    for command in [draft, request] {
        assert_eq!(command["cid"], 51);
        assert_eq!(command["parentCid"], 50);
        assert_eq!(command["parentMid"], 100);
    }
    assert_eq!(m.conversation().unwrap().len(), 2);
}

#[test]
fn older_page_cursor_never_references_a_local_failure() {
    let mut m = open_chat(json!([]), false, false);
    m.setDraft("failed question");
    let first = submit(&mut m);
    finish_turn(&mut m, &first, "error", false);
    m.setDraft("saved question");
    let next = submit(&mut m);
    finish_turn(&mut m, &next, "done", false);
    m.chatFetch(50, 0, -1);
    assert_eq!(last_command()["before"], next["mid"]);
}

#[test]
fn failed_pending_draft_save_does_not_uncommit_the_answer() {
    let mut m = open_chat(
        json!([{"mid":100,"q":"first","text":"saved"},{"mid":101,"q":"second","text":"old"}]),
        false,
        false,
    );
    m.act("ask/edit", 0);
    m.setDraft("edited");
    let branch = submit(&mut m);
    m.update(&json!({"type":"ask","id":branch["id"],"state":"working","liveInput":true}));
    m.setDraft("follow-up");
    m.act("ask/queue", 0);
    let id = m.ask.chatPending[0].inputId;
    m.update(&json!({
        "type":"askRejected","id":branch["id"],"cid":branch["cid"],"inputId":id,"q":"follow-up"
    }));
    m.update(&json!({
        "type":"ask","id":branch["id"],"cid":branch["cid"],"state":"done","text":"saved",
        "pendingUnsaved":true
    }));
    let answer = m.turn().unwrap();
    assert!(answer.done && !answer.unsaved);
    assert!(m.message.contains("待发消息未能保存"));
    assert_eq!(m.ask.chatDraft, "follow-up");
    let next = submit(&mut m);
    assert_eq!(next["cid"], branch["cid"]);
    assert!(next["parentCid"].is_null() && next["parentMid"].is_null());
}

#[test]
fn cold_draft_requires_fresh_scope_review_even_after_cancel_with_direct_send() {
    let mut m = open_chat(json!([]), false, false);
    m.chatFetch(51, 0, 0);
    m.update(
        &json!({"type":"chatStore","op":"load","cid":51,"request":m.ask.chatLoad,
            "turns":[{"mid":10,"scope":"all","q":"old","text":"answer"}],
            "draft":"try again"
        }),
    );
    assert_eq!(m.ask.chatDraft, "try again");
    for pass in 0..2 {
        let r = submit(&mut m);
        assert_eq!(r["reviewDraft"], true);
        assert_eq!(r["image"], false);
        assert_eq!(r["consent"], false);
        assert!(m.turn().unwrap().awaitingConsent);
        if pass == 1 {
            COMMANDS.with_borrow_mut(VecDeque::clear);
            m.setDraft("do not send yet");
            for action in ["ask/send", "ask/queue", "ask/steer"] {
                m.act(action, 0);
            }
            assert_eq!(m.ask.chatDraft, "do not send yet");
            assert!(COMMANDS.with_borrow(VecDeque::is_empty));
            m.setDraft("");
        }
        m.update(&json!({"type":"ask","id":r["id"],"cid":51,"state":"confirm","text":"review","canRemember":false}));
        if pass == 0 {
            m.act("ask/stop", 0);
            assert_eq!(m.ask.chatDraft, "try again");
        } else {
            let approved = ask_command(&mut m, "ask/allow");
            assert_eq!(approved["reviewDraft"], true);
            assert_eq!(approved["id"], r["id"]);
            assert_eq!(approved["consent"], true);
            finish_turn(&mut m, &r, "done", false);
        }
    }
    m.setDraft("follow up");
    assert!(submit(&mut m)["reviewDraft"].is_null());
}

#[test]
fn cancelling_an_edited_question_orders_the_clear_after_its_autosave() {
    let mut m = open_chat(
        json!([{"mid":100,"scope":"today","q":"original","text":"saved"}]),
        false,
        false,
    );
    m.act("ask/at/100/edit", 0);
    m.setDraft("updated");
    m.saveDraft(false);
    let saved = last_command();
    m.act("ask/editCancel", 0);
    let clear = last_command();
    assert_eq!(clear["cid"], saved["cid"]);
    assert_eq!(clear["draft"], "");
    assert!(clear["issued"].as_i64().unwrap() > saved["issued"].as_i64().unwrap());
}

#[test]
fn stop_keeps_unfinished_question_and_newer_draft_through_close() {
    for confirm in [false, true] {
        let mut m = open_chat(json!([]), false, confirm);
        m.setDraft("first");
        let req = submit(&mut m);
        if confirm {
            m.update(&json!({"type":"ask","id":req["id"],"state":"confirm","text":"OK?"}));
            m.act("ask/allow", 0);
        }
        m.update(&json!({"type":"ask","id":req["id"],"state":"working"}));
        m.setDraft("second");
        m.act("ask/stop", 0);
        assert_eq!(m.ask.chatDraft, "first\nsecond");
        m.suspendAsk();
        assert_eq!(last_command()["draft"], "first\nsecond");
    }
}

fn quoted_turns() -> Value {
    json!([
        {"mid":100,"scope":"all","q":"源头？","text":"先前结论",
         "searched":true,"searches":2,"refs":[
             {"lane":0,"at":155,"start":145,"app":"Editor","text":"first"},
             {"lane":1,"at":155,"start":120,"app":"Editor","text":"private-source"}
         ]},
        {"mid":101,"scope":"week","q":"另一个话题","text":"最近一条"}
    ])
}

#[test]
fn ask_from_source_pins_the_selected_frame_without_copying_or_sending_private_text() {
    let mut m = open_chat(quoted_turns(), false, false);
    m.player.pos = 311;
    m.player.lane = 0;
    COMMANDS.with_borrow_mut(VecDeque::clear);
    m.act("ask/at/100/continue/1", 0);
    assert!(COMMANDS.with_borrow(VecDeque::is_empty));
    assert!(m.ask.chatAttached && !m.ask.chatImage && m.ask.chatNearbyText);
    assert_eq!((m.player.pos, m.player.lane), (311, 0));
    assert_eq!((m.ask.imageAt, m.ask.imageLane), (155, 1));
    assert_eq!(
        m.ask.chatDraft,
        "请从这条引用核实，当时能确认什么，哪些还不能确定？"
    );
    m.player.pos = 398;
    m.timeline.thumbKeys.clear();
    m.setDraft("后来完成了吗？");
    let request = submit(&mut m);
    assert_eq!(request["scope"], "week");
    assert_eq!(request["referenceMid"], 100);
    assert_eq!(request["referenceStart"], 120);
    assert_eq!(request["at"], 155);
    assert_eq!(request["cursorLane"], 1);
    assert_eq!(request["lane"], 1);
    assert_eq!(request["textOnly"], true);
    assert_eq!(request["image"], false);
    assert!(!request.to_string().contains("private-source"));
    assert!(!request.to_string().contains("先前结论"));
    finish_turn(&mut m, &request, "error", false);
    let retry = ask_command(&mut m, "ask/retry");
    for k in [
        "referenceMid",
        "referenceStart",
        "at",
        "lane",
        "cursorLane",
        "scope",
        "textOnly",
        "image",
    ] {
        assert_eq!(request[k], retry[k], "{k}");
    }
    assert_eq!(retry["cid"], 50);
    assert_eq!(m.conversation().unwrap().len(), 3);
    finish_turn(&mut m, &retry, "done", false);
    assert!(m.ask.chatReference.is_none() && !m.ask.chatAttached);
    m.setDraft("明天有什么安排？");
    let next = submit(&mut m);
    assert!(next.get("referenceMid").is_none() && next.get("referenceStart").is_none());
    assert_eq!(next["scope"], "week");
}

#[test]
fn duplicates_merge_without_collapsing_screens_or_losing_anchor_positions() {
    let mut data = quoted_turns();
    let mut refs = data[0]["refs"].as_array().unwrap().clone();
    refs.insert(1, refs[0].clone());
    refs[0]["text"] = json!("");
    data[0]["refs"] = json!(refs);
    data[0]["anchors"] = json!([{"offset":2,"ref":0},{"offset":2,"ref":1},{"offset":2,"ref":2},{"offset":4,"ref":1}]);
    let m = open_chat(data, false, false);
    let turn = m.chatTurn(100).unwrap();
    assert_eq!(turn.refs.len(), 2);
    assert_eq!(turn.refs[0].text, "first");
    assert_eq!(turn.refs[1].lane, 1);
    assert_eq!(turn.anchors, [(2, 0), (2, 1), (4, 0)]);
}

#[test]
fn references_do_not_overwrite_drafts_or_silently_rebind_after_expiry() {
    let mut m = open_chat(quoted_turns(), false, false);
    m.setDraft("已有草稿");
    m.act("ask/at/100/continue/1", 0);
    assert_eq!(m.ask.chatDraft, "已有草稿");
    assert!(m.ask.chatReference.is_none());
    m.setDraft("");
    m.act("ask/at/100/continue/99", 0);
    assert!(m.ask.chatReference.is_none());
    m.act("ask/at/100/continue/1", 0);
    assert!(m.ask.chatReference.is_some());
    m.timeline.first = 190;
    COMMANDS.with_borrow_mut(VecDeque::clear);
    m.act("ask/send", 0);
    assert!(COMMANDS.with_borrow(VecDeque::is_empty));
    assert!(!m.asking() && m.message.contains("引用"));
    m.act("ask/detach", 0);
    assert!(!m.ask.chatAttached && m.ask.chatReference.is_none());
    assert!(!m.ask.chatDraft.is_empty());
    m.setDraft("改问今天的计划");
    let request = submit(&mut m);
    assert!(request.get("referenceMid").is_none() && request.get("referenceStart").is_none());
}

#[test]
fn here_source_requires_review_even_if_direct_text_is_enabled() {
    let mut q = quoted_turns();
    q[1]["scope"] = json!("here");
    q[1]["at"] = json!(298);
    q[1]["lane"] = json!(1);
    let mut m = open_chat(q, false, false);
    m.act("ask/at/100/continue/1", 0);
    assert!(!m.asking());
    assert!(m.message.contains("15 分钟"));
    let req = submit(&mut m);
    assert_eq!(req["scope"], "here");
    assert_eq!(req["at"], 155);
    assert!(m.turn().unwrap().awaitingConsent);
    assert_eq!(req["textOnly"], true);
    assert_eq!(req["image"], false);
    m.cancelAsk();
    assert!(m.ask.chatReference.is_some());
    m.resetChat();
    assert!(m.ask.chatReference.is_none());
}

#[test]
fn cooldown_repeated_clicks_do_not_queue_requests_and_one_retry_preserves_thread() {
    let mut m = open_chat(quoted_turns(), false, false);
    m.setDraft("继续");
    let first = submit(&mut m);
    m.update(
        &json!({"type":"ask","state":"error","id":first["id"],"cid":50,
        "retryAfterMs":60_000,"text":"模型服务限流或暂时繁忙，请在 60 秒后重试。"}),
    );
    let until = m.turn().unwrap().retryUntil.unwrap();
    assert_eq!(m.askRetryWake(until - 2150., until - 2110.), Some(110));
    assert_eq!(m.askRetryWake(until - 2150., until - 1990.), Some(0));
    assert_eq!(m.askRetryWake(until - 100., until), Some(0));
    assert_eq!(m.askRetryWake(until, until + 5.), None);
    assert_eq!(m.turn().unwrap().retrySeconds(until - 1.), 1);
    m.ask.chatOpen = false;
    assert_eq!(m.askRetryWake(until - 50., until - 10.), None);
    m.ask.chatOpen = true;
    COMMANDS.with_borrow_mut(VecDeque::clear);
    for _ in 0..100 {
        m.act("ask/retry", 0);
    }
    assert!(COMMANDS.with_borrow(VecDeque::is_empty));
    assert_eq!(m.ask.chatEdit, 0);
    assert_eq!(m.ask.chatCid, 50);
    assert_eq!(m.conversation().unwrap().len(), 3);
    m.turnMut().unwrap().retryUntil = Some(ms() - 1.);
    let next = ask_command(&mut m, "ask/retry");
    assert_eq!(next["q"], "继续");
    assert_eq!(next["cid"], 50);
    assert_ne!(next["id"], first["id"]);
    assert_eq!(m.conversation().unwrap().len(), 3);
}

#[test]
fn condensed_trace_retains_individual_times_and_never_counts_distinct_frames_from_hits() {
    let mut m = open_chat(quoted_turns(), false, false);
    m.setDraft("核实记录");
    let request = submit(&mut m);
    let steps = vec![
        "查看时刻文字 · 14:05:00 · 屏幕 1 · 1 条 · 7 ms",
        "查看时刻文字 · 14:05:01 · 屏幕 1 · 1 条 · 复用 1 · 3 ms",
        "查看时刻文字 · 14:05:02 · 2 条 · 复用 1 · 10 ms",
        "检索「复用 77」 · 2 条 · 11 ms",
    ];
    m.update(
        &json!({"type":"ask","state":"working","id":request["id"],"cid":50,
        "text":"正在核实","activity":steps}),
    );
    let t = m.turn().unwrap();
    assert_eq!(
        t.traceSummary,
        "读取文字 3 次  ·  复用 2 条  ·  最近 14:05:02"
    );
    assert!(!t.expanded);
    m.act("ask/trace", 0);
    let t = m.turn().unwrap();
    assert!(t.expanded);
    assert_eq!(t.activity, steps);
}

#[test]
fn supplements_wait_for_the_host_even_after_approving_a_one_shot_request() {
    for reference in [true, false] {
        let mut turns = quoted_turns();
        turns[1]["scope"] = json!("here");
        turns[1]["at"] = json!(298);
        turns[1]["lane"] = json!(1);
        let mut m = open_chat(turns, false, false);
        if reference {
            m.act("ask/at/100/continue/1", 0);
        } else {
            m.setDraft("请回顾后台关注命中");
        }
        let r = submit(&mut m);
        assert!(!m.canSupplement());
        m.update(&json!({"type":"ask","id":r["id"],"state":"confirm","text":"仅本次授权","canRemember":false}));
        ask_command(&mut m, "ask/allow");
        assert!(!m.canSupplement());
        m.update(&json!({"type":"ask","id":r["id"],"state":"working","liveInput":false}));
        m.update(&json!({"type":"ask","id":r["id"],"state":"working","partial":"正在检查"}));
        assert!(m.cfg.directTextEnabled && !m.canSupplement());
        m.setDraft("别漏掉这条");
        COMMANDS.with_borrow_mut(VecDeque::clear);
        for action in ["ask/send", "ask/queue", "ask/steer"] {
            m.act(action, 0);
        }
        assert!(COMMANDS.with_borrow(VecDeque::is_empty));
        assert!(m.ask.chatPending.is_empty());
        assert_eq!(m.ask.chatDraft, "别漏掉这条");
    }
}

#[test]
fn live_navigation_starts_on_tool_results_and_playhead_input_wins_until_resume() {
    let mut m = open_chat(json!([]), false, false);
    m.setDraft("两块屏幕上分别显示了什么？");
    let request = submit(&mut m);
    let a = json!({"lane":1,"at":350,"start":340,"kind":"inspect","bounds":[1400,1200,4600,5300],"crop":true});
    let b = json!({"lane":0,"at":220,"start":220,"kind":"text"});
    let working = |focus: &Value| json!({"type":"ask","id":request["id"],"cid":50,"state":"working","focus":focus,"stages":["我先对比两块屏幕。"]});
    m.update(&working(&a));
    m.update(&working(&a));
    assert_eq!(m.turn().unwrap().trail.len(), 1);
    assert!(m.asking() && m.ask.nav.enabled);
    assert_eq!((m.player.lane, m.player.pos), (1, 350));
    m.act("seek", 174);
    m.update(&working(&b));
    assert_eq!(m.player.pos, 174);
    assert!(m.ask.nav.paused && m.followDelay().is_none());
    m.act("ask/trackResume", 0);
    assert_eq!((m.player.lane, m.player.pos), (0, 220));
    m.act("ask/trackReturn", 0);
    assert_eq!((m.player.lane, m.player.pos), (0, 140));
    m.update(&json!({"type":"ask","state":"done","id":request["id"],"cid":50,"searched":true,
        "trail":[a,b],"text":"已核对。","memoryUsed":1,"memoryHints":[{"text":"先看主屏","kind":"preference"}]}));
    assert_eq!(m.player.pos, 140);
    assert_eq!(m.turn().unwrap().stages, ["我先对比两块屏幕。"]);
    assert_eq!(m.turn().unwrap().memoryHints, ["偏好\n先看主屏"]);
    m.act("ask/usedMemory", 0);
    assert_eq!(m.ask.chatPop, "memory");
    m.act("ask/dismiss", 0);
    COMMANDS.with_borrow_mut(VecDeque::clear);
    m.act("ask/replay", 0);
    assert_eq!((m.player.lane, m.player.pos), (1, 350));
    assert!(COMMANDS.with_borrow(VecDeque::is_empty));
}

#[test]
fn reopened_trail_rejects_invalid_geometry_and_reused_timestamps() {
    let mark = json!({"lane":1,"at":220,"start":200,"bounds":[100,200,3000,4000],"crop":true,"kind":"inspect"});
    let mut m = open_chat(
        json!([{"mid":10,"q":"q","text":"answer","searched":true,
        "trail":[{"lane":2,"at":220,"start":200},{"lane":0,"at":220,"start":0},
            {"lane":0,"at":220,"start":200,"bounds":[-1,2,3,4]},mark],
        "views":vec![mark.clone();25],"stages":["去核对。","去核对。","已经定位。"]}]),
        false,
        false,
    );
    let t = m.turn().unwrap();
    assert_eq!(t.stages, ["去核对。", "已经定位。"]);
    assert_eq!((t.views.len(), t.trail.len()), (24, 1));
    m.timeline.timelineReady = true;
    m.timeline.runs[1] = vec![Segment {
        a: 10,
        b: 500,
        app: "sample".into(),
    }];
    m.timeline.times[1] = vec![10, 210];
    m.act("ask/replay", 0);
    assert_eq!(m.player.pos, 140);
    assert!(m.ask.nav.paused);
}

#[test]
fn crop_consent_is_bound_to_the_selected_frame_and_steering_only_appends_text() {
    let crop = follow::Focus {
        lane: 0,
        at: 140,
        start: 130,
        bounds: [800, 2000, 4400, 6000],
        kind: follow::Visit::Inspect,
    };
    let mut m = open_chat(json!([]), false, false);
    m.setDraft("现有草稿");
    m.applyRegion(crop, false);
    assert_eq!(m.ask.chatDraft, "现有草稿");
    let request = submit(&mut m);
    assert_eq!(request["selection"], crop.selection());
    assert_eq!(request["image"], true);
    assert_eq!(request["consent"], false);
    m.update(
        &json!({"type":"ask","state":"confirm","id":request["id"],"cid":50,"text":"核对圈选范围"}),
    );
    let allowed = ask_command(&mut m, "ask/allow");
    assert_eq!(allowed["selection"], request["selection"]);
    assert_eq!(allowed["consent"], true);

    let mut steer = open_chat(json!([]), false, false);
    steer.setDraft("问题");
    let q = submit(&mut steer);
    steer.update(&json!({"type":"ask","state":"working","liveInput":true,"id":q["id"],"cid":50}));
    steer.setDraft("只看标题");
    COMMANDS.with_borrow_mut(VecDeque::clear);
    steer.applyRegion(crop, true);
    assert!(COMMANDS.with_borrow(VecDeque::is_empty));
    assert!(!steer.ask.chatImage && steer.ask.chatDraft.starts_with("只看标题\n"));
    steer.act("ask/steer", 0);
    let input = last_command();
    assert_eq!(input["mode"], "steer");
    assert!(input.get("image").is_none() && input.get("selection").is_none());
    assert!(input["q"].str().contains("8.0%"));
}

#[test]
fn fast_local_search_and_sample_are_visible_before_done_and_respect_manual_control() {
    let mut m = open_chat(json!([]), false, false);
    m.setDraft("时间轴上找这两个文件");
    let request = submit(&mut m);
    let a = json!({"kind":"match","lane":0,"at":222,"start":220});
    let b = json!({"kind":"sample","lane":1,"at":342,"start":340});
    let event = json!({"type":"ask","id":request["id"],"cid":50,"state":"working","focusSeq":2,"focusLead":[a],"focus":b});
    m.update(&event);
    assert!(m.asking());
    assert_eq!((m.player.lane, m.player.pos), (0, 222));
    let turn = m.turn().unwrap();
    assert_eq!(turn.trail.len(), 2);
    assert_eq!(turn.trail[0].label(), "检索命中");
    assert_eq!(turn.trail[1].label(), "时间轴抽样");
    assert!(m.followDelay().is_some());
    m.update(&event);
    assert_eq!(m.turn().unwrap().trail.len(), 2);
    assert_eq!(m.ask.nav.merged, 0);
    m.act("seek", 115);
    assert!(m.ask.nav.paused && m.followDelay().is_none());
    m.update(&json!({"type":"ask","id":request["id"],"cid":50,"state":"done","text":"已定位","searched":true,"trail":[a,b],"refs":[b],"reveal":0}));
    assert_eq!(m.player.pos, 115);
}

#[test]
fn opt_out_and_stale_grants_block_live_and_explicit_final_navigation() {
    for case in ["default", "off", "expired", "disabled"] {
        let mut m = open_chat(json!([]), false, false);
        if case == "off" {
            m.act("ask/track", 0);
        }
        m.setDraft("帮我定位原文");
        let request = submit(&mut m);
        if case == "expired" {
            m.cfg.configRevision += 1;
        }
        if case == "disabled" {
            m.cfg.historyTools = false;
        }
        let item = json!({"kind":"match","lane":1,"at":282,"start":280});
        m.update(&json!({"type":"ask","id":request["id"],"cid":50,"state":"working","focus":item}));
        let expected = if case == "default" {
            (1, 282)
        } else {
            (0, 140)
        };
        assert_eq!((m.player.lane, m.player.pos), expected, "{case}");
        let selected = json!({"lane":0,"at":260,"start":250});
        m.update(&json!({"type":"ask","id":request["id"],"cid":50,"state":"done","text":"这里","searched":true,"refs":[selected],"reveal":0}));
        assert_eq!(
            m.player.pos,
            if case == "default" { 260 } else { 140 },
            "{case}"
        );
        assert!(m.followDelay().is_none());
    }
}

#[test]
fn reopened_live_worker_can_follow_without_regranting_retry_or_ignoring_config_changes() {
    for late in [false, true] {
        let mut m = open_chat(json!([]), false, false);
        if late {
            m.cfg.providerLoaded = false;
            m.cfg.historyTools = false;
        }
        m.chatFetch(51, 0, 0);
        let hit = json!({"kind":"match","lane":1,"at":350,"start":340});
        m.update(&json!({
            "type":"chatStore","op":"load","cid":51,"request":m.ask.chatLoad,"turns":[],
            "active":{"id":200,"mid":200,"cid":51,"state":"working","q":"find","scope":"today","focus":hit}
        }));
        if late {
            assert_eq!(m.player.pos, 140);
            m.update(&json!({"type":"modelConfig","enabled":true,"tools":true,"model":"fixture"}));
        }
        assert!(m.asking());
        assert_eq!((m.player.lane, m.player.pos), (1, 350));
        assert_eq!(m.turn().unwrap().revision, -1);
        m.act("seek", 174);
        m.act("ask/trackResume", 0);
        assert_eq!(m.player.pos, 350);
        m.update(&json!({"type":"modelSaved","enabled":true,"tools":true,"model":"fixture"}));
        m.update(&json!({"type":"ask","id":200,"cid":51,"state":"working",
            "focus":{"kind":"text","lane":0,"at":220,"start":220}}));
        m.act("ask/trackResume", 0);
        assert_eq!(m.player.pos, 350);
        assert!(m.followDelay().is_none());
    }
}

#[test]
fn in_flight_view_does_not_count_as_a_receipt_or_restart_the_camera() {
    for ok in [false, true] {
        let mut m = open_chat(json!([]), false, false);
        m.setDraft("放大看标题");
        let req = submit(&mut m);
        let hit = json!({"kind":"text","lane":0,"at":200,"start":200});
        let crop = json!({"kind":"inspect","lane":0,"at":200,"start":200,"crop":true,"bounds":[100,200,4500,6000]});
        let mut j = json!({"type":"ask","id":req["id"],"state":"working","focus":hit,"focusSeq":1});
        m.update(&j);
        j["focusPreview"] = json!([crop]);
        j["previewSeq"] = json!(1);
        m.update(&j);
        m.update(&j);
        assert_eq!(m.turn().unwrap().trail.len(), 1);
        assert!(m.turn().unwrap().visibleStep().unwrap().focus.cropped());
        assert!(m.followStep().unwrap().focus.cropped() && m.followDelay().is_none());
        m.act("ask/trackPause", 0);
        m.act("ask/trackResume", 0);
        assert!(m.followStep().unwrap().focus.cropped());
        if ok {
            m.update(
                &json!({"type":"ask","id":req["id"],"state":"working","focusSeq":2,"focus":crop}),
            );
            assert!(m.followDelay().is_none());
            assert_eq!(m.turn().unwrap().trail.len(), 2);
            assert_eq!(m.followStep().unwrap().i, 1);
        } else {
            m.update(&json!({"type":"ask","id":req["id"],"state":"error","text":"模型连接中断"}));
            assert_eq!(m.turn().unwrap().trail.len(), 1);
            assert!(m.followStep().is_none());
        }
        assert!(m.turn().unwrap().pendingView.is_none());
    }
}

#[test]
fn live_follow_and_generation_remain_bound_to_the_current_turn_after_history_trimming() {
    let mut m = open_chat(json!([]), false, false);
    let mut previous = 0;
    for round in 0..96 {
        m.setDraft(format!("核对第 {round} 轮的局部"));
        let request = submit(&mut m);
        let id = request["id"].as_i64().unwrap();
        assert_ne!(id, previous);
        let lane = round % 2;
        let at = 200 + round;
        let crop = json!({"kind":"inspect","lane":lane,"at":at,"start":at,
            "crop":true,"bounds":[1000,1000,5000,5000]});
        m.update(
            &json!({"type":"ask","state":"working","id":previous,"cid":50,
            "focus":{"kind":"text","lane":1,"at":380,"start":380},"outputTokens":900000}),
        );
        assert_eq!(m.turn().unwrap().outputTokens, 0);
        m.update(&json!({"type":"ask","id":id,"cid":50,"state":"working",
            "focusPreview":[crop],"previewSeq":1,"outputTokens":118,"outputEstimated":true,
            "tokensPerSecond":33.5}));
        let step = m
            .followStep()
            .expect("first region of each new turn must be live");
        assert_eq!(
            (step.focus.lane, step.focus.at),
            (lane as i32, i64::from(at))
        );
        assert!(m.turn().unwrap().trail.is_empty());
        assert_eq!(m.turn().unwrap().tokensPerSecond, Some(33.5));
        assert!(m.turn().unwrap().outputEstimated);
        m.update(
            &json!({"type":"ask","id":id,"cid":50,"state":"working","focus":crop,"focusSeq":1}),
        );
        assert!(m.followDelay().is_none() && m.turn().unwrap().outputTokens == 118);
        m.update(
            &json!({"type":"ask","id":id,"cid":50,"state":"done","text":"已核对",
            "searched":true,"trail":[crop],"outputTokens":115,"outputEstimated":false}),
        );
        let t = m.turn().unwrap();
        assert_eq!(t.outputTokens, 115);
        assert!(!t.outputEstimated && t.tokensPerSecond.is_none() && t.pendingView.is_none());
        assert_eq!(t.trail.len(), 1);
        assert!(m.conversation().unwrap().len() <= 64);
        previous = id;
    }
}

#[test]
fn live_subscription_coalesces_text_hits_but_a_crop_preempts_the_queue() {
    use crate::events::{diagnostics::Phase, Camera, Focus, Hub, Key};
    let mut m = open_chat(json!([]), false, false);
    m.setDraft("找到文件，然后放大");
    let req = submit(&mut m);
    let (tx, rx) = std::sync::mpsc::channel();
    let hub = Hub::new(
        Key {
            request: m.ask.chatId,
            cid: m.ask.chatCid,
            mid: m.turn().unwrap().mid,
            revision: 0,
        },
        Default::default(),
        move |wake| tx.send(wake).unwrap(),
        None,
    );
    let at = |x| Focus::read(&json!({"kind":"text","lane":0,"at":x,"start":x})).unwrap();
    for i in 1..=8 {
        hub.camera(
            Camera {
                committed: Some(at(200 + i)),
                confirmed_seq: i,
                ..Camera::default()
            },
            Phase::Selected,
        );
        m.consumeSignals(rx.try_recv().unwrap());
    }
    assert_eq!(m.player.pos, 201);
    assert_eq!(m.turn().unwrap().trail.len(), 8);
    assert!(m.followDelay().is_some());
    assert_eq!(m.ask.nav.merged, 6);
    let f = Focus::read(
        &json!({"kind":"inspect","lane":1,"at":350,"start":340,"bounds":[100,200,4500,6000]}),
    )
    .unwrap();
    hub.camera(
        Camera {
            committed: Some(at(208)),
            confirmed_seq: 8,
            preview_seq: 1,
            candidate: Some(f),
        },
        Phase::Preview,
    );
    m.consumeSignals(rx.try_recv().unwrap());
    assert_eq!(m.followStep().unwrap().focus, f);
    assert!(m.followDelay().is_none());
    assert_eq!(m.turn().unwrap().trail.len(), 8);
    m.act("seek", 115);
    assert!(m.canResumeFollow());
    hub.camera(
        Camera {
            committed: Some(f),
            confirmed_seq: 9,
            preview_seq: 1,
            candidate: None,
        },
        Phase::Delivered,
    );
    m.consumeSignals(rx.try_recv().unwrap());
    assert_eq!(m.player.pos, 115);
    m.act("ask/trackResume", 0);
    assert_eq!(m.player.pos, 350);
    assert_eq!(m.turn().unwrap().trail.len(), 9);
    finish_turn(&mut m, &req, "error", false);
    assert!(!m.canResumeFollow());
    assert!(m.followStep().is_none());
    m.act("ask/trackResume", 0);
    assert!(m.followStep().is_none());
}

#[test]
fn idle_or_failed_chat_never_offers_to_resume_a_missing_target() {
    let mut m = open_chat(json!([]), false, false);
    m.act("ask/toggle", 0);
    m.act("ask/toggle", 0);
    assert!(!m.canResumeFollow());
    m.setDraft("读取数据");
    let req = submit(&mut m);
    m.update(&json!({"type":"ask","id":req["id"],"cid":req["cid"],"state":"error","retryAfterMs":30000,"text":"服务繁忙"}));
    assert!(!m.canResumeFollow() && m.followStep().is_none());
}

#[test]
fn queued_follow_up_keeps_manual_control_but_not_the_previous_camera() {
    for manual in [false, true] {
        let mut m = open_chat(json!([]), false, false);
        m.setDraft("先找副屏记录");
        let req = submit(&mut m);
        let a = json!({"kind":"text","lane":1,"at":350,"start":340});
        let b = json!({"kind":"match","lane":0,"at":200,"start":200});
        for hit in [&a, &b] {
            m.update(
                &json!({"type":"ask","state":"working","id":req["id"],"cid":50,
                "liveInput":true,"focus":hit}),
            );
        }
        assert_eq!((m.player.lane, m.player.pos), (1, 350));
        assert!(m.followDelay().is_some());
        m.setDraft("再显示主屏原文");
        m.act("ask/queue", 0);
        let mid = m.ask.chatPending[0].inputId;
        if manual {
            m.act("seek", 175);
        }
        m.update(&json!({"type":"ask","id":req["id"],"cid":50,"mid":mid,
            "state":"working","mode":"follow","accepted":[mid],"q":"再显示主屏原文",
            "priorTurns":[{"mid":req["mid"],"q":"先找副屏记录","text":"找到",
                "searched":true,"trail":[a,b]}]}));
        assert_eq!(m.turn().unwrap().mid, mid);
        assert!(m.ask.nav.current.is_none() && m.ask.nav.retryFrame.is_none());
        assert!(m.followDelay().is_none() && m.ask.nav.hasReturn());
        assert_eq!(m.ask.nav.paused, manual);
        let target = json!({"lane":0,"at":250,"start":240});
        m.update(&json!({"type":"ask","id":req["id"],"cid":50,"mid":mid,
            "state":"done","text":"原文","searched":true,"refs":[target],"reveal":0}));
        if manual {
            assert_eq!((m.player.lane, m.player.pos), (1, 175));
            m.act("ask/trackResume", 0);
        }
        assert_eq!((m.player.lane, m.player.pos), (0, 250));
        m.act("ask/trackReturn", 0);
        assert_eq!((m.player.lane, m.player.pos), (0, 140));
    }
}

#[test]
fn cancelling_a_follow_up_never_resumes_the_previous_turn() {
    let mut m = open_chat(json!([]), false, false);
    m.setDraft("第一问");
    let req = submit(&mut m);
    m.update(&json!({"type":"ask","state":"done","id":req["id"],"cid":50,
        "text":"原文","searched":true,"trail":[{"lane":1,"at":350,"start":340}]}));
    assert_eq!(m.player.pos, 350);
    m.setDraft("第二问");
    submit(&mut m);
    m.act("seek", 175);
    m.act("ask/stop", 0);
    assert_eq!(m.turn().unwrap().q, "第一问");
    assert!(!m.canResumeFollow());
    m.act("ask/trackResume", 0);
    assert_eq!(m.player.pos, 175);
    m.act("ask/replay", 0);
    assert_eq!(m.player.pos, 350);
}
