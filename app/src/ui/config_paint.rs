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
        self.round(bounds, 11., 0xffffffed, 0.);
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
        if (i == 1 || i == 2) && !self.model.watchService() {
            field.right -= 30.;
        }
        if c.loaded && !c.saving {
            self.hit(bounds, &id, false);
        }
        let c = &self.model.cfg.provider;
        let source = &c.input[i];
        let n = utf16_len(source);
        let k = n.min(self.model.caret);
        let composing = if active {
            utf16_len(&self.model.composition)
        } else {
            0
        };
        let mut value = Vec::with_capacity(n + composing);
        if i == 1 && (!c.showKey || self.model.watchService()) {
            value.resize(n + composing, '•' as u16);
        } else {
            value.extend(source.encode_utf16().take(k));
            if active {
                if i == 1 {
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
        self.closeButton(rect(984., 70., 33., 33.), "cfg/soulBack");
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
        self.text(rect(460., 65., 340., 43.), "记忆与上下文", 20., 620, INK, 0);
        self.closeButton(rect(984., 70., 33., 33.), "cfg/memoBack");
        self.round(rect(423., 119., 594., 1.), 0., 0x3e58871a, 0.);
        let c = &self.model.cfg.provider;
        for (y, id, title, desc, on, enabled) in [
            (
                142.,
                "cfg/memoToggle",
                "允许此模型按需读取个人偏好",
                if c.tools {
                    "模型可查阅下方偏好。新增建议需你确认，默认不共享。"
                } else {
                    "需先启用工具调用。"
                },
                c.memories,
                c.tools,
            ),
            (
                213.,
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
        self.round(rect(423., 288., 594., 1.), 0., 0x3e58871a, 0.);
        let c = &self.model.cfg.provider;
        let n = c.notes.len();
        let page = c.memoPage;
        let editing = c.memoEdit != 0;
        self.text(
            rect(423., 306., 350., 30.),
            &format!("个人偏好  ·  {n}"),
            15.,
            580,
            INK,
            0,
        );
        if n != 0 {
            let clear = rect(900., 306., 117., 30.);
            let confirm = c.memoConfirm == -1;
            self.text(
                clear,
                if confirm {
                    "确认全部清空"
                } else {
                    "清空偏好"
                },
                13.,
                450,
                if confirm { 0xbc404bff } else { MUTED },
                2,
            );
            self.hit(clear, "cfg/memoClear", false);
        }
        self.configField(rect(423., 352., 475., 41.), 6, "添加称呼、术语或工作习惯");
        self.button(
            rect(910., 352., 107., 41.),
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
                    "还没有保存偏好"
                },
                14.,
                450,
                MUTED,
                1,
            );
        }
        for i in page * 5..n.min(page * 5 + 5) {
            let y = 408. + 48. * (i % 5) as f32;
            let c = &self.model.cfg.provider;
            let (key, body) = &c.notes[i];
            let confirm = c.memoConfirm == *key;
            let edit = format!("cfg/memoItem{i}");
            let row = rect(423., y, 510., 44.);
            if self.surface.hover == edit || c.memoEdit == *key {
                self.round(row, 10., 0xdde9ff9a, 0.);
            }
            self.text(
                rect(433., y, 482., 44.),
                &self.fitLabel(body, 482., 14., 450),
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
        if editing {
            self.button(
                rect(423., 659., 107., 34.),
                "cfg/memoReset",
                "取消编辑",
                false,
            );
        }
        if page != 0 {
            self.button(rect(825., 659., 90., 34.), "cfg/memoPrev", "上一页", false);
        }
        if (page + 1) * 5 < n {
            self.button(rect(927., 659., 90., 34.), "cfg/memoNext", "下一页", false);
        }
        self.text(
            rect(423., 704., 594., 25.),
            "对话和偏好由 Windows 加密保存。偏好增删立即生效，清空对话时保留。",
            13.,
            430,
            MUTED,
            0,
        );
        self.text(
            rect(423., 732., 594., 25.),
            "访问权限和摘要设置随模型保存。请勿填写密钥等敏感信息。",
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
        self.button(rect(900., 776., 117., 41.), "cfg/memoBack", "返回", true);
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
                if access { 423. } else { 732. },
                700. - height,
                285.,
                height,
            );
            self.shadow(drop, 14.);
            self.round(drop, 14., 0xfcfdffff, 0.);
            self.round(drop, 14., 0xffffffff, 1.);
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
            rect(423., 438., 470., (rows * 35 + 12) as f32)
        } else {
            rect(834., 567., 183., 222.)
        };
        self.shadow(drop, 14.);
        self.round(drop, 14., 0xfcfdffff, 0.);
        self.round(drop, 14., 0xffffffff, 1.);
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

impl Ui {
    pub fn modelEditor(&mut self) {
        let bounds = rect(392., 44., 656., 812.);
        self.round(self.viewport(), 0., 0x26365627, 0.);
        self.askBackdrop(bounds);
        let c = &self.model.cfg.provider;
        if c.memoryPage {
            return self.memoryEditor();
        }
        if c.soulPage {
            return self.soulEditor();
        }
        let soul = rect(837., 69., 128., 36.);
        let editable = c.loaded && !c.saving;
        if editable && c.pending.is_empty() {
            self.round(
                soul,
                12.,
                if self.surface.hover == "cfg/soul" {
                    0xe1eaffff
                } else {
                    0xeef3ffff
                },
                0.,
            );
            self.text(
                soul,
                if c.input[5].is_empty() {
                    "灵魂设定   ›"
                } else {
                    "灵魂设定  ·  已设"
                },
                13.,
                500,
                INDIGO,
                1,
            );
            self.hit(soul, "cfg/soul", false);
        }
        self.sparkle(436., 88., 24.);
        self.text(rect(460., 65., 160., 43.), "编辑模型", 20., 620, INK, 0);
        self.text(
            rect(614., 68., 240., 38.),
            "自定义  ·  OpenAI 兼容",
            13.,
            450,
            MUTED,
            0,
        );
        self.closeButton(rect(984., 70., 33., 33.), "esc");
        self.round(rect(423., 119., 594., 1.), 0., 0x3e58871a, 0.);
        let c = &self.model.cfg.provider;
        for (x, id, label, on) in [
            (423., "cfg/enabled", "启用 Ask LifeOS", c.enabled),
            (732., "cfg/confirmText", "发送文字前确认", c.confirmText),
        ] {
            let row = rect(x, 129., 285., 34.);
            let track = rect(row.right - 42., 134., 42., 25.);
            self.text(rect(x, 129., 229., 34.), label, 14., 560, INK, 0);
            let fill = match (on, self.surface.hover == id) {
                (true, true) => 0x1269ebff,
                (true, false) => 0x2477f7ff,
                (false, true) => 0x94a8c6ff,
                (false, false) => 0xaab9cfff,
            };
            self.round(track, 13., fill, 0.);
            self.round(
                rect(
                    track.left + if on { 20. } else { 3. },
                    track.top + 3.,
                    19.,
                    19.,
                ),
                10.,
                0xffffffff,
                0.,
            );
            if editable {
                self.hit(row, id, false);
            }
        }
        let c = &self.model.cfg.provider;
        let policy = if c.confirmText {
            "发送文字前可核对模型和内容。手动添加的截图每次都需确认。"
        } else if c.tools {
            "直接发送问题、近期问答、回溯时间、应用、活动片段与检索文字。手动附图另确认。"
        } else {
            "问题与最近问答将直接发给此模型。手动附图仍需确认。"
        };
        self.text(rect(423., 164., 594., 22.), policy, 12.5, 400, MUTED, 0);
        let caption = |ui: &Self, y: f32, label: &str| {
            ui.text(rect(423., y, 410., 24.), label, 13.5, 520, INK, 0)
        };
        caption(self, 195., "接口地址");
        self.configField(rect(423., 224., 594., 41.), 0, "https://api.example.com/v1");
        caption(self, 278., "API Key");
        let c = &self.model.cfg.provider;
        let hasKey = c.hasKey;
        if hasKey || !c.input[1].is_empty() {
            let clear = rect(724., 277., 169., 25.);
            self.text(
                clear,
                if hasKey && c.input[1].is_empty() {
                    "移除密钥"
                } else {
                    "清空密钥"
                },
                12.,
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
            rect(423., 307., 470., 41.),
            1,
            if hasKey {
                "••••••••••••   已保存，输入以替换"
            } else {
                "粘贴密钥，无需认证时可留空"
            },
        );
        self.button(
            rect(903., 307., 114., 41.),
            "cfg/test",
            if self.model.cfg.provider.pending == "test" {
                "测试中…"
            } else {
                "测试连接"
            },
            false,
        );
        caption(self, 361., "模型名称");
        self.configField(rect(423., 390., 470., 41.), 2, "输入模型 ID 或从列表中选择");
        self.button(
            rect(903., 390., 114., 41.),
            "cfg/list",
            if self.model.cfg.provider.pending == "list" {
                "获取中…"
            } else {
                "获取模型"
            },
            false,
        );
        let c = &self.model.cfg.provider;
        let message = self.layout(&c.status, 12.5, 450, 586., 39., true);
        unsafe {
            let _ = message.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, 18., 14.);
            self.dc().DrawTextLayout(
                pt(424., 436.),
                &message,
                self.brush(if c.error { 0xb14134ff } else { 0x4866a4ff }),
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
        }
        self.round(rect(423., 478., 594., 1.), 0., 0x3d598b1d, 0.);
        if editable {
            self.button(
                rect(859., 487., 158., 34.),
                "cfg/memory",
                "记忆与上下文   ›",
                false,
            );
        }
        self.text(rect(423., 490., 250., 32.), "高级配置", 15., 600, INK, 0);
        let c = &self.model.cfg.provider;
        for (x, id, label, checked) in [
            (423., "cfg/tools", "工具调用", c.tools),
            (558., "cfg/vision", "图片输入", c.vision),
            (696., "cfg/thinking", "思考模式", c.thinking),
        ] {
            if self.surface.hover == id {
                self.round(rect(x - 7., 526., 108., 33.), 9., 0x4168df10, 0.);
            }
            let r = rect(x, 534., 17., 17.);
            self.round(r, 5., if checked { 0x3774faff } else { 0xffffffff }, 0.);
            if checked {
                self.line(x + 4., 542., x + 7., 545., 0xffffffff, 1.65);
                self.line(x + 7., 545., x + 13., 539., 0xffffffff, 1.65);
            } else {
                self.round(r, 5., 0x8295b57f, 1.1);
            }
            self.text(rect(x + 25., 526., 81., 33.), label, 13.5, 450, INK, 0);
            self.hit(rect(x - 4., 526., 108., 33.), id, false);
        }
        let c = &self.model.cfg.provider;
        let effort = rect(834., 524., 183., 37.);
        self.round(effort, 11., 0xffffffdc, 0.);
        self.round(effort, 11., 0x49619226, 1.);
        self.text(
            rect(839., 524., 148., 37.),
            &format!("思考强度    {}", EFFORT_NAMES[c.effort as usize]),
            13.,
            450,
            if c.thinking { INK } else { MUTED },
            1,
        );
        self.chevron(
            effort.right - 17.,
            effort.top + 19.,
            c.popup == "effort",
            0x627799ff,
        );
        self.hit(effort, "cfg/effort", true);
        for col in 0..2 {
            let x = 423. + 309. * col as f32;
            self.text(
                rect(x, 580., 280., 24.),
                if col != 0 {
                    "最大输出长度"
                } else {
                    "上下文长度"
                },
                13.5,
                520,
                INK,
                0,
            );
            self.text(
                rect(x + 157., 580., 126., 24.),
                "Tokens",
                12.,
                400,
                MUTED,
                2,
            );
            self.configField(rect(x, 612., 285., 41.), col + 3, "输入 token 数量");
            for n in 0..4 {
                let k = (if col != 0 { 8 } else { 32 }) << n;
                let choice = rect(x + 73. * n as f32, 662., 65., 30.);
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
        let c = &self.model.cfg.provider;
        if c.tools && c.vision {
            for (x, label, id, value, enabled) in [
                (
                    423.,
                    "查看历史画面",
                    "cfg/visual",
                    VISUAL_NAMES[c.visual as usize],
                    true,
                ),
                (
                    732.,
                    "清晰度",
                    "cfg/quality",
                    QUALITY_NAMES[c.quality as usize],
                    c.visual != 0,
                ),
            ] {
                let field = rect(x + 99., 707., 186., 36.);
                self.text(
                    rect(x, 707., 98., 36.),
                    label,
                    13.5,
                    520,
                    if enabled { INK } else { MUTED },
                    0,
                );
                let active = self.model.cfg.provider.popup == id[4..];
                self.round(
                    field,
                    11.,
                    if enabled { 0xffffffdc } else { 0xffffff65 },
                    0.,
                );
                self.round(
                    field,
                    11.,
                    if active {
                        0x7597ffff
                    } else if self.surface.hover == id && enabled {
                        0xaac3f7ff
                    } else {
                        0x49619226
                    },
                    1.,
                );
                self.text(
                    rect(field.left + 13., 707., 143., 36.),
                    value,
                    13.,
                    450,
                    if enabled { INK } else { MUTED },
                    0,
                );
                self.chevron(
                    field.right - 17.,
                    725.,
                    active,
                    if enabled { 0x627799ff } else { 0x96a4bdff },
                );
                if enabled {
                    self.hit(field, id, false);
                }
            }
        } else {
            let note = if c.vision {
                "可在对话中手动附图。启用「工具调用」后可设置历史画面权限。"
            } else {
                "启用「图片输入」和「工具调用」后，可允许模型按需查看历史画面。"
            };
            self.text(rect(424., 708., 592., 25.), note, 12.5, 400, MUTED, 0);
        }
        self.round(rect(423., 752., 594., 1.), 0., 0x4961921e, 0.);
        let c = &self.model.cfg.provider;
        let foot = if !c.tools {
            "已关闭工具调用，模型无法检索历史。"
        } else if !c.vision {
            "密钥仅在此电脑上加密保存。"
        } else if c.visual == 2 && c.plainHttp() {
            "范围内的画面可直接发送，HTTP 传输未加密。"
        } else if c.visual == 2 {
            "每轮可直接发送所选时段和屏幕内最多 6 张图。"
        } else if c.visual == 1 {
            "每轮提问先征得同意，再按需发送历史画面。"
        } else {
            "模型只能查看你手动附加的图片。"
        };
        self.text(
            rect(423., 778., 344., 36.),
            foot,
            12.5,
            450,
            if c.vision && c.tools && c.visual == 2 {
                0x8a531cff
            } else {
                MUTED
            },
            0,
        );
        self.button(rect(784., 776., 105., 41.), "cfg/cancel", "取消", false);
        let c = &self.model.cfg.provider;
        self.button(
            rect(900., 776., 117., 41.),
            if !c.loaded { "cfg/retry" } else { "cfg/save" },
            if !c.loaded {
                "重新读取"
            } else if c.saving {
                "保存中…"
            } else {
                "保存"
            },
            true,
        );
        self.configPopup();
    }
}
