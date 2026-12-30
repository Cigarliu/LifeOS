//! A loopback provider chooses tools; the existing Ask worker constructs the
//! progress events. The provider cannot send its next reply until the native
//! renderer has captured the result of the previous tool.
use super::*;
use crate::ask::tests::{call, provider_with_grants, reply};
use std::sync::mpsc::{channel, Receiver, Sender};

pub(crate) enum Event {
    Worker(Value),
    Signal(crate::events::Subscription),
    ProviderWaiting(usize, Sender<()>),
}

pub(crate) fn issued(center: i64, turn: u64) -> i64 {
    center + 122_000 + (turn as i64 - 1) * 4000
}

pub(crate) fn exercise(center: i64, consume: impl FnOnce(Receiver<Event>, &mut dyn FnMut(Value))) {
    let dir = std::env::temp_dir().join(format!("lifeos-live-{}-{}", std::process::id(), now_ms()));
    fs::create_dir(&dir).unwrap();
    let scratch = Scratch(dir);
    let path = scratch.0.join("history.db");
    let second = center + 120_000;
    {
        let mut archive = Archive::open(&path).unwrap();
        for (m, t, source, app, text) in [
            (0, center, "left", "msedge", "山脊之上 · Dolomites, Italy"),
            (1, second, "right", "WeChat", "项目讨论 · 拖动和回放"),
        ] {
            let app = archive.label(app.into(), String::new).unwrap();
            let sample = Sample {
                m,
                t,
                until: t + 2000,
                app,
                size: (1920, 1080),
                hevc: false,
            };
            // The first access unit is the exact frame used by the renderer.
            let idr = fs::read(format!("target/live-{source}.avc")).unwrap();
            archive.store(&sample, t, None, &idr).unwrap();
            archive.annotate(m, t, text).unwrap();
        }
    }

    let (tx, rx) = channel();
    let pause = tx.clone();
    // Use separate SSE writes so the counter measures real arrival intervals.
    let (call_delta, stop) = call("article", "read_moment", json!({"at":center,"screen":1}));
    let first = (
        json!([
            {"role":"assistant","content":"先核对"},
            {"content":"主屏文章里的地名，"},
            {"content":"再查副屏讨论。"},
            call_delta
        ]),
        stop,
    );
    // The next user turn starts on the last frame located by the first.
    // Target its green reply without a lookup or a source ID from turn one.
    let (current, stop) = call(
        "green",
        "inspect_region",
        json!({"current":true,"screen":2,
            "region":{"x":0.59,"y":0.405,"width":0.27,"height":0.1}}),
    );
    let follow_up = (
        json!([
            {"role":"assistant","content":"我再看一眼"},
            {"content":"副屏绿色"},
            {"content":"气泡里的字。"},
            current
        ]),
        stop,
    );
    let (ep, start) = provider_with_grants(
        move |index| {
            if matches!(index, 1..=3 | 5) {
                let (ack, ready) = channel();
                pause.send(Event::ProviderWaiting(index, ack)).unwrap();
                ready
                    .recv_timeout(Duration::from_secs(30))
                    .expect("UI did not render a live step");
            }
            true
        },
        vec![
            first,
            call(
                "title",
                "inspect_region",
                json!({"source_id":1,"region":{"x":0.17,"y":0.62,"width":0.214,"height":0.182}}),
            ),
            call("chat", "read_moment", json!({"at":second,"screen":2})),
            reply("主屏文章标注的地点是意大利多洛米蒂山脉。副屏在讨论拖动和回放。"),
            follow_up,
            reply("绿色气泡里写着「再看一下拖动和回放的效果。」"),
        ],
        || {},
    );
    assert!(ep.profile.base.starts_with("http://127.0.0.1:"));
    crate::model_config::handle(
        &scratch.0,
        &json!({
            "cmd":"modelSave","base":ep.profile.base,"model":"protocol","clearKey":true,"soul":"",
            "enabled":true,"tools":true,"confirmText":false,"directTextChosen":true,
            "vision":true,"visual":"always","alwaysChosen":true,"context":32768,"output":2048
        }),
        |out| assert_eq!(out["type"], "modelSaved"),
    );
    let actual = crate::model_config::read(&scratch.0).unwrap();
    assert!(actual.base == ep.profile.base && actual.key.is_empty() && !actual.confirm_text);
    let recorder = Arc::new(crate::events::diagnostics::Recorder::new(256));
    let epoch = Arc::new(AtomicU64::new(0));
    let server = start();
    consume(rx, &mut |mut payload: Value| {
        let ticket = epoch.fetch_add(1, Ordering::AcqRel) + 1;
        payload["askRevision"] = json!(ticket);
        let post = tx.clone();
        let wake = tx.clone();
        launch_events(
            scratch.0.clone(),
            path.clone(),
            payload,
            issued(center, ticket),
            epoch.clone(),
            move |out| {
                assert!(!out.to_string().contains("data:image/"));
                let _ = post.send(Event::Worker(out));
            },
            move |signal| {
                let _ = wake.send(Event::Signal(signal));
            },
            Some(recorder.clone()),
        )
        .unwrap();
    });
    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 6);
    assert!(requests[1]["messages"].to_string().contains("Dolomites"));
    assert!(requests[2]["messages"]
        .to_string()
        .contains("data:image/jpeg;base64,"));
    assert!(requests[3]["messages"].to_string().contains("项目讨论"));
    let history = requests[4]["messages"].to_string();
    assert!(history.contains("意大利多洛米蒂山脉"));
    assert!(!history.contains("data:image/"));
    assert_eq!(
        requests[5]["messages"]
            .to_string()
            .matches("data:image/jpeg;base64,")
            .count(),
        1
    );
    let report = recorder.snapshot();
    let replayed = crate::events::diagnostics::replay(&report, |_, _, _| {});
    assert_eq!(replayed.as_ref(), Some(&report["stats"]));
    fs::write(
        "target/evidence/live-diagnostics.json",
        serde_json::to_vec_pretty(&report).unwrap(),
    )
    .unwrap();
}
