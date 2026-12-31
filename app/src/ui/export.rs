//! Explicit exports use the accepted video texture, never the composited
//! desktop, the desktop capture stream, or an OCR/model request.
use super::*;
use follow::{Focus, Visit};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
mod files;
mod pixels;
#[cfg(feature = "acceptance")]
mod samples;

#[derive(Clone, Default)]
pub(super) struct LocalTools {
    pub(super) tour: u8,
    frames: [Option<Focus>; 2],
}
#[derive(Clone, Copy)]
pub(super) enum Job {
    Copy(Focus),
    Png(Focus),
    Markdown(i64, i64),
}
pub(super) fn request(job: Job) {
    COMMANDS.with_borrow_mut(|q| q.push_back(Effect::Export(job)));
}
impl AskTurn {
    pub(super) fn exportable(&self) -> bool {
        self.done && !self.privateTurn && !self.answer.trim().is_empty()
    }

    fn markdown(&self) -> Option<String> {
        if !self.exportable() {
            return None;
        }
        use std::fmt::Write;
        // Disable embedded HTML and external Markdown resources in exported
        // model text. Never serialize the live request or its source excerpts.
        let safe = |s: &str| {
            s.replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('[', "&#91;")
        };
        let mut out = String::from("# LifeOS 工作回顾\n\n");
        if self.issued > 0 {
            let _ = writeln!(
                out,
                "{} {}（本地时间）\n",
                dateLabel(self.issued),
                clockLabel(self.issued, true)
            );
        }
        let _ = writeln!(
            out,
            "## 提问\n\n{}\n\n## 回答\n\n{}",
            safe(&self.questionText()),
            safe(&self.answer)
        );
        if !self.refs.is_empty() {
            out.push_str("\n## 引用时刻\n\n");
            for (i, r) in self.refs.iter().enumerate() {
                let _ = writeln!(
                    out,
                    "{}. {} {} · {}",
                    i + 1,
                    dateLabel(r.t),
                    clockLabel(r.t, true),
                    screen(r.lane)
                );
            }
        }
        Some(out)
    }
}
fn screen(lane: i32) -> &'static str {
    if lane == 0 {
        "主屏"
    } else {
        "副屏"
    }
}
impl Model {
    fn exportFrame(&self, lane: i32) -> Option<Focus> {
        if !(0..=1).contains(&lane)
            || (self.player.lane != 2 && self.player.lane != lane)
            || !self.timeline.timelineReady
            || self.player.playing
            || self.player.gliding
            || self.player.large
            || self.ask.chatState == "confirm"
            || self.pointer.dragging
        {
            return None;
        }
        let at = self.player.pos;
        let start = self.frameAt(lane, at);
        (start > 0 && start <= at).then_some(Focus {
            lane,
            at,
            start,
            bounds: [0, 0, 10000, 10000],
            kind: Visit::Inspect,
        })
    }
    pub(super) fn frameAction(&mut self, op: &str) -> bool {
        if op == "frames"
            && self.sheet == "-"
            && self.ask.chatPop.is_empty()
            && self.ask.chatState != "confirm"
        {
            if !self.composition.is_empty() {
                self.tell("请先完成输入法选字");
                return true;
            }
            self.player.playing = false;
            self.pauseFollow();
            self.sheet = "frameExport".into();
            self.tools.frames = [self.exportFrame(0), self.exportFrame(1)];
            return true;
        }
        if self.sheet != "frameExport" {
            return false;
        }
        if op == "esc" {
            self.sheet = "-".into();
            return true;
        }
        let Some((action, lane)) = op
            .split_once('/')
            .filter(|(_, id)| matches!(*id, "0" | "1"))
        else {
            return true;
        };
        let lane = i32::from(lane == "1");
        let Some(f) =
            self.tools.frames[lane as usize].filter(|f| Some(*f) == self.exportFrame(lane))
        else {
            self.tell("当前画面已变化，请重新选择");
            return true;
        };
        match action {
            "copyFrame" => request(Job::Copy(f)),
            "saveFrame" => request(Job::Png(f)),
            "cropFrame" => {
                self.ask.region.export = Some(f);
                self.ask.region.armed = true;
                self.tell("在所选屏幕上拖动，松开即复制。Esc 取消");
            }
            _ => return true,
        }
        self.sheet = "-".into();
        true
    }
}
impl Ui {
    pub(super) fn framePanel(&mut self) {
        let dual = self.model.player.lane == 2;
        let y = if dual { 288. } else { 319. };
        self.card(
            rect(438., y, 564., if dual { 324. } else { 262. }),
            "导出当前画面",
            true,
        );
        let t = self.model.player.pos;
        self.text(
            rect(465., y + 71., 510., 23.),
            &format!(
                "{}   {}    ·    仅导出历史原图，不含标注或回溯界面",
                dateLabel(t),
                clockLabel(t, true)
            ),
            13.,
            400,
            MUTED,
            0,
        );
        let mut top = y + 114.;
        for lane in 0..2 {
            if !self.selectedLane(lane) {
                continue;
            }
            self.round(rect(462., top, 516., 53.), 13., 0xffffffcf, 0.);
            self.text(rect(480., top, 68., 53.), screen(lane), 14., 600, INK, 0);
            if self.model.tools.frames[lane as usize].is_some_and(|f| self.exportReady(f)) {
                self.button(
                    rect(600., top + 9., 112., 35.),
                    &format!("copyFrame/{lane}"),
                    "复制整帧",
                    false,
                );
                self.button(
                    rect(720., top + 9., 112., 35.),
                    &format!("cropFrame/{lane}"),
                    "框选复制",
                    false,
                );
                self.button(
                    rect(840., top + 9., 126., 35.),
                    &format!("saveFrame/{lane}"),
                    "另存为 PNG",
                    true,
                );
            } else {
                self.text(
                    rect(565., top, 394., 53.),
                    "此刻没有可导出的完整画面",
                    13.,
                    400,
                    MUTED,
                    0,
                );
            }
            top += 62.;
        }
        self.text(
            rect(465., top + 5., 514., 24.),
            "剪贴板内容可被其他应用读取，框选后松开鼠标即复制。",
            12.5,
            450,
            MUTED,
            0,
        );
        self.text(
            rect(465., top + 30., 514., 24.),
            "导出文件未经加密。请使用个人目录和新文件名。",
            12.5,
            450,
            MUTED,
            0,
        );
    }
    pub(super) fn exportReady(&self, f: Focus) -> bool {
        self.model
            .exportFrame(f.lane)
            .is_some_and(|s| s.start == f.start && s.at == f.at)
            && self.followDisplayReady(f)
            && self.presenter.displays[f.lane as usize].failure.is_empty()
    }
    fn exportAllowed(&self) -> bool {
        !self.locked
            && self.open
            && self.entered
            && !self.welcoming
            && !self.changingArchive
            && !self.isolated
            && self.testDir.is_empty()
            && !self.dialogOpen
    }
    pub(super) fn beginExport(&mut self, job: Job) {
        if !self.exportAllowed() {
            return;
        }
        if self.exportPending() {
            self.model.tell("上一份文件正在保存，请稍后重试");
        } else if let Job::Copy(f) = job {
            let message = match self.exportPixels(f) {
                Ok(bitmap) if bitmap.copy(self.host) => "画面已复制",
                Ok(_) => "剪贴板忙，请重试",
                Err(_) => "画面已变化或不可用，请重新选择",
            };
            self.model.tell(message);
        } else {
            self.dialogOpen = true;
            self.modal = Some(shell::Modal::Export(job));
        }
        repaint();
    }
    pub(super) fn saveExport(&mut self, job: Job, selection: WinResult<Option<PathBuf>>) {
        if !self.exportAllowed() {
            return;
        }
        repaint();
        let path = match selection {
            Ok(Some(p)) => p,
            Ok(None) => return,
            Err(_) => return self.model.tell("无法选择文件，请重试"),
        };
        let data = match job {
            Job::Png(f) => match self.exportPixels(f) {
                Ok(image) => files::Output::Frame(image),
                Err(_) => return self.model.tell("画面已变化或不可用，请重新选择"),
            },
            Job::Markdown(cid, mid) if self.model.ask.chatCid == cid && self.model.ask.chatOpen => {
                let Some(md) = self.model.chatTurn(mid).and_then(AskTurn::markdown) else {
                    return self.model.tell("回答已不可用，请重新选择");
                };
                files::Output::Document(md)
            }
            _ => return self.model.tell("内容已变化，请重新选择"),
        };
        let cancel = Arc::new(AtomicBool::new(false));
        self.exporting = Some(cancel.clone());
        let page = self.generation as u32;
        if std::thread::Builder::new()
            .name("save-export".into())
            .spawn(move || {
                let message = files::save(path, data, &cancel)
                    .err()
                    .unwrap_or("已保存文件");
                if !cancel.swap(true, Ordering::AcqRel) {
                    shell::post_json(json!({"message":message}), page);
                }
            })
            .is_err()
        {
            self.exporting = None;
            self.model.tell("无法启动保存，请重试");
        }
    }
    pub(super) fn exportPending(&self) -> bool {
        self.exporting
            .as_ref()
            .is_some_and(|token| !token.load(Ordering::Acquire))
    }
    pub(super) fn revokeExport(&mut self) {
        if let Some(cancel) = self.exporting.take() {
            cancel.store(true, Ordering::Release);
        }
    }
}
pub(super) use files::{cancelPicker, choosePath};

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn markdown_is_one_completed_nonprivate_turn_without_internal_context() {
        let mut t = AskTurn {
            answer: "**明天复核**\n![img](https://example.invalid/track)<img src='remote'>".into(),
            q: "我的问题".into(),
            stages: vec!["内部步骤".into()],
            memoryHints: vec!["私有记忆".into()],
            refs: vec![SearchResult {
                lane: 1,
                t: 1730000000000,
                text: "原文摘录".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        assert!(t.markdown().is_none());
        t.done = true;
        let text = t.markdown().unwrap();
        for present in ["我的问题", "**明天复核**", "副屏"] {
            assert!(text.contains(present));
        }
        for absent in ["内部步骤", "私有记忆", "原文摘录", "![", "<img"] {
            assert!(!text.contains(absent));
        }
        t.privateTurn = true;
        assert!(t.markdown().is_none());
    }

    #[test]
    fn frame_menu_never_falls_back_to_another_time_or_screen() {
        COMMANDS.with_borrow_mut(VecDeque::clear);
        let mut m = Model::default();
        m.timeline.timelineReady = true;
        m.timeline.runs[0] = vec![Segment {
            a: 1,
            b: 500,
            app: "demo".into(),
        }];
        m.timeline.times[0] = vec![20, 100, 250];
        m.player.pos = 120;
        m.player.lane = 0;
        m.act("frames", 0);
        assert_eq!(m.sheet, "frameExport");
        m.act("copyFrame/1", 0);
        m.player.pos = 280;
        m.act("saveFrame/0", 0);
        m.act("esc", 0);
        assert_eq!(m.sheet, "-");
        assert!(COMMANDS.with_borrow(VecDeque::is_empty));
        m.act("frames", 0);
        m.act("cropFrame/0", 0);
        assert!(m.ask.region.armed);
        assert_eq!(m.ask.region.export.unwrap().start, 250);
        assert!(!m.ask.chatOpen && !m.ask.chatImage);
    }
}
