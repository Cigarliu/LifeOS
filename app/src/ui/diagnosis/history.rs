//! Local history maintenance. Only the archive owner can mint an erase ticket.
use super::*;

const FIELDS: [&str; 3] = ["history/from", "history/until", "history/note"];
#[derive(Default, Clone)]
pub(in crate::ui) struct Maintenance {
    pub(in crate::ui) fields: [String; 3],
    pub(in crate::ui) status: String,
    request: i64,
    pending: String,
    running: bool,
    bookmark: Option<(i32, i64)>,
    loaded: bool,
    saved: String,
}
fn stamp(t: i64) -> String {
    format!("{} {}", dateLabel(t), clockLabel(t, true))
}
fn parse_stamp(text: &str) -> Option<i64> {
    let text = text.trim();
    if text.len() != 19 {
        return None;
    }
    let [y, m, d, h, min, s]: [i32; 6] = text
        .split(['-', ' ', ':'])
        .map(|s| s.parse().ok())
        .collect::<Option<Vec<_>>>()?
        .try_into()
        .ok()?;
    let t = asLocal(y, m, d, h, min, s);
    (t > 0 && stamp(t) == text).then_some(t)
}
impl Maintenance {
    fn interval(&self) -> Option<(i64, i64)> {
        let from = parse_stamp(&self.fields[0])?;
        let until = parse_stamp(&self.fields[1])?;
        (from < until).then_some((from, until))
    }
    fn issue(&mut self, op: &str, mut body: Value) {
        self.request += 1;
        self.pending = op.into();
        body["id"] = json!(self.request);
        body["cmd"] = json!("historyTools");
        body["op"] = json!(op);
        send(body.to_string());
    }
}

