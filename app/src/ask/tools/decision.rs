//! Optional Ask second opinions. The runner cannot supply evidence, paths,
//! image bytes, transport configuration, grants or new source identifiers.
use super::*;
use crate::archive::Archive;
use crate::watch;
use crate::watch::DecisionService;
use crate::watch::Judgment;
use serde_json::json;
use std::time::Duration;

mod input;

#[derive(Copy, Clone, PartialEq, Eq)]
enum Mode {
    Evaluate,
    Rank,
    Locate,
}

struct Tool(Mode, Arc<Session>);
struct Session {
    search: Search,
    service: DecisionService,
    // Bound all three tools together, including concurrent calls.
    budget: tokio::sync::Mutex<Budget>,
    decoder: fn(&std::path::Path, i64, i64, i64) -> Result<Vec<u8>, String>,
    #[cfg(test)]
    resolve: fn(&Archive) -> Result<Option<DecisionService>, String>,
}
#[derive(Default)]
struct Budget {
    requests: usize,
    images: usize,
}

pub(in crate::ask) fn enable_decisions(
    s: &Search,
    tools: &mut Vec<Box<dyn HostTool>>,
    service: &DecisionService,
    v: &Value,
) {
    register(
        tools,
        v,
        Session {
            search: s.clone(),
            service: service.clone(),
            budget: Default::default(),
            decoder: decode,
            #[cfg(test)]
            resolve: watch::decision_service,
        },
    );
}

fn register(tools: &mut Vec<Box<dyn HostTool>>, v: &Value, mut session: Session) {
    // The host bit also fails closed when a revocation failed to persist
    // and the on-disk projection still describes the old grant.
    if v["decisionAllowed"] != true {
        return;
    }
    session.service.images &= DecisionService::image_turn(v);
    let session = Arc::new(session);
    for mode in [Mode::Evaluate, Mode::Rank, Mode::Locate] {
        if mode != Mode::Locate || session.service.images {
            tools.push(Box::new(Tool(mode, session.clone())));
        }
    }
}

fn decode(path: &std::path::Path, lane: i64, at: i64, start: i64) -> Result<Vec<u8>, String> {
    #[cfg(windows)]
    return crate::vision::inspect_source(path, lane, at, start, 960, None);
    #[cfg(not(windows))]
    {
        #[cfg(test)]
        if std::env::var("LIFEOS_EVAL_FFMPEG").as_deref() == Ok("1") {
            return crate::ask::field::software_frame(path, lane, at, start, 960, None);
        }
        let _ = (path, lane, at, start);
        Err("此平台无图像解码器".into())
    }
}

const STALE: &str = "决策授权或来源已失效，请用本轮仍有效的来源。";
const CANCEL: &str = "已取消辅助判断。";
const TEXT_ONLY: &str = "正在确认图片权限或已选择仅文字。请仅使用文字来源。";
const LIMIT: &str = "本轮辅助判断已达上限，请使用已有来源。";
const UNAVAILABLE: &str = "辅助判断不可用，请直接核对来源，不要重试。";

fn unavailable() -> HostResult {
    HostResult::rows(json!({"status":"unavailable","items":[],"note":UNAVAILABLE}))
}

