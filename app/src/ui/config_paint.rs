use super::*;
pub struct SoulLayout {
    pub layout: IDWriteTextLayout,
    pub x: f32,
    pub y: f32,
    pub height: f32,
}
impl SoulLayout {
    pub const px: f32 = 439.;
    pub const py: f32 = 258.;
    pub const width: f32 = 562.;
    pub const visible: f32 = 368.;
}

impl Ui {
    // Build directly from UTF-16. The provider key and personal prompt must
    // never become keys in the persistent DirectWrite label cache.
    pub(super) fn privateLayout(
        &self,
        mut value: Vec<u16>,
        size: f32,
        width: f32,
        height: f32,
    ) -> IDWriteTextLayout {
        let format = self.layout(" ", size, 400, 25., 40., false);
        let result = unsafe {
            self.surface
                .write
                .as_ref()
                .unwrap()
                .CreateTextLayout(&value, &*format, width, height)
        };
        for unit in &mut value {
            unsafe {
                std::ptr::write_volatile(unit, 0);
            }
        }
        result.unwrap()
    }

    pub(super) fn configField(&mut self, bounds: Rect, i: usize, placeholder: &str) {
        let c = &self.model.cfg.provider;
        let id = format!("cfg/field{i}");
        let active = self.model.editingProvider() && c.field == i as i32;
        let mut field = self.fieldFrame(
            bounds,
            &id,
            active,
            c.loaded && !c.saving && (i != 6 || !c.memoryBusy),
        );
        if (i == 1 || i == 2) && !self.model.watchService() {
            field.right -= 30.;
        }
        let c = &self.model.cfg.provider;
        let source = &c.input[i];
        self.lineContent(
            field,
            placeholder,
            source,
            active,
            (i == 1).then_some(c.showKey && !self.model.watchService()),
        );
        if self.model.watchService() {
            return;
        }
        if i == 1 {
            let (x, y) = (bounds.right - 22., bounds.top + 20.5);
            let enabled = !source.is_empty() && !c.saving;
            let penColor = if enabled { INDIGO } else { 0x8d9ab3ff };
            unsafe {
                self.dc().DrawEllipse(
                    &D2D1_ELLIPSE {
                        point: pt(x, y),
                        radiusX: 8.,
                        radiusY: 5.5,
                    },
                    self.brush(penColor),
                    1.2,
                    None,
                );
            }
            self.round(rect(x - 2.5, y - 2.5, 5., 5.), 2.5, penColor, 1.25);
            if !c.showKey {
                self.line(x - 7., y - 7., x + 7., y + 7., penColor, 1.4);
            }
            if enabled {
                self.hit(rect(x - 16., y - 16., 32., 32.), "cfg/eye", false);
            }
        } else if i == 2 {
            let menu = rect(bounds.right - 38., bounds.top, 36., 41.);
            if self.surface.hover == "cfg/models" {
                self.round(
                    rect(menu.left + 3., menu.top + 6., 29., 29.),
                    9.,
                    0x4067df12,
                    0.,
                );
            }
            self.chevron(
                menu.left + 18.,
                menu.top + 21.,
                c.popup == "models",
                0x627799ff,
            );
            if c.loaded && !c.saving {
                self.hit(menu, "cfg/models", false);
            }
        }
    }

    pub(super) fn fieldFrame(
        &mut self,
        bounds: Rect,
        id: &str,
        active: bool,
        enabled: bool,
    ) -> Rect {
        self.round(
            bounds,
            11.,
            if enabled { 0xffffffed } else { 0xe4ebf6cc },
            0.,
        );
        self.round(
            bounds,
            11.,
            if active {
                0x7597ffff
            } else if self.surface.hover == id {
                0xb2c5efff
            } else {
                0x415f971e
            },
            if active { 1.4 } else { 1. },
        );
        let mut field = bounds;
        field.left += 12.;
        field.right -= 12.;
        if enabled {
            self.hit(bounds, id, false);
        }
        field
    }

    // `show_key` is None for ordinary fields. A hidden key's composition
    // remains masked even when the saved portion is temporarily revealed.
    pub(super) fn lineContent(
        &self,
        field: Rect,
        placeholder: &str,
        source: &str,
        active: bool,
        show_key: Option<bool>,
    ) {
        let n = utf16_len(source);
        let k = n.min(self.model.caret);
        let composing = if active {
            utf16_len(&self.model.composition)
        } else {
            0
        };
        let mut value = Vec::with_capacity(n + composing);
        if show_key == Some(false) {
            value.resize(n + composing, '•' as u16);
        } else {
            value.extend(source.encode_utf16().take(k));
            if active {
                if show_key.is_some() {
                    value.resize(k + composing, '•' as u16);
                } else {
                    value.extend(self.model.composition.encode_utf16());
                }
            }
            value.extend(source.encode_utf16().skip(k));
        }
        let size = field.right - field.left;
        if value.is_empty() {
            self.text(field, placeholder, 13.5, 400, 0x7484a4ff, 0);
            if active {
                self.round(rect(field.left, field.top + 11., 1.4, 19.), 1., INDIGO, 0.);
            }
        } else {
            let entry = self.privateLayout(value, 14., 131072., 41.);
            let metrics = self.textMetrics(&entry);
            let (mut advance, mut dy) = (0., 0.);
            let mut caret = DWRITE_HIT_TEST_METRICS::default();
            if active {
                unsafe {
                    let _ = entry.HitTestTextPosition(
                        (k + composing) as u32,
                        false,
                        &mut advance,
                        &mut dy,
                        &mut caret,
                    );
                }
            }
            let origin = field.left - (advance - size + 4.).max(0.);
            self.clip(field);
            if active && self.model.selecting {
                self.round(
                    rect(
                        origin,
                        field.top + 9.,
                        metrics.widthIncludingTrailingWhitespace,
                        23.,
                    ),
                    3.,
                    0x2176f72b,
                    0.,
                );
            }
            self.drawAskLayout(origin, field.top, &entry, INK);
            if active {
                self.round(
                    rect(origin + advance, field.top + 11., 1.4, 19.),
                    1.,
                    INDIGO,
                    0.,
                );
            }
            self.unclip();
        }
    }