impl Model {
    pub(in crate::ui) fn historyField(&self) -> Option<usize> {
        let h = &self.cfg.maintenance;
        if self.sheet != "historyTools" || h.running {
            return None;
        }
        FIELDS
            .iter()
            .position(|&name| name == self.focus)
            .filter(|&i| i < 2 || (h.loaded && h.pending != "save" && h.pending != "preview"))
    }
    pub(in crate::ui) fn historyAction(&mut self, op: &str) {
        self.selecting = false;
        self.composition.clear();
        self.pendingHigh = 0;
        let h = &mut self.cfg.maintenance;
        let pos = self.player.pos;
        match op {
            "history/open" if self.sheet == "privacy" => {
                self.sheet = "historyTools".into();
                self.player.playing = false;
                let until = if pos > 0 { pos } else { now_ms() } / 1000 * 1000 + 1000;
                *h = Maintenance {
                    request: h.request,
                    fields: [stamp(until - 300000), stamp(until), String::new()],
                    ..Default::default()
                };
                h.bookmark = self
                    .timeline
                    .stars
                    .iter()
                    .copied()
                    .filter(|&(m, t)| m == self.player.lane && t.abs_diff(pos) < 850)
                    .min_by_key(|&(_, t)| t.abs_diff(pos));
                if let Some((m, t)) = h.bookmark {
                    h.issue("load", json!({"m":m,"t":t}));
                }
            }
            "esc" if h.pending == "save" => h.status = "正在保存备注，请稍候…".into(),
            "esc" if h.loaded && h.saved != h.fields[2] => {
                if h.running {
                    h.running = false;
                    h.issue("cancel", json!({}));
                    h.pending.clear();
                }
                self.ask(
                    "当前收藏备注尚未保存。放弃本次修改并返回本地历史？",
                    "discardNote",
                );
            }
            "history/discard" | "esc" => {
                if h.running || h.pending == "preview" {
                    h.issue("cancel", json!({}))
                }
                *h = Maintenance {
                    request: h.request,
                    ..Default::default()
                };
                self.sheet = "privacy".into();
            }
            "history/stop" if h.running => {
                h.running = false;
                h.issue("cancel", json!({}));
            }
            _ if h.running => (),
            _ if FIELDS.contains(&op) => {
                self.focus = op.into();
                if self.historyField().is_some() {
                    self.caret = utf16_len(self.editBuffer());
                }
            }
            "history/start" | "history/end" if pos > 0 => {
                if op == "history/start" {
                    h.fields[0] = stamp(pos)
                } else {
                    h.fields[1] = stamp(pos / 1000 * 1000 + 1000)
                }
                h.status.clear();
            }
            _ if !h.pending.is_empty() => (),
            "history/cancelPreview" => {
                h.issue("cancel", json!({}));
                h.pending.clear();
            }
            "history/save" if h.loaded => {
                h.status = "正在保存备注…".into();
                if let Some((m, t)) = h.bookmark {
                    h.issue("save", json!({"m":m,"t":t,"note":h.fields[2]}));
                }
            }
            "history/preview" if h.loaded && h.saved != h.fields[2] => {
                h.status = "收藏备注有未保存的修改，请先保存或恢复原文。".into();
            }
            "history/preview" | "history/ocr" => {
                let Some((from, until)) = h.interval() else {
                    h.status =
                        "请输入有效的起止时间，例如 2026-12-28 15:00:00。终点须晚于起点。".into();
                    return;
                };
                h.running = op == "history/ocr";
                h.status = if h.running {
                    "正在检查缺失索引…"
                } else {
                    "正在预览删除范围…"
                }
                .into();
                h.issue(
                    if h.running { "ocr" } else { "preview" },
                    json!({"from":from,"until":until}),
                );
            }
            _ => (),
        }
    }
    pub(in crate::ui) fn historyMessage(&mut self, j: &Value) {
        if self.sheet != "historyTools" {
            return;
        }
        let h = &mut self.cfg.maintenance;
        if j["type"] == "historyProgress" {
            if h.running && j["id"].as_i64() == Some(h.request) {
                h.running = j["running"].boolean();
                h.status = j["status"].str();
            }
            return;
        }
        if j["id"].as_i64() != Some(h.request) || h.pending.is_empty() {
            return;
        }
        let op = std::mem::take(&mut h.pending);
        h.status = j["status"].str();
        if op == "load" && j["note"].is_string() {
            h.fields[2] = j["note"].str();
            h.saved = h.fields[2].clone();
            h.loaded = true;
        } else if op == "save" && j["saved"] == true {
            h.fields[2] = h.fields[2].trim().to_owned();
            h.saved = h.fields[2].clone();
        } else if op == "ocr" {
            h.running = j["running"].boolean();
        } else if op == "preview" && j["ticket"].is_u64() {
            let Some((from, until)) = h.interval() else {
                return;
            };
            if j["from"] != from || j["until"] != until {
                return;
            }
            let [Some(a), Some(b)] = [j["end"][0].as_i64(), j["end"][1].as_i64()] else {
                return;
            };
            if a < until || b < until {
                return;
            }
            let end = |t| format!("{}.{:03}", stamp(t), t % 1000);
            let body=format!("{} 至 {}（不含终点）\n为保留可解码画面，实际删除至以下时间（不含）\n屏幕 1　{}\n屏幕 2　{}\n移除 {} 帧、{} 个收藏及关联备注、文字索引与提醒，截短 {} 帧。\n此前相同画面、对话、偏好与备份保留。无法撤销。",
                stamp(from),stamp(until),end(a),end(b),j["frames"],j["stars"],j["shortened"]);
            self.focus.clear();
            self.selecting = false;
            self.composition.clear();
            self.ask(
                body,
                json!({"cmd":"erase","from":from,"until":until,"all":false,"ticket":j["ticket"]})
                    .to_string(),
            );
        }
    }
}

