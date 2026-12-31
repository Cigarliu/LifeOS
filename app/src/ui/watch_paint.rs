use super::*;

const LEFT: f32 = 408.;
const WIDTH: f32 = 624.;
const RULE: u32 = 0x405e8b20;
const WARNING: u32 = 0xa34a27ff;

fn process(row: &Value) -> &str {
    row["app"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or("所有应用")
}

impl Ui {
    pub(super) fn watchPanel(&mut self) {
        use WatchPage::*;
        let page = self.model.watch.page;
        self.round(self.viewport(), 0., 0x26365627, 0.);
        self.askBackdrop(rect(376., 82., 688., 736.));
        self.sparkle(420., 124., 23.);
        let title = match page {
            Service => "决策模型",
            Review(_) => "核对关注规则",
            Delete(_) => "删除关注规则",
            _ => "后台关注",
        };
        self.text(rect(445., 101., 220., 44.), title, 20., 620, INK, 0);
        if page == Service {
            self.button(
                rect(744., 106., 106., 36.),
                "watch/probe",
                "文字测试",
                false,
            );
            self.button(
                rect(861., 106., 106., 36.),
                "watch/probeImage",
                "图片测试",
                false,
            );
        } else {
            self.text(
                rect(692., 105., 288., 36.),
                if self.notices.status.quiet {
                    "已开启免打扰"
                } else if self.notices.status.alerts {
                    "命中时提醒，隐藏详细内容"
                } else {
                    "命中提醒已关闭，可从托盘开启"
                },
                13.,
                450,
                MUTED,
                2,
            );
        }
        self.closeButton(rect(999., 107., 33., 33.), "esc");
        self.round(rect(LEFT, 163., WIDTH, 1.), 0., RULE, 0.);
        self.round(rect(LEFT, 730., WIDTH, 1.), 0., RULE, 0.);
        let w = &self.model.watch;
        if w.pending || w.locating.is_some() || !w.data.is_object() {
            let label = if w.locating.is_some() {
                "正在定位原画面…"
            } else if w.pending {
                "正在更新…"
            } else {
                &w.message
            };
            self.text(rect(LEFT, 391., WIDTH, 40.), label, 15., 500, MUTED, 1);
            if !w.pending && w.locating.is_none() {
                self.button(
                    rect(663., 449., 114., 40.),
                    "watch/refresh",
                    "重新读取",
                    true,
                );
            }
            return;
        }
        match page {
            Rules | Hits => self.watchList(),
            Service => self.watchConfig(),
            Review(id) => self.watchReview(id, false),
            Delete(id) => self.watchReview(id, true),
        }
    }

    fn watchList(&mut self) {
        let hits = self.model.watch.page == WatchPage::Hits;
        for (x, label, id, active) in [
            (LEFT, "关注规则", "watch/rules", !hits),
            (513., "命中记录", "watch/hits", hits),
        ] {
            let r = rect(x, 182., 99., 36.);
            if active {
                self.round(r, 11., 0xdfebffff, 0.);
            }
            self.hit(r, id, true);
            self.text(r, label, 14., 570, if active { INDIGO } else { MUTED }, 1);
        }
        if hits && self.model.watch.rows().iter().any(|r| r["unread"] == true) {
            self.button(
                rect(700., 182., 113., 36.),
                "watch/readAll",
                "全部已读",
                false,
            );
        }
        self.button(rect(821., 182., 67., 36.), "watch/refresh", "刷新", false);
        self.button(
            rect(896., 182., 136., 36.),
            "watch/service",
            "d1 / Jev 设置  ›",
            false,
        );
        let w = &self.model.watch;
        let hint = if hits {
            "点击查看原画面。「询问 Ask」只准备草稿。命中记录最多保留 7 天。"
        } else if !w.ready() && w.data["allowAsk"] == true {
            if w.data["allowAskImages"] == true {
                "Ask 已启用图文判断。后台规则尚未授权。"
            } else {
                "Ask 已启用文字判断。后台规则尚未授权。"
            }
        } else if !w.ready() && w.data["allowMemory"] == true {
            "已允许辅助筛选记忆。后台规则尚未授权。"
        } else if !w.ready() {
            "后台判断已关闭。请先在「d1 / Jev 设置」中授权，再逐条启用规则。"
        } else if !self.model.prefs.ocr {
            "屏幕文字索引已关闭。请在设置中开启，后台关注才会检查新记录。"
        } else {
            "Ask LifeOS 提议的规则默认关闭。启用后最多运行 30 天，到期需重新确认。"
        };
        self.text(rect(LEFT, 226., WIDTH, 29.), hint, 13., 450, MUTED, 0);
        if w.rows().is_empty() {
            self.round(rect(690., 383., 60., 60.), 22., 0xe9efffff, 0.);
            self.askIcon(720., 413., if hits { "history" } else { "scan" }, INDIGO);
            self.text(
                rect(LEFT, 458., WIDTH, 34.),
                if hits {
                    "暂无命中记录"
                } else {
                    "还没有关注规则"
                },
                17.,
                570,
                INK,
                1,
            );
            self.text(
                rect(LEFT, 496., WIDTH, 28.),
                if hits {
                    "只有启用的规则才会检查新记录。"
                } else {
                    "在 Ask LifeOS 里说出想持续关注的情况，再到这里确认规则。"
                },
                13.5,
                400,
                MUTED,
                1,
            );
        }
        let offset = w.index * WatchState::ROWS;
        for i in 0..WatchState::ROWS {
            let Some(row) = self.model.watch.rows().get(offset + i).cloned() else {
                break;
            };
            let Some(id) = row["id"].as_u64() else {
                continue;
            };
            let y = 264. + i as f32 * 112.;
            self.round(rect(LEFT, y, WIDTH, 104.), 14., 0xffffffbc, 0.);
            self.round(rect(LEFT, y, WIDTH, 104.), 14., 0x5574b317, 1.);
            if hits {
                self.watchHit(y, id, &row)
            } else {
                self.watchRule(y, id, &row)
            }
        }
        let w = &self.model.watch;
        let (page, pages) = (w.index + 1, w.pages());
        let summary = if w.message.is_empty() {
            let status = w.data["status"].str();
            let checks = w.data["checks"].as_u64().unwrap_or(0);
            let unknown = w.data["unknown"].as_u64().unwrap_or(0);
            format!("{status}    已判断 {checks} 次  ·  证据不足 {unknown} 次")
        } else {
            w.message.clone()
        };
        self.text(
            rect(LEFT, 754., 390., 36.),
            &self.fitLabel(&summary, 388., 13., 450),
            13.,
            450,
            if w.failed && !w.message.is_empty() {
                WARNING
            } else {
                MUTED
            },
            0,
        );
        if pages > 1 {
            if page > 1 {
                self.button(rect(805., 753., 72., 36.), "watch/prev", "上一页", false);
            }
            self.text(
                rect(879., 753., 79., 36.),
                &format!("{page} / {pages}"),
                13.,
                500,
                MUTED,
                1,
            );
            if page < pages {
                self.button(rect(960., 753., 72., 36.), "watch/next", "下一页", false);
            }
        } else {
            self.text(
                rect(846., 754., 186., 36.),
                &format!("共 {} 条", w.rows().len()),
                13.,
                450,
                MUTED,
                2,
            );
        }
    }

    fn watchRule(&mut self, y: f32, id: u64, row: &Value) {
        let state = row["state"].as_str().unwrap_or_default();
        let (label, color) = match state {
            "enabled" => ("已启用", 0x117665ff),
            "paused" => ("已暂停", MUTED),
            "expired" => ("已到期", WARNING),
            _ => ("待确认", INDIGO),
        };
        self.round(
            rect(426., y + 14., 56., 24.),
            8.,
            (color & 0xffffff00) | 0x13,
            0.,
        );
        self.text(rect(426., y + 14., 56., 24.), label, 12., 550, color, 1);
        self.text(
            rect(493., y + 11., 338., 30.),
            &self.fitLabel(&row["title"].str(), 337., 15., 600),
            15.,
            600,
            INK,
            0,
        );
        self.text(
            rect(426., y + 43., 588., 24.),
            &self.fitLabel(&row["question"].str(), 586., 13.5, 400),
            13.5,
            400,
            INK,
            0,
        );
        let app = self.fitLabel(process(row), 233., 12.5, 450);
        let cooldown = row["cooldown_minutes"].num(0);
        let scope = if state != "enabled" {
            ""
        } else if row["images"].boolean() && row["direct"].boolean() {
            "  ·  每次附图"
        } else if row["images"].boolean() {
            "  ·  按需附图"
        } else {
            "  ·  仅文字"
        };
        let expiry = match row["expires"].as_i64() {
            Some(at) if state == "enabled" => format!("  ·  {}到期", dayLabel(at)),
            _ => String::new(),
        };
        self.text(
            rect(426., y + 70., 586., 23.),
            &format!("{app}  ·  冷却 {cooldown} 分钟{scope}{expiry}"),
            12.5,
            450,
            MUTED,
            0,
        );
        if state == "enabled" {
            self.button(
                rect(834., y + 10., 56., 32.),
                &format!("watch/review/{id}"),
                "详情",
                false,
            );
        }
        let (action, button, x) = if state == "enabled" {
            ("pause", "暂停", 895.)
        } else {
            ("review", "查看规则", 849.)
        };
        self.button(
            rect(x, y + 10., 949. - x, 32.),
            &format!("watch/{action}/{id}"),
            button,
            false,
        );
        let remove = rect(951., y + 10., 64., 32.);
        self.hit(remove, &format!("watch/drop/{id}"), true);
        self.text(remove, "删除", 13., 500, WARNING, 1);
    }

    fn watchHit(&mut self, y: f32, id: u64, row: &Value) {
        self.hit(
            rect(LEFT, y, WIDTH, 104.),
            &format!("watch/seek/{id}"),
            true,
        );
        if row["unread"] == true {
            self.round(rect(414., y + 22., 6., 6.), 3., INDIGO, 0.);
        }
        let at = row["at"].num(0);
        let lane = row["lane"].num(0) + 1;
        let app = self.fitLabel(process(row), 163., 12.5, 450);
        let meta = format!(
            "{} {}  ·  屏幕 {lane}  ·  {app}",
            dayLabel(at),
            clockLabel(at, true)
        );
        self.text(
            rect(426., y + 10., 399., 30.),
            &self.fitLabel(&row["title"].str(), 398., 15., 600),
            15.,
            600,
            INK,
            0,
        );
        self.text(
            rect(426., y + 42., 588., 22.),
            &self.fitLabel(&row["reason"].str(), 586., 13.5, 400),
            13.5,
            400,
            INK,
            0,
        );
        self.text(
            rect(426., y + 68., 401., 24.),
            &self.fitLabel(&meta, 399., 12.5, 450),
            12.5,
            450,
            MUTED,
            0,
        );
        self.button(
            rect(838., y + 64., 81., 32.),
            &format!("watch/question/{id}"),
            "询问 Ask",
            false,
        );
        self.text(
            rect(916., y + 65., 99., 30.),
            "查看原画面  ›",
            13.,
            500,
            INDIGO,
            2,
        );
        for (x, op, label) in [(855., "correct", "正确"), (939., "incorrect", "误报")] {
            let selected = row["feedback"] == op;
            self.button(
                rect(x, y + 10., 76., 32.),
                &format!("watch/{op}/{id}"),
                if selected {
                    if op == "correct" {
                        "已标正确"
                    } else {
                        "已标误报"
                    }
                } else {
                    label
                },
                selected,
            );
        }
    }

    fn watchToggle(&mut self, y: f32, id: &str, label: &str, enabled: bool, on: bool) {
        let r = rect(LEFT, y, WIDTH, 36.);
        if enabled {
            self.hit(r, id, true);
        }
        self.text(
            rect(LEFT, y, 563., 36.),
            label,
            14.5,
            550,
            if enabled { INK } else { MUTED },
            0,
        );
        self.round(
            rect(990., y + 6., 42., 24.),
            12.,
            if on {
                0x2176f7ff
            } else if enabled {
                0xa6b6ceff
            } else {
                0xd2d9e7ff
            },
            0.,
        );
        self.round(
            rect(if on { 1011. } else { 993. }, y + 9., 18., 18.),
            9.,
            0xffffffff,
            0.,
        );
    }

    fn watchConfig(&mut self) {
        let official = self.model.cfg.provider.input[0].trim() == crate::watch::DEFAULT_ENDPOINT;
        self.round(rect(LEFT, 175., 284., 36.), 11., 0xe5ebf8ff, 0.);
        for (x, width, label, id, active) in [
            (LEFT + 3., 153., "自部署 / 兼容", "watch/self", !official),
            (LEFT + 156., 125., "Jev 官方", "watch/official", official),
        ] {
            let r = rect(x, 178., width, 30.);
            if active {
                self.round(r, 9., 0xffffffff, 0.);
            } else if self.surface.hover == id {
                self.round(r, 9., 0xffffff70, 0.);
            }
            self.hit(r, id, true);
            self.text(
                r,
                label,
                13.5,
                if active { 600 } else { 450 },
                if active { INDIGO } else { MUTED },
                1,
            );
        }
        self.text(
            rect(702., 176., 330., 34.),
            if official {
                "使用 Jev 官方接口，后台请求可能计费。"
            } else {
                "支持 d1-2b 等兼容服务，请核对发送地址。"
            },
            13.,
            450,
            MUTED,
            2,
        );
        for (i, label, hint) in [
            (
                0,
                "接口地址",
                "完整的 HTTPS 判断接口地址，本机回环也可用 HTTP",
            ),
            (
                1,
                "API 密钥",
                if self.model.cfg.provider.hasKey {
                    "••••••••••••   已保存，输入以替换"
                } else if official {
                    "请输入 Jev 官方 API 密钥，与 Ask 分开保存"
                } else {
                    "与 Ask 分开保存，本机回环服务可留空"
                },
            ),
            (2, "模型名称", "输入判断模型 ID"),
        ] {
            let y = 219. + i as f32 * 83.;
            self.text(rect(LEFT, y, 380., 24.), label, 13.5, 540, INK, 0);
            self.configField(rect(LEFT, y + 28., WIDTH, 41.), i, hint);
        }
        let c = &self.model.cfg.provider;
        if c.hasKey || !c.input[1].is_empty() {
            let remove = rect(941., 300., 91., 26.);
            self.hit(remove, "watch/remove", true);
            self.text(remove, "移除密钥", 12.5, 500, INDIGO, 2);
        }
        let w = &self.model.watch;
        let (chat, text, images, direct, ask, with_images, memory) = (
            w.chat_tab,
            w.allowText,
            w.allowImages,
            w.allowDirect,
            w.allowAsk,
            w.allowAskImages,
            w.allowMemory,
        );
        for (x, label, id, active) in [
            (LEFT, "对话与记忆", "watch/chatAccess", chat),
            (LEFT + 117., "后台规则", "watch/ruleAccess", !chat),
        ] {
            let r = rect(x, 466., 100., 35.);
            self.text(
                r,
                label,
                14.,
                if active { 600 } else { 440 },
                if active { INDIGO } else { MUTED },
                1,
            );
            self.hit(r, id, true);
            if active {
                self.round(rect(x + 11., 501., 78., 2.), 1., INDIGO, 0.);
            }
        }
        self.round(rect(LEFT, 503., WIDTH, 1.), 0., RULE, 0.);
        let rows = if chat {
            [
                (
                    "watch/ask",
                    "允许 Ask 调用判断工具",
                    "发送问题、来源应用名及相关文字摘录，可同时核对多项证据。",
                    true,
                    ask,
                ),
                (
                    "watch/askImage",
                    "允许 Ask 附图判断",
                    "可独立发送本轮范围内的历史画面，不转发手动附件。仅文字时禁用。",
                    ask,
                    with_images,
                ),
                (
                    "watch/memory",
                    "辅助筛选记忆",
                    "开启模型记忆后，仅发送符合规则的语言、篇幅或格式偏好，不发送截图。",
                    true,
                    memory,
                ),
            ]
        } else {
            [
                (
                    "watch/text",
                    "允许后台发送文字",
                    "已启用的规则可发送问题、前台应用信息和屏幕文字摘录。",
                    true,
                    text,
                ),
                (
                    "watch/images",
                    "允许规则按需附图",
                    "文字不足时可发送整屏缩略图，可能含敏感内容。",
                    text,
                    images,
                ),
                (
                    "watch/direct",
                    "允许规则每次附图",
                    "单条规则选择「每次附图」后生效，可能增加费用。",
                    images,
                    direct,
                ),
            ]
        };
        for (i, (id, title, hint, enabled, on)) in rows.into_iter().enumerate() {
            let y = 509. + i as f32 * 56.;
            self.watchToggle(y, id, title, enabled, on);
            self.text(rect(LEFT, y + 30., WIDTH, 24.), hint, 13., 430, MUTED, 0);
        }
        let w = &self.model.watch;
        let (label, color) = if w.probe_result.is_empty() {
            (
                "测试只发送示例文字或合成图。更换服务后请重新授权。".to_string(),
                MUTED,
            )
        } else {
            (
                w.probe_result.clone(),
                if w.probe_failed { WARNING } else { INDIGO },
            )
        };
        self.round(rect(LEFT, 689., WIDTH, 38.), 10., 0xe7edf998, 0.);
        self.text(
            rect(421., 689., 596., 38.),
            &self.fitLabel(&label, 596., 13., 460),
            13.,
            460,
            color,
            0,
        );
        let c = &self.model.cfg.provider;
        if !c.status.is_empty() {
            let note = self.layout(&c.status, 13., 450, 390., 56., true);
            let height = self.textMetrics(&note).height.min(56.);
            self.drawAskLayout(
                LEFT,
                772. - height / 2.,
                &note,
                if c.error { WARNING } else { MUTED },
            );
        }
        self.button(rect(819., 751., 94., 41.), "esc", "取消", false);
        self.button(rect(923., 751., 109., 41.), "cfg/save", "保存", true);
    }

    fn watchReview(&mut self, id: u64, deleting: bool) {
        let w = &self.model.watch;
        let Some(row) = w.entry(id) else { return };
        let ready = w.ready();
        let enabled = row["state"] == "enabled" && !deleting;
        let images = ready && w.data["allowImages"] == true;
        let direct = images && w.data["allowDirect"] == true;
        let (chosen, always) = if enabled {
            (row["images"].boolean(), row["direct"].boolean())
        } else {
            (w.images, w.direct)
        };
        let suggestion = match row["evidence"].as_str() {
            Some("visual") if !always => "Ask 建议每次附图（未采用）",
            Some("auto") if !chosen || always => "Ask 建议按需附图（未采用）",
            Some("text") if chosen => "Ask 建议仅文字（未采用）",
            Some("text" | "auto" | "visual") => "与 Ask 建议一致",
            _ => "",
        };
        let panel = rect(LEFT, 183., WIDTH, if deleting { 339. } else { 279. });
        self.round(panel, 14., 0xffffffc0, 0.);
        let area = rect(425., 197., 583., if deleting { 311. } else { 251. });
        // Never ellipsize a question or destination in a consent surface.
        // Measure the actual DirectWrite lines, including fallback fonts.
        let mut content = vec![
            ("规则", row["title"].str()),
            ("判断问题", row["question"].str()),
            ("前台应用", process(row).to_owned()),
            (
                "冷却时间",
                format!("{} 分钟", row["cooldown_minutes"].num(0)),
            ),
        ];
        if !deleting {
            content.push(("判断模型", w.data["model"].str()));
            content.push(("发送至", w.data["base"].str()));
        }
        let mut height = 0.;
        let mut lines = Vec::new();
        for (label, value) in content {
            let layout = self.privateLayout(value.encode_utf16().collect(), 14., 487., 60000.);
            unsafe {
                let _ = layout.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
                let _ = layout.SetWordWrapping(DWRITE_WORD_WRAPPING_CHARACTER);
                let _ = layout.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, 22., 17.);
            }
            let h = self.textMetrics(&layout).height.max(22.);
            lines.push((label, height, layout));
            height += h + 10.;
        }
        let w = &mut self.model.watch;
        w.limit = (height - (area.bottom - area.top)).ceil().max(0.) as i32;
        w.scroll = w.scroll.min(w.limit);
        let (scroll, limit) = (w.scroll, w.limit);
        self.clip(area);
        for (label, y, layout) in lines {
            let top = area.top + y - scroll as f32;
            self.text(rect(425., top, 82., 22.), label, 13., 480, MUTED, 0);
            self.drawAskLayout(520., top, &layout, INK);
        }
        self.unclip();
        if limit > 0 {
            let size = ((area.bottom - area.top).powi(2) / height).max(14.);
            let y = area.top + (area.bottom - area.top - size) * scroll as f32 / limit as f32;
            self.round(rect(1022., y, 3., size), 1.5, 0x5470a566, 0.);
        }
        if deleting {
            self.text(
                rect(LEFT, 554., WIDTH, 38.),
                "确定要删除这条规则吗？",
                16.,
                590,
                INK,
                0,
            );
            self.text(
                rect(LEFT, 599., WIDTH, 28.),
                "删除后将停止关注并清除这条规则的命中记录，无法撤销。",
                13.5,
                450,
                MUTED,
                0,
            );
        } else {
            self.text(
                rect(LEFT, 474., WIDTH, 26.),
                "最多同时启用 10 条。仅检查启用后的新记录，30 天后需重新确认。",
                13.5,
                500,
                INK,
                0,
            );
            self.text(
                rect(LEFT, 503., WIDTH, 26.),
                "需开启屏幕文字索引。逐屏检查所有活动屏幕，每次每屏最多 2 帧。",
                13.5,
                450,
                MUTED,
                0,
            );
            self.text(
                rect(LEFT, 532., WIDTH, 26.),
                "应用匹配时自动发送以上问题、前台进程名及每帧最多 768 字的 OCR 摘录。",
                13.5,
                450,
                MUTED,
                0,
            );
            self.text(
                rect(LEFT, 561., WIDTH, 26.),
                "后台请求可能计费，命中记录最多保留 7 天。",
                13.5,
                450,
                MUTED,
                0,
            );
            self.round(rect(LEFT, 597., WIDTH, 1.), 0., RULE, 0.);
            self.text(
                rect(LEFT, 605., 220., 29.),
                "这条规则的发送方式",
                14.,
                550,
                INK,
                0,
            );
            if !enabled {
                self.text(rect(633., 605., 399., 29.), suggestion, 13., 450, MUTED, 2);
            }
            self.round(rect(LEFT, 641., 324., 38.), 11., 0xe5ebf8ff, 0.);
            for (i, (id, label, allowed, selected)) in [
                ("watch/text", "仅文字", ready, !chosen),
                ("watch/images", "按需附图", images, chosen && !always),
                ("watch/direct", "每次附图", direct, chosen && always),
            ]
            .into_iter()
            .enumerate()
            {
                let r = rect(LEFT + 3. + i as f32 * 106., 644., 106., 32.);
                if allowed && !enabled {
                    self.hit(r, id, true);
                }
                let color = if selected {
                    self.round(r, 9., 0x236ef6ff, 0.);
                    0xffffffff
                } else if allowed && !enabled {
                    if self.surface.hover == id {
                        self.round(r, 9., 0xffffffb0, 0.);
                    }
                    INK
                } else {
                    0x8291adff
                };
                self.text(r, label, 13.5, 550, color, 1);
            }
            if !enabled && ready && !direct {
                self.button(
                    rect(885., 643., 147., 34.),
                    "watch/service",
                    "d1 / Jev 设置  ›",
                    false,
                );
            }
            let disclosure = if chosen && always {
                "每次判断都会随文字发送整屏缩略图，可能包含其他窗口和敏感内容。"
            } else if chosen {
                "仅在文字无法判断时发送整屏缩略图，可能包含其他窗口和敏感内容。"
            } else if enabled || direct {
                "这条规则只发送文字，不发送截图。"
            } else if images {
                "当前只发送文字。若要每次附图，请先在服务设置中允许。"
            } else {
                "当前只发送文字。若要附图，请先在服务设置中允许。"
            };
            self.text(
                rect(LEFT, 685., WIDTH, 28.),
                disclosure,
                13.,
                450,
                if chosen && always { WARNING } else { MUTED },
                0,
            );
        }
        let w = &self.model.watch;
        let note = if !w.message.is_empty() {
            &w.message
        } else if scroll < limit {
            "请向下滚动，核对完整内容。"
        } else if !deleting && !ready {
            "请先配置服务并授权发送文字。"
        } else {
            ""
        };
        self.text(
            rect(LEFT, 751., 355., 42.),
            &self.fitLabel(note, 354., 13., 450),
            13.,
            450,
            if w.failed { WARNING } else { MUTED },
            0,
        );
        self.button(rect(780., 751., 99., 41.), "esc", "取消", false);
        let action = rect(888., 751., 144., 41.);
        if scroll < limit {
            self.button(action, "watch/next", "继续核对  ↓", false);
        } else if deleting {
            self.button(action, "watch/delete", "确认删除", true);
        } else if enabled {
            self.button(action, "watch/pause", "暂停关注", false);
        } else if !ready {
            self.button(action, "watch/service", "d1 / Jev 设置  ›", true);
        } else {
            self.button(action, "watch/enable", "确认启用", true);
        }
    }
}
