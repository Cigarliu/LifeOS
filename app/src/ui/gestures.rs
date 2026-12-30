//! Run the shipping model with a disposable outbox. No action in this
//! fixture is forwarded to the profile store, archive or network.
use super::*;
fn parse(s: &str) -> Value {
    serde_json::from_str(s).unwrap_or_else(|e| panic!("invalid synthetic json {e}"))
}
impl Ui {
    pub fn exerciseControls(&mut self) {
        let saved = COMMANDS.with_borrow_mut(std::mem::take);
        let previously_dirty = DIRTY.get();
        let mut x = Model::default();
        let mut checks = 0usize;
        macro_rules! test {
            ($e:expr,$name:expr) => {{
                checks += 1;
                assert!($e, "UI state #{} {}", checks, $name);
            }};
        }
        macro_rules! receiveTest {
            ($s:expr) => {{
                let data = parse(&$s);
                x.update(&data)
            }};
        }
        let a = asLocal(2024, 2, 29, 15, 0, 0);
        macro_rules! sendHit{($id:expr)=>{x.update(&json!({"type":"hits","id":$id,"rows":[[0,a+100000,"文档",0]]}))}}
        macro_rules! page{($offset:expr,$more:expr)=>{x.update(&json!({"type":"hits","id":x.resultsView.findId,"rows":[[0,a+$offset,"摘要",0,[],"完整命中行",1,a+$offset,"notepad"]],"next":if $more {json!([99,98])}else{Value::Null}}))}}
        macro_rules! loadEmpty{()=>{x.update(&json!({"type":"chatStore","op":"load","request":x.ask.chatLoad,"cid":0,"turns":[]}))}}
        macro_rules! payload {
            () => {
                parse(&format!("{{{}}}", x.ask.chatPayload))
            };
        }
        macro_rules! askReply {
            ($id:expr,$body:expr) => {{
                let mut data = parse(&format!("{{{}}}", $body));
                data["type"] = "ask".into();
                data["id"] = json!($id);
                x.update(&data);
            }};
        }
        macro_rules! store {
            ($op:expr,$key:expr,$body:expr) => {{
                let mut data = parse(&format!("{{{}}}", $body));
                data["type"] = "chatStore".into();
                data["op"] = json!($op);
                data["request"] = json!($key);
                x.update(&data);
            }};
        }

        let timeline="{\"type\":\"timeline\",\"runs\":[[".to_owned()+&(a+0).to_string()+","+&(a+100000).to_string()+",0,\"code\"],["+&(a+100000).to_string()+","+&(a+250000).to_string()+",0,\"msedge\"],["+&(a+300000).to_string()+","+&(a+1200000).to_string()+",0,\"notepad\"],["+&(a+0).to_string()+","+&(a+1200000).to_string()+",1,\"wechat\"]],\"times\":[["+&(a+0).to_string()+","+&(a+50000).to_string()+","+&(a+100000).to_string()+","+&(a+300000).to_string()+","+&(a+600000).to_string()+"],["+&(a+0).to_string()+","+&(a+600000).to_string()+"]],\"gaps\":[["+&(a+250000).to_string()+","+&(a+300000).to_string()+",3]],\"stars\":[[2,"+&(a+600000).to_string()+"]],\"prefs\":{\"days\":7,\"gib\":2,\"folder\":\"Local\"},\"diag\":{\"历史库\":\"1 MiB\"},\"backend\":3,\"icons\":{\"notepad\":\"test\"}}";
        receiveTest!(timeline);
        test!(
            x.timeline.timelineReady && x.player.pos == a + 1199999,
            "last visible millisecond"
        );
        test!(
            x.timeline.runs[0].len() == 3 && x.timeline.runs[1].len() == 1,
            "two timelines"
        );
        test!(
            !x.enabled("next") && x.enabled("previous"),
            "latest disables next"
        );
        {
            let mut one = x.clone();
            one.timeline.runs[1].clear();
            one.timeline.times[1].clear();
            one.act("play", 0);
            one.act("screens", 0);
            test!(
                !one.player.playing
                    && one.enabled("@0")
                    && !one.enabled("@1")
                    && !one.enabled("@2"),
                "single screen options"
            );
            one.act("esc", 0);
            one.act("play", 0);
            one.act("status", 0);
            test!(
                !one.player.playing && one.statusLeft && one.sheet == "main",
                "status menu anchor and pause"
            );
            one.act("esc", 0);
            one.act("more", 0);
            test!(!one.statusLeft && one.sheet == "main", "right menu anchor");
        }
        test!(
            x.frameAt(0, a - 1) < 0 && x.frameAt(0, a) == a,
            "lower bound"
        );
        test!(
            x.frameAt(0, a + 99999) == a + 50000 && x.frameAt(0, a + 100000) == a + 100000,
            "adjacent application boundary"
        );
        test!(
            x.frameAt(0, a + 249999) == a + 100000 && x.frameAt(0, a + 250000) < 0,
            "half-open gap"
        );
        test!(
            x.frameAt(1, a + 265000) == a && x.frameAt(0, a + 265000) < 0,
            "independent coverage"
        );
        test!(
            x.frameAt(0, a + 1200000) < 0 && x.frameAt(2, a) < 0,
            "invalid lane or time"
        );
        test!(x.gap(0, a + 260000).contains("锁屏"), "gap explanation");
        test!(
            x.prefs.folder == "Local" && x.prefs.history == "1 MiB",
            "history settings"
        );
        test!(
            x.timeline.apps.len() == 4 && x.timeline.icons["notepad"] == "test",
            "application registry"
        );
        test!(
            Model::title("WeChat") == "微信" && Model::title("CODE") == "VS Code",
            "application aliases"
        );
        x.act("oldest", 0);
        test!(x.player.pos == a, "oldest");
        test!(
            !x.enabled("previous") && x.enabled("next"),
            "oldest disables previous"
        );
        x.act("next", 0);
        test!(x.player.pos == a + 100000, "next application");
        x.act("next", 0);
        test!(x.player.pos == a + 300000, "skip gap");
        x.act("previous", 0);
        test!(x.player.pos == a + 100000, "previous application");
        x.act("seek", a + 280000);
        x.act("gapPrev0", 0);
        test!(x.player.pos == a + 249999, "previous gap boundary");
        x.act("seek", a + 280000);
        x.act("gapNext0", 0);
        test!(x.player.pos == a + 300000, "next gap boundary");
        x.glide(a + 320000, true);
        test!(
            x.player.gliding && x.player.pos == a + 300000,
            "deferred smooth step"
        );
        x.player.glideAt -= 200.;
        test!(
            x.tick() && !x.player.gliding && x.player.pos == a + 320000,
            "bounded easing"
        );
        x.act("seek", a + 600000);
        test!(!x.starred(), "dual bookmark scope");
        x.act("tab", 0);
        test!(x.player.lane == 1, "secondary");
        x.act("tab", 0);
        test!(x.player.lane == 2 && x.starred(), "dual and bookmark");
        x.act("next2", 0);
        test!(
            x.player.pos == a + 602000 && !x.starred(),
            "plus two seconds"
        );
        x.act("prev2", 0);
        test!(
            x.player.pos == a + 600000 && x.starred(),
            "minus two seconds"
        );
        x.act("star", 0);
        test!(x.starred(), "bookmark waits for storage confirmation");
        receiveTest!("{\"type\":\"stars\",\"stars\":[]}");
        test!(!x.starred(), "bookmark cleared");
        receiveTest!(
            "{\"type\":\"stars\",\"stars\":[[2,".to_owned() + &(a + 600000).to_string() + "]]}"
        );
        test!(x.starred(), "bookmark confirmation");
        x.act("speed", 0);
        test!(x.player.rate == 60, "speed 60");
        x.act("speed", 0);
        test!(x.player.rate == 120, "speed 120");
        x.act("speed", 0);
        test!(x.player.rate == 1, "real time");
        x.act("speed", 0);
        test!(x.player.rate == 10, "speed 10");
        x.act("speed", 0);
        test!(x.player.rate == 30, "speed wrap");
        x.act("in", 0);
        test!(x.player.zoom == 0 && x.span() == 600000, "zoom in");
        x.act("in", 0);
        test!(x.player.zoom == 0, "zoom limit");
        test!(!x.enabled("in") && x.enabled("out"), "zoom button limit");
        x.act("out", 0);
        test!(x.player.zoom == 1 && x.span() == 1800000, "zoom out");
        x.act("wheel", 1);
        test!(x.player.zoom == 2 && x.span() == 3600000, "wheel");
        x.act("scale", 0);
        test!(
            x.player.zoom == 3 && x.span() >= x.timeline.last - x.timeline.first,
            "fit history"
        );
        x.act("scale", 0);
        test!(x.player.zoom == 0, "zoom cycle");
        x.act("slide", 20000);
        test!(x.player.pos == a + 620000, "drag");
        x.act("slide", 9999999);
        test!(x.player.pos == x.timeline.last, "drag bound");
        x.act("play", 0);
        test!(x.player.playing && x.player.pos == a, "restart at start");
        x.player.lastTick -= 100.;
        test!(
            x.tick() && x.player.pos > a && x.player.pos <= a + 4200,
            "bounded playback delta"
        );
        x.act("space", 0);
        test!(!x.player.playing, "pause");
        x.act("play", 0);
        x.act("seek", a + 600000);
        test!(!x.player.playing, "seek interrupts playback");
        x.act("dbl", 1);
        test!(x.player.lane == 1 && !x.player.large, "dual detail");
        x.act("dbl", 0);
        test!(x.player.large, "enlarge");
        x.act("esc", 0);
        test!(!x.player.large, "leave zoom");
        x.act("backtab", 0);
        test!(x.player.lane == 0, "reverse lane");
        x.act("screens", 0);
        test!(x.sheet == "screens", "display selector");
        x.act("@2", 0);
        test!(x.player.lane == 2 && x.sheet == "-", "select dual");
        x.act("when", 0);
        test!(
            x.sheet == "time"
                && x.calendarView.year == 2024
                && x.calendarView.month == 2
                && x.calendarView.day == 29,
            "leap day"
        );
        test!(
            !x.enabled("monthPrev") && !x.enabled("monthNext"),
            "one month archive"
        );
        x.act("monthNext", 0);
        test!(
            x.calendarView.month == 2 && x.calendarView.day == 29,
            "reject out of range month"
        );
        {
            let mut next = x.clone();
            next.timeline.last = asLocal(2024, 3, 31, 1, 0, 0);
            next.act("monthNext", 0);
            test!(
                next.calendarView.month == 3 && next.calendarView.day == 29,
                "calendar next"
            );
            next.act("monthPrev", 0);
            test!(
                next.calendarView.month == 2 && next.calendarView.day == 29,
                "calendar previous"
            );
            next.act("t0", 0);
            next.calendarView.entered[0] = 23;
            next.adjustTime(1);
            test!(next.calendarView.entered[0] == 0, "hour wrap");
            next.act("t2", 0);
            next.calendarView.entered[2] = 0;
            next.adjustTime(-1);
            test!(next.calendarView.entered[2] == 59, "second wrap");
            next.calendarView.entered[0] = 1;
            next.jump();
            test!(next.sheet == "time", "keep out-of-range request editable");
        }
        x.act("t1", 0);
        x.digit(0);
        x.digit(8);
        test!(
            x.calendarView.field == 2 && x.calendarView.entered[1] == 8,
            "calendar auto advance"
        );
        x.digit(2);
        x.digit(4);
        x.act("jumpGo", 0);
        test!(
            x.sheet == "-" && x.player.pos == a + 504000,
            "calendar jump"
        );
        x.act("more", 0);
        test!(x.sheet == "main", "menu");
        x.act("keys", 0);
        test!(x.sheet == "help" && x.modal(), "shortcut sheet");
        x.act("esc", 0);
        test!(x.sheet == "-", "close shortcut sheet");
        x.act("status", 0);
        test!(x.sheet == "main", "status menu");
        x.act("prefs", 0);
        test!(
            x.sheet == "settings" && x.prefs.days == 7 && x.prefs.gib == 2,
            "settings"
        );
        x.act("backend", 0);
        test!(x.picker == "backend" && x.option == 0, "backend options");
        x.act("esc", 0);
        test!(
            x.picker == "-" && x.sheet == "settings",
            "escape current layer"
        );
        x.act("days", 0);
        test!(x.option == 2 && x.picker == "days", "day options");
        x.act("opt1", 0);
        test!(
            x.prefs.days == 3 && x.prefs.originalDays == 7,
            "pending reduction"
        );
        x.act("apply", 0);
        test!(
            x.sheet == "confirm" && x.focus == "cancel",
            "confirm reduction"
        );
        x.act("cancel", 0);
        test!(
            x.sheet == "settings" && x.prefs.originalDays == 7,
            "cancel reduction"
        );
        x.act("esc", 0);
        test!(x.prefs.days == 7, "discard unsaved changes");
        x.act("prefs", 0);
        x.act("gib", 0);
        test!(x.option == 1 && x.picker == "gib", "size options");
        x.act("select", 2);
        test!(
            x.prefs.gib == 4 && x.prefs.originalGib == 2,
            "pending increase"
        );
        receiveTest!("{\"type\":\"startup\",\"code\":1}");
        test!(x.prefs.login, "startup enabled");
        receiveTest!("{\"type\":\"startup\",\"code\":0}");
        test!(!x.prefs.login, "startup disabled");
        x.update(&json!({"type":"startup","code":4}));
        test!(!x.prefs.login, "wrong path must not look enabled");
        x.act("loginAction", 0);
        test!(COMMANDS.with_borrow(|q| matches!(q.back(),Some(Effect::Send(v)) if parse(v)==json!({"cmd":"startup","enable":true}))),"repair targets this executable, not delete");
        for code in [2, 5] {
            x.update(&json!({"type":"startup","code":code}));
            test!(!x.prefs.login, "shell disabled or unknown");
            x.act("login", 0);
            test!(
                COMMANDS.with_borrow(
                    |q| matches!(q.back(),Some(Effect::Send(v)) if v=="openStartupSettings")
                ),
                "open Windows settings instead of bypassing approval"
            );
        }
        x.update(&json!({"type":"startup","code":0}));
        x.act("hot0", 0);
        test!(x.prefs.watch && x.prefs.hot == 0, "listen rewind");
        x.act("esc", 0);
        test!(!x.prefs.watch && x.sheet == "settings", "cancel capture");
        x.act("hot0", 0);
        x.act("chord", 0x7b);
        test!(
            x.prefs.watch && x.prefs.keys[0] == 0x320,
            "reject reserved F12"
        );
        x.act("chord", 0xba);
        test!(
            !x.prefs.watch && x.prefs.keys[0] == 0x320,
            "OEM awaits confirmation"
        );
        receiveTest!("{\"type\":\"keys\",\"values\":[954,848],\"active\":[1,1],\"result\":0}");
        test!(
            x.prefs.keys[0] == 0x3ba && x.toast == "saved",
            "OEM confirmation"
        );
        x.act("hot1", 0);
        test!(x.prefs.watch && x.prefs.hot == 1, "listen pause");
        receiveTest!("{\"type\":\"keys\",\"values\":[954,848],\"active\":[1,1],\"result\":2}");
        test!(
            !x.prefs.watch && x.toast == "duplicate" && x.prefs.keys[1] == 0x350,
            "duplicate binding"
        );
        receiveTest!("{\"type\":\"keys\",\"values\":[954,848],\"active\":[0,1],\"result\":3}");
        test!(
            x.player.failed[0] && !x.player.failed[1] && x.prefs.keys[1] == 0x350,
            "registration failure"
        );
        x.act("hot1", 0);
        x.act("chord", 0x6b);
        test!(!x.prefs.watch, "numeric keypad");
        x.act("hot1", 0);
        x.act("chord", 0x25);
        test!(!x.prefs.watch, "arrow shortcut");
        x.act("hot1", 0);
        x.act("chord", 8);
        test!(!x.prefs.watch, "backspace shortcut");
        x.act("resetKey0", 0);
        receiveTest!("{\"type\":\"keys\",\"values\":[800,848],\"active\":[1,1],\"result\":0}");
        test!(
            x.prefs.keys[0] == 0x320 && !x.player.failed[0],
            "reset binding"
        );
        x.act("dismissNotice", 0);
        test!(x.toast.is_empty(), "dismiss feedback");
        x.act("esc", 0);
        x.act("search", 0);
        test!(
            x.onSearch() && x.resultsView.searching && x.resultsView.results.is_empty(),
            "start search"
        );

        sendHit!(x.resultsView.findId - 1);
        test!(x.resultsView.results.is_empty(), "ignore stale response");
        sendHit!(x.resultsView.findId);
        test!(
            x.resultsView.results.len() == 1 && x.resultsView.results[0].text == "文档",
            "Chinese result"
        );
        x.act("status", 0);
        test!(
            x.sheet == "main" && x.onSearch() && !x.editingSearch(),
            "status above search"
        );
        x.act("esc", 0);
        test!(
            x.editingSearch() && x.resultsView.results.len() == 1,
            "restore results"
        );
        x.act("appSelect", 0);
        test!(
            x.resultsView.appsOpen && x.resultsView.appMatches.len() == x.timeline.apps.len(),
            "expand apps"
        );
        x.resultsView.appTerm = "微信".into();
        x.matchApps();
        test!(
            x.resultsView.appMatches.len() == 1
                && x.timeline.apps[x.resultsView.appMatches[0] as usize] == "wechat",
            "filter localized app aliases"
        );
        x.resultsView.appTerm = "CoDe".into();
        x.matchApps();
        test!(
            x.resultsView.appMatches.len() == 1
                && x.timeline.apps[x.resultsView.appMatches[0] as usize] == "code",
            "case-insensitive app match"
        );
        x.resultsView.appTerm = "not installed".into();
        x.matchApps();
        test!(
            x.resultsView.appMatches.is_empty() && x.focus.is_empty(),
            "empty app matches"
        );
        x.resultsView.appTerm.clear();
        x.matchApps();
        test!(
            x.resultsView.appMatches.len() == 4 && x.focus == "app/0",
            "reset app filter"
        );
        x.act("app/0", 0);
        test!(
            !x.resultsView.appsOpen
                && x.resultsView.app == x.timeline.apps[0]
                && x.sheet == "filter",
            "choose app"
        );
        x.act("all", 0);
        test!(
            x.resultsView.app.is_empty() && x.sheet == "search",
            "clear app"
        );
        x.act("filter1", 0);
        test!(x.resultsView.filter == "0", "filter primary");
        x.act("filter2", 0);
        test!(x.resultsView.filter == "1", "filter secondary");
        x.act("filter3", 0);
        test!(x.resultsView.filter == "star", "filter bookmarks");
        x.resultsView.query = "2024-02-29 15:10".into();
        x.find(true);
        test!(
            x.resultsView.results.len() == 1 && x.resultsView.results[0].lane == 2,
            "time and bookmark query"
        );
        x.act("filter0", 0);
        test!(
            x.resultsView.results.len() == 2 && x.resultsView.filter.is_empty(),
            "unfiltered timestamp"
        );
        x.act("result", 0);
        test!(
            !x.onSearch() && x.resultsView.query.is_empty() && x.player.pos == a + 600000,
            "open result"
        );
        sendHit!(x.resultsView.findId);
        test!(
            x.resultsView.results.is_empty(),
            "ignore result after dismissal"
        );
        x.act("search", 0);
        x.resultsView.query = "记事本".into();
        x.find(false);
        test!(x.resultsView.findDue > 0., "query debounce");
        x.act("searchEnd", 0);
        test!(
            !x.onSearch() && x.resultsView.findDue == 0.,
            "cancel pending query"
        );
        x.act("search", 0);
        sendHit!(x.resultsView.findId);
        x.act("hit0", 0);
        test!(
            x.player.lane == 0 && x.player.pos == a + 100000,
            "navigate hit"
        );
        test!(
            x.player.pinned.is_empty(),
            "legacy hit never guesses an area"
        );
        x.act("search", 0);
        receiveTest!(
            "{\"type\":\"hits\",\"id\":".to_owned()
                + &(x.resultsView.findId).to_string()
                + ",\"rows\":[[0,"
                + &(a + 100000).to_string()
                + ",\"文档\",0,[[0,100,200,300,400],[1,10,20,30,40],[0,-5,0,90,800]]]]}"
        );
        test!(
            x.resultsView.results.len() == 1 && x.resultsView.results[0].marks.len() == 1,
            "reject wrong screen and invalid bounds"
        );
        x.resultsView
            .results
            .resize(60, x.resultsView.results[0].clone());
        x.scrollTo(99999., false);
        test!(
            x.resultsView.resultOffset >= 48 && x.resultsView.visibleResults <= 12,
            "last virtual row"
        );
        x.scrollBy(-111., false);
        test!(
            x.resultsView.scrollY < x.maxScroll() && x.resultsView.scrollY > 0.,
            "reverse partial wheel"
        );
        x.scrollTo(0., false);
        x.act("hit0", 0);
        test!(
            x.player.pinned.len() == 1 && x.player.pinned[0].at == a + 100000,
            "pin by frame"
        );
        x.act("ocrtext", 0);
        test!(x.sheet == "text" && x.textId > 0, "request OCR");
        receiveTest!(
            "{\"type\":\"text\",\"id\":".to_owned()
                + &(x.textId).to_string()
                + ",\"text\":\"回溯\"}"
        );
        test!(x.ocrText == "回溯", "local recognition");
        x.act("esc", 0);
        x.act("diag", 0);
        test!(
            x.sheet == "diag" && !x.prefs.diagnostics.is_empty(),
            "diagnostics"
        );
        x.act("lab", 0);
        test!(x.sheet == "confirm", "capture benchmark consent");
        x.act("esc", 0);
        test!(x.sheet == "diag", "cancel capture benchmark");
        x.act("privacy", 0);
        x.act("eraseRecent", 0);
        test!(
            x.sheet == "confirm" && x.confirmAction.contains("false"),
            "recent erase confirmation"
        );
        x.act("cancel", 0);
        x.act("eraseAll", 0);
        test!(
            x.sheet == "confirm" && x.confirmAction.contains("true"),
            "all erase confirmation"
        );
        x.act("cancel", 0);
        test!(x.sheet == "privacy", "cancel erase");
        x.act("prefs", 0);
        receiveTest!("{\"type\":\"target\",\"path\":\"D:/Archive/history.db\"}");
        test!(
            x.sheet == "confirm" && x.confirmation.contains("history.db"),
            "folder approval"
        );
        x.act("esc", 0);
        test!(x.sheet == "settings", "cancel migration");
        x.act("esc", 0);
        // Bounded metadata and off-window hit routing. This test must never
        // dispatch a frame, a network request, or a consent dialog.
        x.act("search", 0);
        x.resultsView.query = "昨天下午 验收报告".into();
        x.caret = 5;
        x.find(true);
        test!(
            x.resultsView.rangeLabel == "昨天下午"
                && clockParts(x.resultsView.from).hour == 12
                && clockParts(x.resultsView.until).hour == 18,
            "local interval + keyword"
        );
        x.act("literal", 0);
        test!(
            x.resultsView.literal && x.resultsView.rangeLabel.is_empty(),
            "undo inferred time"
        );
        x.act("textOnly", 0);
        x.act("filter1", 0);
        x.act("favoriteFilter", 0);
        test!(
            x.resultsView.textOnly && x.resultsView.filter == "star0",
            "intersect favorite screen and text"
        );
        x.act("timeSearch", 0);
        x.act("opt3", 0);
        test!(
            x.resultsView.period == 3 && x.resultsView.from == x.player.pos - 900000,
            "manual range"
        );

        page!(600000, true);
        x.moreResults();
        test!(x.resultsView.appending, "request another page");
        page!(300000, false);
        test!(
            x.resultsView.results.len() == 2 && x.resultsView.nextPage.is_empty(),
            "append verified rows"
        );
        x.act("hit1", 0);
        x.act("previewLine", 0);
        test!(
            x.previewing() && x.resultsView.fullLine == "完整命中行",
            "preview full line"
        );
        x.act("esc", 0);
        x.act("esc", 0);
        test!(
            x.resultsView.selected == 1
                && x.caret == 5
                && x.resultsView.filter == "star0"
                && x.resultsView.results.len() == 2
                && x.resultsView.period == 3,
            "restore cursor, filters and hit"
        );
        x.act("esc", 0);
        x.act("prefs", 0);
        x.act("days", 0);
        x.act("opt7", 0);
        test!(x.prefs.days == 1095, "long history");
        x.act("gib", 0);
        x.act("opt9", 0);
        test!(x.prefs.gib == 512, "large capacity");
        x.act("esc", 0);
        x.timeline.earlier = true;
        x.timeline.windowStart = a + 300000;
        x.timeline.windowEnd = x.timeline.last + 1;
        x.moveTo(a);
        x.checkWindow();
        let revision = x.timeline.windowId;
        test!(
            x.timeline.waitingWindow && x.thumbAt(0, a) == a,
            "off-window thumbnail key"
        );
        receiveTest!(
            "{\"type\":\"timeline\",\"windowId\":".to_owned() + &(revision + 1).to_string() + "}"
        );
        test!(
            x.timeline.waitingWindow && x.player.pos == a,
            "stale window ignored"
        );
        receiveTest!(
            timeline[..timeline.len() - 1].to_string()
                + ",\"windowId\":"
                + &(revision).to_string()
                + "}"
        );
        test!(
            !x.timeline.waitingWindow && x.player.pos == a && x.frameAt(0, a) == a,
            "recenter without jumping to end"
        );
        {
            let mut trial = x.clone();
            let dayMs = 86400000;
            trial.timeline.first = a - 60 * dayMs;
            trial.timeline.last = a + 60 * dayMs;
            trial.timeline.earlier = true;
            trial.timeline.later = true;
            trial.timeline.windowStart = a - dayMs;
            trial.timeline.windowEnd = a + 2 * dayMs;
            use DayState as Day;
            test!(
                trial.calendarDay(a, a + dayMs) == Day::Recorded,
                "loaded day marked recorded"
            );
            test!(
                trial.calendarDay(a + dayMs, a + 2 * dayMs) == Day::Empty,
                "known empty interval disabled"
            );
            test!(
                trial.calendarDay(trial.timeline.first, trial.timeline.first + dayMs)
                    == Day::Unknown
                    && trial.calendarDay(trial.timeline.last - dayMs, trial.timeline.last + 1)
                        == Day::Unknown,
                "both unloaded sides navigable"
            );
            test!(
                trial.calendarDay(trial.timeline.first - dayMs, trial.timeline.first) == Day::Empty
                    && trial.calendarDay(trial.timeline.last + 1, trial.timeline.last + dayMs)
                        == Day::Empty,
                "archive bounds respected"
            );
            trial.act("when", 0);
            trial.act("monthPrev", 0);
            trial.act("date15", 0);
            trial.act("jumpGo", 0);
            trial.checkWindow();
            test!(
                trial.timeline.waitingWindow
                    && trial.timeline.requestedAt == asLocal(2024, 1, 15, 15, 0, 0),
                "cross-month jump requests just the target window"
            );
        }

        x.act("ask/toggle", 0);
        loadEmpty!();
        {
            let mut failed = x.clone();
            failed.update(&json!({"type":"modelError","error":"配置暂不可用"}));

            test!(
                failed.needsModel() && failed.cfg.providerReadFailed && !failed.asking(),
                "profile read failure offers settings"
            );
        }
        x.setDraft("你好");
        x.act("ask/send", 0);
        askReply!(x.ask.chatId, "\"state\":\"setup\"");
        test!(
            x.turn().is_none() && x.needsModel() && x.ask.chatDraft == "你好" && !x.asking(),
            "setup keeps draft, never fakes a reply"
        );
        x.act("cfg/open", 0);
        test!(x.sheet == "-", "model editor only accessible from settings");
        x.act("ask/local", 0);
        test!(
            x.onSearch() && x.resultsView.query.is_empty(),
            "independent local search"
        );
        x.resultsView.query = "local only".into();
        x.act("ask/toggle", 0);
        test!(
            x.chatEditing() && x.ask.chatDraft == "你好" && x.caret == 2,
            "Ctrl+J restores private draft after Ctrl+K"
        );
        x.act("ask/local", 0);
        x.act("esc", 0);
        test!(
            x.chatEditing() && x.ask.chatDraft == "你好" && x.caret == 2,
            "Escape restores draft and caret"
        );
        x.act("prefs", 0);
        x.act("cfg/open", 0);
        test!(x.sheet == "model", "general settings opens provider");
        receiveTest!("{\"type\":\"modelConfig\",\"enabled\":false}");
        test!(
            x.cfg.provider.confirmText && !x.cfg.provider.directTextChosen,
            "old profile defaults to confirmation"
        );
        x.act("cfg/enabled", 0);
        x.cfg.provider.input[0] = "https://example.invalid/v1".into();
        x.cfg.provider.input[2] = "test".into();
        test!(
            x.cfg.provider.enabled && x.cfg.provider.confirmText,
            "enabling Ask does not consent"
        );
        x.act("cfg/confirmText", 0);
        test!(
            x.cfg.provider.enabled
                && !x.cfg.provider.confirmText
                && x.cfg.provider.directTextChosen,
            "direct text leaves Ask enabled"
        );
        test!(
            x.cfg.provider.confirmationFields(true)
                == ",\"confirmText\":false,\"directTextChosen\":true"
                && x.cfg.provider.confirmationFields(false) == ",\"confirmText\":false",
            "only save forwards explicit choice"
        );
        x.act("cfg/enabled", 0);
        test!(
            !x.cfg.provider.enabled && !x.cfg.provider.confirmText,
            "Ask switch independent from confirmation"
        );
        x.act("cfg/enabled", 0);
        x.act("cfg/save", 0);
        receiveTest!("{\"type\":\"modelSaved\",\"base\":\"https://example.invalid/v1\",\"model\":\"test\",\"enabled\":true,\"tools\":true,\"confirmText\":false}");
        x.act("esc", 0);
        test!(
            x.ask.chatOpen && !x.needsModel() && x.ask.chatDraft == "你好" && x.turn().is_none(),
            "saving does not auto-send"
        );
        {
            let mut trial = x.clone();
            trial.act("ask/attach", 0);
            test!(
                trial.ask.chatPop == "attach"
                    && !trial.ask.chatImage
                    && !trial.ask.chatAttached
                    && !trial.asking(),
                "plus only opens chooser"
            );
            trial.act("ask/image0", 0);
            test!(
                !trial.ask.chatImage && !trial.asking() && trial.ask.chatDraft == "你好",
                "text-only profiles cannot attach a frame"
            );
            trial.act("view", 1);
            trial.act("seek", a);
            trial.act("ask/attach", 0);
            trial.act("ask/pin", 0);
            trial.act("view", 0);
            trial.act("seek", a + 100000);
            trial.act("ask/send", 0);
            test!(
                trial.turn().is_some()
                    && !trial.turn().unwrap().image
                    && trial.turn().unwrap().scope == 1
                    && trial.turn().unwrap().lane == 1
                    && trial.turn().unwrap().at == a,
                "nearby text stays anchored to selected time and display"
            );
            trial = x.clone();
            trial.composition = "ni".into();
            trial.act("ask/send", 0);
            test!(
                !trial.asking() && trial.ask.chatDraft == "你好",
                "IME composition cannot send partial text"
            );
            trial = x.clone();
            trial.act("ask/attach", 0);
            trial.act("ask/dismiss", 0);
            test!(
                trial.chatEditing()
                    && !trial.ask.chatAttached
                    && !trial.ask.chatImage
                    && trial.ask.chatDraft == "你好",
                "dismiss preserves draft"
            );
        }
        {
            let before = x.clone();
            x.act("view", 1);
            x.act("seek", a);
            x.act("ask/attach", 0);
            x.act("ask/pin", 0);
            x.act("ask/pinVision", 0);
            test!(
                x.ask.chatNearbyText && !x.canChangePinMode(),
                "text pin cannot enable a disabled capability"
            );
            x.setDraft("能看清这个图案吗？");
            x.act("ask/send", 0);
            let cid = x.ask.chatCid;
            test!(
                x.turn().is_some() && x.turn().unwrap().textOnly,
                "the original request is limited to nearby text"
            );
            askReply!(
                x.ask.chatId,
                "\"state\":\"done\",\"text\":\"还需要查看图案。\""
            );
            x.act("prefs", 0);
            x.act("cfg/open", 0);
            receiveTest!("{\"type\":\"modelConfig\",\"enabled\":true,\"model\":\"test\",\"base\":\"https://example.invalid/v1\",\"vision\":false,\"tools\":true,\"visual\":\"ask\"}");
            x.act("cfg/vision", 0);
            x.act("cfg/save", 0);
            receiveTest!("{\"type\":\"modelSaved\",\"enabled\":true,\"model\":\"test\",\"base\":\"https://example.invalid/v1\",\"vision\":true,\"tools\":true,\"visual\":\"ask\"}");
            x.act("esc", 0);
            x.act("view", 0);
            x.act("seek", a + 600000);
            x.setDraft("授权了，请再看看");
            test!(
                x.canChangePinMode() && x.ask.chatNearbyText && !x.asking(),
                "a saved profile never widens an existing text pin"
            );
            {
                let enabled = x.clone();
                x.act("ask/send", 0);
                test!(
                    x.turn().unwrap().textOnly && !x.turn().unwrap().image,
                    "the user's words cannot lift a text restriction"
                );
                x.act("ask/pinVision", 0);
                test!(
                    x.ask.chatNearbyText,
                    "a running question keeps its original restriction"
                );
                x = enabled.clone();
                receiveTest!("{\"type\":\"modelConfig\",\"enabled\":true,\"model\":\"test\",\"base\":\"https://example.invalid/v1\",\"vision\":true,\"tools\":true,\"visual\":\"off\"}");
                x.act("ask/pinVision", 0);
                test!(
                    !x.canChangePinMode() && x.ask.chatNearbyText,
                    "manual screenshot support alone does not enable viewing"
                );
                x = enabled.clone();
            }
            x.act("ask/pinVision", 0);
            test!(
                !x.ask.chatNearbyText
                    && !x.ask.chatImage
                    && x.ask.chatAttached
                    && !x.asking()
                    && x.ask.chatDraft == "授权了，请再看看",
                "explicit mode switch neither attaches pixels nor sends the draft"
            );
            x.act("ask/pinText", 0);
            test!(
                x.ask.chatNearbyText && x.ask.imageLane == 1 && x.ask.imageAt == a,
                "restore the original text restriction in place"
            );
            x.act("ask/pinVision", 0);
            x.act("ask/send", 0);
            let data = payload!();
            let wire = data;
            test!(wire["cid"].num(0)==cid&&wire["scope"].str()=="here"&&wire["lane"].num(0)==1&&
            wire["at"].num(0)==a&&wire["textOnly"].num(1)==0&&wire["image"].num(1)==0&&
            x.turn().unwrap().awaitingConsent&&x.ask.chats[0][0].textOnly,
            "same screen, time and conversation despite a moved cursor, without bypassing consent");
            x = before.clone();
            x.suspendAsk();
            x.act("ask/toggle", 0);
            receiveTest!("{\"type\":\"modelConfig\",\"enabled\":true,\"model\":\"test\",\"base\":\"https://example.invalid/v1\",\"vision\":true,\"tools\":true,\"visual\":\"always\"}");
            receiveTest!("{\"type\":\"chatStore\",\"op\":\"load\",\"request\":".to_owned()+&(x.ask.chatLoad).to_string()+
            ",\"cid\":"+&(cid).to_string()+",\"turns\":[{\"mid\":51,\"at\":"+&(a+0).to_string()+
            ",\"scope\":\"here\",\"lane\":1,\"textOnly\":true,\"q\":\"问题\",\"text\":\"答复\"}]}");
            test!(
                x.canChangePinMode() && x.ask.chatNearbyText && x.ask.chatVisualPolicy == "always",
                "restoring a text pin preserves its restriction even with automatic vision"
            );
            x.act("ask/pinVision", 0);
            test!(!x.ask.chatNearbyText&&x.ask.chatAttached&&x.ask.imageAt==a&&x.ask.imageLane==1&&x.ask.chatCid==cid&&!x.asking(),
             "the restored pin can explicitly change modes without switching threads or moving the target");
            x = before.clone();
        }
        {
            let before = x.clone();
            x.cfg.visionEnabled = true;
            x.act("view", 1);
            x.act("seek", a + 600000);
            x.act("ask/send", 0);
            let msg = payload!();
            test!(
                msg["cursorLane"].num(0) == 1 && msg["at"].num(0) == a + 600000,
                "bind playback cursor at submit"
            );
            askReply!(
                x.ask.chatId,
                "\"state\":\"confirm\",\"visualToken\":12,\"text\":\"test\",\"canRemember\":true"
            );
            test!(
                x.turn().unwrap().visualToken == 12 && !x.turn().unwrap().canRemember,
                "image and text permissions distinct"
            );
            x.act("ask/allow", 0);
            x.act("ask/remember", 0);
            test!(
                x.ask.chatState == "confirm" && x.turn().unwrap().visualToken == 12,
                "text cannot approve historical images"
            );
            let pending = x.clone();
            x.act("ask/skipVision", 0);
            test!(
                x.ask.chatState == "working" && x.turn().unwrap().visualToken == 0,
                "continue text-only"
            );
            x = pending.clone();
            x.act("ask/see", 0);
            test!(
                x.ask.chatState == "working" && x.turn().unwrap().visualToken == 0,
                "resume in place"
            );
            askReply!(x.ask.chatId,"\"state\":\"done\",\"text\":\"ok\",\"searched\":true,\"views\":[{\"lane\":1,\"at\":".to_owned()+&(a+100000).to_string()+",\"bounds\":[100,200,7000,8000],\"crop\":true},{\"lane\":1,\"at\":"+&(a+100000).to_string()+",\"bounds\":[100,0,20000,500]}]");
            test!(
                x.turn().unwrap().views.len() == 1 && x.player.pos == a + 600000,
                "keep validated receipt without implicit navigation"
            );
            x.act("ask/seen/0", 0);
            test!(
                x.player.lane == 1 && x.player.pos == a + 100000 && x.player.pinned.len() == 1,
                "view exact source with crop"
            );
            x = pending.clone();
            askReply!(x.ask.chatId, "\"state\":\"error\",\"text\":\"expired\"");
            test!(
                !x.asking() && x.turn().unwrap().visualToken == 0,
                "approval timeout cannot strand UI"
            );
            x = before.clone();
        }
        let originalPos = x.player.pos;
        x.act("ask/send", 0);
        askReply!(x.ask.chatId,"\"state\":\"done\",\"text\":\"嗨 [1]\",\"searched\":false,\"refs\":[{\"lane\":0,\"at\":".to_owned()+&(a+100000).to_string()+"}]");
        test!(
            x.turn().unwrap().done
                && !x.turn().unwrap().searched
                && x.turn().unwrap().refs.is_empty()
                && x.turn().unwrap().answer == "嗨 [1]"
                && x.suggestions().is_empty()
                && x.player.pos == originalPos,
            "plain conversation, no synthetic sources or follow-ups"
        );
        {
            let mut trial = x.clone();
            trial.act("ask/retry", 0);
            test!(
                trial.asking()
                    && trial.turn().unwrap().q == "你好"
                    && trial.ask.chatId > x.ask.chatId,
                "retry in unchanged visible scope"
            );
            trial.setDraft("下一条");
            trial.act("ask/stop", 0);
            test!(
                trial.chatEditing() && trial.ask.chatDraft == "下一条",
                "stop keeps a newer draft"
            );
            trial = x.clone();
            trial.setDraft("正在编辑");
            trial.act("ask/retry", 0);
            test!(
                !trial.asking()
                    && trial.ask.chatDraft == "正在编辑"
                    && trial.ask.chatId == x.ask.chatId,
                "retry does not replace draft"
            );
            for boundary in 0..5 {
                trial = x.clone();
                if boundary == 0 {
                    trial.cfg.configRevision += 1;
                }
                if boundary == 1 {
                    trial.act("ask/setScope2", 0);
                }
                if boundary == 2 {
                    trial.turnMut().unwrap().lane = 1;
                }
                if boundary == 3 {
                    trial.turnMut().unwrap().scope = 1;
                    trial.ask.chatScope = 1;
                    trial.turnMut().unwrap().at -= 1;
                }
                if boundary == 4 {
                    trial.turnMut().unwrap().issued -= 86400000;
                }

                trial.act("ask/retry", 0);
                test!(
                    !trial.asking()
                        && trial.ask.chatId == x.ask.chatId
                        && trial.ask.chatDraft == "你好"
                        && trial.turn().unwrap().done,
                    "changed grant requires manual resend and preserves reply"
                );
            }
        }
        x.setDraft("再说一次");
        x.act("ask/send", 0);
        {
            let data = payload!();
            let wire = data;
            test!(
                wire["cid"].num(0) > 0
                    && wire["mid"].num(0) == x.ask.chatId
                    && wire["issued"].num(0) == x.ask.chatId
                    && wire["cid"].num(0) == x.ask.chatCid
                    && wire["context"].is_null()
                    && wire["q"].str() == "再说一次",
                "stable conversation key, no client reconstruction of prior messages"
            );
        }
        askReply!(
            x.ask.chatId,
            "\"state\":\"done\",\"text\":\"二\",\"searched\":false"
        );
        for i in 3..=5 {
            x.setDraft(i.to_string());
            x.act("ask/send", 0);
            if i == 5 {
                let data = payload!();
                test!(
                    x.ask.chats[x.ask.chatIndex as usize].len() == 5 && data["context"].is_null(),
                    "transcript spans more than three turns and stays local"
                );
            }
            askReply!(
                x.ask.chatId,
                "\"state\":\"done\",\"text\":\"回答\",\"searched\":false"
            );
        }
        {
            let original = x.clone();
            let prior = &original.ask.chats[0];
            let prefix = "ask/at/".to_owned() + &(prior[2].mid).to_string() + "/";
            x.act(&(prefix.clone() + "trace"), 0);
            test!(
                x.ask.chats[0][2].expanded && !x.turn().unwrap().expanded,
                "an earlier disclosure is independent"
            );
            x.act(&(prefix.clone() + "follow"), 0);
            test!(
                x.ask.chats[0][2].follow && !x.turn().unwrap().follow,
                "follow operates on the clicked message"
            );
            x.act(&(prefix.clone() + "edit"), 0);
            test!(
                x.ask.chatEdit == prior[2].mid && x.ask.chatDraft == "3",
                "edit selects the original question"
            );
            x.act("ask/editCancel", 0);
            test!(
                x.ask.chatEdit == 0 && x.ask.chatDraft.is_empty() && x.ask.chats[0].len() == 5,
                "cancel edit preserves transcript"
            );
            x.act(&(prefix.clone() + "edit"), 0);
            x.setDraft("修改后的问题");
            x.act("ask/send", 0);
            let branch = payload!();
            let wire = branch;
            test!(
                x.ask.chatCid != original.ask.chatCid
                    && wire["parentCid"].num(0) == original.ask.chatCid
                    && wire["parentMid"].num(0) == prior[1].mid
                    && wire["q"].str() == "修改后的问题"
                    && x.ask.chats[0].len() == 3
                    && wire["context"].is_null(),
                "edit creates a branch before the selected question"
            );
            test!(
                !wire["image"].boolean() && x.turn().unwrap().views.is_empty(),
                "edited question does not inherit image grants"
            );
            x = original.clone();
            x.act(&(prefix.clone() + "retry"), 0);
            let retry = payload!();
            test!(
                x.asking()
                    && retry["parentMid"].num(0) == prior[1].mid
                    && x.turn().unwrap().q == "3",
                "retry earlier answer branches without replaying future content"
            );
            x = original.clone();
            x.cfg.directTextEnabled = false;
            x.setDraft("下一问");
            x.act("ask/send", 0);
            let running = x.ask.chatId;
            x.setDraft("补充一下");
            x.act("ask/steer", 0);
            x.act("ask/queue", 0);
            test!(
                x.ask.chatDraft == "补充一下" && x.ask.chatId == running && x.asking(),
                "additional input respects text consent and retains draft"
            );
            x.cfg.directTextEnabled = true;
            x.act("ask/steer", 0);
            test!(
                x.ask.chatPending.is_empty() && x.ask.chatDraft == "补充一下",
                "changing a preference cannot skip the pending approval"
            );
            askReply!(running, "\"state\":\"confirm\",\"text\":\"同意？\"");
            x.act("ask/allow", 0);
            askReply!(
                running,
                "\"state\":\"working\",\"liveInput\":true,\"text\":\"准备回答\""
            );
            x.act("ask/steer", 0);
            test!(
                x.ask.chatPending.len() == 1
                    && x.ask.chatPending[0].mode == "steer"
                    && x.ask.chatPending[0].q == "补充一下",
                "submission is visible immediately"
            );
            let correction = (x.ask.chatPending[0].inputId).to_string();
            let additions = "\"supplements\":[{\"inputId\":".to_owned()
                + &correction
                + ",\"q\":\"补充一下\",\"mode\":\"steer\"}]";
            askReply!(
                running,
                "\"state\":\"working\",\"q\":\"下一问\",\"partial\":\"一段\",\"accepted\":["
                    .to_owned()
                    + &correction
                    + "],"
                    + &additions
            );
            test!(
                x.ask.chatPending.is_empty()
                    && x.ask.chatDraft.is_empty()
                    && x.turn().unwrap().q == "下一问"
                    && x.ask.chatId == running
                    && x.turn().unwrap().supplements.len() == 1
                    && x.turn().unwrap().supplements[0].q == "补充一下",
                "accepted correction remains distinct before the first answer"
            );
            x.setDraft("还有一点");
            x.act("ask/queue", 0);
            test!(
                x.asking()
                    && x.ask.chatId == running
                    && x.ask.chatDraft.is_empty()
                    && x.ask.chatPending.len() == 1
                    && x.ask.chatPending[0].mode == "follow",
                "follow-up does not spawn a second foreground generation"
            );
            let followId = x.ask.chatPending[0].inputId;
            {
                let saved = x.clone();
                x.setDraft("新草稿");
                x.composition = "pi".into();
                x.caret = 1;
                let refused = "{\"type\":\"askRejected\",\"id\":".to_owned()
                    + &(running).to_string()
                    + ",\"inputId\":"
                    + &(followId).to_string()
                    + "}";
                receiveTest!(refused);
                receiveTest!(refused);
                test!(
                    x.ask.chatDraft == "新草稿\n还有一点"
                        && x.ask.chatPending.is_empty()
                        && x.caret == 1
                        && x.composition == "pi",
                    "a rejection restores once without disrupting the active input method"
                );
                x = saved.clone();
                x.act("ask/stop", 0);
                test!(
                    x.ask.chatPending.is_empty() && x.ask.chatDraft == "下一问\n补充一下\n还有一点",
                    "cancel recovers all unfinished questions"
                );
                x = saved.clone();
                x.setDraft("另一条");
                x.act("ask/queue", 0);
                x.setDraft("另一条");
                x.act("ask/queue", 0);
                let repeated = x.ask.chatPending.last().unwrap().inputId;
                let rejected = "{\"type\":\"askRejected\",\"id\":".to_owned()
                    + &(running).to_string()
                    + ",\"inputId\":"
                    + &(repeated).to_string()
                    + ",\"q\":\"另一条\"}";
                receiveTest!(rejected);
                test!(
                    x.ask.chatDraft == "另一条"
                        && x.ask.chatPending.len() == 2
                        && x.ask.chatPending.last().unwrap().inputId != repeated,
                    "repeated identical text distinguished by input id"
                );
                askReply!(running, "\"state\":\"error\",\"text\":\"失败\"");
                test!(
                    x.ask.chatPending.is_empty() && x.ask.chatDraft == "另一条\n还有一点\n另一条",
                    "late rejection after error cannot consume the draft"
                );
                x = saved.clone();
            }
            let next = "\"mid\":".to_owned()
                + &(followId).to_string()
                + ",\"q\":\"还有一点\",\"mode\":\"follow\",\"priorTurns\":[{\"mid\":"
                + &(running).to_string()
                + ",\"q\":\"下一问\",\"text\":\"第一份答复\","
                + &additions
                + "}],\"accepted\":["
                + &correction
                + ","
                + &(followId).to_string()
                + "]";
            x.ask.chatTail = false;
            x.ask.chatScroll = 10;
            askReply!(
                running,
                next.clone() + ",\"state\":\"working\",\"partial\":\"新内容\""
            );
            test!(
                x.turn().unwrap().mid == followId
                    && x.turn().unwrap().answer == "新内容"
                    && x.ask.chatPending.is_empty()
                    && x.chatTurn(running).is_some()
                    && x.chatTurn(running).unwrap().answer == "第一份答复"
                    && x.chatTurn(running).unwrap().supplements.len() == 1,
                "follow-up has its own question and leaves finished reply intact"
            );
            askReply!(
                running,
                "\"mid\":".to_owned()
                    + &(running).to_string()
                    + ",\"state\":\"working\",\"partial\":\"迟到\""
            );
            test!(
                x.turn().unwrap().answer == "新内容" && !x.ask.chatTail && x.ask.chatScroll == 10,
                "late subturn delta does not clobber answer or scroll"
            );
            x.act("ask/toggle", 0);
            test!(
                !x.ask.chatOpen && x.asking(),
                "hiding the panel leaves the response running"
            );
            askReply!(running,next+",\"state\":\"done\",\"text\":\"答复\",\"contextUsed\":1024,\"contextMax\":8192,\"compacted\":true,\"proposal\":\"优先简短回答\"");
            x.act("ask/toggle", 0);
            test!(
                x.ask.chats[0].len() == 7
                    && x.turn().unwrap().answer == "答复"
                    && x.turn().unwrap().budget == 8192
                    && x.turn().unwrap().used == 1024
                    && x.turn().unwrap().compacted,
                "closed panel receives completion and context accounting"
            );
            {
                let saved = x.clone();
                let priorId = x.turn().unwrap().mid;
                test!(
                    std::ptr::eq(x.chatMeter().unwrap(), x.turn().unwrap())
                        && x.turn().unwrap().contextTurns < 0
                        && x.turn().unwrap().usageLabel() == "≈12.5%",
                    "legacy usage has no fabricated history count or provider attribution"
                );
                x.setDraft("再看一下");
                x.act("ask/send", 0);
                test!(
                    std::ptr::eq(x.chatMeter().unwrap(), x.chatTurn(priorId).unwrap())
                        && !std::ptr::eq(x.chatMeter().unwrap(), x.turn().unwrap()),
                    "pending request distinguishes previous usage"
                );
                askReply!(x.ask.chatId,"\"state\":\"working\",\"contextUsed\":3120,\"contextMax\":262144,\"contextTurns\":7,\"contextReported\":false");
                test!(
                    std::ptr::eq(x.chatMeter().unwrap(), x.turn().unwrap())
                        && x.turn().unwrap().contextTurns == 7
                        && x.turn().unwrap().usageLabel() == "≈1.2%",
                    "large context estimate has decimal precision and confirmed transcript count"
                );
                askReply!(x.ask.chatId,"\"state\":\"working\",\"contextUsed\":0,\"contextMax\":262144,\"activity\":[\"检查历史\"]");
                askReply!(x.ask.chatId,"\"state\":\"working\",\"cid\":131,\"contextUsed\":400,\"contextMax\":262144,\"contextTurns\":0");
                test!(
                    x.turn().unwrap().used == 3120 && x.turn().unwrap().contextTurns == 7,
                    "empty activity and foreign thread updates cannot clear usage"
                );
                askReply!(x.ask.chatId,"\"state\":\"confirm\",\"visualToken\":27,\"contextUsed\":65536,\"contextMax\":262144,\"contextTurns\":7,\"contextReported\":true");
                test!(
                    std::ptr::eq(x.chatMeter().unwrap(), x.turn().unwrap())
                        && x.turn().unwrap().usageLabel() == "25%",
                    "vision confirmation retains last measured usage"
                );
                x.act("ask/see", 0);
                askReply!(x.ask.chatId, "\"state\":\"error\",\"text\":\"暂不可用\"");
                test!(
                    x.turn().unwrap().used == 65536
                        && x.turn().unwrap().contextTurns == 7
                        && x.turn().unwrap().contextReported,
                    "failed request keeps its own receipt instead of switching to an earlier turn"
                );
                x = saved.clone();
                x.setDraft("按新范围继续");
                x.act("ask/send", 0);
                askReply!(x.ask.chatId,"\"state\":\"done\",\"contextTurns\":1,\"contextQuestions\":6,\"contextUsed\":10,\"contextMax\":262144,\"contextNotice\":\"仅保留提问\",\"text\":\"答复\"");
                test!(x.turn().unwrap().contextNotice=="仅保留提问"&&x.turn().unwrap().contextQuestions==6&&x.turn().unwrap().usageLabel()=="<0.1%",
                "restricted history distinguishes questions from answers and never rounds positive usage to zero");
                x.act("ask/edit", 0);
                test!(
                    std::ptr::eq(x.chatMeter().unwrap(), x.chatTurn(priorId).unwrap()),
                    "branch meter excludes replaced and future messages"
                );
                x.act("ask/editCancel", 0);
                x.act("ask/new", 0);
                test!(
                    x.chatMeter().is_none() && x.turn().is_none(),
                    "new conversation does not reuse the last receipt"
                );
                x = saved.clone();
            }
            x.act(
                &("ask/at/".to_owned() + &(running).to_string() + "/edit"),
                0,
            );
            test!(
                x.ask.chatDraft == "下一问\n补充一下",
                "editing the earlier turn includes all corrections, not the follow-up"
            );
            x.act("ask/editCancel", 0);
            x.act("ask/saveProposal", 0);
            test!(
                !x.turn().unwrap().proposal.is_empty(),
                "no preference write before explicit review"
            );
            x.act("ask/proposal", 0);
            x.act("ask/dismiss", 0);
            test!(
                !x.turn().unwrap().proposal.is_empty(),
                "dismiss does not accept proposal"
            );
            x.act("ask/proposal", 0);
            x.act("ask/saveProposal", 0);
            test!(
                x.turn().unwrap().proposal.is_empty(),
                "reviewed preference consumed once"
            );
            x = original.clone();
        }
        x.act("ask/setScope2", 0);
        x.setDraft("这周呢？");
        x.act("ask/send", 0);
        test!(
            payload!()["scope"].str() == "week" && payload!()["context"].is_null(),
            "time scope sent to host"
        );
        askReply!(
            x.ask.chatId,
            "\"state\":\"done\",\"text\":\"没有结果\",\"searched\":true,\"searches\":2"
        );
        test!(
            x.turn().unwrap().searched
                && x.turn().unwrap().searches == 2
                && x.turn().unwrap().refs.is_empty()
                && x.player.pos == originalPos,
            "real search without matching rows"
        );
        x.act("prefs", 0);
        x.act("cfg/open", 0);
        receiveTest!("{\"type\":\"modelConfig\",\"base\":\"https://example.invalid/v1\",\"model\":\"test\",\"enabled\":true,\"tools\":true,\"confirmText\":false}");
        test!(
            !x.cfg.provider.confirmText
                && !x.cfg.provider.directTextChosen
                && x.cfg.provider.confirmationFields(true) == ",\"confirmText\":false",
            "readback does not re-grant trust"
        );
        x.act("cfg/confirmText", 0);
        test!(
            x.cfg.provider.enabled
                && x.cfg.provider.confirmText
                && !x.cfg.provider.directTextChosen,
            "restore confirmation without disabling Ask"
        );
        x.act("cfg/save", 0);
        receiveTest!("{\"type\":\"modelSaved\",\"base\":\"https://example.invalid/v1\",\"model\":\"test\",\"enabled\":true,\"tools\":true}");
        x.act("esc", 0);
        x.setDraft("继续");
        x.act("ask/send", 0);
        test!(
            payload!()["context"].is_null(),
            "no UI-side replay after revision"
        );
        x.act("ask/stop", 0);
        x.forgetAsk();
        x.act("ask/toggle", 0);
        loadEmpty!();
        x.act("ask/suggest0", 0);
        test!(
            x.turn().is_none() && !x.ask.chatDraft.is_empty(),
            "examples never auto-submit"
        );
        x.setDraft("帮我找到「文档」");
        x.act("ask/send", 0);
        let first = x.ask.chatId;
        test!(
            x.turn().is_some() && x.turn().unwrap().awaitingConsent,
            "early hide can recover an as-yet-unapproved question"
        );
        askReply!(
            first,
            "\"state\":\"confirm\",\"text\":\"仅在确认后发送\",\"canRemember\":true"
        );
        test!(
            x.ask.chatState == "confirm" && !x.chatEditing() && x.turn().unwrap().canRemember,
            "per-turn consent with optional remember"
        );
        {
            let once = parse(&approvedAsk(&x.ask.chatPayload, false));
            let persistent = parse(&approvedAsk(&x.ask.chatPayload, true));

            test!(
                once["consent"].boolean() && once["rememberText"].is_null(),
                "one-shot never persists"
            );
            test!(
                persistent["consent"].boolean()
                    && persistent["rememberText"].boolean()
                    && persistent["id"].num(0) == first,
                "remember choice applies to matching question"
            );
            let mut trial = x.clone();
            trial.act("ask/remember", 0);
            test!(
                trial.ask.chatState == "working"
                    && !trial.turn().unwrap().canRemember
                    && !trial.turn().unwrap().awaitingConsent,
                "approve direct text only once"
            );
            trial = x.clone();
            trial.act("esc", 0);
            test!(
                trial.ask.chatOpen
                    && trial.chatEditing()
                    && trial.ask.chatDraft == "帮我找到「文档」",
                "escape keeps draft and conversation"
            );
        }
        x.act("ask/stop", 0);
        test!(
            x.ask.chatOpen
                && x.chatEditing()
                && x.turn().is_none()
                && x.ask.chatDraft == "帮我找到「文档」",
            "cancel restores draft"
        );
        x.act("ask/send", 0);
        askReply!(first, "\"state\":\"done\",\"text\":\"过期结果\"");
        test!(
            x.asking() && x.turn().unwrap().answer.is_empty(),
            "stale answer ignored"
        );
        askReply!(x.ask.chatId,"\"state\":\"done\",\"text\":\"找到两个时刻\",\"searched\":true,\"searches\":1,\"refs\":[{\"lane\":0,\"at\":".to_owned()+&(a+100000).to_string()+"},{\"lane\":2,\"at\":"+&(a+0).to_string()+"},{\"lane\":1,\"at\":"+&(a+600000).to_string()+"}]");
        test!(
            x.turn().unwrap().refs.len() == 2
                && x.player.pos == originalPos
                && x.turn().unwrap().answer == "找到两个时刻",
            "valid sources without implicit seek or injected citations"
        );
        {
            let original = x.clone();
            macro_rules! submit {
                () => {{
                    x.setDraft("把刚才的画面调出来");
                    x.act("ask/send", 0);
                    let data = payload!();
                    test!(
                        data["cid"].num(0) == original.ask.chatCid
                            && x.ask.chats[x.ask.chatIndex as usize][0].refs.len() == 2
                            && data["context"].is_null(),
                        "follow-up references local session without resending client OCR"
                    );
                }};
            }
            submit!();
            x.ask.chatScroll = 74;
            x.turnMut().unwrap().expanded = true;
            x.ask.chatTail = false;
            askReply!(x.ask.chatId,"\"state\":\"working\",\"text\":\"正在回答\",\"partial\":\"一段\",\"activity\":[\"查找历史\"]");
            askReply!(x.ask.chatId,"\"state\":\"working\",\"text\":\"正在回答\",\"partial\":\"一段文字\",\"activity\":[\"查找历史\"]");
            test!(
                x.ask.chatScroll == 74
                    && x.turn().unwrap().expanded
                    && x.turn().unwrap().answer == "一段文字"
                    && x.turn().unwrap().activity.len() == 1,
                "stream does not duplicate or steal scroll"
            );
            let done="\"state\":\"done\",\"text\":\"定位请求\",\"searched\":true,\"reveal\":1,\"refs\":[{\"lane\":2,\"at\":".to_owned()+&(a+0).to_string()+"},{\"lane\":1,\"at\":"+&(a+600000).to_string()+"}],\"anchors\":[{\"offset\":1,\"ref\":0},{\"offset\":4,\"ref\":1},{\"offset\":500,\"ref\":1}]";
            askReply!(x.ask.chatId, done);
            test!(
                x.turn().unwrap().anchors.len() == 1
                    && x.turn().unwrap().anchors[0].1 == 0
                    && x.turn().unwrap().answer == "定位请求",
                "invalid citations cannot shift a valid source or duplicate text"
            );
            test!(
                x.player.pos == a + 600000 && x.player.lane == 1 && x.turn().unwrap().reveal == 0,
                "verified reveal seeks on the requested monitor"
            );
            x = original.clone();
            submit!();
            x.moveTo(a + 51000);
            askReply!(x.ask.chatId, done);
            test!(
                x.player.pos == a + 51000 && x.turn().unwrap().reveal == 0,
                "manual seek outranks pending reveal"
            );
            x = original.clone();
            submit!();
            x.act("ask/stop", 0);
            askReply!(x.ask.chatId - 1, done);
            test!(
                x.player.pos == originalPos,
                "cancelled request cannot navigate"
            );
            x = original.clone();
        }
        x.act("ask/ref0", 0);
        test!(
            x.player.pos == a + 100000,
            "explicit citation selection seeks"
        );
        x.act("ask/ref1", 0);
        test!(
            x.player.lane == 1 && x.player.pos == a + 600000,
            "cross-display citation"
        );
        x.act("ask/follow", 0);
        test!(x.turn().unwrap().follow, "follow the selected answer");
        x.act("ask/new", 0);
        x.act("ask/tasks", 0);
        receiveTest!(
            "{\"type\":\"chatStore\",\"op\":\"list\",\"request\":".to_owned()
                + &(x.ask.chatList).to_string()
                + ",\"threads\":[{\"cid\":80,\"mid\":81,\"title\":\"文档\",\"follow\":true}]}"
        );
        x.act("ask/task/0", 0);
        receiveTest!("{\"type\":\"chatStore\",\"op\":\"load\",\"request\":".to_owned()+&(x.ask.chatLoad).to_string()+
        ",\"cid\":80,\"turns\":[{\"mid\":81,\"q\":\"文档\",\"text\":\"一条\",\"follow\":true}]}");
        test!(
            x.turn().is_some() && x.turn().unwrap().follow && x.ask.chatCid == 80,
            "reopen followed answer"
        );
        {
            x.setDraft("还没发");
            x.suspendAsk();
            test!(
                !x.ask.chatOpen && x.turn().is_none() && x.ask.chatDraft.is_empty(),
                "suspend releases transcript and draft"
            );
            x.act("ask/toggle", 0);
            let ticket = x.ask.chatLoad;
            store!("load", ticket - 1, "\"cid\":600,\"draft\":\"过时\"");
            test!(
                x.ask.chatDraft.is_empty() && x.ask.chatLoad == ticket,
                "ignore late restoration from a previous page"
            );
            {
                let saved = x.clone();
                x.setDraft("接着问");
                x.act("ask/toggle", 0);
                test!(
                    !x.ask.chatOpen
                        && x.restoringChat()
                        && x.ask.chatCid == 0
                        && x.ask.chatLoadedDraft.is_empty()
                        && x.ask.chatDraft == "接着问",
                    "collapsing a pane during restore cannot create a new thread"
                );
                store!("load",ticket,"\"cid\":80,\"draft\":\"旧草稿\",\"turns\":[{\"mid\":89,\"q\":\"前文\",\"text\":\"答复\"}]");
                test!(
                    x.ask.chatCid == 80
                        && x.ask.chatDraft == "旧草稿\n接着问"
                        && x.ask.chatLoadedDraft == x.ask.chatDraft,
                    "a collapsed pane saves both draft parts to the restored thread"
                );
                x.act("ask/toggle", 0);
                x.act("ask/send", 0);
                test!(
                    x.asking() && payload!()["cid"].num(0) == 80 && x.ask.chats[0].len() == 2,
                    "reopening a collapsed pane continues the loaded dialogue"
                );
                x = saved.clone();
                x.setDraft("再问");
                x.act("ask/history", 0);
                let search = x.ask.chatList;
                x.ask.chatFind = "查找历史".into();
                x.composition = "wen".into();
                x.caret = 3;
                store!("load",ticket,"\"cid\":80,\"draft\":\"旧草稿\",\"turns\":[{\"mid\":89,\"q\":\"前文\",\"text\":\"答复\"}]");
                test!(
                    x.chatFinding()
                        && x.ask.chatList == search
                        && x.editBuffer() == "查找历史"
                        && x.composition == "wen"
                        && x.caret == 3
                        && x.ask.chatDraft == "旧草稿\n再问",
                    "restore leaves the history editor and IME in their own buffer"
                );
                x.act("ask/dismiss", 0);
                test!(
                    x.chatEditing()
                        && x.composition.is_empty()
                        && x.caret == utf16_len(&x.ask.chatDraft)
                        && !x.asking(),
                    "history composition cannot become a question"
                );
                x = saved.clone();
                x.setDraft("问题");
                x.act("ask/history", 0);
                x.composition = "zi".into();
                x.caret = 1;
                store!("load",ticket,"\"cid\":80,\"active\":{\"cid\":80,\"state\":\"confirm\",\"id\":81,\"visualToken\":44,\"q\":\"上一问\"}");
                test!(x.ask.chatState=="confirm"&&!x.chatFinding()&&x.ask.chatList==0&&x.composition.is_empty()&&x.ask.chatDraft=="问题",
                "a restored vision prompt closes history without carrying its unfinished IME text");
                x = saved.clone();
                x.setDraft("保留在原对话");
                x.act("ask/history", 0);
                store!(
                    "list",
                    x.ask.chatList,
                    "\"threads\":[{\"cid\":90,\"title\":\"另一段对话\"}]"
                );
                x.act("ask/history/0", 0);
                let selected = x.ask.chatLoad;
                store!("load", ticket, "\"cid\":80,\"draft\":\"上一段草稿\"");
                test!(
                    x.restoringChat()
                        && x.ask.chatLoad == selected
                        && x.ask.chatDraft.is_empty()
                        && x.ask.chatRestoreRequest == selected,
                    "choosing another thread detaches the unresolved draft from the new load"
                );
                store!("load", selected, "\"cid\":90,\"draft\":\"当前草稿\"");
                test!(
                    x.ask.chatCid == 90 && x.ask.chatDraft == "当前草稿",
                    "late drafts do not follow the user into another dialogue"
                );
                x = saved.clone();
                x.setDraft("等一下");
                x.act("ask/send", 0);
                test!(
                    x.restoringChat()
                        && x.ask.chatLoad == ticket
                        && x.ask.chatCid == 0
                        && !x.asking()
                        && x.ask.chatDraft == "等一下",
                    "Enter during restore never opens an empty conversation"
                );
                store!("load", ticket, "\"cid\":80,\"error\":\"失败\"");
                x.act("ask/send", 0);
                test!(
                    x.restoringChat() && !x.asking() && x.ask.chatDraft == "等一下",
                    "failed restore never sends without history"
                );
                x.act("ask/reload", 0);
                x.composition = "ne".into();
                x.caret = 1;
                test!(
                    x.ask.chatLoadCid == 80
                        && x.ask.chatRestoreRequest == x.ask.chatLoad
                        && ticket != x.ask.chatLoad,
                    "retry uses a fresh ticket for the same resolved conversation"
                );
                store!("load",x.ask.chatLoad,"\"cid\":80,\"turns\":[{\"mid\":89,\"q\":\"原问题\",\"text\":\"原答复\",\n                \"contextTurns\":4,\"contextQuestions\":1,\"contextNotice\":\"授权已收窄\",\"contextReported\":true,\"contextUsed\":128,\"contextMax\":8192}]");
                test!(
                    x.chatMeter().is_some()
                        && x.chatMeter().unwrap().contextTurns == 4
                        && x.chatMeter().unwrap().contextQuestions == 1
                        && x.chatMeter().unwrap().contextNotice == "授权已收窄"
                        && x.chatMeter().unwrap().contextReported
                        && x.ask.chatDraft == "等一下"
                        && x.composition == "ne"
                        && x.caret == 1,
                    "restoration keeps the receipt and in-progress IME"
                );
                x.composition.clear();
                x.act("ask/send", 0);
                test!(
                    x.asking() && payload!()["cid"].num(0) == 80 && x.ask.chats[0].len() == 2,
                    "retried load continues the selected conversation"
                );
                x = saved.clone();
            }
            store!("load",ticket,"\"cid\":80,\"draft\":\"还没发\",\"turns\":[{\"mid\":89,\"q\":\"第一步\",\"text\":\"你好\",\"activity\":[\"接收输入\"]}],\"more\":true");
            test!(
                x.turn().is_some()
                    && x.turn().unwrap().mid == 89
                    && x.ask.chatDraft == "还没发"
                    && x.turn().unwrap().activity.len() == 1,
                "reopen restores draft and transcript without sending"
            );
            x.ask.chatScroll = 17;
            x.ask.chatTail = false;
            x.chatFetch(80, 0, -1);
            store!("load",x.ask.chatLoad,"\"cid\":80,\"before\":89,\"turns\":[{\"mid\":87,\"q\":\"一\",\"text\":\"二\"},{\"mid\":88,\"q\":\"三\",\"text\":\"四\"},{\"mid\":89,\"q\":\"重复\"}]");
            test!(
                x.ask.chats[0].len() == 3
                    && x.turn().unwrap().mid == 89
                    && x.ask.chatScroll == 417
                    && x.ask.chatDraft == "还没发",
                "older page prepends without duplicates, preserving the reading anchor and draft"
            );
            x.act("ask/history", 0);
            test!(
                x.chatFinding() && x.editBuffer().is_empty(),
                "history has an independent IME buffer"
            );
            let firstTicket = x.ask.chatList;
            *x.editBufferMut() = "工作".into();
            x.chatBrowse(false);
            store!(
                "list",
                firstTicket,
                "\"threads\":[{\"cid\":2,\"title\":\"过时\"}]"
            );
            test!(
                x.ask.chatTitles.is_empty(),
                "older search cannot replace current results"
            );
            store!(
                "list",
                x.ask.chatList,
                "\"threads\":[],\"more\":true,\"before\":33,\"resume\":23"
            );
            x.act("ask/more", 0);
            test!(
                x.ask.chatList > 0,
                "continue a sparse local search across an empty page"
            );
            store!(
                "list",
                x.ask.chatList,
                "\"threads\":[{\"cid\":9,\"mid\":23,\"title\":\"工作日志\"}]"
            );
            x.act("ask/remove/0", 0);
            test!(
                x.ask.chatRemove == 9 && x.ask.chatTitles.len() == 1,
                "deletion requires confirmation"
            );
            x.act("ask/dismiss", 0);
            test!(
                x.ask.chatDraft == "还没发" && x.caret == utf16_len(&x.ask.chatDraft),
                "dismiss search restores composer"
            );
            x.act("ask/history", 0);
            store!(
                "list",
                x.ask.chatList,
                "\"threads\":[{\"cid\":80,\"title\":\"第一步\"}]"
            );
            x.act("ask/clear", 0);
            test!(
                x.ask.chatRemove == -1 && x.turn().is_some(),
                "clear all also requires confirmation"
            );
            x.act("ask/clear", 0);
            store!("clear", 0, "\"cid\":0");
            test!(
                x.turn().is_none() && x.ask.chatDraft.is_empty() && x.ask.chatTitles.is_empty(),
                "confirmed clear invalidates in-memory content"
            );
            x.suspendAsk();
            x.act("ask/toggle", 0);
            store!("load",x.ask.chatLoad,"\"cid\":99,\"turns\":[{\"mid\":98,\"scope\":\"here\",\"at\":".to_owned()+&(x.timeline.first).to_string()+
            ",\"lane\":0,\"q\":\"旧\",\"text\":\"已完成\"}],\"active\":{\"scope\":\"here\",\"lane\":1,\"textOnly\":true,\"at\":"+&(x.timeline.last).to_string()+
            ",\"state\":\"working\",\"id\":100,\"q\":\"待续\",\"partial\":\"正在处理\"}");
            test!(
                x.ask.chatAttached
                    && x.ask.imageLane == 1
                    && x.ask.imageAt == x.timeline.last
                    && x.ask.chatNearbyText
                    && !x.ask.chatImage,
                "active screen and text grant override prior session pin"
            );
            test!(
                x.asking() && x.turn().is_some() && x.turn().unwrap().answer == "正在处理",
                "reattach an in-flight turn after reopening"
            );
            askReply!(100, "\"state\":\"done\",\"text\":\"已完成\"");
            test!(
                x.turn().unwrap().done && x.turn().unwrap().answer == "已完成",
                "resume accepts completion without duplicates"
            );
            {
                let saved = x.clone();
                x.suspendAsk();
                x.act("ask/toggle", 0);
                store!("load",x.ask.chatLoad,"\"cid\":99,\"turns\":[\n                {\"mid\":100,\"q\":\"最初\",\"text\":\"第一次答复\",\"supplements\":[{\"inputId\":101,\"mode\":\"steer\",\"q\":\"补充\"}]},\n                {\"mid\":104,\"q\":\"临时纠正\",\"text\":\"第二次答复\",\"mode\":\"steer\"}],\n                \"active\":{\"state\":\"working\",\"id\":100,\"mid\":102,\"q\":\"排在后面的追问\",\"mode\":\"follow\",\n                \"priorTurns\":[{\"mid\":100,\"q\":\"最初\",\"text\":\"第一次答复\"},{\"mid\":104,\"q\":\"临时纠正\",\"text\":\"第二次答复\"}],\n                \"accepted\":[101,102,104],\"pending\":[{\"inputId\":103,\"q\":\"待答\",\"mode\":\"follow\"}],\"partial\":\"第三次\"}");
                test!(x.asking()&&x.ask.chatId==100&&x.turn().unwrap().mid==102&&x.turn().unwrap().mode=="follow"&&x.ask.chats[0].len()==3&&
                 x.chatTurn(100).unwrap().supplements.len()==1&&x.chatTurn(104).unwrap().answer=="第二次答复"&&
                 x.ask.chatPending.len()==1&&x.ask.chatPending[0].inputId==103,
                 "reopen during a follow-up deduplicates committed earlier turns, preserves queue and execution order");
                askReply!(100,"\"mid\":103,\"mode\":\"follow\",\"q\":\"待答\",\"text\":\"第四次答复\",\"state\":\"done\",\"accepted\":[101,104,102,103],\n                  \"priorTurns\":[{\"mid\":102,\"q\":\"排在后面的追问\",\"text\":\"第三次答复\",\"mode\":\"follow\"}]");
                test!(
                    !x.asking()
                        && x.ask.chatPending.is_empty()
                        && x.ask.chatDraft.is_empty()
                        && x.ask.chats[0].len() == 4
                        && x.turn().unwrap().answer == "第四次答复"
                        && x.chatTurn(102).unwrap().answer == "第三次答复",
                    "completion can advance and close the final subturn in a single event"
                );
                x.suspendAsk();
                x.act("ask/toggle", 0);
                store!("load",x.ask.chatLoad,"\"cid\":99,\"turns\":[{\"mid\":104,\"q\":\"先处理\",\"text\":\"先答\",\"mode\":\"steer\"},\n                {\"mid\":102,\"q\":\"后处理\",\"text\":\"后答\",\"mode\":\"follow\"},{\"mid\":103,\"q\":\"待答\",\"text\":\"第四次答复\",\"mode\":\"follow\"}]");
                test!(
                    x.ask.chats[0].len() == 3
                        && x.ask.chats[0][1].mid == 102
                        && x.ask.chats[0][1].mode == "follow"
                        && x.turn().unwrap().mid == 103,
                    "history order follows persisted sequence even when IDs are not monotonic"
                );
                x.chatFetch(99, 0, -1);
                store!("load",x.ask.chatLoad,"\"cid\":99,\"before\":104,\"turns\":[{\"mid\":105,\"q\":\"早些时候\",\"text\":\"答复\"},{\"mid\":104,\"q\":\"重叠\",\"text\":\"重叠\"}]");
                test!(
                    x.ask.chats[0].len() == 4
                        && x.ask.chats[0][0].mid == 105
                        && x.chatTurn(104).unwrap().q == "先处理",
                    "older pagination keeps nonmonotonic IDs and skips overlapping replies"
                );
                x = saved.clone();
            }
            for _ in 0..66 {
                x.setDraft("连续问答");
                x.act("ask/send", 0);
                askReply!(x.ask.chatId, "\"state\":\"done\",\"text\":\"已答复\"");
            }
            test!(
                x.ask.chats[0].len() == 64 && x.ask.chatMore,
                "live transcript remains bounded and older messages are pageable"
            );
            let before = x.ask.chats[0][0].mid;
            x.chatFetch(x.ask.chatCid, 0, -1);
            store!(
                "load",
                x.ask.chatLoad,
                "\"cid\":99,\"before\":".to_owned()
                    + &(before).to_string()
                    + ",\"turns\":[{\"mid\":100,\"q\":\"最早\",\"text\":\"第一条\"}]"
            );
            test!(
                x.ask.chats[0][0].mid == 100 && x.ask.chatNewer && x.ask.chats[0].len() == 64,
                "reverse paging evicts only the opposite edge"
            );
            let after = x.turn().unwrap().mid;
            x.chatFetch(x.ask.chatCid, 0, 1);
            store!(
                "load",
                x.ask.chatLoad,
                "\"cid\":99,\"after\":".to_owned()
                    + &(after).to_string()
                    + ",\"turns\":[{\"mid\":"
                    + &(after + 1).to_string()
                    + ",\"q\":\"末尾\",\"text\":\"最后\"}]"
            );
            test!(
                x.ask.chatMore
                    && !x.ask.chatNewer
                    && x.turn().unwrap().answer == "最后"
                    && x.ask.chats[0].len() == 64,
                "forward paging rejoins newest answer"
            );
        }
        x.forgetAsk();
        test!(
            x.ask.chats.is_empty() && x.ask.chatDraft.is_empty(),
            "clear private session"
        );
        x.act("prefs", 0);
        x.act("cfg/open", 0);
        test!(
            x.sheet == "model" && !x.cfg.provider.loaded,
            "settings to provider"
        );
        receiveTest!("{\"type\":\"modelConfig\",\"base\":\"https://example.invalid/v1\",\"model\":\"offline-sample\",\"key\":\"must-not-hydrate\",\"hasKey\":true,\"enabled\":true,\"vision\":true,\"context\":262144,\"output\":65536,\"effort\":\"high\"}");
        {
            let mut edit = x.clone();
            edit.act("cfg/soul", 0);
            test!(
                edit.cfg.provider.soulPage
                    && edit.editingProvider()
                    && edit.cfg.provider.field == 5,
                "soul editor focus"
            );
            *edit.editBufferMut() = "请先给结论\n再给依据".into();
            edit.providerChanged();
            edit.act("cfg/soulDone", 0);
            test!(
                edit.cfg.provider.soulEdited
                    && !edit.cfg.provider.soulPage
                    && edit.cfg.provider.input[5].len() > 0,
                "apply style locally"
            );
            edit.act("cfg/soul", 0);
            edit.act("cfg/soulReset", 0);
            edit.act("esc", 0);
            test!(
                !edit.cfg.provider.input[5].is_empty() && edit.sheet == "model",
                "discard style reset"
            );
            edit.providerFocus(2);
            edit.providerChanged();
            test!(
                edit.cfg.provider.input[5].is_empty() && !edit.cfg.provider.soulEdited,
                "never retarget previous style"
            );
        }
        test!(
            x.cfg.provider.input[1].is_empty()
                && x.cfg.provider.hasKey
                && x.cfg.provider.effort == 4,
            "never hydrate stored key"
        );
        for key in ["cfg/tools", "cfg/vision", "cfg/remove"] {
            let mut trial = x.clone();
            trial.act("cfg/confirmText", 0);
            trial.act(key, 0);
            test!(
                trial.cfg.provider.confirmText && !trial.cfg.provider.directTextChosen,
                "capability or key removal resets trust"
            );
        }
        x.act("cfg/confirmText", 0);
        x.act("cfg/field1", 0);
        x.cfg.provider.input[1] = "temporary".into();
        x.providerChanged();
        x.act("cfg/eye", 0);
        test!(x.cfg.provider.showKey, "reveal new key");
        test!(
            x.cfg.provider.confirmText && !x.cfg.provider.directTextChosen,
            "key rotation resets trust"
        );
        x.act("cfg/confirmText", 0);
        x.act("cfg/field0", 0);
        x.cfg.provider.input[0] = "https://other.invalid/v1".into();
        x.providerChanged();
        test!(
            x.cfg.provider.input[1].is_empty()
                && x.cfg.provider.clearKey
                && !x.cfg.provider.hasKey
                && !x.cfg.provider.showKey,
            "credential isolated by destination"
        );
        test!(
            x.cfg.provider.confirmText && !x.cfg.provider.directTextChosen,
            "address change resets trust"
        );
        x.act("cfg/confirmText", 0);
        x.act("cfg/list", 0);
        let staleId = x.cfg.providerId;
        x.act("cfg/field2", 0);
        x.cfg.provider.input[2] = "new".into();
        x.providerChanged();
        test!(
            x.cfg.provider.confirmText && !x.cfg.provider.directTextChosen,
            "typed model resets trust"
        );
        receiveTest!(
            "{\"type\":\"modelResult\",\"id\":".to_owned()
                + &(staleId).to_string()
                + ",\"ok\":true,\"models\":[\"obsolete\"]}"
        );
        test!(
            x.cfg.provider.models.is_empty(),
            "ignore stale provider response"
        );
        x.act("cfg/confirmText", 0);
        x.act("cfg/list", 0);
        receiveTest!(
            "{\"type\":\"modelResult\",\"id\":".to_owned()
                + &(x.cfg.providerId).to_string()
                + ",\"ok\":true,\"models\":[\"model-a\",\"model-b\"]}"
        );
        x.act("cfg/choice1", 0);
        test!(x.cfg.provider.input[2] == "model-b", "choose fetched model");
        test!(
            x.cfg.provider.confirmText && !x.cfg.provider.directTextChosen,
            "fetched model resets trust"
        );
        x.act("cfg/size0", 0);
        x.act("cfg/size7", 0);
        x.act("cfg/save", 0);
        test!(
            x.cfg.provider.error && !x.cfg.provider.saving,
            "reject oversized output"
        );
        x.act("cfg/size3", 0);
        x.act("cfg/thinking", 0);
        x.act("cfg/effort", 0);
        x.act("cfg/choice5", 0);
        test!(
            x.cfg.provider.thinking
                && x.cfg.provider.effort == 5
                && x.cfg.provider.limit(3) == 262144,
            "advanced options"
        );
        x.act("cfg/test", 0);
        receiveTest!(
            "{\"type\":\"modelResult\",\"id\":".to_owned()
                + &(x.cfg.providerId).to_string()
                + ",\"ok\":true,\"message\":\"OK\"}"
        );
        test!(
            x.cfg.provider.status == "OK" && !x.cfg.provider.error,
            "test model"
        );
        x.act("cfg/save", 0);
        test!(x.cfg.provider.saving, "save in flight");
        receiveTest!(
            "{\"type\":\"modelSaved\",\"model\":\"model-b\",\"enabled\":true,\"vision\":true}"
        );
        test!(
            x.sheet == "settings" && x.cfg.visionEnabled && x.cfg.configuredModel == "model-b",
            "save without returning a key"
        );
        x.act("esc", 0);
        x.act("ask/toggle", 0);
        loadEmpty!();
        x.act("view", 2);
        x.act("ask/image", 0);
        test!(!x.ask.chatImage, "reject ambiguous image lane");
        {
            let mut trial = x.clone();
            trial.act("seek", a + 260000);
            trial.act("ask/attach", 0);
            trial.act("ask/image0", 0);
            test!(
                !trial.ask.chatImage && !trial.asking(),
                "missing frame cannot attach"
            );
            trial.act("ask/attach", 0);
            trial.act("ask/image1", 0);
            test!(
                trial.ask.chatImage
                    && trial.ask.imageLane == 1
                    && trial.ask.imageAt == a + 260000
                    && !trial.asking(),
                "secondary attachment does not submit"
            );
            trial.act("ask/scope", 0);
            trial.act("ask/setScope3", 0);
            test!(
                trial.ask.chatPop.is_empty() && trial.ask.chatImage && trial.ask.chatScope != 3,
                "scope cannot silently discard explicit attachment"
            );
            trial.act("ask/detach", 0);
            trial.setDraft("保留原文\n下一行");
            trial.act("ask/send", 0);
            test!(
                trial.turn().is_some()
                    && !trial.turn().unwrap().image
                    && trial.turn().unwrap().q == "保留原文\n下一行",
                "removed image excluded from multiline question"
            );
            trial = x.clone();
            trial.act("ask/image0", 0);
            test!(
                !trial.ask.chatImage,
                "stale image choice ignored outside chooser"
            );
        }
        x.act("view", 0);
        x.act("seek", a);
        x.act("ask/image", 0);
        x.act("seek", a + 100000);
        x.setDraft("图片内容");
        x.act("ask/send", 0);
        test!(
            x.turn().unwrap().image
                && x.turn().unwrap().lane == 0
                && x.turn().unwrap().at == a
                && !x.ask.chatImage,
            "one-shot pinned frame"
        );
        askReply!(
            x.ask.chatId,
            "\"state\":\"confirm\",\"text\":\"附图\",\"canRemember\":true"
        );
        x.act("ask/remember", 0);
        test!(
            x.ask.chatState == "confirm" && !x.turn().unwrap().canRemember,
            "even a malformed response cannot grant persistent image consent"
        );
        x.act("ask/allow", 0);
        test!(x.ask.chatState == "working", "image can only be sent once");
        askReply!(
            x.ask.chatId,
            "\"state\":\"done\",\"text\":\"图片内容\",\"image\":true,\"searched\":false"
        );
        test!(
            x.turn().unwrap().image && !x.turn().unwrap().searched,
            "image-only conversation"
        );
        x.act("ask/retry", 0);
        test!(
            !x.asking() && !x.ask.chatImage && x.ask.chatDraft == "图片内容",
            "image retry returns only the question to the composer"
        );
        x.act("ask/send", 0);
        test!(
            x.turn().is_some() && !x.turn().unwrap().image,
            "retry must not reattach private evidence"
        );
        x.forgetAsk();
        receiveTest!(
            "{\"type\":\"timeline\",\"times\":[[],[]],\"runs\":[],\"stars\":[],\"paused\":true}"
        );
        test!(
            !x.haveFrames() && x.gap(0, x.player.pos) == "已暂停记录",
            "empty paused history"
        );
        x.act("play", 0);
        test!(
            !x.player.playing && x.shortHistory(),
            "disable empty playback"
        );
        x.sheet = "welcome".into();
        x.act("mode2", 0);
        test!(x.prefs.wgc, "choose compatibility");
        x.act("prefs", 0);
        test!(x.sheet == "welcome", "welcome isolation");
        x.act("mode3", 0);
        test!(!x.prefs.wgc, "choose DDA");
        test!(checks >= 81, "interaction coverage");

        assert_eq!(checks, 339, "the full interaction baseline must run");
        eprintln!("Native controls: {checks} state checks passed");
        COMMANDS.with_borrow_mut(|q| *q = saved);
        DIRTY.set(previously_dirty);
    }
}
