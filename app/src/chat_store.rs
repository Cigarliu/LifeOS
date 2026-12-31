//! Ask's durable projection. The agent owns execution and context management.
//! Never serialize its transcript (images, arguments, reasoning, OCR, etc.).
//! Share history.db so relocation, WAL recovery and private erasure stay atomic.
use crate::{archive::ocr_preview, db::Db};
#[cfg(windows)]
use lifeos::crypt;
use lifeos::Res;
use serde_json::{json, Value};
use std::path::Path;

pub(crate) mod learning;
pub(crate) use learning::{proactive, recall_for};

// SQLite and schema tests run on Linux too. No production fallback to plaintext.
#[cfg(all(test, not(windows)))]
fn crypt(data: &[u8], _: bool) -> Res<Vec<u8>> {
    Ok(data.to_vec())
}

const TURNS: usize = 8;
const THREADS: usize = 16;
const SCAN: i64 = 256;
const MAX_MEMORIES: i64 = 64;
const BAD: &str = "无法读取本机对话";

fn ready(db: &Db) -> Res<bool> {
    Ok(db.one(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='chat_threads')",
        &[],
    )? != 0)
}

fn writer(path: &Path) -> Res<Db> {
    // Only Archive::open may provision an archive. A delayed save after
    // relocation must never recreate history.db at its old location.
    if !path.is_file() {
        return Err("历史库不可用".into());
    }
    let db = Db::open(path)?;
    db.exec("PRAGMA busy_timeout=1500", &[])?;
    db.exec("PRAGMA secure_delete=ON", &[])?;
    if !ready(&db)? {
        db.transaction(|| {
            // Branches share immutable encrypted turns, never provider transcripts.
            for sql in [
                "CREATE TABLE IF NOT EXISTS chat_threads(cid INTEGER PRIMARY KEY,issued INTEGER NOT NULL,draft BLOB,started INTEGER NOT NULL DEFAULT 0)",
                "CREATE INDEX IF NOT EXISTS chat_recent ON chat_threads(issued DESC,cid DESC)",
                "CREATE TABLE IF NOT EXISTS chat_turns(mid INTEGER PRIMARY KEY,body BLOB NOT NULL)",
                "CREATE TABLE IF NOT EXISTS chat_path(cid INTEGER,seq INTEGER,mid INTEGER NOT NULL,follow INTEGER NOT NULL DEFAULT 0,PRIMARY KEY(cid,seq),UNIQUE(cid,mid)) WITHOUT ROWID",
                "CREATE INDEX IF NOT EXISTS chat_refs ON chat_path(mid)",
                "CREATE INDEX IF NOT EXISTS chat_follow ON chat_path(cid,seq) WHERE follow=1",
                "CREATE TABLE IF NOT EXISTS chat_notes(id INTEGER PRIMARY KEY AUTOINCREMENT,body BLOB NOT NULL)",
            ] { db.exec(sql,&[])?; }
            Ok(())
        })?;
    }
    Ok(db)
}

// A generation label for the in-process queue, not an authentication key.
fn generation() -> i64 {
    use std::{collections::hash_map::RandomState, hash::BuildHasher, sync::OnceLock};
    static ID: OnceLock<i64> = OnceLock::new();
    *ID.get_or_init(|| (RandomState::new().hash_one(0u8) as i64) | 1)
}

// Run inside the write transaction. Only numeric ordering/identity keys:
// cid zero tracks the current process, input zero denotes a thread guard,
// positive inputs are recovery receipts. Nothing is provisioned on a read.
fn prepare_guards(db: &Db) -> Res<()> {
    if guarded(db)? && db.one("SELECT input FROM chat_guards WHERE cid=0", &[])? == generation() {
        return Ok(());
    }
    db.exec(
        "CREATE TABLE IF NOT EXISTS chat_guards(
        cid INTEGER, input INTEGER, cleared INTEGER NOT NULL DEFAULT 0,
        parent INTEGER NOT NULL DEFAULT 0, prefix INTEGER NOT NULL DEFAULT 0,
        PRIMARY KEY(cid,input)) WITHOUT ROWID",
        &[],
    )?;
    // A previous process cannot deliver delayed writes. Discard its empty
    // tombstones so clock rollback cannot permanently lock out new chats.
    db.exec(
        "DELETE FROM chat_guards WHERE cid=0 OR NOT EXISTS
        (SELECT 1 FROM chat_threads WHERE cid=chat_guards.cid)",
        &[],
    )?;
    db.exec(
        "INSERT INTO chat_guards(cid,input) VALUES(0,?)",
        &[generation()],
    )
}

fn guarded(db: &Db) -> Res<bool> {
    Ok(db.one(
        "SELECT 1 FROM sqlite_master WHERE type='table' AND name='chat_guards'",
        &[],
    )? != 0)
}

fn cleared(db: &Db, cid: i64) -> Res<i64> {
    // After an explicit erase only a single monotone conversation-id
    // boundary remains. No per-thread identifiers or branch edges survive.
    db.one(
        "SELECT CASE WHEN (SELECT cleared FROM chat_guards WHERE cid=0)>=?1
        THEN ?2 ELSE (SELECT cleared FROM chat_guards WHERE cid=?1 AND input=0) END",
        &[cid, i64::MAX],
    )
}

pub fn verify_copy(source: &Db, copy: &Db) -> Res<()> {
    if ready(source)? {
        if has_selection(source)? {
            let sql = "SELECT cid FROM chat_selection WHERE id=1";
            if source.one(sql, &[])? != copy.one(sql, &[])? {
                return Err("当前对话已变化".into());
            }
        }
        for table in [
            "chat_threads",
            "chat_path",
            "chat_turns",
            "chat_notes",
            "chat_guards",
            "chat_learning",
            "chat_auto",
        ] {
            if matches!(table, "chat_learning" | "chat_auto") && !learning::present(source)? {
                continue;
            }
            if table == "chat_guards" && !guarded(source)? {
                continue;
            }
            let sql = format!("SELECT count(*) FROM {table}");
            if source.one(&sql, &[])? != copy.one(&sql, &[])? {
                return Err("对话已变化，迁移未完成".into());
            }
        }
    }
    Ok(())
}

fn has_selection(db: &Db) -> Res<bool> {
    Ok(db.one(
        "SELECT 1 FROM sqlite_master WHERE type='table' AND name='chat_selection'",
        &[],
    )? != 0)
}
fn clear(db: &Db) -> Res<()> {
    learning::discard(db, 0)?;
    if guarded(db)? || db.one("SELECT 1 FROM chat_threads LIMIT 1", &[])? != 0 {
        prepare_guards(db)?;
        db.exec(
            "UPDATE chat_guards SET cleared=max(cleared,
            coalesce((SELECT max(cid) FROM chat_threads),0),
            coalesce((SELECT max(cid) FROM chat_guards),0)) WHERE cid=0",
            &[],
        )?;
        db.exec("DELETE FROM chat_guards WHERE cid<>0", &[])?;
    }
    if has_selection(db)? {
        db.exec("DELETE FROM chat_selection", &[])?;
    }
    db.exec("DELETE FROM chat_path", &[])?;
    db.exec("DELETE FROM chat_threads", &[])?;
    db.exec("DELETE FROM chat_turns", &[])
}

// Called inside the archive's erasure transaction; do not create chat tables
// in archives that have never used Ask.
pub fn purge(db: &Db) -> Res<()> {
    if ready(db)? {
        clear(db)?; // Keep explicit user preferences, never derived from the transcript.
    }
    Ok(())
}

fn n(v: &Value, key: &str) -> i64 {
    v[key].as_i64().unwrap_or(0)
}
fn s<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("")
}
fn items(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}
fn positive(id: i64) -> Res<i64> {
    if id > 0 {
        Ok(id)
    } else {
        Err("无效的记录编号".into())
    }
}