    pub fn soulEdit(&self) -> SoulLayout {
        let c = &self.model.cfg.provider;
        let mut value = c.input[5].encode_utf16().collect::<Vec<_>>();
        let mut at = value.len().min(self.model.caret);
        if c.field == 5 {
            value.splice(at..at, self.model.composition.encode_utf16());
            at += utf16_len(&self.model.composition);
        }
        let layout = self.privateLayout(value, 14.5, SoulLayout::width, 60000.);
        let (mut x, mut y) = (0., 0.);
        unsafe {
            let _ = layout.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
            let _ = layout.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
            let _ = layout.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, 24., 18.);
            let mut hit = DWRITE_HIT_TEST_METRICS::default();
            let _ = layout.HitTestTextPosition(at as u32, false, &mut x, &mut y, &mut hit);
        }
        let height = self.textMetrics(&layout).height.max(y + 24.);
        SoulLayout {
            layout,
            x,
            y,
            height,
        }
    }
    pub fn placeSoulCaret(&mut self, x: f32, y: f32) {
        let edit = self.soulEdit();
        let (mut tail, mut inside) = (
            windows::core::BOOL::default(),
            windows::core::BOOL::default(),
        );
        let mut m = DWRITE_HIT_TEST_METRICS::default();
        if unsafe {
            edit.layout
                .HitTestPoint(x, y, &mut tail, &mut inside, &mut m)
        }
        .is_ok()
        {
            let c = &mut self.model.cfg.provider;
            self.model.caret = utf16_len(&c.input[5])
                .min((m.textPosition + if tail.as_bool() { m.length } else { 0 }) as usize);
            self.model.selecting = false;
            c.soulFollow = true;
        }
    }

    fn soulEditor(&mut self) {
        let editor = self.soulEdit();
        let (px, py, width, visible) = (
            SoulLayout::px,
            SoulLayout::py,
            SoulLayout::width,
            SoulLayout::visible,
        );
        let c = &mut self.model.cfg.provider;
        c.soulLimit = ((editor.height - visible).ceil() as i32).max(0);
        if c.soulFollow && c.field == 5 {
            if editor.y < (c.soulScroll as f32) {
                c.soulScroll = editor.y as i32;
            }
            if editor.y + 24. > c.soulScroll as f32 + visible {
                c.soulScroll = (editor.y + 24. - visible) as i32;
            }
            c.soulFollow = false;
        }
        c.soulScroll = c.soulScroll.clamp(0, c.soulLimit);
        let active = c.field == 5;
        let len = utf16_len(&c.input[5]);
        self.sparkle(436., 88., 24.);
        self.text(rect(460., 65., 255., 43.), "灵魂设定", 20., 620, INK, 0);
        self.closeButton(rect(984., 70., 33., 33.), "esc");
        self.round(rect(423., 119., 594., 1.), 0., 0x3e58871a, 0.);
        self.text(
            rect(423., 139., 587., 28.),
            "你希望 Ask LifeOS 怎样和你合作？",
            16.,
            600,
            INK,
            0,
        );
        self.text(
            rect(423., 174., 590., 26.),
            "可以写下习惯的称呼、回答风格和工作偏好。留空使用默认行为。",
            13.5,
            400,
            MUTED,
            0,
        );
        self.text(
            rect(423., 210., 305., 24.),
            "自定义提示词",
            13.5,
            550,
            INK,
            0,
        );
        self.text(
            rect(783., 210., 234., 24.),
            &format!("{len} / 2000"),
            12.,
            450,
            MUTED,
            2,
        );
        let bounds = rect(423., 242., 594., 400.);
        self.round(bounds, 14., 0xffffffff, 0.);
        self.round(
            bounds,
            14.,
            if active { 0x91adffff } else { 0xd1def7ff },
            1.15,
        );
        self.hit(bounds, "cfg/field5", false);
        let area = rect(px, py, width + 2., visible);
        self.clip(area);
        let c = &self.model.cfg.provider;
        let y = py - c.soulScroll as f32;
        if c.input[5].is_empty() && self.model.composition.is_empty() {
            let hint=self.layout("例如，直接给我结论，技术细节按需展开。\n\n回顾工作时，优先引用能点开的时间。证据不足就告诉我还缺什么。\n如果我的判断有问题，请直接指出来。",14.5,400,width,200.,true);
            unsafe {
                let _ = hint.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, 24., 18.);
            }
            self.drawAskLayout(px, y, &hint, 0x8292afff);
        }
        if self.model.selecting && active {
            let mut rects = [DWRITE_HIT_TEST_METRICS::default(); 32];
            let mut count = 0;
            unsafe {
                let _ = editor.layout.HitTestTextRange(
                    0,
                    len as u32,
                    px,
                    y,
                    Some(&mut rects),
                    &mut count,
                );
            }
            if count > 32 {
                self.round(area, 2., 0x2176f721, 0.);
            } else {
                for r in rects.iter().take(count as usize) {
                    self.round(rect(r.left, r.top, r.width, r.height), 2., 0x2176f726, 0.);
                }
            }
        }
        self.drawAskLayout(px, y, &editor.layout, INK);
        if active {
            self.round(
                rect(px + editor.x, y + editor.y + 2., 1.3, 20.),
                0.5,
                INDIGO,
                0.,
            );
        }
        self.unclip();
        if c.soulLimit != 0 {
            let h = (visible * visible / editor.height).max(18.);
            self.round(
                rect(
                    1009.,
                    py + (visible - h) * c.soulScroll as f32 / c.soulLimit as f32,
                    3.,
                    h,
                ),
                1.5,
                0x5470a54d,
                0.,
            );
        }
        self.text(
            rect(423., 660., 592., 25.),
            "提问时会把这段文字发给当前模型。请勿填写密钥或其他敏感信息。",
            13.,
            450,
            MUTED,
            0,
        );
        self.text(
            rect(423., 687., 592., 25.),
            "工具权限、检索范围和截图确认仍由 LifeOS 控制。",
            13.,
            450,
            MUTED,
            0,
        );
        self.round(rect(423., 752., 594., 1.), 0., 0x4961921e, 0.);
        let reset = rect(415., 776., 110., 41.);
        self.text(
            reset,
            "恢复默认",
            13.,
            450,
            if self.surface.hover == "cfg/soulReset" {
                INDIGO
            } else {
                MUTED
            },
            1,
        );
        self.hit(reset, "cfg/soulReset", false);
        self.button(rect(779., 776., 105., 41.), "cfg/soulBack", "取消", false);
        self.button(rect(895., 776., 122., 41.), "cfg/soulDone", "完成", true);
    }
}

