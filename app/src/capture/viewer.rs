//! Resolve a user-facing request, retain the current playback worker and
//! expose completion metrics. Device removal is recoverable on the next call.
use super::{pct, Archive, Indexer};
use crate::platform::replay::{Playback, Sink};
use lifeos::Res;
use serde_json::{json, Value};
use std::{collections::VecDeque, time::Instant};

pub struct Viewer<S: Sink> {
    playback: Option<Playback<S>>,
    pub info: String,
    durations: VecDeque<f64>,
}
impl<S: Sink> Viewer<S> {
    pub fn new() -> Res<Self> {
        Ok(Self {
            playback: None,
            info: String::new(),
            durations: VecDeque::new(),
        })
    }
    pub(crate) fn worker(&mut self) -> Res<&mut Playback<S>> {
        // A removed device can be recreated without closing the overlay.
        if self.playback.as_ref().is_some_and(|p| !p.is_bound()) {
            self.playback = None;
        }
        if self.playback.is_none() {
            self.playback = Some(Playback::<S>::new()?);
        }
        Ok(self.playback.as_mut().unwrap())
    }
    pub fn text(&mut self, db: &Archive, m: i64, t: i64, id: i64, idx: &mut Indexer) -> Res<()> {
        let c = db.clip(m, t)?;
        let pixels = self.worker()?.read(db, m, &c)?;
        idx.manual(m as usize, c.t, c.size, pixels, id)
    }
    pub fn frame(
        &mut self,
        db: &Archive,
        m: i64,
        t: i64,
        thumb: bool,
        id: i64,
        fast: bool,
    ) -> Res<Value> {
        #[cfg(all(windows, feature = "acceptance"))]
        crate::archive::timing::reset();
        let start = Instant::now();
        let c = db.clip(m, t)?;
        let label = if fast && !thumb {
            self.worker()?.frame_fast(db, m, &c, id, start)?
        } else {
            self.worker()?.frame(db, m, &c, thumb, id, start)?
        };
        #[cfg(all(windows, feature = "acceptance"))]
        crate::archive::timing::finish(start);
        if let Some(path) = label {
            self.info = path;
        }
        self.durations
            .push_back(start.elapsed().as_secs_f64() * 1000.);
        if self.durations.len() > 300 {
            self.durations.pop_front();
        }
        let stats = S::stats();
        let info = format!(
            "{} · 取帧 P95 {:.1} ms · 直通 {} / 回读 {} / 命中 {} · 纹理 {:.1} / {:.1} MiB · 顺序续解 {} / 回退 {} · 省送 {} 包",
            self.info,
            pct(&self.durations),
            stats.direct,
            stats.staged,
            stats.hits,
            stats.bytes as f64 / 1048576.,
            stats.budget as f64 / 1048576.,stats.sequential,stats.retries,stats.avoided
        );
        Ok(
            json!({"type":"frame","id":id,"m":m,"at":c.t,"thumb":thumb,"decoder":info,
                 "direct":stats.direct,"staged":stats.staged,"hits":stats.hits,"bytes":stats.bytes,
                 "cancelled":stats.cancelled,"decodeMs":stats.decode_ms,"warp":stats.warps,"failure":stats.failure}),
        )
    }
}
