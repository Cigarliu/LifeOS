//! One authorized screen + time range per batch. OCR and pixels are ephemeral.
use super::*;
use sha2::{Digest, Sha256};
use std::{
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

pub(super) struct Job {
    pub lane: usize,
    pub app: String,
    pub times: Vec<i64>,
    pub rules: Vec<Rule>,
    pub previous: Option<[u8; 32]>,
}
pub(super) struct Review {
    pub lane: usize,
    pub at: i64,
    pub app: String,
    pub answers: Vec<(u64, Option<bool>, bool)>,
    pub digest: [u8; 32],
    pub image_failed: bool,
}

impl Book {
    pub(super) fn prepare(
        &self,
        db: &Archive,
        lane: usize,
        now: i64,
        session: i64,
        last: i64,
        previous: Option<[u8; 32]>,
    ) -> Res<Option<Job>> {
        if !self.can_run(now) || lane > 1 {
            return Ok(None);
        }
        // Lag a little behind capture to allow async OCR to commit. Never reuse
        // an old foreground label across an interruption or across an app switch.
        let end = now.saturating_sub(4000);
        let start = session.max(now.saturating_sub(60_000));
        if end < start {
            return Ok(None);
        }
        let rows = db.watch_pair(lane as i64, start, end)?;
        let Some(frame) = rows.first() else {
            return Ok(None);
        };
        if frame.start <= last || db.interrupted(frame.start, now)? {
            return Ok(None);
        }
        let Some(app) = db.ask_app(frame.app).filter(|n| {
            !n.is_empty()
                && *n != crate::archive::UNIDENTIFIED_APP
                && !n.chars().any(unsafe_label)
                && n.chars().count() <= 80
                && !n.contains(['/', '\\', ':'])
        }) else {
            return Ok(None);
        };
        let rules: Vec<_> = self
            .policies
            .iter()
            .filter(|r| r.eligible(lane, now, app) && r.since <= frame.start)
            .cloned()
            .collect();
        if rules.is_empty() || rules.len() > 10 {
            return Ok(None);
        }
        let floor = rules.iter().map(|r| r.since).max().unwrap_or(start);
        let times = rows
            .iter()
            .rev()
            .map(|f| f.start)
            .filter(|&t| t >= floor)
            .collect();
        Ok(Some(Job {
            lane,
            app: app.into(),
            times,
            rules,
            previous,
        }))
    }
    pub(super) fn apply(&mut self, review: Review, now: i64) {
        if !self.can_run(now) || review.lane > 1 || review.at > now {
            return;
        }
        for (id, value, visual) in review.answers {
            let Some(rule) = self.policies.iter_mut().find(|p| p.id == id) else {
                continue;
            };
            if !rule.eligible(review.lane, now, &review.app)
                || review.at < rule.since
                || (visual && (!rule.images || !self.service.images))
            {
                continue;
            }
            self.checks = self.checks.saturating_add(1);
            if value.is_none() {
                self.unknown = self.unknown.saturating_add(1)
            }
            if value != Some(true) {
                continue;
            }
            let Some(next) = self.next.checked_add(1) else {
                continue;
            };
            self.next = next;
            rule.last_hit[review.lane] = now;
            self.hits.insert(
                0,
                Hit {
                    unread: true,
                    id: next,
                    policy_id: id,
                    at: review.at,
                    lane: review.lane as i64,
                    app: review.app.clone(),
                    feedback: String::new(),
                    visual,
                },
            );
        }
        self.clean(now);
    }
}

fn clock() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}
fn granted(cancel: &AtomicBool) -> Res<()> {
    if cancel.load(Ordering::Acquire) || crate::privacy::check().is_err() {
        Err("已取消后台判断".into())
    } else {
        Ok(())
    }
}

