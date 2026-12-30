//! The only background queue is an index into protected, completed turns.
//! It holds no provider response, prompt, credentials or copy of a screenshot.
//! Stage 0 = unexamined, 1 = local summary, 2 = suggestion awaiting review.
use super::*;

mod extract;
mod retrieve;
pub(crate) use extract::{explicit_withdrawal, opt_out, safe};
pub(crate) use retrieve::{proactive, recall_for};
#[cfg(test)]
mod tests;

const CAP: i64 = 96;
const DAY: i64 = 86_400_000;
const AGE: i64 = 90 * DAY;
const BATCH: i64 = 4;

// One scan on startup recovers durable jobs from a previous process. Ordinary
// idle recorder ticks need only an atomic read until a new turn is committed.
#[cfg(windows)]
static DIRTY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
#[cfg(windows)]
pub(crate) fn wake() {
    DIRTY.store(true, std::sync::atomic::Ordering::Release)
}
#[cfg(windows)]
pub(crate) fn take_wake() -> bool {
    DIRTY.swap(false, std::sync::atomic::Ordering::AcqRel)
}

pub(super) fn present(db: &Db) -> Res<bool> {
    Ok(db.one(
        "SELECT 1 FROM sqlite_master WHERE type='table' AND name='chat_learning'",
        &[],
    )? != 0)
}

fn provision(db: &Db) -> Res<()> {
    if !present(db)? {
        db.exec("CREATE TABLE chat_learning(id INTEGER PRIMARY KEY AUTOINCREMENT,
            cid INTEGER NOT NULL,mid INTEGER NOT NULL UNIQUE,stage INTEGER NOT NULL DEFAULT 0,body BLOB)", &[])?;
        db.exec(
            "CREATE INDEX chat_learn_tail ON chat_learning(cid,id DESC)",
            &[],
        )?;
        db.exec(
            "CREATE INDEX chat_learn_queue ON chat_learning(stage,id)",
            &[],
        )?;
        db.exec(
            "CREATE TABLE chat_auto(id INTEGER PRIMARY KEY,first INTEGER NOT NULL,
            second INTEGER NOT NULL,proof BLOB NOT NULL)",
            &[],
        )?;
    }
    Ok(())
}

// A reference is inserted in the same transaction as its source. No model,
// network, history scan or decryption on the foreground write path.
pub(super) fn enqueue(db: &Db, v: &Value, row: &Value) -> Res<()> {
    let cid = n(v, "cid");
    let utterances =
        || std::iter::once(s(row, "q")).chain(items(&row["supplements"]).map(|x| s(x, "q")));
    if let Some(q) = utterances().find(|q| explicit_withdrawal(q)) {
        return withdraw_source(db, cid, q, n(v, "mid"));
    }
    if v["memoryEnabled"] != true
        || row["tools"] != true
        || s(row, "grant").is_empty()
        || n(row, "issued") <= 0
        || utterances().any(opt_out)
    {
        return Ok(());
    }
    if row["image"] == true
        || row["reviewOnce"] == true
        || row["searched"] == true
        || n(row, "searches") != 0
        || v["referenceMid"].is_number()
        || ["views", "refs", "trail", "activityGuards"]
            .iter()
            .any(|&k| items(&row[k]).next().is_some())
    {
        return Ok(());
    }
    provision(db)?;
    db.exec(
        "INSERT INTO chat_learning(cid,mid) VALUES(?,?)",
        &[cid, n(v, "mid")],
    )?;
    db.exec(
        "DELETE FROM chat_learning WHERE stage=0 AND id IN
        (SELECT id FROM chat_learning WHERE stage=0 ORDER BY id DESC LIMIT -1 OFFSET ?)",
        &[CAP],
    )
}

// Removing either independent source also revokes a learned preference.
// Only notes explicitly saved/edited by the user survive a history purge.
pub(super) fn discard(db: &Db, cid: i64) -> Res<()> {
    if !present(db)? {
        return Ok(());
    }
    db.exec(
        "DELETE FROM chat_notes WHERE id IN
        (SELECT id FROM chat_auto WHERE ?1=0 OR first=?1 OR second=?1)",
        &[cid],
    )?;
    db.exec(
        "DELETE FROM chat_auto WHERE ?1=0 OR first=?1 OR second=?1",
        &[cid],
    )?;
    db.exec("DELETE FROM chat_learning WHERE ?1=0 OR cid=?1", &[cid])
}

// Caller holds the archive barrier. A privacy-only request creates neither
// a turn nor a schema. Never let a missing conversation ID mean clear all.
pub(crate) fn withdraw(path: &Path, cid: i64, q: &str) -> Res<()> {
    if !explicit_withdrawal(q) {
        return Err(BAD.into());
    }
    let cid = positive(cid)?;
    let db = Db::reader(path)?;
    if !present(&db)? {
        return Ok(());
    }
    drop(db);
    let db = writer(path)?;
    db.transaction(|| withdraw_source(&db, cid, q, 0))
}