// Bind the blob to its role and stable ID so accidental row swaps fail closed.
fn seal(kind: &str, id: i64, value: &Value) -> Res<Vec<u8>> {
    let data = serde_json::to_vec(&(kind, id, value)).map_err(|_| BAD)?;
    if data.len() > 192 * 1024 {
        return Err("内容过长，未保存".into());
    }
    crypt(&data, true)
}
fn unseal(kind: &str, id: i64, blob: &[u8]) -> Res<Value> {
    if blob.len() > 256 * 1024 {
        return Err(BAD.into());
    }
    let (ty, key, data): (String, i64, Value) =
        serde_json::from_slice(&crypt(blob, false)?).map_err(|_| BAD)?;
    if key != id || ty != kind {
        return Err(BAD.into());
    }
    Ok(data)
}

fn turn(v: &Value, out: &Value) -> Res<Value> {
    if out["state"] != "done" || s(v, "q").trim().is_empty() || s(out, "text").trim().is_empty() {
        return Err("仅能保存已完成的对话".into());
    }
    let mut row = json!({"state":"done","q":s(v,"q"),"text":s(out,"text"),
        "issued":n(v,"issued"),"scope":s(v,"scope"),"at":n(v,"at"),"lane":n(v,"lane"),
        "base":s(v,"base"),"model":s(v,"model"),"grant":s(v,"grant"),
        "tools":v["tools"]==true,"vision":v["vision"]==true,"textOnly":v["textOnly"]==true,
        "contextUsed":n(out,"contextUsed"),"contextMax":n(out,"contextMax"),"compacted":out["compacted"]==true,
        "image":out["image"]==true || v["image"]==true,"searches":n(out,"searches"),"searched":out["searched"]==true});
    if v["memoryEnabled"] == true {
        row["memoryAuto"] = json!(v["memoryAuto"] == true);
        row["memoryService"] = json!(s(v, "memoryService"));
    }
    if v["reviewOnce"] == true {
        row["reviewOnce"] = json!(true);
    }
    if matches!(s(v, "scope"), "today" | "week") && v["scopeFrom"].is_i64() {
        row["scopeFrom"] = v["scopeFrom"].clone();
    }
    if row["image"] == true && v["attachmentStart"].is_i64() {
        row["attachmentStart"] = v["attachmentStart"].clone();
        if let Some(key) = v.get("attachmentKey") {
            row["attachmentKey"] = key.clone();
        }
    }
    if v["tools"] == true && v["oldCursor"].is_object() {
        let c = &v["oldCursor"];
        row["oldCursor"] = json!({"at":n(c,"at"),"lane":n(c,"lane"),"start":n(c,"start")});
    }
    if let Some(checks) = out["activityGuards"].as_array() {
        if checks.len() > 168 {
            return Err(BAD.into());
        }
        row["activityGuards"] = Value::Array(checks.clone());
    }
    // Private dependency keys, never the sent labels or a clickable source.
    // Queued questions share the prompt, so each saved answer needs them.
    if v["tools"] == true && v["cursorBindings"].is_array() {
        row["cursorBindings"] = Value::Array(items(&v["cursorBindings"]).take(2).map(|c|
            json!({"at":n(c,"at"),"lane":n(c,"lane"),"start":n(c,"start"),"appKey":s(c,"appKey")})
        ).collect());
    }
    if out["contextTurns"].is_u64() {
        row["contextTurns"] = out["contextTurns"].clone();
        row["contextQuestions"] = json!(n(out, "contextQuestions"));
        row["contextReported"] = json!(out["contextReported"] == true);
        row["contextNotice"] = json!(s(out, "contextNotice").chars().take(60).collect::<String>());
    }
    row["supplements"]=Value::Array(items(&v["supplements"]).take(4)
        .filter(|a|matches!(s(a,"mode"),"steer"|"follow") && !s(a,"q").is_empty())
        .map(|a|json!({"q":s(a,"q").chars().take(1500).collect::<String>(),"mode":s(a,"mode"),"inputId":n(a,"inputId")})).collect());
    // A label must come from the most recent accepted user input. Search
    // attempts can refer to an earlier input in this same turn.
    let latest = items(&row["supplements"])
        .last()
        .map(|a| s(a, "q"))
        .unwrap_or_else(|| s(v, "q"))
        .to_owned();
    for key in ["goal", "constraint", "correction", "pending"] {
        if let Some(q) = out["working"][key]
            .as_str()
            .filter(|q| !q.is_empty() && q.chars().count() <= 120 && latest.contains(*q))
        {
            row["working"][key] = json!(q);
        }
    }
    let attempts = items(&out["working"]["attempts"])
        .take(5)
        .filter_map(|record| {
            let op = s(record, "operation");
            let outcome = s(record, "outcome");
            if !matches!(op, "search_history" | "list_apps" | "sample_timeline")
                || !matches!(outcome, "found" | "empty" | "failed")
            {
                return None;
            }
            let mut hint =
                json!({"operation":op,"outcome":outcome,"partial":record["partial"]==true});
            let term = s(record, "term");
            if !term.is_empty()
                && term.chars().count() <= 48
                && (s(v, "q").contains(term)
                    || items(&row["supplements"]).any(|a| s(a, "q").contains(term)))
            {
                hint["term"] = json!(term)
            }
            if outcome == "found" {
                let apps = items(&record["unconfirmed_apps"])
                    .filter_map(Value::as_str)
                    .filter(|name| {
                        !name.is_empty()
                            && name.chars().count() <= 64
                            && !name.contains(['/', '\\', '\r', '\n'])
                    })
                    .take(2)
                    .collect::<Vec<_>>();
                if !apps.is_empty() {
                    hint["unconfirmed_apps"] = json!(apps);
                }
            }
            Some(hint)
        })
        .collect::<Vec<_>>();
    if !attempts.is_empty() {
        row["working"]["attempts"] = json!(attempts);
    }
    if matches!(s(v, "mode"), "steer" | "follow") {
        row["mode"] = v["mode"].clone();
    }
    if out["decisionImage"] == true {
        row["decisionImage"] = json!(true);
    }
    if out["stages"].is_array() {
        row["stages"] = json!(items(&out["stages"])
            .filter_map(Value::as_str)
            .take(12)
            .map(|v| v.chars().take(360).collect::<String>())
            .collect::<Vec<_>>());
    }
    for key in ["refs", "views", "trail"] {
        let mut links = vec![];
        for (i, r) in items(&out[key])
            .take(match key {
                "views" => 24,
                "trail" => 32,
                _ => 8,
            })
            .enumerate()
        {
            let mut link =
                json!({"lane":n(r,"lane"),"at":n(r,"at"),"start":n(r,"start"),"app":s(r,"app")});
            if let Some(keys) = out["sourceGuards"].get(key) {
                link["appKey"] = keys[i].as_str().ok_or(BAD)?.into();
            }
            if key == "trail" {
                link["kind"] = r["kind"].clone();
            }
            if key != "refs" {
                link["crop"] = json!(r["crop"] == true);
                link["bounds"] = Value::Array(
                    items(&r["bounds"])
                        .take(4)
                        .filter(|b| b.is_number())
                        .cloned()
                        .collect(),
                );
            }
            links.push(link);
        }
        row[key] = Value::Array(links);
    }
    row["anchors"] = Value::Array(
        items(&out["anchors"])
            .take(64)
            .filter_map(|a| Some(json!({"offset":a["offset"].as_u64()?,"ref":a["ref"].as_u64()?})))
            .collect(),
    );
    row["activity"] = Value::Array(
        items(&out["activity"])
            .take(32)
            .filter(|v| v.as_str().is_some_and(|l| l.len() <= 256))
            .cloned()
            .collect(),
    );
    Ok(row)
}

