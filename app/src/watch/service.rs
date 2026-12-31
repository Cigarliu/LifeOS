//! Scheduled only by the existing capture maintenance opportunity. The
//! recording thread never opens a connection, decrypts OCR or decodes images.
use super::*;
mod review;
use std::{
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, Weak,
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};
static ACTIVE: Mutex<Weak<AtomicBool>> = Mutex::new(Weak::new());
pub(crate) fn revoke() {
    if let Some(current) = ACTIVE.lock().unwrap_or_else(|e| e.into_inner()).upgrade() {
        current.store(true, Ordering::Release);
    }
}
struct Flight {
    task: JoinHandle<(Res<evaluate::Review>, u32)>,
    stop: Arc<AtomicBool>,
}

#[derive(Default)]
pub(crate) struct Watch {
    book: Book,
    status: String,
    blocked: bool,
    flight: Option<Flight>,
    next: Option<Instant>,
    floor: i64,
    latest: [i64; 2],
    digests: [Option<[u8; 32]>; 2],
    lane: usize,
    dual: bool,
    priority_left: u8,
}
impl Drop for Watch {
    fn drop(&mut self) {
        self.interrupt()
    }
}
impl Watch {
    #[cfg(windows)]
    pub(crate) fn inactive(&self) -> bool {
        self.flight.as_ref().is_none_or(|f| f.task.is_finished())
    }
    pub(crate) fn open(db: &Archive, now: i64) -> Self {
        let mut w = Self::default();
        match Book::load(db) {
            Ok(mut book) => {
                let expired = book
                    .hits
                    .iter()
                    .any(|h| h.at > now || h.at <= now.saturating_sub(7 * DAY))
                    || book
                        .policies
                        .iter()
                        .any(|p| p.state == Status::Enabled && !p.active(now));
                book.clean(now);
                if expired && book.store(db).is_err() {
                    w.blocked = true;
                    w.status = "清理过期关注数据失败，验证已停用".into();
                }
                w.book = book;
            }
            Err(_) => {
                w.blocked = true;
                w.status = "读取关注设置失败，后台验证已停用".into();
            }
        }
        w
    }
    pub(crate) fn interrupt(&mut self) {
        if let Some(flight) = &self.flight {
            flight.stop.store(true, Ordering::Release);
        }
        self.floor = 0;
        self.digests = [None; 2];
    }
    pub(crate) fn started(&mut self, now: i64, displays: usize) {
        self.dual = displays == 2;
        self.lane = 0;
        self.priority_left = 0;
        self.floor = now;
        self.latest = [0; 2];
    }
    fn save(&mut self, db: &Archive, book: Book) -> Res<()> {
        if self.blocked {
            return Err("关注数据不可读，未进行操作".into());
        }
        if book.store(db).is_err() {
            self.blocked = true;
            self.interrupt();
            self.status =
                "设置未写入，已停止本次运行的后台验证。重启前请检查存储，原有授权仍在磁盘上。"
                    .into();
            return Err(self.status.clone());
        }
        self.book = book;
        Ok(())
    }
    pub(crate) fn propose(&mut self, db: &Archive, proposal: Draft) -> Res<()> {
        let mut book = self.book.clone();
        book.propose(proposal)?;
        self.save(db, book)
    }
    pub(crate) fn erase_interval(&mut self, db: &mut Archive, cut: crate::archive::Cut) -> Res<()> {
        self.interrupt();
        if self.blocked {
            return Err("关注数据不可读，未执行删除".into());
        }
        let mut book = self.book.clone();
        let inside =
            |lane: usize, t: i64| t >= cut.from && cut.end.get(lane).is_some_and(|end| t < *end);
        book.hits.retain(|h| !inside(h.lane as usize, h.at));
        for policy in &mut book.policies {
            for (m, t) in policy.last_hit.iter_mut().enumerate() {
                if inside(m, *t) {
                    *t = 0;
                }
            }
        }
        if let Err(error) = db.apply_cut(cut, |a| book.store(a)) {
            // A committed deletion may have been followed by a failed
            // application-label refresh. Do not re-save removed hits later.
            match Book::load(db) {
                Ok(stored) => self.book = stored,
                Err(_) => self.blocked = true,
            }
            return Err(error);
        }
        self.book = book;
        Ok(())
    }
    pub(crate) fn forget(&mut self, db: &Archive, from: i64) -> Res<()> {
        self.interrupt();
        if self.blocked {
            return Err("关注数据损坏，无法清理关联记录".into());
        }
        if from > 0 && self.book.policies.is_empty() && self.book.hits.is_empty() {
            return Ok(());
        }
        let mut book = self.book.clone();
        book.hits.retain(|h| h.at < from);
        for p in &mut book.policies {
            for t in &mut p.last_hit {
                if *t >= from {
                    *t = 0
                }
            }
            if from == 0 {
                p.pause();
            }
        }
        if from == 0 {
            book.stats = Usage::default();
            book.checks = 0;
            book.unknown = 0;
            book.policies.retain(|p| p.state != Status::Draft);
        }
        self.save(db, book)
    }
    pub(crate) fn command(&mut self, db: &Archive, v: &Value, now: i64) -> Value {
        self.interrupt();
        let mut book = self.book.clone();
        book.clean(now);
        if !self.blocked
            && (book.hits.len() != self.book.hits.len()
                || book
                    .policies
                    .iter()
                    .zip(&self.book.policies)
                    .any(|(a, b)| a.state != b.state))
            && self.save(db, book.clone()).is_err()
        {
            self.blocked = true;
            self.status = "清理过期关注数据失败".into();
        }
        let result = if self.blocked {
            Err(self.status.clone())
        } else if v["action"] == "list" {
            Ok("")
        } else {
            book.edit(v, now).and_then(|note| {
                let active_before = self.book.can_run(now);
                self.save(db, book.clone())?;
                if !matches!(v["action"].as_str(), Some("feedback" | "read" | "readAll")) {
                    self.status.clear();
                }
                if !active_before && self.book.can_run(now) {
                    self.next = None;
                }
                Ok(note)
            })
        };
        match result {
            Ok(note) => json!({"type":"watch","watch":book.view(&self.status),"message":note}),
            Err(e) => json!({"type":"watch","error":true,"message":e}),
        }
    }
    fn finish(&mut self, db: &Archive, now: i64) {
        let Some(f) = self.flight.take() else { return };
        if !f.task.is_finished() {
            self.flight = Some(f);
            return;
        }
        let res = f.task.join();
        if f.stop.load(Ordering::Acquire) {
            return;
        }
        match res {
            Ok((Ok(review), elapsed_ms)) => {
                self.latest[review.lane] = review.at;
                self.digests[review.lane] = Some(review.digest);
                if review.answers.is_empty() {
                    self.book.stats.dedup = self.book.stats.dedup.saturating_add(1);
                    return;
                }
                let failed = review.image_failed;
                let mut book = self.book.clone();
                let u = &mut book.stats;
                u.batches = u.batches.saturating_add(1);
                u.per_display[review.lane] = u.per_display[review.lane].saturating_add(1);
                u.saved_ms.insert(0, elapsed_ms);
                u.saved_ms.truncate(128);
                if review.answers.iter().any(|(_, _, image)| *image) {
                    u.visual = u.visual.saturating_add(1)
                }
                if failed {
                    u.failures = u.failures.saturating_add(1)
                }
                book.apply(review, now);
                if db.try_idle(|db| self.save(db, book)).is_err() {
                    self.status = "无法保存验证结果，后台已停用".into();
                    self.blocked = true;
                } else if failed {
                    self.status = "画面判断失败，相关问题按证据不足处理".into();
                    self.next = Some(Instant::now() + Duration::from_secs(120));
                } else {
                    self.status = "最近一次判断已完成".into();
                }
            }
            _ => {
                self.next = Some(Instant::now() + Duration::from_secs(120));
                self.book.stats.failures = self.book.stats.failures.saturating_add(1);
                if db.try_idle(|db| self.book.store(db)).is_err() {
                    self.blocked = true;
                }
                self.status = "判断服务或证据不可用，已退避 2 分钟".into();
            }
        }
    }
    pub(crate) fn tick(&mut self, db: &Archive, path: &Path, now: i64) {
        if self.blocked {
            return;
        }
        if self.flight.is_some() {
            self.finish(db, now);
        }
        if self.floor <= 0 || self.flight.is_some() || self.next.is_some_and(|v| Instant::now() < v)
        {
            return;
        }
        if self.book.policies.is_empty() {
            return;
        }
        self.next = Some(Instant::now() + Duration::from_secs(20));
        let had = self.book.hits.len();
        let active = self
            .book
            .policies
            .iter()
            .filter(|p| p.state == Status::Enabled)
            .count();
        self.book.clean(now);
        if (had != self.book.hits.len()
            || active
                != self
                    .book
                    .policies
                    .iter()
                    .filter(|p| p.state == Status::Enabled)
                    .count())
            && db.try_idle(|db| self.book.store(db)).is_err()
        {
            self.status = "关注数据无法更新，后台已停用".into();
            self.blocked = true;
            return;
        }
        if !self.book.can_run(now) {
            return;
        }
        let job = match db.try_idle(|db| self.choose(db, now)) {
            Ok(Some(j)) => j,
            Ok(None) => {
                // Missing OCR is a local miss. Never spend the request budget on it.
                self.next = Some(Instant::now() + Duration::from_millis(1500));
                return;
            }
            Err(_) => {
                self.status = "无法读取观察记录".into();
                return;
            }
        };
        let service = self.book.service.clone();
        let path = path.to_owned();
        let stop = Arc::new(AtomicBool::new(false));
        let cancel = stop.clone();
        *ACTIVE.lock().unwrap_or_else(|e| e.into_inner()) = Arc::downgrade(&stop);
        #[cfg(windows)]
        if crate::cancelled() {
            stop.store(true, Ordering::Release);
            return;
        }
        let handle = std::thread::Builder::new()
            .name("lifeos-shadow".into())
            .spawn(move || {
                let start = Instant::now();
                let out = job.run(&path, &service, &cancel);
                (
                    out,
                    start.elapsed().as_millis().min(u32::MAX as u128) as u32,
                )
            });
        match handle {
            Ok(task) => self.flight = Some(Flight { task, stop }),
            Err(_) => self.status = "无法启动验证任务".into(),
        }
    }