#[async_trait::async_trait]
impl HostTool for Tool {
    fn name(&self) -> &str {
        match self.0 {
            Mode::Evaluate => "evaluate_evidence",
            Mode::Rank => "rank_evidence",
            Mode::Locate => "locate_visual",
        }
    }
    fn label(&self) -> &str {
        match self.0 {
            Mode::Evaluate => "辅助判断来源",
            Mode::Rank => "筛选候选来源",
            Mode::Locate => "查找画面线索",
        }
    }
    fn description(&self) -> &str {
        match self.0 {
            Mode::Evaluate => "用本轮单个来源 id 的文字摘录同时判断 1–10 个短命题。只作线索，按问题顺序返回，不足为 unknown。禁止传入原文、指令、密钥或其他资料。",
            Mode::Rank => "对本轮多个来源 ids 分别判断同一短命题，按支持、未知、反对分组。仅作筛选，请核对来源。命题不得含其他资料或凭据。",
            Mode::Locate => "在本轮已取得的 1–3 个来源 ids 中逐张看图，按问题顺序查找视觉线索。只返回候选，不会跳转或向主模型返回图片。请复核，勿传其他资料。",
        }
    }
    fn parameters_schema(&self) -> Value {
        self.schema()
    }
    async fn execute(&self, args: Value, ctx: HostContext) -> Result<HostResult, HostError> {
        let session = &self.1;
        let request = self.parse(&args)?;
        let picture = if request.image {
            Some(
                session
                    .search
                    .discovery
                    .pictures
                    .lease()
                    .ok_or_else(|| HostError(TEXT_ONLY.into()))?,
            )
        } else {
            None
        };
        let visual_stop = picture.as_ref().map(|p| &p.stop).unwrap_or(&ctx.cancel);
        let stop = async {
            while !session.search.expired() {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        };
        let result = tokio::select! {
            biased;
            _ = ctx.cancel.cancelled() => Err(HostError(CANCEL.into())),
            _ = stop => Err(HostError(CANCEL.into())),
            _ = visual_stop.cancelled(), if picture.is_some() => Err(HostError(TEXT_ONLY.into())),
            result = self.run(request, &ctx.cancel,picture.as_ref()) => result,
        };
        if ctx.cancel.is_cancelled() || session.search.expired() {
            return Err(HostError(CANCEL.into()));
        }
        if visual_stop.is_cancelled() {
            return Err(HostError(TEXT_ONLY.into()));
        }
        result
    }
}

fn stale() -> HostError {
    HostError(STALE.into())
}

impl Session {
    // No SQLite handles or archive locks survive an await. Validate the entire
    // selection before the first send and each source again after decoding.
    fn verify(&self, rows: &[Value], images: bool) -> Result<(), HostError> {
        let s = &self.search;
        let db = Archive::read_snapshot(&s.path).map_err(|_| stale())?;
        #[cfg(test)]
        let resolve = self.resolve;
        #[cfg(not(test))]
        let resolve = watch::decision_service;
        let live = resolve(&db).map_err(|_| stale())?.ok_or_else(stale)?;
        if !live.client.same_target(&self.service.client)
            || images && !(self.service.images && live.images)
        {
            return Err(stale());
        }
        for row in rows {
            s.recheck(&db, row).map_err(|_| stale())?;
        }
        db.end_snapshot().map_err(|_| stale())
    }
}

impl Tool {
    async fn run(
        &self,
        request: input::Request<'_>,
        cancel: &CancellationToken,
        picture: Option<&sight::PictureLease>,
    ) -> Result<HostResult, HostError> {
        let session = &self.1;
        let s = &session.search;
        // Each source gets its own network timeout. A whole-tool deadline
        // still bounds queued work, decoding and slow serial providers.
        let deadline = tokio::time::Instant::now() + Duration::from_secs(26);
        let Ok(mut budget) =
            tokio::time::timeout(Duration::from_secs(8), session.budget.lock()).await
        else {
            #[cfg(test)]
            eprintln!("decision failure: busy");
            return Ok(unavailable());
        };
        let count = request.ids.len();
        if budget.requests + count > 12 || request.image && budget.images + count > 6 {
            return Err(HostError(LIMIT.into()));
        }
        let rows: Vec<Value> = {
            let refs = s.ids.lock().map_err(|_| stale())?;
            request
                .ids
                .iter()
                .map(|id| {
                    refs.get(*id - 1)
                        .filter(|r| r["pending"] != true && r["discarded"] != true)
                        .cloned()
                        .ok_or_else(stale)
                })
                .collect::<Result<_, _>>()?
        };
        session.verify(&rows, request.image)?;
        if !request.image
            && rows.iter().any(|r| {
                r["sampled"] == true || r["text"].as_str().is_none_or(|t| t.trim().is_empty())
            })
        {
            return Err(HostError(
                "缺少文字摘录，请先用 read_moment 核对该来源。".into(),
            ));
        }
        s.take_read(true).map_err(discovery::failure)?;
        budget.requests += count;
        if request.image {
            budget.images += count;
        }
        let mut items = Vec::with_capacity(count);
        for (id, row) in request.ids.iter().zip(&rows) {
            let attempt = self.judge(row, &request, cancel, picture);
            let Ok(result) = tokio::time::timeout_at(deadline, attempt).await else {
                #[cfg(test)]
                eprintln!("decision failure: batch_deadline");
                break;
            };
            let Some(answers) = result? else {
                break;
            };
            if request.image {
                s.discovery.observe(
                    &json!({"lane":row["lane"],"at":row["at"],"start":row["start"],
                    "bounds":[0,0,10000,10000],"crop":false,"kind":"inspect"}),
                );
            }
            s.idle.progress();
            let rank = match answers[0].choice {
                Some(true) => 0,
                None => 1,
                Some(false) => 2,
            };
            let mapped: Vec<_> = answers.into_iter().map(answer).collect();
            items.push((rank, json!({"id":id,"answers":mapped})));
        }
        if items.is_empty() {
            return Ok(unavailable());
        }
        session.verify(&rows, request.image)?;
        if self.0 == Mode::Rank {
            // Preserve original order for ties, including conflicting scores.
            items.sort_by_key(|(rank, _)| *rank);
        }
        let items: Vec<_> = items.into_iter().map(|(_, row)| row).collect();
        let mut response = json!({"status":"ok","evidence":"model_estimate_only","items":items,
            "note":"仅供核对，按问题顺序作答。unknown 表示证据不足。置信度含义依服务而异，不代表事实，请引用原始来源。"});
        if items.len() < count {
            response["status"] = json!("partial");
            response["unavailable_ids"] = json!(&request.ids[items.len()..]);
            response["fallback"] = json!(UNAVAILABLE);
        }
        Ok(HostResult::rows(response))
    }