impl Ui {
    fn memoryEditor(&mut self) {
        self.sparkle(436., 88., 24.);
        self.text(rect(460., 65., 340., 43.), "记忆中心", 20., 620, INK, 0);
        self.closeButton(rect(984., 70., 33., 33.), "esc");
        self.round(rect(423., 119., 594., 1.), 0., 0x3e58871a, 0.);
        let c = &self.model.cfg.provider;
        if let Some(row) = c
            .candidates
            .iter()
            .find(|row| c.memoReview > 0 && row["id"] == c.memoReview)
        {
            let summary = row["text"].str();
            let at = row["at"].num(0);
            let detail = format!(
                "{}  {}  ·  已提及 {} 次",
                dayLabel(at),
                clockLabel(at, true),
                row["count"].num(1)
            );
            self.text(
                rect(423., 153., 594., 36.),
                "核对记忆建议",
                19.,
                600,
                INK,
                0,
            );
            self.text(rect(423., 199., 594., 28.), &detail, 14., 450, MUTED, 0);
            let full = self.layout(&summary, 16., 450, 544., 408., true);
            let height = self.textMetrics(&full).height;
            self.round(
                rect(423., 255., 594., (height + 50.).clamp(118., 454.)),
                14.,
                0xe9eff977,
                0.,
            );
            self.drawAskLayout(448., 280., &full, INK);
            self.text(
                rect(423., 725., 594., 28.),
                "确认后存为本机长期记忆，允许读取记忆的模型可按需使用。",
                13.,
                430,
                MUTED,
                0,
            );
            self.button(
                rect(423., 776., 103., 41.),
                "cfg/memoReviewBack",
                "返回",
                false,
            );
            self.button(rect(789., 776., 94., 41.), "cfg/memoDecline", "忽略", false);
            if height <= 408. {
                self.button(
                    rect(898., 776., 119., 41.),
                    "cfg/memoAccept",
                    "确认记住",
                    true,
                );
            }
            return;
        }
        for (y, id, title, desc, on, enabled) in [
            (
                128.,
                "cfg/memoToggle",
                "使用跨对话记忆",
                if c.tools {
                    "整理本机对话，按需向此模型提供相关摘要、原话和已保存偏好。"
                } else {
                    "需先启用工具调用。"
                },
                c.memories,
                c.tools,
            ),
            (
                188.,
                "cfg/memoAuto",
                "自动保存重复出现的低风险偏好",
                "仅保存多次表达的稳定偏好，其他建议由你确认。可随时移除。",
                c.autoPreferences,
                c.tools && c.memories,
            ),
            (
                248.,
                "cfg/memoSummary",
                "长对话自动摘要",
                "允许向同一模型额外发送较早问答生成摘要，可能计费。关闭时仅本地精简。",
                c.summarize,
                true,
            ),
        ] {
            self.text(
                rect(423., y, 510., 30.),
                title,
                15.,
                570,
                if enabled { INK } else { MUTED },
                0,
            );
            self.text(rect(423., y + 31., 566., 26.), desc, 13., 420, MUTED, 0);
            self.round(
                rect(975., y + 3., 42., 25.),
                13.,
                if on { 0x2477f7ff } else { 0xaab9cfff },
                0.,
            );
            self.round(
                rect(975. + if on { 20. } else { 3. }, y + 6., 19., 19.),
                10.,
                0xffffffff,
                0.,
            );
            if enabled {
                self.hit(rect(423., y, 594., 56.), id, false);
            }
        }
        self.round(rect(423., 312., 594., 1.), 0., 0x3e58871a, 0.);
        let c = &self.model.cfg.provider;
        let (pending, saved) = c.memoryRows();
        let n = saved.len() + pending;
        let total = c.notes.len() + c.candidates.len();
        let filter = c.memoFilter;
        let dirty = !c.input[6].is_empty();
        let page = c.memoPage;
        let editing = c.memoEdit != 0;
        self.text(
            rect(423., 321., 125., 30.),
            &if filter == 0 {
                format!("本机记忆  ·  {total}")
            } else {
                format!("本机记忆 {n}/{total}")
            },
            15.,
            580,
            INK,
            0,
        );
        self.text(
            rect(552., 321., 325., 30.),
            &if c.memoConfirm == -1 {
                "将清空笔记、建议、摘要和待整理内容".into()
            } else {
                format!(
                    "待确认 {}  ·  摘要 {}  ·  待整理 {}",
                    c.candidates.len(),
                    c.memoSummaries,
                    c.memoPending
                )
            },
            13.,
            430,
            MUTED,
            0,
        );
        if total != 0 || c.memoSummaries > 0 || c.memoPending > 0 {
            let clear = rect(900., 321., 117., 30.);
            let confirm = c.memoConfirm == -1;
            self.text(
                clear,
                if confirm {
                    "确认全部清空"
                } else {
                    "清空全部记忆"
                },
                13.,
                450,
                if confirm { 0xbc404bff } else { MUTED },
                2,
            );
            self.hit(clear, "cfg/memoClear", false);
        }
        self.configField(rect(423., 362., 475., 41.), 6, "添加偏好、项目进展或待办");
        self.button(
            rect(910., 362., 107., 41.),
            "cfg/memoSave",
            if editing { "更新" } else { "添加" },
            true,
        );
        if n == 0 {
            self.text(
                rect(423., 430., 594., 98.),
                if self.model.cfg.provider.memoryBusy {
                    "正在读取…"
                } else {
                    if filter == 0 {
                        "还没有保存偏好或项目备忘"
                    } else {
                        "此分类暂无记忆"
                    }
                },
                14.,
                450,
                MUTED,
                1,
            );
        }
        for i in page * 4..n.min(page * 4 + 4) {
            let y = 415. + 58. * (i % 4) as f32;
            let c = &self.model.cfg.provider;
            if i < pending {
                let item = &c.candidates[i];
                let title = item["text"].str();
                let count = item["count"].num(1);
                let label = match item["kind"].as_str() {
                    Some("project") => "项目",
                    Some("preference") => "偏好",
                    _ => "建议",
                };
                let hint = format!(
                    "待确认{label}  ·  {}  ·  提及 {count} 次",
                    dayLabel(item["at"].num(0))
                );
                self.text(
                    rect(433., y, 426., 25.),
                    &self.fitLabel(&title, 426., 14., 480),
                    14.,
                    480,
                    INK,
                    0,
                );
                self.text(rect(433., y + 25., 426., 21.), &hint, 12., 430, MUTED, 0);
                for (x, prefix, txt, color) in [
                    (866., "memoSkip", "忽略", MUTED),
                    (941., "memoKeep", "核对", INDIGO),
                ] {
                    let r = rect(x, y + 5., 76., 36.);
                    self.text(r, txt, 14., 520, color, 1);
                    self.hit(r, &format!("cfg/{prefix}{i}"), false);
                }
                self.round(rect(433., y + 52., 584., 1.), 0., 0x3e588712, 0.);
                continue;
            }
            let i = saved[i - pending];
            let (key, body) = &c.notes[i];
            let body = if c.automatic.contains(key) {
                format!("自动保存  ·  {body}")
            } else {
                body.clone()
            };
            let confirm = c.memoConfirm == *key;
            let edit = format!("cfg/memoItem{i}");
            let row = rect(423., y, 510., 44.);
            if self.surface.hover == edit || c.memoEdit == *key {
                self.round(row, 10., 0xdde9ff9a, 0.);
            }
            self.text(
                rect(433., y, 482., 44.),
                &self.fitLabel(&body, 482., 14., 450),
                14.,
                450,
                INK,
                0,
            );
            self.hit(row, &edit, false);
            let del = rect(935., y, 82., 44.);
            self.text(
                del,
                if confirm { "确认删除" } else { "移除" },
                13.,
                450,
                if confirm { 0xbc404bff } else { MUTED },
                2,
            );
            self.hit(del, &format!("cfg/memoDrop{i}"), false);
            self.round(rect(433., y + 46., 584., 1.), 0., 0x3e588712, 0.);
        }
        for (k, (id, label)) in [
            ("cfg/memoAll", "全部"),
            ("cfg/memoPending", "待确认"),
            ("cfg/memoManual", "已确认"),
            ("cfg/memoAutoOnly", "自动保存"),
        ]
        .into_iter()
        .enumerate()
        {
            let r = rect(423. + 70. * k as f32, 659., 70., 34.);
            if filter == k || self.surface.hover == id {
                self.round(r, 10., 0xdde9ffa0, 0.);
            }
            self.text(
                r,
                label,
                13.,
                500,
                if filter == k { INDIGO } else { MUTED },
                1,
            );
            self.hit(r, id, false);
        }
        if editing || dirty {
            self.button(
                rect(710., 659., 103., 34.),
                "cfg/memoReset",
                "取消编辑",
                false,
            );
        }
        if page != 0 {
            self.button(rect(825., 659., 90., 34.), "cfg/memoPrev", "上一页", false);
        }
        if (page + 1) * 4 < n {
            self.button(rect(927., 659., 90., 34.), "cfg/memoNext", "下一页", false);
        }
        self.text(
            rect(423., 704., 594., 25.),
            "点击已保存的记忆可编辑。记忆在本机加密保存，清空对话仍保留手动确认的内容。",
            13.,
            430,
            MUTED,
            0,
        );
        self.text(
            rect(423., 732., 594., 25.),
            "开关需返回后保存才生效。请勿填写密钥等敏感信息。",
            13.,
            430,
            MUTED,
            0,
        );
        let c = &self.model.cfg.provider;
        self.text(
            rect(423., 776., 456., 41.),
            &c.status,
            13.,
            450,
            if c.error { 0xbc404bff } else { MUTED },
            0,
        );
        self.button(
            rect(900., 776., 117., 41.),
            "cfg/memoBack",
            if c.memoConfirm == -2 {
                "放弃修改"
            } else {
                "返回"
            },
            false,
        );
    }