fn exists(db: &Db, cid: i64) -> Res<bool> {
    Ok(db.one("SELECT 1 FROM chat_threads WHERE cid=?", &[cid])? != 0)
}
fn position(db: &Db, cid: i64, mid: i64) -> Res<i64> {
    let seq = db.one(
        "SELECT seq FROM chat_path WHERE cid=? AND mid=?",
        &[cid, mid],
    )?;
    if seq <= 0 {
        return Err("该消息已删除".into());
    }
    Ok(seq)
}
// Bind the first inherited prefix even if a draft beats the completed
// answer to disk. Validate subsequent explicit parents against that binding.
// A materialized branch stays independent when its source is removed.
fn inherit(db: &Db, v: &Value, cid: i64) -> Res<()> {
    let parent = n(v, "parentCid");
    let mut prefix = n(v, "parentMid");
    let before = n(v, "beforeMid");
    if parent == 0 && prefix == 0 && before == 0 {
        return Ok(());
    }
    let mismatch = "对话分支与原消息不匹配";
    if parent <= 0 || parent == cid || prefix < 0 || before < 0 || (before > 0 && prefix > 0) {
        return Err(mismatch.into());
    }
    if before > 0 {
        let seq = position(db, parent, before)? - 1;
        prefix = db.one(
            "SELECT mid FROM chat_path WHERE cid=? AND seq=?",
            &[parent, seq],
        )?;
        if seq > 0 && prefix == 0 {
            return Err(mismatch.into());
        }
    }
    let bound = db.one(
        "SELECT parent FROM chat_guards WHERE cid=? AND input=0",
        &[cid],
    )?;
    if bound != 0 {
        if bound != parent
            || db.one(
                "SELECT prefix FROM chat_guards WHERE cid=? AND input=0",
                &[cid],
            )? != prefix
        {
            return Err(mismatch.into());
        }
        if prefix > 0 {
            position(db, cid, prefix)?;
        }
        return Ok(());
    }
    let through = if prefix > 0 {
        position(db, parent, prefix)?
    } else {
        0
    };
    let count = db.one("SELECT max(seq) FROM chat_path WHERE cid=?", &[cid])?;
    if count > 0 {
        // A pre-upgrade draft may already have copied its prefix. A
        // completed independent conversation may never be reparented.
        if count != through
            || position(db, cid, prefix)? != through
            || db.one("SELECT started FROM chat_threads WHERE cid=?", &[cid])? != 0
        {
            return Err(mismatch.into());
        }
    } else if through > 0 {
        db.exec("INSERT INTO chat_path(cid,seq,mid) SELECT ?,seq,mid FROM chat_path WHERE cid=? AND seq<=?", &[cid,parent,through])?;
        if db.one("SELECT changes()", &[])? != through {
            return Err(mismatch.into());
        }
    }
    db.exec(
        "INSERT INTO chat_guards(cid,input,parent,prefix) VALUES(?,0,?,?)
        ON CONFLICT(cid,input) DO UPDATE SET parent=excluded.parent,prefix=excluded.prefix",
        &[cid, parent, prefix],
    )
}

fn ensure_thread(db: &Db, v: &Value, cid: i64, issued: i64) -> Res<()> {
    let floor = cleared(db, cid)?;
    if floor == i64::MAX {
        return Err("对话已删除".into());
    }
    inherit(db, v, cid)?;
    let time = if issued > 0 {
        issued
    } else {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64
    };
    let time = time.max(floor);
    if exists(db, cid)? {
        db.exec(
            "UPDATE chat_threads SET issued=max(issued,?) WHERE cid=?",
            &[time, cid],
        )?;
    } else {
        db.exec(
            "INSERT INTO chat_threads(cid,issued) VALUES(?,?)",
            &[cid, time],
        )?;
        if has_selection(db)? {
            db.exec("DELETE FROM chat_selection", &[])?;
        }
    }
    Ok(())
}

pub fn append(path: &Path, v: &Value, out: &Value) -> Res<()> {
    let cid = positive(n(v, "cid"))?;
    let mid = positive(n(v, "mid"))?;
    let mut row = turn(v, out)?;
    let db = writer(path)?;
    for (i, link) in row["refs"].as_array_mut().into_iter().flatten().enumerate() {
        if link["appKey"].is_string() {
            if let Some(text) = out["refs"][i]["text"].as_str().filter(|s| !s.is_empty()) {
                let keyword = s(&out["refs"][i], "keyword");
                let first = text.find(keyword).unwrap_or(0);
                let begin = text[..first]
                    .char_indices()
                    .rev()
                    .nth(15)
                    .map_or(0, |x| x.0);
                if let Some(hint) = ocr_preview(&db, link, Some(&text[begin..])) {
                    link["preview"] = hint;
                }
            }
        }
    }
    let body = seal("turn", mid, &row)?;
    db.transaction(|| {
        prepare_guards(&db)?;
        // Draft and mid use the UI's strictly increasing clock. The host's
        // issued time can advance while waiting for permission to send.
        ensure_thread(&db, v, cid, mid)?;
        db.put("INSERT INTO chat_turns VALUES(?,?)", &[mid], &body)?;
        db.exec(
            "INSERT INTO chat_path(cid,seq,mid)
             SELECT ?1,coalesce(max(seq),0)+1,?2 FROM chat_path WHERE cid=?1",
            &[cid, mid],
        )?;
        learning::enqueue(&db, v, &row)?;
        db.exec(
            "UPDATE chat_threads SET started=1,
             draft=CASE WHEN issued<=?2 THEN NULL ELSE draft END WHERE cid=?1",
            &[cid, mid],
        )
    })?;
    #[cfg(windows)]
    if v["memoryEnabled"] == true {
        learning::wake();
    }
    Ok(())
}

// The overlay can disappear before the native queue consumes a message.
// Append rejected text to any newer draft without erasing what was typed.
pub fn return_pending(path: &Path, v: &Value, input: &[Value]) -> Res<()> {
    return_interrupted(path, v, &[], input)
}

