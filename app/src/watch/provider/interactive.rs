//! Non-blocking single-source queries. Callers must resolve the ID and verify
//! its independent grant. No cursor, arbitrary image URL or tool data here.
use super::*;

impl Jev {
    pub(crate) fn same_target(&self, other: &Self) -> bool {
        self.endpoint == other.endpoint && self.model == other.model && self.auth == other.auth
    }

    pub(crate) async fn classify(
        &self,
        app: &str,
        text: &str,
        questions: &[&str],
        cancel: &CancellationToken,
    ) -> Result<Vec<Judgment>, String> {
        self.classify_frame(app, Some(text), None, questions, cancel)
            .await
    }

    pub(crate) async fn classify_frame(
        &self,
        app: &str,
        text: Option<&str>,
        jpeg: Option<&[u8]>,
        questions: &[&str],
        cancel: &CancellationToken,
    ) -> Result<Vec<Judgment>, String> {
        self.classify_scoped(app, text, jpeg, questions, cancel, None)
            .await
    }

    pub(crate) async fn classify_scoped(
        &self,
        app: &str,
        text: Option<&str>,
        jpeg: Option<&[u8]>,
        questions: &[&str],
        cancel: &CancellationToken,
        sent: Option<&AtomicBool>,
    ) -> Result<Vec<Judgment>, String> {
        if cancel.is_cancelled() {
            return Err(CANCELLED.into());
        }
        if self
            .cooldown
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some_and(|t| t > Instant::now())
        {
            return Err(RATE_LIMIT.into());
        }
        if jpeg.is_some_and(|j| j.len() > MAX_REQUEST * 3 / 4)
            || jpeg.is_none() && text.is_none_or(|v| v.trim().is_empty())
            || !(1..=IDS.len()).contains(&questions.len())
        {
            return Err("请检查问题数量和证据内容。".into());
        }
        let questions: Vec<_> = questions
            .iter()
            .map(|text| Question {
                text,
                images: jpeg.is_some(),
            })
            .collect();
        let evidence = Observation {
            app,
            frames: vec![(0, text)],
        };
        let images: Vec<_> = jpeg.into_iter().map(|p| STANDARD.encode(p)).collect();
        let body = self.body(&questions, &evidence, &images)?;
        drop(images);
        tokio::select! {
            biased;
            _ = cancel.cancelled() => Err(CANCELLED.into()),
            result = tokio::time::timeout(Duration::from_secs(8), self.post(body, jpeg.is_some(), questions.len(),sent.filter(|_|jpeg.is_some()).map(|s|(cancel,s)))) =>
                result.map_err(|_| TIMEOUT)?,
        }
    }

    #[cfg(test)]
    pub(crate) fn failure_class(&self, message: &str) -> &'static str {
        match message {
            NETWORK => "network_or_tls",
            TIMEOUT => "timeout",
            RATE_LIMIT => "rate_limited",
            INVALID => "invalid_reply",
            CANCELLED => "cancelled",
            "判断服务认证失败，请检查密钥与授权。" => "authentication",
            "为保护密钥，已拒绝判断接口重定向。" => "redirect",
            other if other.starts_with("判断服务返回 HTTP 4") => "http_4xx",
            other if other.starts_with("判断服务返回 HTTP 5") => "http_5xx",
            _ => "validation_or_transport",
        }
    }

    /// A synthetic connectivity and recognition check. Text and pixels take
    /// separate requests so OCR cannot supply an answer for the picture.
    pub(crate) async fn probe(
        &self,
        images: bool,
        cancel: &CancellationToken,
    ) -> Result<String, String> {
        let answers = self
            .classify(
                "Test",
                "任务状态：已完成",
                &["任务是否已完成？", "任务是否仍在运行？"],
                cancel,
            )
            .await?;
        if choices(answers) != [Some(true), Some(false)] {
            return Err("已连接，文字判断未通过（预期已完成、未在运行）。".into());
        }
        if !images {
            return Ok("文字判断测试通过（2 项）。未发送图片。".into());
        }
        // Synthetic solid red square, 448×448, no metadata or user material.
        let answers = self
            .classify_frame(
                "Test",
                None,
                Some(include_bytes!("probe.jpg")),
                &["图片的主要颜色是红色吗？", "图片的主要颜色是蓝色吗？"],
                cancel,
            )
            .await?;
        if choices(answers) != [Some(true), Some(false)] {
            return Err("文字测试通过，图片判断未通过（合成图为红色）。".into());
        }
        Ok("合成文字和图片判断均通过（各 2 项）。".into())
    }
}

#[cfg(test)]
mod tests;
