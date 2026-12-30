//! A loopback provider chooses tools; the existing Ask worker constructs the
//! progress events. The provider cannot send its next reply until the native
//! renderer has captured the result of the previous tool.
use super::*;
use crate::ask::tests::{call, provider_with_grants, reply};
use std::sync::mpsc::{channel, Receiver, Sender};

pub(crate) enum Event {
    Worker(Value),
    ProviderWaiting(usize, Sender<()>),
}

pub(crate) fn exercise(center: i64, mut payload: Value, consume: impl FnOnce(Receiver<Event>)) {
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
    let (ep, start) = provider_with_grants(
        move |index| {
            if index != 0 {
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
    payload["askRevision"] = json!(1);
    let server = start();
    launch(
        scratch.0.clone(),
        path,
        payload,
        second + 2000,
        Arc::new(AtomicU64::new(1)),
        move |out| {
            assert!(!out.to_string().contains("data:image/"));
            let _ = tx.send(Event::Worker(out));
        },
    )
    .unwrap();
    consume(rx);
    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 4);
    assert!(requests[1]["messages"].to_string().contains("Dolomites"));
    assert!(requests[2]["messages"]
        .to_string()
        .contains("data:image/jpeg;base64,"));
    assert!(requests[3]["messages"].to_string().contains("项目讨论"));
}