    // A local menu needs a tighter shadow than the full modal behind it.
    fn configMenuSurface(&self, drop: Rect) {
        for i in (1..=6).rev() {
            let d = i as f32 * 1.5;
            self.round(
                rect(
                    drop.left - d,
                    drop.top - d * 0.5,
                    drop.right - drop.left + 2. * d,
                    drop.bottom - drop.top + 2. * d,
                ),
                14. + d,
                0x23376204,
                0.,
            );
        }
        self.round(drop, 14., 0xfcfdffff, 0.);
        self.round(drop, 14., 0x53688a24, 1.);
    }

    fn configPopup(&mut self) {
        if self.model.cfg.provider.saving {
            self.surface.hits.clear();
            return;
        }
        if self.model.cfg.provider.popup.is_empty() {
            return;
        }
        self.surface.hits.clear();
        self.hit(self.viewport(), "cfg/dismiss", false);
        let c = &self.model.cfg.provider;
        let n = c.menuCount();
        let index = c.index;
        if matches!(c.popup.as_str(), "visual" | "quality") {
            let accessHints = [
                "只允许你手动选择并确认的截图",
                "同一轮提问只请求一次历史画面权限",
                "所选时间和屏幕内的画面可直接发送",
            ];
            let qualityHints = [
                "由模型按需选择画面精度",
                "快速浏览，减少传输量",
                "看清画面主体，兼顾传输量",
                "尽量保留细节，长边上限 2160 px",
            ];
            let access = c.popup == "visual";
            let selected = if access { c.visual } else { c.quality };
            let height = 12. + 60. * n as f32;
            let drop = rect(
                732.,
                if access { ACCESS_Y } else { QUALITY_Y } + 47.,
                285.,
                height,
            );
            self.configMenuSurface(drop);
            for i in 0..n {
                let row = rect(drop.left + 6., drop.top + 6. + 60. * i as f32, 273., 59.);
                let id = format!("cfg/choice{i}");
                if index == i {
                    self.round(row, 10., 0x3c72ff17, 0.);
                } else if self.surface.hover == id {
                    self.round(row, 10., 0x3c72ff0d, 0.);
                }
                let (title, hint) = if access {
                    (VISUAL_NAMES[i as usize], accessHints[i as usize])
                } else {
                    (QUALITY_NAMES[i as usize], qualityHints[i as usize])
                };
                self.text(
                    rect(row.left + 11., row.top + 5., 220., 24.),
                    title,
                    13.5,
                    550,
                    if selected == i { INDIGO } else { INK },
                    0,
                );
                self.text(
                    rect(row.left + 11., row.top + 29., 231., 22.),
                    hint,
                    12.,
                    400,
                    MUTED,
                    0,
                );
                if selected == i {
                    self.askIcon(row.right - 18., row.top + 29., "check", INDIGO);
                }
                self.hit(row, &id, false);
            }
            return;
        }
        let list = c.popup == "models";
        let offset = c.offset;
        let rows = n.min(6);
        let drop = if list {
            rect(423., MODEL_Y + 47., 594., (rows * 35 + 12) as f32)
        } else {
            rect(756., EFFORT_Y + 47., 195., 222.)
        };
        self.configMenuSurface(drop);
        for i in 0..rows {
            let c = &self.model.cfg.provider;
            let j = i + offset;
            let id = format!("cfg/choice{j}");
            let row = rect(
                drop.left + 6.,
                drop.top + 6. + 35. * i as f32,
                drop.right - drop.left - 12.,
                34.,
            );
            if index == j || self.surface.hover == id {
                self.round(row, 9., 0x3c72ff17, 0.);
            }
            let label = if list {
                c.models[j as usize].clone()
            } else {
                format!("{}   {}", EFFORT_NAMES[j as usize], EFFORTS[j as usize])
            };
            self.text(
                rect(row.left + 10., row.top, row.right - row.left - 38., 34.),
                &self.fitLabel(&label, row.right - row.left - 40., 13., 450),
                13.,
                450,
                INK,
                0,
            );
            let active = if list {
                c.input[2] == label
            } else {
                c.effort == j
            };
            if active {
                self.askIcon(row.right - 16., row.top + 17., "check", INDIGO);
            }
            self.hit(row, &id, false);
        }
        if n > rows {
            let h = (210. * 6. / n as f32).max(9.);
            self.round(
                rect(
                    drop.right - 5.,
                    drop.top + 6. + (210. - h) * offset as f32 / (n - 6) as f32,
                    3.,
                    h,
                ),
                1.5,
                0x53638466,
                0.,
            );
        }
    }
}

