//! Diagnostic values wrap independently from labels. Copying the report uses
//! the original, unabridged text rather than the visible rows.
use super::*;
mod history;
pub(super) use history::Maintenance;

const SECTIONS: [&str; 6] = [
    "需要关注",
    "后台记录",
    "采集与硬件",
    "编码与回放",
    "本地历史",
    "系统",
];
type Sections<'a> = [Vec<(&'a str, &'a str)>; 6];

fn sections(report: &str) -> Sections<'_> {
    let mut groups: Sections = Default::default();
    for line in report.lines().filter(|line| !line.is_empty()) {
        let (key, value) = line.split_once("    ").unwrap_or(("解码路径", line));
        if value.is_empty() {
            continue;
        }
        let has = |words: &[&str]| words.iter().any(|word| key.contains(word));
        let index = if key.ends_with("异常")
            || (key == "历史库可用空间" && value.starts_with("不足"))
            || (key == "后台关注" && value != "判断异常 0 次")
        {
            0
        } else if has(&["后台关注", "CPU", "工作集", "本地识别", "隐私保护"]) {
            1
        } else if has(&["资源复用", "屏幕", "采集", "授权", "图形", "采样", "显卡"])
        {
            2
        } else if has(&["历史", "数据", "视频净量", "时长"]) {
            4
        } else if has(&["版本", "系统", "身份"]) {
            5
        } else {
            3
        };
        let key = match key {
            "解码 / 视频处理 / 3D / 拷贝 (%)" => "解码 / 处理 / 3D / 拷贝",
            "独立 / 共享显存 (MiB)" => "显存分配 (MiB)",
            _ => key,
        };
        groups[index].push((key, value));
    }
    groups
}

impl Ui {
    pub fn panelAction(
        &mut self,
        x: f32,
        y: f32,
        width: f32,
        id: &str,
        title: &str,
        hint: &str,
        c: u32,
    ) {
        let r = rect(x, y, width, 39.);
        if id == "lab" {
            self.round(r, 11., 0xe8f1ffff, 0.);
        }
        self.hit(r, id, true);
        self.text(rect(x + 12., y, width - 130., 39.), title, 13., 500, c, 0);
        self.text(
            rect(r.right - 126., y, 98., 39.),
            hint,
            12.,
            450,
            0x566d91ff,
            2,
        );
        let q = r.right - 16.;
        self.line(q - 2., y + 16., q + 1., y + 19., 0x647996cc, 1.4);
        self.line(q + 1., y + 19., q - 2., y + 22., 0x647996cc, 1.4);
    }
    pub fn panelShell(&mut self, r: Rect, title: &str, hint: &str) {
        self.shadow(r, 20.);
        self.round(r, 20., 0xf6f9fffb, 0.);
        self.round(r, 20., 0xffffffeb, 1.);
        self.text(
            rect(r.left + 22., r.top + 10., 200., 38.),
            title,
            16.,
            620,
            0x192338ff,
            0,
        );
        self.text(
            rect(r.right - 208., r.top + 10., 154., 38.),
            hint,
            12.,
            450,
            0x526783ff,
            2,
        );
        self.closeButton(rect(r.right - 44., r.top + 14., 30., 30.), "esc");
    }