    async fn judge(
        &self,
        row: &Value,
        request: &input::Request<'_>,
        cancel: &CancellationToken,
        picture: Option<&sight::PictureLease>,
    ) -> Result<Option<Vec<Judgment>>, HostError> {
        let session = &self.1;
        let s = &session.search;
        let app = row["app"].as_str().ok_or_else(stale)?;
        let jpeg = if request.image {
            let lease = picture
                .filter(|p| !p.stop.is_cancelled())
                .ok_or_else(|| HostError(TEXT_ONLY.into()))?;
            // An earlier image may spend seconds on the wire. Check the live
            // grant again on the decoder thread, even after waiting in its queue.
            // A dropped batch must not start a previously scheduled decoder.
            let check = lease.stop.child_token();
            let _abort = check.clone().drop_guard();
            let stop = cancel.clone();
            let owner = session.clone();
            let source = row.clone();
            let (lane, at) = s.location(row).map_err(|_| stale())?;
            let start = row["start"].as_i64().ok_or_else(stale)?;
            let decoded = tokio::task::spawn_blocking(move || {
                owner.verify(std::slice::from_ref(&source), true)?;
                if check.is_cancelled() {
                    return Err(HostError(TEXT_ONLY.into()));
                }
                if stop.is_cancelled() || owner.search.expired() {
                    return Err(HostError(CANCEL.into()));
                }
                Ok((owner.decoder)(&owner.search.path, lane, at, start).ok())
            })
            .await
            .unwrap_or(Ok(None))?;
            let Some(bytes) = decoded else {
                #[cfg(test)]
                eprintln!("decision failure: image_decode");
                return Ok(None);
            };
            Some(bytes)
        } else {
            None
        };
        session.verify(std::slice::from_ref(row), request.image)?;
        if s.expired() || cancel.is_cancelled() {
            return Err(HostError(CANCEL.into()));
        }
        let text = if self.0 == Mode::Locate {
            None
        } else {
            row["text"].as_str().filter(|t| !t.is_empty())
        };
        let (wire_stop, sent) = match picture {
            Some(lease) if lease.stop.is_cancelled() => return Err(HostError(TEXT_ONLY.into())),
            Some(lease) => (&lease.stop, Some(lease.sent.as_ref())),
            None => (cancel, None),
        };
        let result = session
            .service
            .client
            .classify_scoped(
                app,
                text,
                jpeg.as_deref(),
                &request.questions,
                wire_stop,
                sent,
            )
            .await;
        #[cfg(test)]
        if let Err(error) = &result {
            eprintln!(
                "decision failure: {}",
                session.service.client.failure_class(error)
            );
        }
        drop(jpeg);
        Ok(result.ok())
    }
}

fn answer(j: Judgment) -> Value {
    let choice = match j.choice {
        Some(true) => "yes",
        Some(false) => "no",
        None => "unknown",
    };
    json!({"choice":choice,"confidence":j.confidence,"confidence_meaning":j.meaning})
}

#[cfg(test)]
mod tests;