pub(crate) fn return_interrupted(
    path: &Path,
    v: &Value,
    current: &[Value],
    pending: &[Value],
) -> Res<()> {
    let cid = positive(n(v, "cid"))?;
    let db = writer(path)?;
    db.transaction(|| {
        prepare_guards(&db)?;
        let floor = cleared(&db, cid)?;
        if floor == i64::MAX {
            return Err("对话已删除".into());
        }
        let mut text = String::new();
        let mut issued = n(v, "mid");
        db.query(
            "SELECT draft,issued FROM chat_threads WHERE cid=?",
            &[cid],
            |r| {
                if !r.bytes(0).is_empty() {
                    text = unseal("draft", cid, r.bytes(0))?
                        .as_str()
                        .ok_or(BAD)?
                        .to_owned();
                }
                issued = issued.max(r.n(1));
                Ok(())
            },
        )?;
        // A lock can detach the live state after append() committed but
        // before advance() rotated to the next question. Recovery receipts
        // alone don't tell us which turns were committed. Check that once
        // under this same transaction, including the turn's supplements.
        let committed = !current.is_empty()
            && db.one(
                "SELECT 1 FROM chat_path WHERE cid=? AND mid=?",
                &[cid, positive(n(v, "mid"))?],
            )? != 0;
        let active = if committed { &[][..] } else { current };
        let mut changed = false;
        for item in active.iter().chain(pending) {
            let id = positive(n(item, "inputId"))?;
            if id <= floor || s(item, "q").trim().is_empty() {
                continue;
            }
            // Claim the input and append its text in the same transaction.
            // Identical words with different ids remain distinct.
            db.exec(
                "INSERT INTO chat_guards(cid,input) VALUES(?,?)
                ON CONFLICT(cid,input) DO NOTHING",
                &[cid, id],
            )?;
            if db.one("SELECT changes()", &[])? == 0 {
                continue;
            }
            changed = true;
            issued = issued.max(id);
            if !text.is_empty() {
                text.push('\n')
            }
            text.push_str(s(item, "q"));
        }
        if !changed {
            return Ok(());
        }
        let draft = json!({"cid":cid,"draft":text,"issued":issued,
            "parentMid":v["parentMid"],"parentCid":v["parentCid"],"beforeMid":v["beforeMid"]});
        save_draft(&db, &draft, cid)
    })
}
fn save_draft(db: &Db, v: &Value, cid: i64) -> Res<()> {
    let draft = s(v, "draft");
    let issued = n(v, "issued");
    let floor = cleared(db, cid)?;
    // Legacy writers may initialize a nonempty draft without a clock.
    // Never let them erase or replace a versioned edit.
    if (floor > 0 && issued <= floor)
        || (issued <= 0
            && (draft.trim().is_empty()
                || db.one(
                    "SELECT draft IS NOT NULL FROM chat_threads WHERE cid=?",
                    &[cid],
                )? != 0))
        || (issued > 0 && db.one("SELECT issued FROM chat_threads WHERE cid=?", &[cid])? > issued)
    {
        return Ok(()); // A late notification cannot overwrite a newer draft.
    }
    if draft.trim().is_empty() {
        inherit(db, v, cid)?;
        if db.one("SELECT started FROM chat_threads WHERE cid=?", &[cid])? == 0 {
            // Includes branches containing only inherited messages.
            return delete(db, cid, issued);
        }
        db.exec(
            "INSERT INTO chat_guards(cid,input,cleared) VALUES(?,0,?)
            ON CONFLICT(cid,input) DO UPDATE SET cleared=excluded.cleared",
            &[cid, issued],
        )?;
        return db.exec(
            "UPDATE chat_threads SET draft=NULL,issued=max(issued,?) WHERE cid=?",
            &[issued, cid],
        );
    }
    ensure_thread(db, v, cid, issued)?;
    db.put(
        "UPDATE chat_threads SET draft=?2 WHERE cid=?1",
        &[cid],
        &seal("draft", cid, &json!(draft))?,
    )
}

fn delete(db: &Db, cid: i64, floor: i64) -> Res<()> {
    learning::discard(db, cid)?;
    db.exec("DELETE FROM chat_guards WHERE cid=?", &[cid])?;
    db.exec(
        "INSERT INTO chat_guards(cid,input,cleared) VALUES(?,0,?)",
        &[cid, floor],
    )?;
    if has_selection(db)? {
        db.exec("DELETE FROM chat_selection WHERE cid=?", &[cid])?;
    }
    // Keep all turns reachable from other branches, including their citations.
    db.exec("DELETE FROM chat_turns WHERE mid IN (SELECT p.mid FROM chat_path p WHERE p.cid=?1 AND NOT EXISTS(SELECT 1 FROM chat_path x WHERE x.mid=p.mid AND x.cid<>?1))",&[cid])?;
    db.exec("DELETE FROM chat_path WHERE cid=?", &[cid])?;
    db.exec("DELETE FROM chat_threads WHERE cid=?", &[cid])
}

#[derive(Default)]
struct Witnesses {
    verifier: crate::archive::activity::Verifier,
    seen: std::collections::HashMap<(i64, i64, i64, i64, String), bool>,
}

fn check_sources(db: &Db, row: &mut Value, witnesses: &mut Witnesses) -> Res<()> {
    let visible = |r: &Value, key: &str, app: Option<&str>| -> Res<bool> {
        match (r["lane"].as_i64(), r["at"].as_i64(), r[key].as_i64()) {
            (Some(lane @ (0 | 1)), Some(at), Some(start)) if start > 0 && at >= start => {
                crate::archive::visible_source(db, lane, start, at, app)
            }
            _ => Ok(false),
        }
    };
    // Legacy rows only know the position. A present but invalid identity
    // must fail closed instead of silently falling back to that old format.
    let attachment = row.as_object_mut().ok_or(BAD)?.remove("attachmentKey");
    if row["image"] == true
        && !visible(
            row,
            "attachmentStart",
            attachment.as_ref().map(|v| v.as_str().unwrap_or_default()),
        )?
    {
        row["expired"] = json!(true);
        row["attachmentStart"] = Value::Null;
    }
    // Unlike a legacy position-only hint, the new prompt can name an app
    // without any tool call. On expiry keep the text locally, never replay it.
    if let Some(checks) = row.get("activityGuards") {
        let mut expired = false;
        for check in items(checks) {
            let [Some(lane), Some(lo), Some(hi), Some(count)] =
                [0, 1, 2, 3].map(|i: usize| check[i].as_i64())
            else {
                expired = true;
                break;
            };
            let key = check[4].as_str().unwrap_or("");
            let index = (lane, lo, hi, count, key.to_owned());
            let valid = if let Some(cached) = witnesses.seen.get(&index) {
                *cached
            } else if witnesses.seen.len() >= 512 {
                false
            } else {
                let valid = witnesses.verifier.retained(db, lane, lo, hi, count, key)?;
                witnesses.seen.insert(index, valid);
                valid
            };
            if !valid {
                expired = true;
                break;
            }
        }
        if expired {
            row["expired"] = json!(true);
        }
    }
    let bindings = row.as_object_mut().ok_or(BAD)?.remove("cursorBindings");
    if let Some(bindings) = bindings {
        for c in items(&bindings) {
            if !visible(c, "start", Some(s(c, "appKey")))? {
                row["expired"] = json!(true);
                row["oldCursor"] = Value::Null;
                break;
            }
        }
    } else if row["oldCursor"].is_object() && !visible(&row["oldCursor"], "start", None)? {
        // A legacy cursor only guides a later read.
        row["oldCursor"] = Value::Null;
    }
    let mut positions = vec![];
    for key in ["refs", "views", "trail"] {
        let mut live = vec![];
        for r in items(&row[key]) {
            let app = r.get("appKey").map(|v| v.as_str().unwrap_or_default());
            let valid = visible(r, "start", app)?;
            if key == "refs" {
                positions.push(valid.then_some(live.len()));
            }
            if valid {
                let mut link = r.clone();
                link.as_object_mut().ok_or(BAD)?.remove("appKey");
                live.push(link)
            }
        }
        if live.len() != items(&row[key]).count() {
            row["expired"] = json!(true)
        }
        row[key] = Value::Array(live);
    }
    // Removed evidence can shift ordinal positions. Never rebind to a neighbor.
    row["anchors"] = Value::Array(
        items(&row["anchors"])
            .filter_map(|a| {
                let index = usize::try_from(a["ref"].as_u64()?).ok()?;
                let live = (*positions.get(index)?)?;
                Some(json!({"ref":live,"offset":a["offset"]}))
            })
            .collect(),
    );
    Ok(())
}

fn read_turns(db: &Db, cid: i64, lower: i64, upper: i64, for_ui: bool) -> Res<Vec<Value>> {
    let mut rows = vec![];
    // Repeated dependencies are checked once in this read snapshot. Give
    // recent turns priority when a path exceeds the verification budget.
    let mut witnesses = Witnesses::default();
    let mut previews = 16usize;
    db.query(
        "SELECT p.mid,p.follow,t.body FROM chat_path p
         JOIN chat_turns t ON t.mid=p.mid
         WHERE p.cid=? AND p.seq BETWEEN ? AND ? ORDER BY p.seq DESC",
        &[cid, lower, upper],
        |r| {
            let mid = r.n(0);
            let mut row = unseal("turn", mid, r.bytes(2))?;
            row["cid"] = json!(cid);
            row["mid"] = json!(mid);
            row["follow"] = json!(r.n(1) != 0);
            if let Some(fields) = row.as_object_mut() {
                fields.remove("memoryAuto");
                fields.remove("memoryService");
            }
            check_sources(db, &mut row, &mut witnesses)?;
            for link in row["refs"].as_array_mut().into_iter().flatten() {
                if for_ui && previews > 0 && link["preview"].is_array() {
                    previews -= 1;
                    if let Some(text) = ocr_preview(db, link, None) {
                        link["text"] = text;
                    }
                }
                if let Some(o) = link.as_object_mut() {
                    o.remove("preview");
                }
            }
            if for_ui {
                let fields = row.as_object_mut().ok_or(BAD)?;
                fields.remove("activityGuards");
                fields.remove("reviewOnce");
                fields.remove("oldCursor");
                fields.remove("working");
                fields.remove("grant");
                fields.remove("base");
                fields.remove("scopeFrom");
                fields.remove("attachmentStart");
            }
            rows.push(row);
            Ok(())
        },
    )?;
    rows.reverse();
    Ok(rows)
}