// Vertical anchors are shared by the controls and their popup menus.
const MODEL_Y: f32 = 476.;
const EFFORT_Y: f32 = 374.;
const ACCESS_Y: f32 = 307.;
const QUALITY_Y: f32 = 401.;

impl Ui {
    fn configSwitch(&mut self, row: Rect, id: &str, on: bool) {
        let x = row.right - 42.;
        let y = (row.top + row.bottom - 25.) / 2.;
        let fill = match (on, self.surface.hover == id) {
            (true, true) => 0x1269ebff,
            (true, false) => 0x2477f7ff,
            (false, true) => 0x94a8c6ff,
            (false, false) => 0xaab9cfff,
        };
        self.round(rect(x, y, 42., 25.), 13., fill, 0.);
        self.round(
            rect(x + if on { 20. } else { 3. }, y + 3., 19., 19.),
            10.,
            0xffffffff,
            0.,
        );
        if self.model.cfg.provider.loaded {
            self.hit(row, id, false);
        }
    }

    fn configSelect(&mut self, field: Rect, id: &str, value: &str, enabled: bool) {
        let active = self.model.cfg.provider.popup == id[4..];
        let edge = if active {
            0x7597ffff
        } else if self.surface.hover == id && enabled {
            0xaac3f7ff
        } else {
            0x49619226
        };
        self.round(
            field,
            11.,
            if enabled { 0xffffffec } else { 0xffffff65 },
            0.,
        );
        self.round(field, 11., edge, 1.);
        self.text(
            rect(
                field.left + 14.,
                field.top,
                field.right - field.left - 46.,
                41.,
            ),
            value,
            13.5,
            500,
            if enabled { INK } else { MUTED },
            0,
        );
        self.chevron(
            field.right - 18.,
            field.top + 20.,
            active,
            if enabled { 0x627799ff } else { 0x96a4bdff },
        );
        if enabled {
            self.hit(field, id, false);
        }
    }