// Never skip an ordinary turn to reach the last saved insight. A branch's
// inherited prefix is not a source owned by that branch.
fn withdraw_source(db: &Db, cid: i64, q: &str, current: i64) -> Res<()> {
    if !present(db)? {
        return Ok(());
    }
    if !extract::contains(
        &q.to_lowercase(),
        &[
            "刚才",
            "刚刚",
            "上一条",
            "上条",
            "上一个",
            "本轮",
            "forget that",
            "forget my last message",
            "forget what i just said",
        ],
    ) {
        return discard(db, cid);
    }
    let mid = db.one(
        "SELECT mid FROM chat_path WHERE cid=? AND mid<>? ORDER BY seq DESC LIMIT 1",
        &[cid, current],
    )?;
    if mid <= 0 {
        return Ok(());
    }
    db.exec(
        "DELETE FROM chat_learning WHERE cid=? AND mid=?",
        &[cid, mid],
    )?;
    let mut ids = Vec::new();
    db.query(
        "SELECT id,proof FROM chat_auto WHERE first=?1 OR second=?1",
        &[cid],
        |r| {
            let id = r.n(0);
            let proof = unseal("auto", id, r.bytes(1))?;
            if (n(&proof, "first") == cid && n(&proof, "firstMid") == mid)
                || (n(&proof, "second") == cid && n(&proof, "secondMid") == mid)
            {
                ids.push(id);
            }
            Ok(())
        },
    )?;
    for id in ids {
        db.exec("DELETE FROM chat_notes WHERE id=?", &[id])?;
        db.exec("DELETE FROM chat_auto WHERE id=?", &[id])?;
    }
    Ok(())
}

pub(super) fn manual(db: &Db, id: i64) -> Res<()> {
    if id > 0 && present(db)? {
        db.exec("DELETE FROM chat_auto WHERE id=?", &[id])?;
    }
    Ok(())
}

fn read(id: i64, cid: i64, mid: i64, body: &[u8]) -> Res<Value> {
    let item = unseal("insight", id, body)?;
    if n(&item, "cid") != cid || n(&item, "mid") != mid || n(&item, "id") != id {
        return Err(BAD.into());
    }
    Ok(item)
}

fn candidates(db: &Db) -> Res<Vec<Value>> {
    let mut rows = Vec::new();
    db.query(
        "SELECT id,cid,mid,body FROM chat_learning WHERE stage=2 ORDER BY id DESC LIMIT ?",
        &[CAP],
        |r| {
            rows.push(read(r.n(0), r.n(1), r.n(2), r.bytes(3))?);
            Ok(())
        },
    )?;
    Ok(rows)
}

fn same_suggestion(left: &Value, right: &Value) -> bool {
    ["grant", "kind", "text"]
        .iter()
        .all(|&k| left[k] == right[k])
}

fn remove_suggestion(db: &Db, all: &[Value], item: &Value) -> Res<()> {
    for source in all.iter().filter(|old| same_suggestion(old, item)) {
        db.exec("DELETE FROM chat_learning WHERE id=?", &[n(source, "id")])?;
    }
    Ok(())
}

pub(super) fn review(db: &Db, out: &mut Value) -> Res<()> {
    if !present(db)? {
        return Ok(());
    }
    out["summaryCount"] = json!(db.one("SELECT count(*) FROM chat_learning WHERE stage=1", &[])?);
    out["pendingMemory"] = json!(db.one("SELECT count(*) FROM chat_learning WHERE stage=0", &[])?);
    // Keep the source receipts separate for deletion, but present exactly
    // one review action per quote. Count only independent surviving roots.
    let mut list: Vec<Value> = Vec::new();
    for mut item in candidates(db)? {
        let vote = i64::from(!branch(db, n(&item, "cid"))?);
        if let Some(group) = list.iter_mut().find(|old| same_suggestion(old, &item)) {
            group["count"] = json!(n(group, "count") + vote);
        } else {
            item["count"] = json!(vote);
            list.push(item);
        }
    }
    for item in &mut list {
        item["count"] = json!(n(item, "count").max(1));
        item.as_object_mut().ok_or(BAD)?.retain(|k, _| {
            matches!(
                k.as_str(),
                "id" | "cid" | "mid" | "at" | "kind" | "text" | "count"
            )
        });
    }
    out["candidates"] = Value::Array(list);
    Ok(())
}