impl Job {
    pub fn run(self, path: &Path, service: &Settings, cancel: &AtomicBool) -> Res<Review> {
        granted(cancel)?;
        if !service.text
            || self.rules.iter().any(|r| {
                (r.images && !service.images) || (r.direct && (!service.direct || !r.images))
            })
        {
            return Err("未获授权".into());
        }
        let db = Archive::cursor_snapshot(path)?;
        let mut texts = Vec::new();
        let lane = self.lane as i64;
        for &t in &self.times {
            let (source, name, _) = db.ask_frame_at(lane, t)?;
            if source.start != t || name.trim() != self.app {
                return Err("观察记录已变更".into());
            }
            texts.push(Some(db.watch_text(lane, t)?.ok_or("文字索引未完成")?));
        }
        db.end_snapshot()?;
        drop(db);
        let app = self.app.clone();
        self.evaluate(&service.provider()?, &texts, cancel, clock, |times| {
            let mut images = Vec::new();
            for &t in times {
                granted(cancel)?;
                images.push(image(path, lane, t, &app)?);
            }
            Ok(images)
        })
    }
    fn evaluate(
        self,
        provider: &dyn DecisionProvider,
        texts: &[Option<String>],
        cancel: &AtomicBool,
        now: impl Fn() -> i64,
        visuals: impl FnOnce(&[i64]) -> Res<Vec<String>>,
    ) -> Res<Review> {
        let check = || -> Res<()> {
            granted(cancel)?;
            let t = now();
            if self.rules.is_empty() || !self.rules.iter().all(|r| r.active(t)) {
                return Err("本次观察授权已到期".into());
            }
            Ok(())
        };
        let at = *self.times.last().ok_or("缺少新画面")?;
        if texts.len() != self.times.len() || texts.len() > 2 {
            return Err("观察数量无效".into());
        }
        let mut h = Sha256::new();
        h.update(self.app.as_bytes());
        for r in &self.rules {
            h.update(r.id.to_le_bytes());
        }
        for &t in &self.times {
            h.update(at.saturating_sub(t).to_le_bytes());
        }
        h.update(serde_json::to_vec(texts).map_err(|_| "观察无效")?);
        let digest: [u8; 32] = h.finalize().into();
        let mut review = Review {
            at,
            lane: self.lane,
            app: self.app,
            answers: vec![],
            digest,
            image_failed: false,
        };
        if self.previous == Some(digest) && !self.rules.iter().any(|p| p.images) {
            return Ok(review);
        }
        // Each rule belongs to one authorized evidence scope. A direct
        // rule skips OCR-only inference, never the index/privacy checks.
        let evidence = provider::Observation {
            app: &review.app,
            frames: texts
                .iter()
                .zip(&self.times)
                .map(|(text, t)| (at - t, text.as_deref()))
                .collect(),
        };
        let mut plain = Vec::new();
        for (i, r) in self.rules.iter().enumerate() {
            if r.direct && !r.images {
                return Err("未获画面授权".into());
            }
            if !r.direct {
                plain.push(i);
            }
            review.answers.push((r.id, None, false));
        }
        let subset = |indices: &[usize]| {
            indices
                .iter()
                .map(|&i| provider::Question {
                    text: &self.rules[i].draft.question,
                    images: self.rules[i].images,
                })
                .collect::<Vec<_>>()
        };
        check()?;
        if !plain.is_empty() {
            let results = provider.decide(&subset(&plain), &evidence, &[], cancel)?;
            if results.len() != plain.len() {
                return Err("回答数量不符".into());
            }
            for (i, v) in plain.into_iter().zip(results) {
                review.answers[i].1 = v;
            }
        }
        // Only a direct grant or an explicit abstention on an image-enabled
        // question is eligible. A network failure cannot enter this path.
        let pending: Vec<_> = self
            .rules
            .iter()
            .enumerate()
            .filter_map(|(i, r)| {
                (r.images && (r.direct || review.answers[i].1.is_none())).then_some(i)
            })
            .collect();
        if !pending.is_empty() {
            check()?;
            let subset = subset(&pending);
            let resolved = visuals(&self.times).and_then(|images| {
                check()?;
                if images.len() != texts.len() {
                    return Err("缺少已授权画面".into());
                }
                provider.decide(&subset, &evidence, &images, cancel)
            });
            match resolved {
                Ok(v) if v.len() == pending.len() => {
                    for (i, a) in pending.into_iter().zip(v) {
                        review.answers[i].1 = a;
                        review.answers[i].2 = true;
                    }
                }
                _ => review.image_failed = true,
            }
        }
        check()?;
        Ok(review)
    }
}
#[cfg(windows)]
fn image(path: &Path, lane: i64, t: i64, app: &str) -> Res<String> {
    use base64::Engine;
    let db = Archive::cursor_snapshot(path)?;
    let (f, name, _) = db.ask_frame_at(lane, t)?;
    if f.start != t || name.trim() != app {
        return Err("观察记录已变更".into());
    }
    db.end_snapshot()?;
    let bytes = crate::vision::inspect_source(path, lane, t, t, 960, None)?;
    Ok(base64::engine::general_purpose::STANDARD.encode(bytes))
}
#[cfg(not(windows))]
fn image(_: &Path, _: i64, _: i64, _: &str) -> Res<String> {
    Err("当前平台不支持".into())
}
#[cfg(test)]
mod tests;