    fn configRow(&self, y: f32, title: &str, hint: &str) {
        self.text(rect(423., y, 315., 25.), title, 15., 590, INK, 0);
        self.text(rect(423., y + 28., 524., 24.), hint, 13., 400, MUTED, 0);
    }

    fn configConnection(&mut self) {
        for (y, title) in [(198., "接口地址"), (321., "API 密钥"), (444., "模型名称")] {
            self.text(rect(423., y, 300., 26.), title, 14.5, 570, INK, 0);
        }
        self.text(
            rect(775., 198., 242., 26.),
            "OpenAI 兼容接口",
            13.,
            450,
            MUTED,
            2,
        );
        self.configField(rect(423., 230., 594., 41.), 0, "https://api.example.com/v1");
        let http = self.model.cfg.provider.plainHttp();
        self.text(
            rect(423., 277., 594., 24.),
            if http {
                "当前地址使用 HTTP，传输内容未经加密。"
            } else {
                "填写服务商提供的 API 根地址，无需附加 /chat/completions。"
            },
            13.,
            400,
            if http { 0x985423ff } else { MUTED },
            0,
        );

        let c = &self.model.cfg.provider;
        let hasKey = c.hasKey;
        if hasKey || !c.input[1].is_empty() {
            let clear = rect(916., 320., 101., 27.);
            self.text(
                clear,
                if hasKey && c.input[1].is_empty() {
                    "移除密钥"
                } else {
                    "清空密钥"
                },
                13.,
                450,
                if self.surface.hover == "cfg/remove" {
                    INDIGO
                } else {
                    MUTED
                },
                2,
            );
            self.hit(clear, "cfg/remove", false);
        }
        self.configField(
            rect(423., 353., 594., 41.),
            1,
            if hasKey {
                "••••••••••••   已保存，输入以替换"
            } else {
                "粘贴 API Key，无需认证时可留空"
            },
        );
        self.text(
            rect(423., 400., 594., 24.),
            "密钥仅在本机加密保存。更改接口地址后需要重新输入。",
            13.,
            400,
            MUTED,
            0,
        );

        self.configField(
            rect(423., MODEL_Y, 470., 41.),
            2,
            "输入模型 ID 或从列表中选择",
        );
        self.button(
            rect(903., MODEL_Y, 114., 41.),
            "cfg/list",
            if self.model.cfg.provider.pending == "list" {
                "获取中…"
            } else {
                "获取模型"
            },
            false,
        );

        // Suppress the test row under even a one-item menu. No stray action
        // remains visible when the modal hit map is owned by the list.
        if self.model.cfg.provider.popup == "models" {
            return;
        }
        self.text(
            rect(423., 649., 398., 36.),
            "为 Ask 和后台关注单独配置判断服务",
            13.,
            440,
            MUTED,
            0,
        );
        self.button(
            rect(838., 647., 179., 38.),
            "watch/fromModel",
            "d1-2B / Jev 决策模型  ›",
            false,
        );
        self.round(rect(423., 555., 594., 1.), 0., 0x405e8b20, 0.);
        self.configRow(
            580.,
            "连接测试",
            "向当前模型发送一条测试消息，不含个人记录，可能计费。",
        );
        self.button(
            rect(903., 586., 114., 41.),
            "cfg/test",
            if self.model.cfg.provider.pending == "test" {
                "测试中…"
            } else {
                "测试连接"
            },
            false,
        );
    }