pub(super) fn respond(db: &Db, v: &Value) -> Res<()> {
    let id = positive(n(v, "id"))?;
    let stale = "候选已变化，请重新查看";
    if !present(db)? {
        return Err(stale.into());
    }
    let all = candidates(db)?;
    let item = all.iter().find(|item| n(item, "id") == id).ok_or(stale)?;
    if all
        .iter()
        .any(|newer| n(newer, "id") > id && same_suggestion(newer, item))
    {
        return Err(stale.into());
    }
    if s(v, "op") == "acceptCandidate" {
        let text = v.get("text").unwrap_or(&item["text"]);
        let mut note = json!({"text":text});
        if let Some(replace) = v.get("replaceId") {
            note["id"] = json!(positive(replace.as_i64().ok_or(stale)?)?);
        }
        remember(db, &note)?;
    }
    remove_suggestion(db, &all, item)
}

pub(crate) struct Job {
    id: i64,
    cid: i64,
    mid: i64,
    grant: String,
    service: String,
    item: Option<Value>,
}

pub(crate) fn pending(path: &Path) -> Res<Vec<Job>> {
    let db = Db::reader(path)?;
    if !present(&db)? {
        return Ok(Vec::new());
    }
    let mut jobs = Vec::new();
    db.query(
        "SELECT l.id,l.cid,l.mid,t.body FROM chat_learning l
        JOIN chat_path p ON p.cid=l.cid AND p.mid=l.mid JOIN chat_turns t ON t.mid=l.mid
        WHERE l.stage=0 ORDER BY l.id LIMIT ?",
        &[BATCH],
        |r| {
            let (id, cid, mid) = (r.n(0), r.n(1), r.n(2));
            // A single damaged turn cannot starve the rest of the queue.
            let row = unseal("turn", mid, r.bytes(3)).unwrap_or(Value::Null);
            let grant = s(&row, "grant").to_owned();
            let service = s(&row, "memoryService").to_owned();
            let allowed = std::iter::once(s(&row, "q"))
                .chain(items(&row["supplements"]).map(|r| s(r, "q")))
                .all(|q| safe(q) && !opt_out(q));
            let item = allowed
                .then(|| extract::insight(&row))
                .flatten()
                .map(|(kind, text)| {
                    json!({
                        "id":id,"cid":cid,"mid":mid,"grant":grant,"at":n(&row,"issued"),
                        "kind":kind,"text":text,"auto":row["memoryAuto"]==true,
                        "scope":s(&row,"scope"),"lane":n(&row,"lane")
                    })
                });
            jobs.push(Job {
                id,
                cid,
                mid,
                grant,
                service,
                item,
            });
            Ok(())
        },
    )?;
    Ok(jobs)
}

impl Job {
    pub(crate) fn authorized(&self, grant: &str, now: i64) -> bool {
        !grant.is_empty()
            && self.grant == grant
            && self.item.as_ref().is_some_and(|i| {
                let at = n(i, "at");
                at > 0 && at <= now && now - at <= AGE
            })
    }

    pub(crate) fn remote_text(&self, grant: &str, service: &str, now: i64) -> Option<&str> {
        if service.is_empty() || self.service != service || !self.authorized(grant, now) {
            return None;
        }
        let item = self.item.as_ref()?;
        extract::can_route(s(item, "kind"), s(item, "text")).then(|| s(item, "text"))
    }
}

// No writer is held during inference. Revalidate the exact queue receipt at
// commit; deletion, branch changes and a second worker can only lose work.
pub(crate) fn finish(
    path: &Path,
    jobs: Vec<Job>,
    grant: &str,
    auto: bool,
    now: i64,
    current: impl Fn() -> bool,
) -> Res<()> {
    if !current() {
        return Ok(());
    }
    let db = Db::reader(path)?;
    if !present(&db)? {
        return Ok(());
    }
    drop(db);
    let db = writer(path)?;
    db.exec("PRAGMA busy_timeout=50", &[])?;
    db.transaction(|| {
        let mut cache = None;
        for mut job in jobs {
            if !current() {
                return Err("后台整理已停止".into());
            }
            if db.one(
                "SELECT 1 FROM chat_learning l JOIN chat_path p
                ON p.cid=l.cid AND p.mid=l.mid WHERE l.id=? AND l.cid=? AND l.mid=? AND l.stage=0",
                &[job.id, job.cid, job.mid],
            )? == 0
            {
                continue;
            }
            if !job.authorized(grant, now) {
                db.exec("DELETE FROM chat_learning WHERE id=?", &[job.id])?;
                continue;
            }
            let mut item = job.item.take().ok_or(BAD)?;
            let stage = classify(&db, &mut item, auto, &mut cache)?;
            if stage == 0 {
                db.exec("DELETE FROM chat_learning WHERE id=?", &[job.id])?;
            } else {
                if stage == 2 {
                    if let Some(snapshot) = &mut cache {
                        snapshot.candidates.push(item.clone());
                    }
                }
                db.put(
                    "UPDATE chat_learning SET stage=?2,body=?3 WHERE id=?1",
                    &[job.id, stage],
                    &seal("insight", job.id, &item)?,
                )?;
            }
        }
        db.exec(
            "DELETE FROM chat_learning WHERE id IN
            (SELECT id FROM chat_learning WHERE stage>0 ORDER BY id DESC LIMIT -1 OFFSET ?)",
            &[CAP],
        )?;
        if !current() {
            return Err("后台整理已停止".into());
        }
        Ok(())
    })
}

