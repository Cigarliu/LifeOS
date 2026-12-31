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
    // The native overlay discards its old view before confirming a mutation.
    // Every exit needs a fresh timeline, even on rejection or a read error.
    // Never resurrect a pre-deletion snapshot or retry a write here.
    pub(super) fn finish_archive(&mut self, note: &str, mut emit: impl FnMut(Value)) {
        self.opening = None;
        if !self.life.shown || self.life.locked {
            return;
        }
        emit(json!({"type":"move","busy":false}));
        let reply = match self.read_timeline() {
            Ok(mut v) => {
                v["message"] = json!(note);
                v
            }
            Err(e) => json!({
                "type":"timeline", "runs":[], "times":[[],[]], "icons":{}, "stars":[],
                "paused":self.life.paused, "ocr":self.idx.enabled, "backend":self.backend,
                "prefs":{"days":self.retention.days,"gib":self.retention.gib,
                    "folder":self.path.parent().map(|p|p.to_string_lossy())},
                "diag":{"历史库":"读取失败"}, "error":e,
                "message":format!("{note} · 时间轴读取失败 · {e}")
            }),
        };
        emit(reply);
    }

    pub(super) fn read_timeline(&mut self) -> Res<Value> {
        self.read_window(None)
    }
    pub(super) fn read_window(&mut self, center: Option<i64>) -> Res<Value> {
        let started = Instant::now();
        if let Err(e) = self.idx.collect(&self.db) {
            self.diag["上次文字索引异常"] = json!(e);
        }
        let (blocked, failures) = self.watch.failures();
        self.diag["后台关注"] = json!(if blocked {
            "已停用，请检查关注设置和本地存储".into()
        } else {
            format!("判断异常 {failures} 次")
        });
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
        v["prefs"] = json!({"restored":storage::preview(&self.db)?,"transparency":transparency.clamp(0,35),"days":self.retention.days,"gib":self.retention.gib,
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
        v["continuity"] = json!(crate::continuity::enabled());
        if self.error == crate::privacy::BLOCKED {
            v["privacyBlocked"] = json!(true);
            v["diag"]["隐私保护"] = json!(crate::privacy::BLOCKED);
        } else {
            v["error"] = json!(self.error);
        }
        Ok(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejected_archive_change_unblocks_view_without_reusing_prepared_frames() {
        let mut s = State::new(":memory:".into()).unwrap();
        s.life.shown = true;
        for v in [
            json!({"cmd":"erase","all":false,"from":i64::MAX}),
            json!({"cmd":"moveApproved","backup":true}),
            json!({"cmd":"retention","days":2,"gib":8}),
        ] {
            s.opening = Some(json!({"stale":true}));
            let error = s.control(&v).unwrap_err();
            let mut sent = Vec::new();
            s.finish_archive(&error, |reply| sent.push(reply));
            assert!(s.opening.is_none());
            assert_eq!(sent.len(), 2);
            assert_eq!(sent[0], json!({"type":"move","busy":false}));
            assert_eq!(sent[1]["type"], "timeline");
            assert_eq!(sent[1]["message"], error);
            assert!(sent[1].get("stale").is_none());
            assert!(sent[1]["prefs"]["days"].is_i64());
        }
    }

    #[test]
    fn archive_read_failure_keeps_both_errors_and_never_posts_while_hidden() {
        let mut s = State::new(":memory:".into()).unwrap();
        s.life.shown = true;
        s.life.paused = false;
        s.db.db.exec("DROP TABLE frames", &[]).unwrap();
        let mut sent = Vec::new();
        s.finish_archive("历史清理异常", |reply| sent.push(reply));
        assert_eq!(sent.len(), 2);
        let result = &sent[1];
        assert_eq!(result["type"], "timeline");
        assert_eq!(result["times"], json!([[], []]));
        assert_eq!(result["paused"], false);
        let message = result["message"].as_str().unwrap();
        let cause = result["error"].as_str().unwrap();
        assert!(!cause.is_empty() && message.contains(cause) && message.contains("历史清理异常"));
        for (shown, locked) in [(false, false), (true, true)] {
            s.life.shown = shown;
            s.life.locked = locked;
            s.finish_archive("ignored", |_| panic!("hidden archive reply"));
        }
    }
}