    fn diagnosticRows(&self, groups: &Sections<'_>, area: Rect, paint: bool, dy: f32) -> f32 {
        let (x, w) = (area.left, area.right - area.left);
        let mut row = area.top - dy;
        for (i, group) in groups.iter().enumerate() {
            if group.is_empty() {
                continue;
            }
            if paint {
                self.text(
                    rect(x + 10., row + 3., 200., 31.),
                    SECTIONS[i],
                    12.,
                    600,
                    if i == 0 { 0xb3422aff } else { 0x536989ff },
                    0,
                );
            }
            row += 35.;
            for &(key, value) in group {
                let label = (self.measure(key, 12., 400) + 4.).clamp(120., 167.);
                let right = w - label - 35.;
                let p = self.layout(value, 12.5, 450, right, 4096., true);
                let caption = self.layout(key, 12., 400, label, 500., true);
                unsafe {
                    p.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, 20., 15.)
                        .unwrap();
                    p.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING).unwrap();
                    caption
                        .SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, 20., 15.)
                        .unwrap();
                }
                let height = (self
                    .textMetrics(&caption)
                    .height
                    .max(self.textMetrics(&p).height)
                    .ceil()
                    + 18.)
                    .max(38.);
                if paint && row < area.bottom && row + height > area.top {
                    self.round(rect(x + 10., row, w - 20., 0.85), 0., 0x364f821b, 0.);
                    unsafe {
                        self.dc().DrawTextLayout(
                            pt(x + 10., row + 9.),
                            &caption,
                            self.brush(0x536988ff),
                            D2D1_DRAW_TEXT_OPTIONS_NONE,
                        );
                        self.dc().DrawTextLayout(
                            pt(x + w - 10. - right, row + 9.),
                            &p,
                            self.brush(if i == 0 { 0xb3422aff } else { 0x243c5aff }),
                            D2D1_DRAW_TEXT_OPTIONS_NONE,
                        );
                    }
                }
                row += height;
            }
            row += 6.;
        }
        row - area.top + dy
    }

    pub fn diagnosticPanel(&mut self) {
        let (x, y, w, h) = (893., 70., 478., 740.);
        let (px, pw) = (x + 14., w - 28.);
        self.panelShell(rect(x, y, w, h), "硬件诊断", "LifeOS  1.3.0");
        let mut at = y + 56.;
        self.panelAction(px, at, pw, "lab", "双屏采集对比", "A / B / C", 0x155ecbff);
        at += 40.;
        if self.model.prefs.report {
            self.panelAction(px, at, pw, "labOpen", "打开上次对比报告", "", 0x253853ff);
            at += 40.;
        }
        let (id, title, hint) = match self.model.prefs.backend {
            3 => ("prefs", "更改采集方式", "DDA"),
            0 => ("pause", "在欢迎页确认记录方式", "尚未确认"),
            _ => (
                "access",
                if self.model.prefs.border == "allowed" {
                    "恢复系统黄边"
                } else {
                    "申请无黄边采集"
                },
                if self.model.prefs.border == "pending" {
                    "等待授权"
                } else {
                    "WGC"
                },
            ),
        };
        self.panelAction(px, at, pw, id, title, hint, 0x253853ff);
        at += 44.;
        let footer = y + h - 94.;
        let mut stop = footer;
        if !self.model.probe.probeNote.is_empty() {
            stop -= 40.;
            self.paragraph(
                rect(px + 10., stop + 2., pw - 14., 38.),
                &self.model.probe.probeNote.clone(),
                12.,
                false,
            );
        }
        let groups = sections(&self.model.prefs.diagnostics);
        let available = stop - at;
        let area = rect(px, at, pw, available);
        let total = self.diagnosticRows(&groups, area, false, 0.);
        let max_y = (total - available).max(0.);
        self.model.scrollMax = (max_y / 20.).ceil() as i32;
        self.model.scroll = self.model.scroll.clamp(0, self.model.scrollMax);
        let offset = max_y.min(20. * self.model.scroll as f32);
        self.clip(area);
        self.diagnosticRows(&groups, area, true, offset);
        self.unclip();
        if max_y > 0. {
            self.round(
                rect(
                    x + w - 8.,
                    at + available * offset / total,
                    3.,
                    available * available / total,
                ),
                1.5,
                0x364f8242,
                0.,
            );
        }
        self.round(rect(px + 10., footer, pw - 20., 1.), 0., 0x354b741f, 0.);
        self.panelAction(
            px,
            footer + 4.,
            pw,
            "measure",
            if self.model.probe.measuring {
                "停止自测"
            } else {
                "随机定位自测"
            },
            "20 次",
            0x253853ff,
        );
        self.panelAction(
            px,
            footer + 43.,
            pw,
            "diagCopy",
            "复制诊断信息",
            "Ctrl + C",
            0x155ecbff,
        );
    }

    pub fn privacyPanel(&mut self) {
        let pos = self.model.player.pos;
        let cursor = pos > 0 && pos >= self.model.timeline.first && pos <= self.model.timeline.last;
        let extent = if cursor { 39. } else { 0. };
        self.panelShell(
            rect(993., 70., 378., 544. + extent),
            if self.model.prefs.restored {
                "本地历史 · 恢复核对"
            } else {
                "本地历史"
            },
            "Windows DPAPI",
        );
        self.text(
            rect(1017., 124., 328., 22.),
            &self.model.prefs.history,
            13.,
            550,
            0x192338ff,
            0,
        );
        for (i, line) in self.model.prefs.estimate.lines().take(2).enumerate() {
            self.text(
                rect(1017., 148. + 19. * i as f32, 330., 20.),
                line,
                12.,
                450,
                0x526783ff,
                0,
            );
        }
        self.paragraph(
            rect(1017., 199., 330., 46.),
            &format!(
                "保留 {} 天，目标 {} GiB。先到上限时自动清理，收藏所在的视频段会保留。",
                self.model.prefs.days, self.model.prefs.gib
            ),
            12.5,
            false,
        );
        self.panelAction(
            1005.,
            250.,
            354.,
            "history/open",
            "管理时段与收藏备注",
            "删除 · 补索引",
            0x155ecbff,
        );
        self.panelAction(
            1005.,
            294.,
            354.,
            "backup",
            "备份并校验历史",
            "保留原库",
            0x155ecbff,
        );
        self.round(rect(1017., 338., 330., 1.), 0., 0x354b741f, 0.);
        self.panelAction(
            1005.,
            346.,
            354.,
            "eraseRecent",
            "删除最近 15 分钟",
            "",
            0x253853ff,
        );
        if cursor {
            self.panelAction(
                1005.,
                385.,
                354.,
                "eraseCursor",
                "从播放位置删除至今",
                &clockLabel(pos, true),
                0x253853ff,
            );
        }
        self.panelAction(
            1005.,
            385. + extent,
            354.,
            "eraseAll",
            "清空历史及对话",
            "",
            0xbb432fff,
        );
        self.round(rect(1017., 430. + extent, 330., 1.), 0., 0x354b741f, 0.);
        self.paragraph(
            rect(1017., 439. + extent, 330., 48.),
            "手动删除会移除范围内的收藏。局部清理后，已有对话和个人偏好中的文字仍会保留。",
            12.5,
            false,
        );
        let top = 493. + extent;
        let on = self.model.prefs.continuity;
        self.round(rect(1017., top, 330., 1.), 0., 0x354b741f, 0.);
        self.panelAction(
            1005.,
            top + 6.,
            354.,
            "continuity",
            "操作线索 · 仅本次运行",
            if on { "关闭并清除" } else { "开启…" },
            if on { 0x253853ff } else { 0x155ecbff },
        );
        self.paragraph(
            rect(1017., top + 51., 330., 56.),
            if on {
                "最多缓存 30 分钟，暂停或锁屏清空。选中单屏，在 Ask 输入「/经过+ 中途切换了什么？」"
            } else {
                "可补充前台切换和画面变化。关闭时也可选中单屏，在 Ask 输入「/经过 前后有什么变化？」"
            },
            12.5,
            false,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn status_alerts_are_first_only_when_needed() {
        let alert = sections("历史库可用空间    不足 1 GiB · 520 MiB\n后台关注    判断异常 1 次");
        assert_eq!(alert[0].len(), 2);
        let ok = sections("历史库可用空间    2048 MiB\n后台关注    判断异常 0 次");
        assert!(ok[0].is_empty() && ok[4].len() == 1 && ok[1].len() == 1);
    }

    #[test]
    fn diagnostic_categories_preserve_complete_values() {
        let report="异常    错误 1\nCPU    12%\n显卡    adapter    more\nFull decoder path\n历史    24 小时\n系统    26\n无值    ";
        let groups = sections(report);
        assert!(groups.iter().all(|group| group.len() == 1));
        assert_eq!(groups[2][0], ("显卡", "adapter    more"));
        assert_eq!(groups[3][0], ("解码路径", "Full decoder path"));
    }
}
