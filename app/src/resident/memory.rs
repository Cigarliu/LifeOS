//! At most one bounded job on an existing idle opportunity. Never hold
//! the serial archive barrier, database or Ask lock while judging a quote.
use super::*;
use crate::chat_store::learning;
use std::{sync::Mutex, thread::JoinHandle};
use tokio_util::sync::CancellationToken;

static CANCEL: Mutex<Option<CancellationToken>> = Mutex::new(None);

pub(super) fn revoke() {
    if let Some(token) = CANCEL.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        token.cancel();
    }
}

#[derive(Default)]
pub(super) struct Idle {
    task: Option<JoinHandle<Res<Option<u64>>>>,
    next: Option<Instant>,
}

impl Idle {
    pub(super) fn inactive(&self) -> bool {
        self.task.as_ref().is_none_or(|task| task.is_finished())
    }
    pub(super) fn tick(
        &mut self,
        root: &std::path::Path,
        path: &std::path::Path,
        watch: &crate::watch::Watch,
    ) {
        if !self.inactive() || self.next.is_some_and(|t| Instant::now() < t) {
            return;
        }
        if let Some(done) = self.task.take() {
            let delay = match done.join() {
                Ok(Ok(Some(delay))) => {
                    learning::wake();
                    delay
                }
                Ok(Ok(None)) => 0,
                _ => {
                    learning::wake();
                    60
                }
            };
            self.next = Some(Instant::now() + Duration::from_secs(delay));
            return;
        }
        if !learning::take_wake() {
            return;
        }
        if !crate::ask::inactive() || !watch.inactive() || cancelled() {
            learning::wake();
            self.next = Some(Instant::now() + Duration::from_secs(2));
            return;
        }
        let path = path.to_path_buf();
        let root = root.to_path_buf();
        let service = watch.memory_id().zip(watch.memory_service());
        let cancel = CancellationToken::new();
        *CANCEL.lock().unwrap_or_else(|e| e.into_inner()) = Some(cancel.clone());
        self.next = Some(Instant::now() + Duration::from_secs(2));
        self.task = std::thread::Builder::new()
            .name("lifeos-memory".into())
            .spawn(move || {
                let current = || !cancel.is_cancelled() && !cancelled() && crate::ask::inactive();
                if !current() {
                    return Ok(Some(3));
                }
                let mut jobs = learning::pending(&path)?;
                if jobs.is_empty() {
                    return Ok(None);
                }
                let config = crate::model_config::read(&root)?;
                let enabled = config.enabled && config.tools && config.memories;
                let grant = if enabled {
                    crate::ask::memory_grant(&config)
                } else {
                    String::new()
                };
                let mut available = true;
                if let Some((id, (base, model, key))) = service.filter(|_| enabled && current()) {
                    if jobs
                        .iter()
                        .any(|job| job.remote_text(&grant, &id, now()).is_some())
                    {
                        if let Ok(client) = crate::watch::Jev::new(&base, &model, &key) {
                            let runtime = tokio::runtime::Builder::new_current_thread()
                                .enable_all()
                                .build()
                                .map_err(|_| "后台整理暂不可用")?;
                            available = runtime.block_on(learning::route(
                                &mut jobs,
                                &grant,
                                &id,
                                now(),
                                &client,
                                &cancel,
                            ));
                            runtime.shutdown_timeout(Duration::from_millis(100));
                        }
                    }
                }
                if current() && config == crate::model_config::read(&root)? {
                    crate::ask::with_archive(|| {
                        learning::finish(
                            &path,
                            jobs,
                            &grant,
                            config.auto_preferences,
                            now(),
                            current,
                        )
                    })?;
                }
                Ok(Some(if available { 3 } else { 30 }))
            })
            .ok();
        if self.task.is_none() {
            learning::wake();
        }
    }
}