    fn configCapabilities(&mut self) {
        let c = &self.model.cfg.provider;
        let (tools, vision, thinking, effort) = (c.tools, c.vision, c.thinking, c.effort);
        for (y, id, title, hint, on) in [
            (
                198.,
                "cfg/tools",
                "工具调用",
                "允许模型按需检索历史文字、应用与活动片段。",
                tools,
            ),
            (
                282.,
                "cfg/vision",
                "图片输入",
                "可在对话中手动附图。历史画面需在「隐私与偏好」中另行设置。",
                vision,
            ),
            (
                366.,
                "cfg/thinking",
                "自定义思考强度",
                if thinking {
                    "仅适用于支持调节推理强度的模型。"
                } else {
                    "使用服务商默认设置。"
                },
                thinking,
            ),
        ] {
            self.configRow(y, title, hint);
            self.configSwitch(
                rect(
                    if id == "cfg/thinking" { 965. } else { 423. },
                    y - 1.,
                    if id == "cfg/thinking" { 52. } else { 594. },
                    55.,
                ),
                id,
                on,
            );
            self.round(rect(423., y + 68., 594., 1.), 0., 0x405e8b20, 0.);
        }
        self.configSelect(
            rect(756., EFFORT_Y, 195., 41.),
            "cfg/effort",
            if thinking {
                EFFORT_NAMES[effort as usize]
            } else {
                "服务商默认"
            },
            thinking,
        );

        self.text(
            rect(423., 457., 310., 28.),
            "上下文与输出",
            15.,
            600,
            INK,
            0,
        );
        self.text(
            rect(807., 457., 210., 28.),
            "1K = 1,024 tokens",
            12.5,
            400,
            MUTED,
            2,
        );
        for col in 0..2 {
            let x = 423. + 309. * col as f32;
            self.text(
                rect(x, 498., 285., 24.),
                if col == 0 {
                    "上下文长度"
                } else {
                    "最大输出长度"
                },
                13.5,
                500,
                INK,
                0,
            );
            self.configField(rect(x, 528., 285., 41.), col + 3, "输入 token 数量");
            for n in 0..4 {
                let k = (if col != 0 { 8 } else { 32 }) << n;
                let choice = rect(x + 73. * n as f32, 579., 65., 32.);
                let id = format!("cfg/size{}", 4 * col + n);
                let active = self.model.cfg.provider.limit(3 + col) == k * 1024;
                self.round(choice, 9., if active { 0xe2ebffff } else { 0xffffffb9 }, 0.);
                self.round(choice, 9., if active { 0xb3c8ffff } else { 0x53688a16 }, 1.);
                self.text(
                    choice,
                    &format!("{k}K"),
                    12.5,
                    500,
                    if active { INDIGO } else { 0x475978ff },
                    1,
                );
                self.hit(choice, &id, true);
            }
        }
        self.text(
            rect(423., 627., 594., 24.),
            "请按模型支持的范围填写，最大输出长度不能超过上下文长度。",
            13.,
            400,
            MUTED,
            0,
        );
    }

    fn configPrivacy(&mut self) {
        let c = &self.model.cfg.provider;
        let policy = if c.confirmText {
            "每轮发送前可核对模型和文字内容。"
        } else if c.tools {
            "直接发送问题、近期问答、回溯时间、应用、活动片段与检索文字。"
        } else {
            "直接发送问题与近期问答。"
        };
        self.configRow(198., "发送文字前确认", policy);
        self.text(
            rect(423., 250., 580., 23.),
            "手动添加的截图每次都需确认。",
            13.,
            400,
            MUTED,
            0,
        );
        self.configSwitch(
            rect(423., 197., 594., 55.),
            "cfg/confirmText",
            c.confirmText,
        );
        self.round(rect(423., 286., 594., 1.), 0., 0x405e8b20, 0.);

        let c = &self.model.cfg.provider;
        let access = c.vision && c.tools;
        let (visual, quality) = (c.visual, c.quality);
        let hint = if !access {
            "请先在「能力与上下文」中开启工具调用和图片输入。"
        } else if visual == 2 && c.plainHttp() {
            "画面可直接发送，HTTP 传输未加密。"
        } else if visual == 2 {
            "根据上下文，每轮最多发送 6 至 24 张画面。"
        } else if visual == 1 {
            "每轮提问先征得同意，再按需发送画面。"
        } else {
            "此模型仅接收手动附图。决策模型单独授权。"
        };
        self.text(
            rect(423., 304., 302., 25.),
            "查看历史画面",
            15.,
            590,
            INK,
            0,
        );
        self.text(
            rect(423., 336., 367., 24.),
            hint,
            13.,
            400,
            if access && visual == 2 {
                0x985423ff
            } else {
                MUTED
            },
            0,
        );
        self.configSelect(
            rect(806., ACCESS_Y, 211., 41.),
            "cfg/visual",
            if access {
                VISUAL_NAMES[visual as usize]
            } else {
                "未启用"
            },
            access,
        );
        self.configRow(397., "画面清晰度", "清晰度越高，传输量和费用可能越高。");
        self.configSelect(
            rect(806., QUALITY_Y, 211., 41.),
            "cfg/quality",
            QUALITY_NAMES[quality as usize],
            access && visual != 0,
        );
        self.round(rect(423., 476., 594., 1.), 0., 0x405e8b20, 0.);

        let c = &self.model.cfg.provider;
        let memory = match (c.memories && c.tools, c.summarize) {
            (true, true) => "可读取偏好与项目备忘，允许发送较早问答生成摘要。",
            (true, false) => "可读取偏好与项目备忘，较早问答仅在本地精简。",
            (false, true) => "不共享偏好与项目备忘，允许发送较早问答生成摘要。",
            (false, false) => "不共享偏好与项目备忘，较早问答仅在本地精简。",
        };
        let soul = if c.input[5].is_empty() {
            "为当前模型设置回复风格与回答偏好。"
        } else {
            "已设置。每次提问都会将这段文字发送给当前模型。"
        };
        for (y, id, title, hint) in [
            (503., "cfg/memory", "偏好、项目备忘与摘要", memory),
            (591., "cfg/soul", "灵魂设定", soul),
        ] {
            let row = rect(423., y - 6., 594., 65.);
            self.hit(row, id, true);
            self.configRow(y, title, hint);
            self.text(rect(889., y + 6., 115., 40.), "编辑", 13.5, 550, INDIGO, 2);
            self.line(1011., y + 22., 1015., y + 26., INDIGO, 1.35);
            self.line(1015., y + 26., 1011., y + 30., INDIGO, 1.35);
        }
    }

