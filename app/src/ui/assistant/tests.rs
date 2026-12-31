use super::*;

fn sent(action: &str) -> Value {
    let Some(Effect::Send(raw)) = COMMANDS.with_borrow_mut(VecDeque::pop_front) else {
        panic!("missing {action}")
    };
    let v: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(v["cmd"], "mcp");
    assert_eq!(v["action"], action);
    assert!(v["ticket"].is_i64());
    v
}
fn reply(m: &mut Model, v: &Value, enabled: bool, clients: Value) {
    m.update(
        &json!({"type":"mcp","ok":true,"ticket":v["ticket"],"clients":clients,"enabled":enabled}),
    );
}
fn start(enabled: bool, clients: Value) -> Model {
    COMMANDS.with_borrow_mut(VecDeque::clear);
    let mut m = Model {
        sheet: "settings".into(),
        ..Default::default()
    };
    m.act("mcp/open", 0);
    reply(&mut m, &sent("status"), enabled, clients);
    m
}
fn existing() -> Value {
    json!([{"id":"workbuddy","configured":true,"minutes":60,"screen":2,"app":"notepad","bookmarks":true,"ocr":false}])
}

#[test]
fn all_assistants_begin_with_activity_only_and_never_autogrant() {
    for (index, &(id, _)) in CLIENTS.iter().enumerate() {
        let mut m = start(false, json!([]));
        m.act(&format!("mcp/client/{index}"), 0);
        m.act("mcp/save", 0);
        assert!(COMMANDS.with_borrow(VecDeque::is_empty));
        m.act("mcp/power", 0);
        m.act("mcp/power", 0);
        let power = sent("enable");
        reply(&mut m, &power, true, json!([]));
        m.act(&format!("mcp/client/{index}"), 0);
        m.act("mcp/save", 0);
        m.act("mcp/save", 0);
        let out = sent(if id == "other" { "copy" } else { "connect" });
        assert_eq!(out["client"], id);
        assert_eq!(out["minutes"], 120);
        assert_eq!(out["screen"], 0);
        assert_eq!(out["app"], "");
        assert_eq!(out["ocr"], false);
        assert_eq!(out["bookmarks"], false);
        assert!(COMMANDS.with_borrow(VecDeque::is_empty));
    }
}
#[test]
fn permissions_are_per_assistant_and_cancel_never_persists() {
    let mut m = start(true, existing());
    m.act("mcp/client/1", 0);
    m.act("mcp/range/0", 0);
    m.act("mcp/screen/1", 0);
    m.act("mcp/ocr", 0);
    m.act("mcp/stars", 0);
    m.act("esc", 0);
    m.act("mcp/client/1", 0);
    m.act("mcp/save", 0);
    let out = sent("grant");
    assert_eq!(out["minutes"], 60);
    assert_eq!(out["screen"], 2);
    assert_eq!(out["app"], "notepad");
    assert_eq!(out["ocr"], false);
    assert_eq!(out["bookmarks"], true);
    reply(&mut m, &out, true, existing());
    m.act("mcp/client/0", 0);
    m.act("mcp/save", 0);
    let out = sent("connect");
    assert_eq!(out["app"], "");
    assert_eq!(out["bookmarks"], false);
    assert!(COMMANDS.with_borrow(VecDeque::is_empty));
}
#[test]
fn one_or_all_revoked_only_after_explicit_confirmation_even_while_disabled() {
    for all in [true, false] {
        let mut m = start(true, existing());
        m.act("mcp/power", 0);
        reply(&mut m, &sent("disable"), false, existing());
        if !all {
            m.act("mcp/client/1", 0)
        }
        let ask = if all { "mcp/all" } else { "mcp/disconnect" };
        m.act("mcp/save", 0);
        m.act(ask, 0);
        assert_eq!(m.focus, "mcp/back");
        m.act("esc", 0);
        m.act("mcp/confirm", 0);
        m.act(ask, 0);
        assert!(COMMANDS.with_borrow(VecDeque::is_empty));
        m.act("mcp/confirm", 0);
        let out = sent(if all { "disconnect_all" } else { "disconnect" });
        if !all {
            assert_eq!(out["client"], "workbuddy");
        }
    }
}
#[test]
fn stale_callbacks_and_failed_config_writes_never_replace_new_scopes() {
    let mut m = start(true, json!([]));
    m.act("mcp/client/1", 0);
    m.act("mcp/save", 0);
    let stale = sent("connect");
    m.act("esc", 0);
    m.act("mcp/open", 0);
    let fresh = sent("status");
    reply(&mut m, &stale, true, existing());
    m.act("mcp/client/1", 0);
    assert!(!m.cfg.links.ready);
    reply(&mut m, &fresh, true, json!([]));
    m.act("mcp/client/1", 0);
    m.act("mcp/screen/1", 0);
    m.act("mcp/range/3", 0);
    m.act("mcp/save", 0);
    let send = sent("connect");
    m.update(&json!({"type":"mcp","ticket":send["ticket"],"ok":false,"enabled":true,"clients":[],"message":"已有同名服务"}));
    assert!(m.cfg.links.failed && m.cfg.links.page == Page::Scope);
    m.act("mcp/save", 0);
    let retry = sent("connect");
    assert_eq!(retry["client"], "workbuddy");
    assert_eq!(retry["screen"], 1);
    assert_eq!(retry["minutes"], 480);
}
#[test]
fn no_overflow_or_partial_paste_in_exact_application_scope() {
    let mut ui = Ui {
        model: start(true, json!([])),
        ..Default::default()
    };
    ui.model.act("mcp/client/0", 0);
    ui.model.act("mcp/app", 0);
    assert!(ui.model.editingAssistant());
    ui.replaceQuery("C:\\Program Files\\editor.exe");
    ui.model.act("mcp/range/0", 0);
    ui.model.act("mcp/save", 0);
    assert!(COMMANDS.with_borrow(VecDeque::is_empty));
    assert!(ui.model.cfg.links.failed);
    ui.model.act("mcp/app", 0);
    ui.replaceQuery("🧩editor");
    ui.replaceQuery("\nchrome");
    ui.replaceQuery("z".repeat(97));
    assert_eq!(ui.model.editBuffer(), "🧩editor");
    ui.model.selecting = true;
    ui.replaceQuery("code.exe");
    ui.model.act("mcp/save", 0);
    assert_eq!(sent("connect")["app"], "code.exe");
}
#[test]
fn guide_can_defer_connection_but_never_enables_it() {
    for choice in ["tour/local", "tour/ask", "tour/assistant"] {
        COMMANDS.with_borrow_mut(VecDeque::clear);
        let mut m = Model {
            sheet: "welcome".into(),
            ..Default::default()
        };
        for op in [
            "tour",
            "tour/next",
            "tour/next",
            choice,
            "tour/next",
            "mcp/open",
            "mcp/power",
            "mcp/save",
        ] {
            m.act(op, 0)
        }
        assert!(COMMANDS.with_borrow(VecDeque::is_empty));
        assert_eq!(m.sheet, "welcome");
        let mut next = Model::default();
        next.firstSettings(m.cfg.links.welcome);
        assert_eq!(
            next.sheet,
            match choice {
                "tour/assistant" => "mcp",
                "tour/ask" => "model",
                _ => "-",
            }
        );
        assert!(COMMANDS.with_borrow(|queue| queue.iter().all(
            |e| matches!(e,Effect::Send(s) if !(s.contains("enable")||s.contains("connect")))
        )));
    }
}
#[test]
fn approved_navigation_requires_same_frame_window_and_idle_view() {
    let mut m = Model::default();
    m.update(
        &json!({"type":"timeline","times":[[20],[25]],"runs":[[20,35,0,"main"],[25,39,1,"sub"]]}),
    );
    let target = Seek {
        start: 25,
        ticket: 7,
        lane: 1,
        at: 25,
        window: 13,
        origin: (m.player.lane, m.player.pos),
    };
    m.applyAssistantSeek(13, target, false);
    m.applyAssistantSeek(14, target, true);
    m.applyAssistantSeek(
        13,
        Seek {
            start: 24,
            ..target
        },
        true,
    );
    m.ask.chatOpen = true;
    m.setDraft("尚未发送的草稿");
    m.applyAssistantSeek(13, target, true);
    assert_eq!((m.player.lane, m.player.pos), target.origin);
    m.ask.chatOpen = false;
    m.applyAssistantSeek(13, target, true);
    assert_eq!((m.player.lane, m.player.pos), (1, 25));
    assert_eq!(m.ask.chatDraft, "尚未发送的草稿");
    COMMANDS.with_borrow_mut(VecDeque::clear);
}
#[test]
fn late_assistant_reply_never_replaces_a_single_page_timeline() {
    let mut m = Model::default();
    m.update(&json!({"type":"timeline","times":[[20],[]],"runs":[[20,35,0,"main"]]}));
    m.requestWindow(25);
    let id = m.timeline.windowId;
    m.cfg.links.locating = Some(Seek {
        ticket: 7,
        lane: 0,
        start: 20,
        at: 25,
        window: id,
        origin: (m.player.lane, m.player.pos),
    });
    m.timeline.windowRequested = ms() - 10_001.;
    assert_eq!(m.assistantDelay(), Some(0));
    m.checkWindow();
    assert!(!m.timeline.waitingWindow && m.assistantDelay().is_none());
    m.update(&json!({"type":"timeline","windowId":id,"times":[[46],[]],"runs":[[46,74,0,"late"]]}));
    assert_eq!(m.frameAt(0, 25), 20);
    assert_eq!(m.player.pos, 34);
    COMMANDS.with_borrow_mut(VecDeque::clear);
}
