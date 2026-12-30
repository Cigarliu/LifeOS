//! Prepare a bounded timeline and diagnostics for one view generation.
use super::*;
impl State {
    pub(super) fn timeline(&mut self) -> Res<()> {
        self.opening = None;
        if self.life.shown && !self.life.locked {
            post(self.read_timeline()?);
        }
        Ok(())
    }
    pub(super) fn read_timeline(&mut self) -> Res<Value> {
        self.read_window(None)
    }
    pub(super) fn read_window(&mut self, center: Option<i64>) -> Res<Value> {
        let started = Instant::now();
        if let Err(e) = self.idx.collect(&self.db) {
            self.diag["上次文字索引异常"] = json!(e);
        }
        self.diag["采集自动恢复"] = json!(self.health.summary());
        if !self.health.last.is_empty() {
            self.diag["上次采集异常"] = json!(self.health.last);
        }
        self.diag["本地识别"] = json!(if self.idx.enabled {
            &self.idx.status
        } else {
            "已关闭"
        });
        let mut v = if let Some(t) = center {
            self.db.timeline_at(t)?
        } else {
            self.db.timeline()?
        };
        v["excluded"] = json!(crate::privacy::rules().unwrap_or_default());
        self.diag["记忆索引"] = json!(match self.db.memory_state() {
            Ok(m) if m["enabled"] == true && m["pending"] == true =>
                "增量构建中 · 未覆盖部分仍可查",
            Ok(m) if m["enabled"] == true => "本地密钥过滤 · 原文核对",
            _ => "候选加速不可用 · 原文检索",
        });
        let frames: usize = v["times"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_array)
            .map(Vec::len)
            .sum();
        self.diag["历史库"] = json!(format!(
            "{:.1} MiB · 当前窗口 {} 帧",
            self.db.bytes()? as f64 / 1048576.,
            frames
        ));
        self.diag["历史读取"] = json!(format!("{} ms", started.elapsed().as_millis()));
        self.diag["数据"] = json!(format!(
            "本地 DPAPI · {} 天 / {} GiB",
            self.retention.days, self.retention.gib
        ));
        let transparency = self.db.option(8, 14)?;
        v["prefs"] = json!({"transparency":transparency.clamp(0,35),"days":self.retention.days,"gib":self.retention.gib,
            "folder":self.path.parent().map(|p|p.to_string_lossy())});
        self.border.report(&mut self.diag);
        v["backend"] = json!(self.backend);
        v["report"] = json!(self.report.is_some());
        if self.backend == 3 {
            self.diag["无边框授权"] = json!("DDA · 不使用 WGC 会话")
        }
        v["border"] = self.border.ui();
        v["diag"] = self.diag.clone();
        v["paused"] = json!(self.life.paused);
        v["ocr"] = json!(self.idx.enabled);
        v["error"] = json!(self.error);
        Ok(v)
    }
}