    // With interleaved OCR, the same display can be ready at every 20 s
    // boundary. Let the other display have a few local maintenance slots
    // before falling back. Never reuse an old indexed frame across a gap.
    fn choose(&mut self, db: &Archive, now: i64) -> Res<Option<evaluate::Job>> {
        let attempts = if self.dual && self.priority_left == 0 {
            2
        } else {
            1
        };
        for offset in 0..attempts {
            let lane = (self.lane + offset) % 2;
            if let Some(job) = self.book.prepare(
                db,
                lane,
                now,
                self.floor,
                self.latest[lane],
                self.digests[lane],
            )? {
                if self.dual {
                    self.lane = 1 - lane;
                    self.priority_left = 5;
                }
                return Ok(Some(job));
            }
        }
        self.priority_left = self.priority_left.saturating_sub(1);
        Ok(None)
    }
}

#[cfg(test)]
mod tests;

impl Watch {
    pub(crate) fn unread(&self) -> usize {
        if self.blocked {
            return 0;
        }
        self.book.hits.iter().filter(|h| h.unread).count()
    }
    // Compare the committed head only. A draft, failed store, or pruning
    // can never be promoted to a new notification.
    pub(crate) fn head(&self) -> (u64, usize) {
        (
            self.book.hits.first().map_or(0, |h| h.id),
            self.book.hits.len(),
        )
    }
    pub(crate) fn failures(&self) -> (bool, u64) {
        (self.blocked, self.book.stats.failures)
    }
    pub(crate) fn ask_allowed(&self) -> bool {
        !self.blocked && self.book.service.ask
    }
    // Only the native host sets this metadata, never the model. Do not send
    // the endpoint's path, headers, secret or raw permission store to the UI.
    pub(crate) fn ask_access(&self, v: &Value) -> Value {
        if !self.ask_allowed() {
            return Value::Null;
        }
        let s = &self.book.service;
        let Ok(client) = s.provider() else {
            return Value::Null;
        };
        json!({"origin":client.origin(),"model":s.model,"text":true,
            "images":s.ask_images && DecisionService::image_turn(v)})
    }
    pub(crate) fn probe_client(&self, v: &Value) -> Res<Jev> {
        if self.blocked {
            return Err("服务设置不可读".into());
        }
        let (base, model, key) = self.book.service.credentials(v)?;
        Jev::new(&base, &model, &key)
    }
    pub(crate) fn memory_service(&self) -> Option<(String, String, String)> {
        let s = &self.book.service;
        (!self.blocked && s.memory_remote).then(|| (s.base.clone(), s.model.clone(), s.key.clone()))
    }
    pub(crate) fn memory_id(&self) -> Option<String> {
        use sha2::{Digest, Sha256};
        let (base, model, key) = self.memory_service()?;
        let mut h = Sha256::new();
        for part in [base, model, key] {
            h.update((part.len() as u64).to_le_bytes());
            h.update(part.as_bytes());
        }
        Some(h.finalize().iter().map(|x| format!("{x:02x}")).collect())
    }
}