pub fn history(path: &Path, cid: i64, through: i64, limit: usize) -> Res<Vec<Value>> {
    if cid <= 0 || limit == 0 {
        return Ok(vec![]);
    }
    let db = Db::reader(path)?;
    if !ready(&db)? {
        return Ok(vec![]);
    }
    let end = if through == 0 {
        db.one("SELECT max(seq) FROM chat_path WHERE cid=?", &[cid])?
    } else {
        position(&db, cid, through)?
    };
    read_turns(
        &db,
        cid,
        (end - limit.min(128) as i64 + 1).max(1),
        end,
        false,
    )
}

// Look at only one encrypted turn at a time. An interrupted search resumes at
// the first unexamined message in the same thread, even for a very long chat.
fn threads(db: &Db, v: &Value, out: &mut Value) -> Res<()> {
    let term = s(v, "keyword").trim().to_lowercase();
    let followed = v["follow"] == true;
    let mut before = n(v, "before");
    let mut resume = n(v, "resume");
    let mut candidates = vec![];
    let cursor = if before > 0 && exists(db, before)? {
        db.one("SELECT issued FROM chat_threads WHERE cid=?", &[before])?
    } else {
        i64::MAX
    };
    db.query(
        "SELECT cid,issued,EXISTS(SELECT 1 FROM chat_path p WHERE p.cid=c.cid AND p.follow=1) AS starred,draft
         FROM chat_threads c WHERE ((issued,cid)<(?1,?2) OR (cid=?2 AND ?3!=0))
         AND (?4=0 OR starred) ORDER BY issued DESC,cid DESC LIMIT ?5",
        &[cursor,before,resume,followed as i64,THREADS as i64+1],
        |r|{
            candidates.push((r.n(0),r.n(1),r.n(2)!=0,r.bytes(3).to_vec()));
            Ok(())
        },
    )?;
    let mut more = candidates.len() > THREADS;
    let mut budget = SCAN;
    let mut results = vec![];
    for (cid, issued, follow, draft) in candidates.into_iter().take(THREADS) {
        if budget == 0 {
            more = true;
            break;
        }
        let upper = if cid == before && resume > 0 {
            position(db, cid, resume)?
        } else {
            i64::MAX
        };
        before = cid;
        resume = 0;
        let mut title = None;
        let mut mid = 0;
        if !draft.is_empty() && !followed && upper == i64::MAX {
            let d = unseal("draft", cid, &draft)?;
            let d = d.as_str().ok_or(BAD)?;
            if d.to_lowercase().contains(&term) {
                title = Some(d.to_owned())
            }
        }
        if title.is_none() {
            // Column names and sort order are fixed; no user text enters SQL.
            let order = if term.is_empty() && !followed {
                "ASC"
            } else {
                "DESC"
            };
            let limit = if term.is_empty() { 1 } else { budget + 1 };
            let sql = format!(
                "SELECT p.mid,t.body FROM chat_path p JOIN chat_turns t ON t.mid=p.mid
                 WHERE p.cid=? AND p.seq<=? AND (?=0 OR p.follow=1)
                 ORDER BY p.seq {order} LIMIT ?"
            );
            db.query(&sql, &[cid, upper, followed as i64, limit], |r| {
                if title.is_some() {
                    return Ok(());
                }
                if budget == 0 {
                    resume = r.n(0);
                    return Ok(());
                }
                budget -= 1;
                let row = unseal("turn", r.n(0), r.bytes(1))?;
                for value in [s(&row, "q"), s(&row, "text")]
                    .into_iter()
                    .chain(items(&row["supplements"]).map(|item| s(item, "q")))
                {
                    if term.is_empty() || value.to_lowercase().contains(&term) {
                        title = Some(value.to_owned());
                        if !term.is_empty() || followed {
                            mid = r.n(0)
                        }
                        break;
                    }
                }
                Ok(())
            })?;
        }
        if let Some(t) = title {
            let title: String = t
                .trim()
                .chars()
                .take(64)
                .map(|c| if c.is_whitespace() { ' ' } else { c })
                .collect();
            results
                .push(json!({"cid":cid,"title":title,"issued":issued,"follow":follow,"mid":mid}));
        }
        if resume != 0 {
            more = true;
            break;
        }
    }
    out["threads"] = Value::Array(results);
    out["more"] = json!(more);
    out["before"] = json!(before);
    out["resume"] = json!(resume);
    Ok(())
}

fn latest(db: &Db) -> Res<i64> {
    if has_selection(db)? {
        let id = db.one(
            "SELECT cid FROM chat_selection JOIN chat_threads USING(cid) WHERE id=1",
            &[],
        )?;
        if id > 0 {
            return Ok(id);
        }
    }
    db.one(
        "SELECT cid FROM chat_threads ORDER BY issued DESC,cid DESC LIMIT 1",
        &[],
    )
}

// A failed body decryption can still leave the thread identity readable.
pub fn latest_thread(path: &Path) -> Res<i64> {
    latest(&Db::reader(path)?)
}

fn load(db: &Db, v: &Value, out: &mut Value) -> Res<()> {
    let requested = n(v, "cid");
    let cid = if requested > 0 {
        requested
    } else {
        latest(db)?
    };
    out["cid"] = json!(cid);
    if cid == 0 {
        return Ok(());
    }
    db.query("SELECT draft FROM chat_threads WHERE cid=?", &[cid], |r| {
        if !r.bytes(0).is_empty() {
            out["draft"] = unseal("draft", cid, r.bytes(0))?;
        }
        Ok(())
    })?;
    // A branch can still be generating its first answer when the overlay
    // reopens. Until the child is persisted, read only its inherited prefix.
    // Keep the child's identity and draft, with no speculative database write.
    let count = db.one("SELECT max(seq) FROM chat_path WHERE cid=?", &[cid])?;
    let parent = n(v, "parentCid");
    let through = n(v, "parentMid");
    let inherited = count == 0 && parent > 0 && parent != cid && through > 0;
    let (source, count) = if inherited {
        out["parentCid"] = json!(parent);
        out["parentMid"] = json!(through);
        (parent, position(db, parent, through)?)
    } else {
        (cid, count)
    };
    let end = if n(v, "before") > 0 {
        (position(db, source, n(v, "before"))? - 1).min(count)
    } else if n(v, "findMid") > 0 {
        position(db, source, n(v, "findMid"))?.min(count)
    } else {
        count
    };
    let start = if n(v, "after") > 0 {
        position(db, source, n(v, "after"))? + 1
    } else {
        (end - TURNS as i64 + 1).max(1)
    };
    let end = end.min(start + TURNS as i64 - 1);
    let mut turns = read_turns(db, source, start, end, true)?;
    if inherited {
        for turn in &mut turns {
            turn["cid"] = json!(cid);
            turn["follow"] = json!(false);
        }
    }
    out["turns"] = Value::Array(turns);
    out["more"] = json!(start > 1);
    out["hasNewer"] = json!(end < count);
    Ok(())
}