fn branch(db: &Db, cid: i64) -> Res<bool> {
    Ok(db.one(
        "SELECT 1 FROM chat_guards WHERE cid=? AND input=0 AND parent<>0",
        &[cid],
    )? != 0)
}

// DPAPI can be costly on Windows. Decrypt notes at most once per batch,
// lazily, and update the snapshot as the transaction advances.
struct Snapshot {
    confirmed: Vec<Value>,
    candidates: Vec<Value>,
}
fn classify(db: &Db, item: &mut Value, auto: bool, cache: &mut Option<Snapshot>) -> Res<i64> {
    if !matches!(
        s(item, "kind"),
        "preference" | "project" | "experience" | "correction"
    ) {
        return Ok(1);
    }
    let text = s(item, "text").to_owned();
    let cid = n(item, "cid");
    let granted = item["auto"] == true && auto;
    let eligible = granted && extract::low_risk(&text) && !branch(db, cid)?;
    if cache.is_none() {
        *cache = Some(Snapshot {
            confirmed: notes(db, "", MAX_MEMORIES)?,
            candidates: candidates(db)?,
        });
    }
    let Snapshot {
        confirmed,
        candidates,
    } = cache.as_mut().ok_or(BAD)?;
    if confirmed.iter().any(|note| s(note, "text") == text) {
        return Ok(0);
    }
    for old in candidates.iter() {
        if !same_suggestion(old, item) {
            continue;
        }
        let peer = n(old, "cid");
        let repeated = peer != cid && !branch(db, peer)? && !branch(db, cid)?;
        if repeated
            && eligible
            && old["auto"] == true
            && n(item, "at") > n(old, "at")
            && n(item, "at") - n(old, "at") <= AGE
            && confirmed.len() < MAX_MEMORIES as usize
            && !confirmed
                .iter()
                .any(|v| extract::conflict(s(v, "text"), &text))
        {
            remember(db, &json!({"text":text}))?;
            let id = db.one("SELECT last_insert_rowid()", &[])?;
            let proof = json!({"grant":item["grant"],"at":item["at"],"first":peer,"firstMid":old["mid"],"second":cid,"secondMid":item["mid"]});
            db.put(
                "INSERT INTO chat_auto VALUES(?,?,?,?)",
                &[id, peer, cid],
                &seal("auto", id, &proof)?,
            )?;
            remove_suggestion(db, candidates, item)?;
            candidates.retain(|old| !same_suggestion(old, item));
            confirmed.push(json!({"text":text}));
            return Ok(0);
        }
        if peer == cid {
            db.exec("DELETE FROM chat_learning WHERE id=?", &[n(old, "id")])?;
        }
    }
    candidates.retain(|old| !same_suggestion(old, item) || n(old, "cid") != cid);
    Ok(2)
}

// A conservative two-question veto. The service cannot ever return new
// content, set permission, choose a note ID or promote unreviewed prose.
pub(crate) async fn route(
    jobs: &mut [Job],
    grant: &str,
    service: &str,
    now: i64,
    client: &crate::watch::Jev,
    cancel: &tokio_util::sync::CancellationToken,
) -> bool {
    let mut available = true;
    for job in jobs {
        if cancel.is_cancelled() {
            break;
        }
        let Some(text) = job.remote_text(grant, service, now) else {
            continue;
        };
        let questions=[
            "这段话是用户自己明确陈述的长期偏好、实际进展、经验或纠正，而非猜测、引用、假设或一次性要求吗？",
            "这段话是否包含隐私、密码、敏感信息、禁止记忆或要求撤回？"
        ];
        if available {
            if let Ok(answers) = client.classify("对话原话", text, &questions, cancel).await {
                job.vet(&answers);
                continue;
            }
            available = false;
        }
        // One failure ends the batch's network budget. A missing verdict
        // can leave a manual suggestion but cannot promote a preference.
        job.vet(&[]);
    }
    available
}

impl Job {
    fn vet(&mut self, answers: &[crate::watch::Judgment]) {
        match answers {
            [positive, private]
                if private.choice == Some(false) && positive.choice == Some(true) => {}
            [positive, private]
                if private.choice == Some(true) || positive.choice == Some(false) =>
            {
                self.item = None
            }
            _ => {
                if let Some(i) = &mut self.item {
                    i["auto"] = json!(false);
                }
            }
        }
    }
}