    pub fn modelEditor(&mut self) {
        self.round(self.viewport(), 0., 0x26365627, 0.);
        self.askBackdrop(rect(392., 44., 656., 812.));
        let c = &self.model.cfg.provider;
        if c.memoryPage {
            return self.memoryEditor();
        }
        if c.soulPage {
            return self.soulEditor();
        }
        self.sparkle(436., 88., 24.);
        self.text(
            rect(460., 65., 220., 43.),
            "编辑 Ask 模型",
            20.,
            620,
            INK,
            0,
        );
        self.text(
            rect(742., 66., 168., 41.),
            "启用 Ask LifeOS",
            14.,
            540,
            INK,
            2,
        );
        if c.loaded && !c.saving && c.pending.is_empty() && c.page != ProviderPage::Privacy {
            self.button(
                rect(624., 70., 112., 33.),
                "cfg/center",
                "记忆中心  ›",
                false,
            );
        }
        let c = &self.model.cfg.provider;
        self.configSwitch(rect(800., 66., 167., 41.), "cfg/enabled", c.enabled);
        self.closeButton(rect(984., 70., 33., 33.), "esc");

        let c = &self.model.cfg.provider;
        let (page, loaded) = (c.page, c.loaded);
        self.round(rect(423., 123., 594., 46.), 13., 0xe5ebf8ff, 0.);
        for (i, (section, id, title)) in ProviderPage::TABS.into_iter().enumerate() {
            let r = rect(427. + 196. * i as f32, 127., 194., 38.);
            let selected = section == page;
            if selected {
                self.round(rect(r.left, r.top + 1., 194., 38.), 10., 0x425c9c1e, 0.);
                self.round(r, 10., 0xffffffff, 0.);
            } else if self.surface.hover == id {
                self.round(r, 10., 0xffffff69, 0.);
            }
            self.text(
                r,
                title,
                14.,
                if selected { 600 } else { 500 },
                if selected { INDIGO } else { MUTED },
                1,
            );
            if loaded {
                self.hit(r, id, false);
            }
        }
        if loaded {
            match page {
                ProviderPage::Connection => self.configConnection(),
                ProviderPage::Capabilities => self.configCapabilities(),
                ProviderPage::Privacy => self.configPrivacy(),
            }
        }

        let c = &self.model.cfg.provider;
        if !c.status.is_empty() && c.popup.is_empty() {
            let message = self.layout(&c.status, 13., 450, 584., 52., true);
            unsafe {
                let _ = message.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, 19., 15.);
                self.dc().DrawTextLayout(
                    pt(424., 682.),
                    &message,
                    self.brush(if c.error { 0xb14134ff } else { 0x4866a4ff }),
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                );
            }
        }
        self.round(rect(423., 752., 594., 1.), 0., 0x4961921e, 0.);
        let waiting = !self.model.cfg.provider.pending.is_empty();
        self.text(
            rect(423., 776., 340., 41.),
            if waiting {
                "请求完成后可保存全部设置"
            } else {
                "Ctrl + Enter    保存全部设置"
            },
            13.,
            450,
            MUTED,
            0,
        );
        self.button(rect(784., 776., 105., 41.), "cfg/cancel", "取消", false);
        let save = rect(900., 776., 117., 41.);
        if waiting {
            self.round(save, 11., 0xe5ebf8ff, 0.);
            self.text(save, "保存", 13., 550, MUTED, 1);
        } else if !loaded {
            self.button(save, "cfg/retry", "重新读取", true);
        } else {
            let label = if self.model.cfg.provider.saving {
                "保存中…"
            } else {
                "保存"
            };
            self.button(save, "cfg/save", label, true);
        }
        self.configPopup();
    }
}