impl Ui {
    pub(in crate::ui) fn historyPanel(&mut self) {
        let h = self.model.cfg.maintenance.clone();
        self.panelShell(
            rect(394., 148., 652., 604.),
            "管理时段与收藏备注",
            "本机时间 · 精确到秒",
        );
        let label =
            |ui: &Self, x, y, w, s: &str| ui.text(rect(x, y, w, 25.), s, 14., 600, 0x192338ff, 0);
        let muted =
            |ui: &Self, x, y, w, s: &str| ui.text(rect(x, y, w, 25.), s, 13., 450, 0x526783ff, 0);
        label(self, 421., 214., 280., "起点");
        label(self, 729., 214., 280., "终点（不含）");
        let field = |ui: &mut Self, i: usize, x, y, w, placeholder: &str| {
            let active = ui.model.historyField() == Some(i);
            let enabled =
                !h.running && (i < 2 || !matches!(h.pending.as_str(), "save" | "preview"));
            let r = ui.fieldFrame(rect(x, y, w, 42.), FIELDS[i], active, enabled);
            ui.lineContent(r, placeholder, &h.fields[i], active, None);
        };
        field(self, 0, 421., 247., 290., "YYYY-MM-DD HH:MM:SS");
        field(self, 1, 729., 247., 290., "YYYY-MM-DD HH:MM:SS");
        if h.running {
            for (r, text) in [
                (rect(421., 300., 150., 34.), "从播放所在秒开始"),
                (rect(729., 300., 164., 34.), "到播放所在秒结束"),
                (rect(876., 379., 143., 37.), "预览删除范围"),
                (rect(876., 582., 143., 38.), "保存备注"),
            ] {
                if !h.loaded && text == "保存备注" {
                    continue;
                }
                self.round(r, 10., 0xd9e2f077, 0.);
                self.text(r, text, 13., 450, 0x7786a3ff, 1);
            }
        }
        if self.model.player.pos > 0 && !h.running {
            self.button(
                rect(421., 300., 150., 34.),
                "history/start",
                "从播放所在秒开始",
                false,
            );
            self.button(
                rect(729., 300., 164., 34.),
                "history/end",
                "到播放所在秒结束",
                false,
            );
        }
        self.round(rect(421., 353., 598., 1.), 0., 0x354b741f, 0.);
        label(self, 421., 371., 370., "永久删除");
        muted(
            self,
            421.,
            398.,
            430.,
            "作用于双屏。若后续画面依赖所选帧，将在确认前列出实际范围。",
        );
        if !h.running {
            self.button(
                rect(876., 379., 143., 37.),
                "history/preview",
                "预览删除范围",
                false,
            );
        }
        label(self, 421., 447., 370., "补建文字索引");
        muted(
            self,
            421.,
            474.,
            437.,
            "仅本地识别缺失索引的画面。每次最多 500 帧，关闭面板即停止。",
        );
        if h.running {
            self.button(
                rect(876., 455., 143., 37.),
                "history/stop",
                "停止补建",
                false,
            );
        } else {
            self.button(
                rect(876., 455., 143., 37.),
                "history/ocr",
                "开始补建",
                false,
            );
        }
        self.round(rect(421., 522., 598., 1.), 0., 0x354b741f, 0.);
        label(self, 421., 543., 114., "收藏备注");
        if let Some((_, t)) = h.bookmark {
            muted(
                self,
                535.,
                543.,
                465.,
                &format!("{}  ·  最多 120 字，留空保存可移除", stamp(t)),
            );
        }
        if h.loaded {
            field(self, 2, 421., 580., 433., "添加便于搜索的备注");
            if !h.running {
                self.button(
                    rect(876., 582., 143., 38.),
                    "history/save",
                    "保存备注",
                    true,
                );
            }
        } else {
            muted(
                self,
                421.,
                585.,
                590.,
                if h.pending == "load" {
                    "正在读取当前收藏…"
                } else if h.bookmark.is_some() {
                    "当前收藏已失效或备注无法读取"
                } else {
                    "先收藏播放位置，或从收藏列表定位到某个时刻，再打开此面板。"
                },
            );
        }
        self.round(rect(421., 651., 598., 1.), 0., 0x354b741f, 0.);
        self.paragraph(
            rect(421., 673., 598., 58.),
            if h.status.is_empty() {
                "设置起止时间后，选择预览删除范围或补建文字索引。备注仅适用于当前收藏。"
            } else {
                &h.status
            },
            13.,
            false,
        );
    }
    #[cfg(feature = "acceptance")]
    pub(in crate::ui) fn exerciseHistoryTools(&mut self) {
        assert_eq!(self.testDir, "bridge");
        let original = self.model.clone();
        let commands = COMMANDS.with_borrow_mut(std::mem::take);
        let dirty = DIRTY.get();
        let isolated = std::mem::replace(&mut self.isolated, true);
        let pos = asLocal(2026, 12, 28, 15, 0, 0);
        self.model.probe.measuring = false;
        self.model.player.playing = false;
        self.model.player.gliding = false;
        self.model.sheet = "privacy".into();
        self.model.player.pos = pos;
        self.model.player.lane = 0;
        self.model.timeline.stars = vec![(0, pos)];
        self.model.prefs.history = "1184.0 MiB · 28410 帧".into();
        self.model.prefs.estimate="近 6.5 天视频日均 180.0 MiB · 30 天约 5.27 GiB\n约 4.8 天达到容量目标（未扣自动清理，仅估视频增量）".into();
        self.snap("history-storage", false);
        self.fixtureClick("history/open");
        let id = self.model.cfg.maintenance.request;
        self.model
            .update(&json!({"type":"historyTools","id":id,"note":"版本评审 · 核对发布时间"}));
        self.snap("history-tools", false);
        self.fixtureClick("history/preview");
        let h = &self.model.cfg.maintenance;
        let (from, until) = h.interval().unwrap();
        let response = json!({"type":"historyTools","id":h.request,"ticket":1,"from":from,"until":until,"end":[until+1780,until],"frames":182,"stars":1,"shortened":1});
        self.model.update(&response);
        assert_eq!(self.model.focus, "cancel");
        self.snap("history-cut", false);
        self.fixtureClick("cancel");
        self.native(1.);
        self.fixtureClick("history/ocr");
        let id = self.model.cfg.maintenance.request;
        self.model.update(&json!({"type":"historyTools","id":id,"running":true,"status":"已处理 64/182 帧，新增 61 条文字索引"}));
        self.snap("history-ocr", false);
        self.model = original;
        COMMANDS.with_borrow_mut(|q| *q = commands);
        self.isolated = isolated;
        DIRTY.set(dirty);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn edited_note_needs_save_or_explicit_discard() {
        let pos = asLocal(2026, 1, 1, 10, 0, 0);
        let mut m = Model::default();
        m.sheet = "privacy".into();
        m.player.pos = pos;
        m.timeline.stars = vec![(m.player.lane, pos)];
        m.act("history/open", 0);
        let id = m.cfg.maintenance.request;
        m.update(&json!({"type":"historyTools","id":id,"note":"原文"}));
        m.act("history/note", 0);
        *m.editBufferMut() = "新内容".into();
        m.act("history/save", 0);
        let id = m.cfg.maintenance.request;
        m.act("history/note", 0);
        assert!(m.historyField().is_none());
        m.act("esc", 0);
        assert_eq!(m.sheet, "historyTools");
        m.update(&json!({"type":"historyTools","id":id,"saved":true}));
        m.act("history/note", 0);
        *m.editBufferMut() = "未保存".into();
        m.act("esc", 0);
        assert_eq!(m.focus, "cancel");
        m.act("cancel", 0);
        assert_eq!(m.cfg.maintenance.fields[2], "未保存");
        m.act("esc", 0);
        m.act("confirm", 0);
        assert_eq!(m.sheet, "privacy");
        assert!(m.cfg.maintenance.fields[2].is_empty());
        COMMANDS.with_borrow_mut(VecDeque::clear);
    }
    #[test]
    fn dates_and_confirmation_resist_stale_requests() {
        let mut m = Model::default();
        m.sheet = "privacy".into();
        m.player.pos = asLocal(2024, 2, 29, 10, 25, 0);
        m.act("history/open", 0);
        assert!(m.modal());
        assert!(parse_stamp("2023-02-29 11:00:00").is_none());
        assert!(parse_stamp("2024-02-29 11:60:00").is_none());
        let (from, until) = m.cfg.maintenance.interval().unwrap();
        assert_eq!(until - from, 300000);
        m.act("history/preview", 0);
        let mut reply = json!({"type":"historyTools","id":m.cfg.maintenance.request,"ticket":34,"from":from,"until":until,"end":[until,until+1400],"frames":12,"stars":1,"shortened":0});
        m.cfg.maintenance.fields[1].clear();
        m.historyMessage(&reply);
        assert_eq!(m.sheet, "historyTools");
        m.cfg.maintenance.fields[1] = stamp(until);
        m.act("history/preview", 0);
        m.historyMessage(&reply);
        assert_eq!(m.sheet, "historyTools");
        reply["id"] = json!(m.cfg.maintenance.request);
        m.historyMessage(&reply);
        assert_eq!(m.sheet, "confirm");
        assert_eq!(m.focus, "cancel");
        assert!(m.confirmation.contains(&stamp(until + 1400)));
        COMMANDS.with_borrow_mut(VecDeque::clear);
        m.act("cancel", 0);
        assert_eq!(m.sheet, "historyTools");
        assert!(COMMANDS
            .with_borrow(|q| matches!(q.back(),Some(Effect::Send(s)) if serde_json::from_str::<Value>(s).unwrap()["op"]=="cancel")));
        COMMANDS.with_borrow_mut(VecDeque::clear);
    }
}