// Check the displayed value inside the same write transaction as the edit.
// Legacy local requests do not carry a snapshot.
fn check_note(db: &Db, v: &Value, id: i64) -> Res<()> {
    if let Some(prior) = v.get("prior") {
        let mut matches = false;
        db.query("SELECT body FROM chat_notes WHERE id=?", &[id], |r| {
            matches = prior.is_string() && unseal("note", id, r.bytes(0))? == *prior;
            Ok(())
        })?;
        if !matches {
            return Err("记忆已变更，请重新打开记忆中心核对。".into());
        }
    }
    Ok(())
}

fn remember(db: &Db, v: &Value) -> Res<()> {
    let text = s(v, "text").trim();
    if text.is_empty() || text.chars().count() > 512 {
        return Err("记忆内容需为 1 至 512 个字".into());
    }
    let mut id = n(v, "id");
    if id == 0 {
        if db.one("SELECT count(*) FROM chat_notes", &[])? >= MAX_MEMORIES {
            return Err("记忆已满，请先删除不再需要的内容".into());
        }
        db.exec("INSERT INTO chat_notes(body) VALUES(zeroblob(0))", &[])?;
        id = db.one("SELECT last_insert_rowid()", &[])?;
    } else if db.one("SELECT 1 FROM chat_notes WHERE id=?", &[id])? == 0 {
        return Err("记忆已删除".into());
    }
    check_note(db, v, id)?;
    learning::manual(db, id)?;
    db.put(
        "UPDATE chat_notes SET body=?2 WHERE id=?1",
        &[id],
        &seal("note", id, &json!(text))?,
    )
}

fn notes(db: &Db, keyword: &str, limit: i64) -> Res<Vec<Value>> {
    let term = keyword.trim().to_lowercase();
    let mut result = vec![];
    db.query(
        if learning::present(db)? {
            "SELECT n.id,n.body,a.id FROM chat_notes n LEFT JOIN chat_auto a ON n.id=a.id ORDER BY n.id DESC LIMIT ?"
        } else {
            "SELECT id,body,0 FROM chat_notes ORDER BY id DESC LIMIT ?"
        },
        &[MAX_MEMORIES],
        |r| {
            if result.len() as i64 >= limit {
                return Ok(());
            }
            let id = r.n(0);
            let text = unseal("note", id, r.bytes(1))?;
            if text.as_str().ok_or(BAD)?.to_lowercase().contains(&term) {
                result.push(json!({"id":id,"text":text,"automatic":r.n(2)>0}));
            }
            Ok(())
        },
    )?;
    Ok(result)
}

// The host enforces the model grant. No API here lets the agent save a note.
pub fn recall(path: &Path, keyword: &str) -> Res<Vec<String>> {
    let db = Db::reader(path)?;
    if !ready(&db)? {
        return Ok(vec![]);
    }
    Ok(notes(&db, keyword, MAX_MEMORIES)?
        .iter()
        .filter(|r| r["automatic"] != true)
        .map(|r| s(r, "text").to_owned())
        .collect())
}

