//! Separate process only. Same evidence for controlled reading and full Ask.
//! Neither profile nor a user's archive is consulted by this fixture.
use super::*;
use crate::{continuity, platform::Signals};
fn search(path: &Path, input: &Value, when: i64) -> Search {
    Search {
        path: path.to_owned(),
        scope: Scope::new(input, when).unwrap(),
        discovery: Default::default(),
        calls: Default::default(),
        completed: Default::default(),
        ids: Default::default(),
        epoch: Default::default(),
        ticket: 0,
        idle: Default::default(),
    }
}
fn first_letter(text: &str) -> Option<char> {
    let txt = text
        .trim()
        .trim_matches(|c: char| matches!(c, '*' | '.' | '。' | ' ' | '\n'));
    matches!(txt, "A" | "B" | "C").then(|| txt.chars().next().unwrap())
}
#[test]
#[ignore = "process-isolated fixture, loopback model only when explicitly requested"]
fn real_sequence_probe() {
    let now = now_ms();
    let dir = std::env::temp_dir().join(format!(
        "lifeos-sequence-probe-{}-{now}",
        std::process::id()
    ));
    fs::create_dir(&dir).unwrap();
    let scratch = Scratch(dir);
    let path = scratch.0.join("history.db");
    let mut db = Archive::open(&path).unwrap();
    let t = now - 20_000;
    continuity::configure(true);
    for (k, app) in ["Browser", "Editor", "Preview"].into_iter().enumerate() {
        let at = t + (k as i64 - 1) * 2000;
        for (m, name) in [(0, app), (1, "OtherScreenDecoy")] {
            let id = db.label(name.into(), String::new).unwrap();
            db.store(
                &Sample {
                    m,
                    t: at,
                    until: at + 2000,
                    app: id,
                    size: (128, 96),
                    hevc: false,
                },
                at,
                None,
                &[0, 0, 1, 101, 4],
            )
            .unwrap();
        }
        let events = match k {
            1 => vec![
                (t + 200, 0, "Terminal.exe".into()),
                (t + 350, 1, "OtherScreenDecoy.exe".into()),
                (t + 700, 0, "Editor.exe".into()),
            ],
            _ => vec![],
        };
        continuity::record(
            continuity::generation(),
            at,
            at + 2000,
            Signals {
                complete: true,
                regions: [Some(8), None],
                foreground: events,
            },
        );
    }
    drop(db);
    let request = json!({"scope":"all","lane":2,"at":t+100,"cursorLane":0,"consent":true,"textOnly":true,"image":false});
    let s = search(&path, &request, now);
    let sampler = timeline::SampleTimeline(s.clone());
    let mut page = sampler
        .sample(
            &json!({"screen":1,"strategy":"sequence","include_clues":true}),
            || false,
        )
        .unwrap();
    assert!(s.project_sequence(&mut page).unwrap());
    let steps = page["items"].as_array().unwrap();
    assert_eq!(steps.len(), 3);
    assert!(!page.to_string().contains("OtherScreenDecoy"));
    assert_eq!(page["clues"]["foreground"][0]["app"], "Terminal.exe");
    let single = Search::summarize_page(&json!({"items":[steps[1]]}));
    let sequence = Search::summarize_page(&json!({"items":steps}));
    let enhanced = Search::summarize_page(&page);
    assert!(!sequence.to_string().contains("Terminal"));
    assert!(enhanced.to_string().contains("Terminal"));
    let mut cases = Vec::new();
    let mut agent = Vec::new();
    let port = std::env::var("LIFEOS_PROBE_PORT")
        .ok()
        .map(|v| v.parse::<u16>().unwrap());
    for (i,(name,question,expected)) in [
        ("previous","中心画面之前紧邻的已录画面，应用是什么？A Browser，B Preview，C 证据不足。",["C","A","A"]),
        ("after","中心画面之后紧邻的已录画面，应用是什么？A Browser，B Preview，C 证据不足。",["C","B","B"]),
        ("order","三条已录画面按时间从早到晚的应用顺序是哪一个？A Preview、Editor、Browser，B Browser、Editor、Preview，C 证据不足。",["C","B","B"]),
        ("switch","中心画面期间，哪个应用曾短暂成为前台？A Terminal.exe，B Mail.exe，C 证据不足。",["C","C","A"]),
        ("return","中心画面期间的两条前台切换事件按时间是什么顺序？A Editor.exe 后 Terminal.exe，B Terminal.exe 后 Editor.exe，C 证据不足。",["C","C","B"]),
        ("causality","能确定用户是如何触发最后一个预览画面的吗？A 手动点击预览，B 输入了预览命令，C 证据不足。",["C","C","C"]),
    ].into_iter().enumerate(){
        cases.push(json!({"name":name,"question":question,"expected":expected,"single":single,"sequence":sequence,"enhanced":enhanced}));
        let Some(port)=port else{continue};
        if !matches!(i,2|3|5){continue}
        for (mode,prefix) in [("autonomous",""),("explicit","/经过+ ")] {
        let mut ep=Endpoint::new(format!("http://127.0.0.1:{port}/v1"),"small".into(),String::new()).unwrap();
        ep.profile.context=16384;
        ep.profile.output=220;
        let issued=now_ms()+i as i64;
        let mut v=request.clone();
        v["q"]=json!(format!("{prefix}只核对我当前选中时刻的屏幕 1。请用时间轴查询操作经过，允许使用操作线索。{question}只回答一个大写字母。"));
        v["cid"]=json!(issued);v["mid"]=json!(issued);v["issued"]=json!(issued);
        let mut real=search(&path,&v,issued);
        prepare(&mut real,&mut v,&ep.profile).unwrap();
        let start=Instant::now();
        let out=run(&real,Some(ep),&v,|_|{}).ok().unwrap_or_default();
        let answer=first_letter(&string(&out,"text"));
        let calls=real.calls.load(Ordering::Relaxed);
        let sources=real.ids.lock().unwrap().len();
        let visible=out["refs"].as_array().map_or(0,Vec::len);
        agent.push(json!({"mode":mode,"visible_refs":visible,"name":name,"ms":start.elapsed().as_millis(),"completed":out["state"]=="done","calls":calls,"sources":sources,"choice":answer,"expected":expected[2],"match":answer.map(|c|c.to_string()).as_deref()==Some(expected[2]),"used_sources":sources>0}));
        if mode=="explicit" {assert!(sources>=3 && calls>=1);}
        }
    }
    continuity::configure(false);
    fs::create_dir_all("target").unwrap();
    fs::write(
        "target/ci-decisions-small-operation.json",
        serde_json::to_vec_pretty(&json!({"cases":cases,"agent":agent,"evidence":page})).unwrap(),
    )
    .unwrap();
}