pub fn handle(path: &Path, v: &Value) -> Res<Value> {
    let op = s(v, "op");
    let cid = n(v, "cid");
    let mut out = json!({"op":op,"request":n(v,"request"),"cid":cid,"requestedCid":cid,"keyword":s(v,"keyword"),"follow":v["follow"]==true,
        "before":n(v,"before"),"after":n(v,"after"),"findMid":n(v,"findMid"),"resume":0,
        "more":false,"hasNewer":false,"draft":"","threads":[],"turns":[],"memories":[],"candidates":[],"pendingMemory":0,"summaryCount":0});
    let db = if matches!(op, "load" | "list" | "memories") {
        let db = Db::reader(path)?;
        if !ready(&db)? {
            return Ok(out);
        }
        db
    } else {
        let db = writer(path)?;
        db.transaction(|| match op {
            "delete" => {
                prepare_guards(&db)?;
                delete(&db, positive(cid)?, i64::MAX)
            }
            "clear" => clear(&db),
            "draft" => {
                prepare_guards(&db)?;
                save_draft(&db, v, positive(cid)?)
            }
            "follow" => db.exec(
                "UPDATE chat_path SET follow=? WHERE cid=? AND mid=?",
                &[
                    (v["follow"] == true) as i64,
                    positive(cid)?,
                    positive(n(v, "mid"))?,
                ],
            ),
            "remember" => remember(&db, v),
            "forget" => {
                let id = positive(n(v, "id"))?;
                check_note(&db, v, id)?;
                learning::manual(&db, id)?;
                db.exec("DELETE FROM chat_notes WHERE id=?", &[id])
            }
            "acceptCandidate" | "dismissCandidate" => learning::respond(&db, v),
            "clearMemories" => {
                learning::discard(&db, 0)?;
                db.exec("DELETE FROM chat_notes", &[])
            }
            _ => Err("未知的对话操作".into()),
        })?;
        db
    };
    match op {
        "load" => {
            load(&db, v, &mut out)?;
            if n(v, "before") == 0 && n(v, "after") == 0 {
                let mut page = json!({});
                threads(&db, &json!({}), &mut page)?;
                out["threads"] = page["threads"].take();
                // A real UI selection, not pagination, lookup or a background
                // read. Keep the draft watermark and the recent order intact.
                if cid > 0 && n(v, "request") > 0 && exists(&db, cid)? {
                    let selection = writer(path)?;
                    selection.transaction(||{
                        selection.exec("CREATE TABLE IF NOT EXISTS chat_selection(id INTEGER PRIMARY KEY CHECK(id=1),cid INTEGER NOT NULL)",&[])?;
                        selection.exec("INSERT OR REPLACE INTO chat_selection SELECT 1,cid FROM chat_threads WHERE cid=?",&[cid])
                    })?;
                }
            }
        }
        "list" => threads(&db, v, &mut out)?,
        "memories" | "forget" | "remember" | "clearMemories" | "acceptCandidate"
        | "dismissCandidate" => {
            out["memories"] = Value::Array(notes(&db, "", MAX_MEMORIES)?);
            learning::review(&db, &mut out)?;
        }
        _ => {}
    }
    Ok(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::Archive;
    use std::{
        path::PathBuf,
        sync::atomic::{AtomicUsize, Ordering},
    };
    struct TestDb(PathBuf);
    impl TestDb {
        fn new() -> Self {
            static SEQ: AtomicUsize = AtomicUsize::new(0);
            let dir = std::env::temp_dir().join(format!(
                "lifeos-store-{}-{}",
                std::process::id(),
                SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir(&dir).unwrap();
            let path = dir.join("history.db");
            drop(Archive::open(&path).unwrap());
            Self(path)
        }
        fn cmd(&self, v: Value) -> Value {
            handle(&self.0, &v).unwrap()
        }
        fn add(&self, cid: i64, mid: i64) {
            append(
                &self.0,
                &json!({"cid":cid,"mid":mid,"q":format!("问题{mid}"),"issued":mid}),
                &json!({"state":"done","text":format!("答复{mid}")}),
            )
            .unwrap();
        }
    }
    impl Drop for TestDb {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(self.0.parent().unwrap());
        }
    }
    #[test]
    fn only_public_final_turns_persist_and_expired_citations_do_not_retarget() {
        let f = TestDb::new();
        let db = Db::open(&f.0).unwrap();
        assert_eq!(f.cmd(json!({"op":"load"}))["cid"], 0);
        assert!(!ready(&db).unwrap());
        db.exec(
            "INSERT INTO frames(m,t,stop,payload) VALUES(0,100,200,x'00'),(0,200,300,x'00')",
            &[],
        )
        .unwrap();
        let v = json!({"cid":2,"mid":3,"q":"private question","issued":3,"scope":"all","lane":2,"grant":"my-grant","key":"OMIT","context":["OMIT"],"messages":[{"image":"OMIT"}]});
        assert!(append(&f.0, &v, &json!({"state":"working","text":"partial"})).is_err());
        append(
            &f.0,
            &v,
            &json!({"state":"done","text":"private answer","thinking":"OMIT","reveal":1,"refs":[
            {"lane":0,"start":100,"at":101,"text":"OMIT","app":"A"},
            {"lane":0,"start":200,"at":201,"text":"OMIT","app":"B"}],
            "views":[{"lane":0,"start":100,"at":102,"app":"A","image":"OMIT"}],
            "anchors":[{"ref":0,"offset":2},{"ref":1,"offset":4}]}),
        )
        .unwrap();
        let h = history(&f.0, 2, 0, 10).unwrap();
        assert_eq!(h[0]["grant"], "my-grant");
        assert!(h[0]["reveal"].is_null());
        assert!(!h[0].to_string().contains("OMIT"));
        assert_eq!(h[0]["anchors"][1]["ref"], 1);
        assert_eq!(h[0]["views"][0]["app"], "A");
        db.exec("DELETE FROM frames WHERE t=100", &[]).unwrap();
        let latest = f.cmd(json!({"op":"load"}));
        let row = &latest["turns"][0];
        assert_eq!(row["expired"], true);
        assert!(row["grant"].is_null());
        assert_eq!(row["anchors"], json!([{"ref":0,"offset":4}]));
        assert_eq!(row["refs"][0]["app"], "B");
        assert_eq!(row["views"], json!([]));
        db.query("SELECT body FROM chat_turns", &[], |r| {
            assert!(unseal("turn", 4, r.bytes(0)).is_err());
            assert!(unseal("draft", 3, r.bytes(0)).is_err());
            #[cfg(windows)]
            assert!(!String::from_utf8_lossy(r.bytes(0)).contains("private"));
            Ok(())
        })
        .unwrap();
    }
    #[test]
    fn reopening_pending_branch_only_reads_the_inherited_prefix() {
        let f = TestDb::new();
        f.add(1, 10);
        f.add(1, 11);
        f.add(1, 12);
        f.cmd(json!({"op":"follow","cid":1,"mid":10,"follow":true}));
        let mut load = json!({"op":"load","cid":2,"parentCid":1,"parentMid":11});
        let open = f.cmd(load.clone());
        assert_eq!(open["cid"], 2);
        assert_eq!(open["parentMid"], 11);
        assert_eq!(open["turns"].as_array().unwrap().len(), 2);
        assert_eq!(open["turns"][0]["follow"], false);
        assert_eq!(open["turns"][1]["mid"], 11);
        assert_eq!(open["hasNewer"], false);
        assert_eq!(f.cmd(json!({"op":"load"}))["cid"], 1);
        load["before"] = json!(11);
        assert_eq!(f.cmd(load.clone())["turns"].as_array().unwrap().len(), 1);
        load["before"] = json!(0);
        load["after"] = json!(11);
        assert_eq!(f.cmd(load.clone())["turns"], json!([]));
        f.cmd(
            json!({"op":"draft","cid":2,"parentCid":1,"parentMid":11,"issued":13,"draft":"edit"}),
        );
        f.add(2, 14);
        let saved = f.cmd(load);
        assert!(saved["parentMid"].is_null());
        assert_eq!(saved["turns"][0]["mid"], 14);
        f.cmd(json!({"op":"draft","cid":3,"parentCid":1,"beforeMid":11,"issued":15,"draft":"earliest"}));
        let reopened = f.cmd(json!({"op":"load","cid":3}));
        assert_eq!(reopened["draft"], "earliest");
        assert_eq!(reopened["turns"].as_array().unwrap().len(), 1);
        assert_eq!(reopened["turns"][0]["mid"], 10);
    }
    #[test]
    fn fork_preserves_ancestors_but_never_siblings() {
        let f = TestDb::new();
        f.add(1, 10);
        f.add(1, 11);
        f.cmd(
            json!({"op":"draft","cid":2,"parentCid":1,"parentMid":10,"issued":12,"draft":"修改"}),
        );
        assert_eq!(f.cmd(json!({"op":"load"}))["draft"], "修改");
        f.add(2, 13);
        assert_eq!(f.cmd(json!({"op":"load"}))["draft"], "");
        let mids = |cid, through| {
            history(&f.0, cid, through, 4)
                .unwrap()
                .iter()
                .map(|r| n(r, "mid"))
                .collect::<Vec<_>>()
        };
        assert_eq!(mids(1, 10), [10]);
        assert_eq!(mids(2, 0), [10, 13]);
        assert!(history(&f.0, 2, 11, 4).is_err());
        assert!(handle(
            &f.0,
            &json!({"op":"draft","cid":4,"parentCid":2,"parentMid":11,"draft":"无效"})
        )
        .is_err());
        f.cmd(json!({"op":"follow","cid":2,"mid":10,"follow":true}));
        let list = f.cmd(json!({"op":"list","follow":true}));
        assert_eq!(list["threads"].as_array().unwrap().len(), 1);
        assert_eq!(list["threads"][0]["cid"], 2);
        assert_eq!(list["threads"][0]["mid"], 10);
        f.cmd(json!({"op":"delete","cid":1}));
        assert_eq!(mids(2, 0), [10, 13]);
        let db = Db::reader(&f.0).unwrap();
        assert_eq!(db.one("SELECT count(*) FROM chat_turns", &[]).unwrap(), 2);
        f.cmd(json!({"op":"delete","cid":2}));
        assert_eq!(db.one("SELECT count(*) FROM chat_turns", &[]).unwrap(), 0);
    }
    #[test]
    fn pages_restore_both_directions_and_search_resumes() {
        let f = TestDb::new();
        let db = writer(&f.0).unwrap();
        db.transaction(|| {
            db.exec("INSERT INTO chat_threads(cid,issued) VALUES(7,1)", &[])?;
            for i in 1..=SCAN + 1 {
                let t = json!({"q":format!("第{i}条"),"text":if i==1 {"dEEP 目标"} else {"无"}});
                db.put(
                    "INSERT INTO chat_turns VALUES(?,?)",
                    &[i],
                    &seal("turn", i, &t)?,
                )?;
                db.exec("INSERT INTO chat_path(cid,seq,mid) VALUES(7,?1,?1)", &[i])?;
            }
            Ok(())
        })
        .unwrap();
        let first = f.cmd(json!({"op":"list","keyword":"Deep"}));
        assert_eq!(first["threads"], json!([]));
        assert_eq!(first["more"], true);
        let result = f.cmd(
            json!({"op":"list","keyword":"Deep","before":first["before"],"resume":first["resume"]}),
        );
        assert_eq!(result["threads"][0]["mid"], 1);
        let page = f.cmd(json!({"op":"load","cid":7,"findMid":10}));
        assert_eq!(page["turns"][0]["mid"], 3);
        assert_eq!(page["more"], true);
        assert_eq!(page["hasNewer"], true);
        let older = f.cmd(json!({"op":"load","cid":7,"before":3}));
        assert_eq!(older["turns"][1]["mid"], 2);
        assert_eq!(older["more"], false);
        let newer = f.cmd(json!({"op":"load","cid":7,"after":10}));
        assert_eq!(newer["turns"][0]["mid"], 11);
        assert_eq!(newer["turns"][7]["mid"], 18);
    }
    #[test]
    fn reopen_follows_explicit_selection_not_the_last_writer() {
        let f = TestDb::new();
        f.add(1, 10);
        f.add(2, 20);
        assert_eq!(f.cmd(json!({"op":"load"}))["cid"], 2);
        f.cmd(json!({"op":"load","cid":1,"request":9}));
        f.cmd(json!({"op":"load","cid":2,"before":20,"request":10}));
        assert_eq!(f.cmd(json!({"op":"load"}))["cid"], 1);
        f.add(3, 30);
        assert_eq!(f.cmd(json!({"op":"load"}))["cid"], 3);
        f.cmd(json!({"op":"load","cid":2,"request":11}));
        f.cmd(json!({"op":"delete","cid":2}));
        assert_eq!(f.cmd(json!({"op":"load"}))["cid"], 3);
        f.cmd(json!({"op":"clear"}));
        assert_eq!(f.cmd(json!({"op":"load"}))["cid"], 0);
    }
    #[test]
    fn memory_is_explicit_and_pending_turn_does_not_erase_newer_draft() {
        let f = TestDb::new();
        f.cmd(json!({"op":"draft","cid":2,"issued":30,"draft":"另一个问题"}));
        append(
            &f.0,
            &json!({"cid":2,"mid":20,"issued":40,"q":"问题"}),
            &json!({"state":"done","text":"回答"}),
        )
        .unwrap();
        assert_eq!(f.cmd(json!({"op":"load"}))["draft"], "另一个问题");
        assert!(recall(&f.0, "").unwrap().is_empty());
        let a = f.cmd(json!({"op":"remember","text":"短句"}));
        let id = &a["memories"][0]["id"];
        f.cmd(json!({"op":"remember","id":id,"text":"prefer 中文"}));
        assert_eq!(recall(&f.0, "PREFER").unwrap(), ["prefer 中文"]);
        let mut archive = Archive::open(&f.0).unwrap();
        archive.erase(100).unwrap();
        assert_eq!(f.cmd(json!({"op":"load"}))["cid"], 2);
        archive.erase(0).unwrap();
        assert_eq!(f.cmd(json!({"op":"load"}))["cid"], 0);
        assert_eq!(recall(&f.0, "").unwrap(), ["prefer 中文"]);
        f.cmd(json!({"op":"forget","id":id}));
        assert!(recall(&f.0, "").unwrap().is_empty());
        assert!(handle(&f.0, &json!({"op":"remember","text":"x".repeat(513)})).is_err());
    }

    #[test]
    fn stale_memory_editor_cannot_remove_or_replace_a_correction() {
        let f = TestDb::new();
        let a = f.cmd(json!({"op":"remember","text":"project A"}));
        let id = &a["memories"][0]["id"];
        f.cmd(json!({"op":"remember","id":id,"prior":"project A","text":"project B"}));
        for op in ["forget", "remember"] {
            assert!(handle(
                &f.0,
                &json!({"op":op,"id":id,"prior":"project A","text":"lost"})
            )
            .is_err());
        }
        assert_eq!(recall(&f.0, "").unwrap(), ["project B"]);
        f.cmd(json!({"op":"forget","id":id,"prior":"project B"}));
        assert!(recall(&f.0, "").unwrap().is_empty());
    }

    #[test]
    fn branch_binding_survives_parent_removal_and_rejects_siblings() {
        let f = TestDb::new();
        f.add(1, 10);
        f.add(1, 11);
        f.cmd(json!({"op":"draft","cid":2,"parentCid":1,"parentMid":10,"issued":20,"draft":"sibling"}));
        f.add(2, 21);
        f.cmd(json!({"op":"draft","cid":3,"parentCid":1,"beforeMid":11,"issued":30,"draft":"pending"}));
        let done = json!({"state":"done","text":"answer"});
        for (parent, mid) in [(1, 11), (2, 10), (2, 21), (3, 10), (0, 11)] {
            let v = json!({"cid":3,"parentCid":parent,"parentMid":mid,"mid":31,"q":"wrong"});
            assert!(append(&f.0, &v, &done).is_err());
            assert_eq!(f.cmd(json!({"op":"load","cid":3}))["draft"], "pending");
        }
        f.cmd(json!({"op":"delete","cid":1}));
        let v = json!({"cid":3,"parentCid":1,"parentMid":10,"mid":31,"q":"ok"});
        append(&f.0, &v, &done).unwrap();
        f.add(3, 32);
        let turns = history(&f.0, 3, 0, 5).unwrap();
        assert_eq!(
            turns.iter().map(|v| n(v, "mid")).collect::<Vec<_>>(),
            [10, 31, 32]
        );
    }

    #[test]
    fn stale_drafts_do_not_resurrect_cleared_or_deleted_conversations() {
        let f = TestDb::new();
        let save =
            |issued, text: &str| f.cmd(json!({"op":"draft","cid":1,"issued":issued,"draft":text}));
        let load = || f.cmd(json!({"op":"load","cid":1}))["draft"].clone();
        save(20, "draft");
        f.cmd(json!({"op":"draft","cid":1,"draft":""}));
        assert_eq!(load(), "draft");
        save(40, "");
        save(30, "late");
        assert_eq!(load(), "");
        save(50, "new");
        assert_eq!(load(), "new");
        f.add(1, 55);
        save(60, "again");
        save(70, "");
        save(70, "replayed");
        assert_eq!(load(), "");
        f.cmd(json!({"op":"delete","cid":1}));
        save(80, "after deletion");
        assert_eq!(load(), "");
        f.add(2, 90);
        f.cmd(json!({"op":"clear"}));
        save(100, "after clear");
        f.cmd(json!({"op":"draft","cid":2,"issued":92,"draft":"after clear"}));
        assert_eq!(f.cmd(json!({"op":"load"}))["cid"], 0);
        f.add(3, 101);
    }

    #[test]
    fn pending_input_is_claimed_once_and_retries_after_rollback() {
        let f = TestDb::new();
        f.add(1, 10);
        let v = json!({"cid":1,"mid":12});
        let a = json!({"inputId":14,"q":"继续"});
        let b = json!({"inputId":15,"q":"继续"});
        let run = |items: &[Value]| return_pending(&f.0, &v, items);
        let db = Db::open(&f.0).unwrap();
        db.exec(
            "CREATE TRIGGER fail_save BEFORE UPDATE OF draft ON chat_threads
            BEGIN SELECT RAISE(FAIL,'retry'); END",
            &[],
        )
        .unwrap();
        assert!(run(std::slice::from_ref(&a)).is_err());
        db.exec("DROP TRIGGER fail_save", &[]).unwrap();
        run(std::slice::from_ref(&a)).unwrap();
        run(&[a.clone(), b.clone(), b.clone()]).unwrap();
        run(&[a, b]).unwrap();
        assert_eq!(f.cmd(json!({"op":"load","cid":1}))["draft"], "继续\n继续");
        f.cmd(json!({"op":"clear"}));
        assert_eq!(
            db.one("SELECT count(*) FROM chat_guards WHERE cid<>0", &[])
                .unwrap(),
            0
        );
    }

    #[test]
    fn legacy_upgrade_is_lazy_and_old_queue_fences_expire() {
        let f = TestDb::new();
        let db = writer(&f.0).unwrap();
        assert!(!guarded(&db).unwrap());
        db.exec("INSERT INTO chat_threads(cid,issued) VALUES(900,901)", &[])
            .unwrap();
        f.cmd(json!({"op":"load","cid":900}));
        assert!(!guarded(&db).unwrap());
        f.cmd(json!({"op":"clear"}));
        f.cmd(json!({"op":"draft","cid":900,"issued":902,"draft":"late"}));
        assert_eq!(f.cmd(json!({"op":"load"}))["cid"], 0);
        f.cmd(json!({"op":"delete","cid":950}));
        db.exec("UPDATE chat_guards SET input=0 WHERE cid=0", &[])
            .unwrap();
        f.add(1, 10);
        assert_eq!(f.cmd(json!({"op":"load"}))["cid"], 1);
        assert_eq!(
            db.one("SELECT count(*) FROM chat_guards WHERE cid=950", &[])
                .unwrap(),
            0
        );
    }
}
