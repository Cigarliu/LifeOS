use super::*;

const INK: u32 = 0x1b2c4aff;
const GRAY: u32 = 0x556b90ff;
const BLUE: u32 = 0x2562caff;
const RED: u32 = 0xac382dff;

fn stamp(ms: i64) -> String {
    if (1..32_503_680_000_000).contains(&ms) {
        format!("{}  {}", dayLabel(ms), clockLabel(ms, true))
    } else {
        "—".into()
    }
}

fn operation(id: &str) -> &'static str {
    match id {
        "get_status" => "查询状态",
        "get_timeline" => "查看时间线",
        "list_apps" => "列出应用",
        "read_moment" => "查看时刻文字",
        "search_history" => "检索历史",
        "open_moment" => "定位原画面",
        "get_screenshot" => "请求截图",
        "list_bookmarks" => "查找收藏",
        _ => "访问请求",
    }
}

impl Ui {
    // Keep permission details at native size on smaller displays when the
    // 640 px panel fits with a 24 px margin on each side.
    pub(in crate::ui) fn assistantZoom(&self) -> f32 {
        let fit = (self.surface.width.min(self.surface.height) as f32 / 688.).min(1.);
        (fit / self.surface.scale).max(1.)
    }
    fn assistantToggle(&mut self, r: Rect, id: &str, on: bool, enabled: bool) {
        let x = r.right - 42.;
        let y = (r.top + r.bottom - 25.) / 2.;
        let hot = enabled && self.surface.hover == id;
        let fill = match (on, hot) {
            (true, true) => 0x1269ebff,
            (true, false) => 0x2477f7ff,
            (false, true) => 0x94a8c6ff,
            _ => 0xaab9cfff,
        };
        self.round(rect(x, y, 42., 25.), 13., fill, 0.);
        self.round(
            rect(x + if on { 20. } else { 3. }, y + 3., 19., 19.),
            10.,
            0xffffffff,
            0.,
        );
        if enabled {
            self.hit(r, id, false)
        }
    }

    pub(in crate::ui) fn assistantPanel(&mut self) {
        let a = &self.model.cfg.links;
        let page = a.page;
        let busy = a.busy();
        let client = CLIENTS[a.index].1;
        if let Page::Revoke(all) = page {
            self.card(rect(462., 322., 516., 256.), "确认断开访问", true);
            let text = if all {
                "所有已配置的助手都将失去访问权限。".to_owned()
            } else {
                format!("{client} 将失去访问权限。")
            };
            self.text(rect(491., 397., 462., 26.), &text, 15., 550, INK, 0);
            self.text(
                rect(491., 434., 462., 25.),
                "已发送给助手的内容无法撤回。仍可重新连接。",
                13.,
                400,
                GRAY,
                0,
            );
            if busy {
                self.text(rect(491., 510., 455., 38.), "正在断开…", 14., 550, GRAY, 2);
            } else {
                self.button(rect(706., 510., 110., 38.), "mcp/back", "取消", false);
                self.button(rect(827., 510., 121., 38.), "mcp/confirm", "确认断开", true);
            }
            return;
        }
        let title = match page {
            Page::Scope => format!("{client} 的访问权限"),
            Page::Audit => "最近访问".into(),
            _ => "连接 AI 助手".into(),
        };
        self.card(rect(400., 130., 640., 640.), &title, true);
        self.line(428., 688., 1012., 688., 0x3a57932a, 1.);
        self.button(
            rect(428., 707., 105., 37.),
            "mcp/back",
            if page == Page::List {
                "返回设置"
            } else {
                "返回"
            },
            false,
        );
        match page {
            Page::List => self.assistantList(),
            Page::Scope => self.assistantScope(),
            Page::Audit => self.assistantLog(),
            _ => (),
        }
        let a = &self.model.cfg.links;
        let hint = match a.pending {
            "status" => "正在读取本机连接状态…",
            "connect" => "正在添加配置…",
            "copy" => "正在准备配置指令…",
            "" => a.issue.as_str(),
            _ => "正在更新…",
        };
        let (hint, warning) = if !hint.is_empty() {
            (hint, a.failed)
        } else if self.model.prefs.paused {
            ("记录已暂停，助手暂时无法查询。", true)
        } else if self.model.prefs.privacyBlocked {
            ("正在保护隐私，助手暂时无法查询。", true)
        } else if page == Page::Scope && !a.enabled {
            ("访问已关闭。返回并开启访问后可修改权限。", true)
        } else {
            ("", false)
        };
        if !hint.is_empty() {
            self.text(
                rect(429., 645., 582., 32.),
                &self.fitLabel(hint, 578., 13., 500),
                13.,
                500,
                if warning { RED } else { BLUE },
                0,
            );
        }
    }

    fn assistantList(&mut self) {
        let (ready, on, busy, any) = {
            let a = &self.model.cfg.links;
            (a.ready, a.enabled, a.busy(), a.any())
        };
        if !ready {
            self.text(
                rect(428., 200., 584., 32.),
                if busy {
                    "正在检查 AI 助手的访问状态"
                } else {
                    "暂时无法获取连接状态"
                },
                15.,
                500,
                GRAY,
                0,
            );
            if !busy {
                self.button(rect(876., 707., 136., 37.), "mcp/refresh", "重新加载", true)
            }
            return;
        }
        self.text(
            rect(774., 150., 145., 32.),
            if on {
                "允许访问"
            } else {
                "访问已关闭"
            },
            14.,
            500,
            if on { BLUE } else { GRAY },
            2,
        );
        self.assistantToggle(rect(925., 146., 51., 40.), "mcp/power", on, !busy);
        let detail = if !on && any {
            "已暂停所有访问。重新开启后，已配置的助手会恢复原有权限。"
        } else if !on {
            "打开右上角开关，再选择本机助手并设定可查询的内容。"
        } else {
            "使用助手已有的账号和模型，无需在 LifeOS 里填写密钥。"
        };
        self.text(rect(428., 188., 584., 26.), detail, 14., 450, GRAY, 0);
        self.round(rect(427., 231., 586., 340.), 17., 0xffffffc9, 0.);
        for (i, (_, label)) in CLIENTS.iter().enumerate() {
            let y = 231. + i as f32 * 68.;
            let grant = self.model.cfg.links.grant(i);
            let configured = grant.is_some();
            let other = i == CLIENTS.len() - 1;
            let (summary, color) = if let Some(row) = grant {
                let at = row["last"].num(0);
                if !on {
                    ("访问已暂停".into(), GRAY)
                } else if at > 0 {
                    (format!("最近访问   {}", stamp(at)), 0x15735eff)
                } else if other {
                    ("已授权范围 · 会话需确认".into(), BLUE)
                } else {
                    ("已配置 · 等待首次访问".into(), BLUE)
                }
            } else if other {
                ("每次连接需确认".into(), GRAY)
            } else {
                ("未配置".into(), GRAY)
            };
            if i > 0 {
                self.line(446., y, 993., y, 0x3a57931c, 1.);
            }
            self.text(rect(447., y + 17., 154., 34.), label, 15., 600, INK, 0);
            self.text(rect(610., y + 17., 258., 34.), &summary, 13., 450, color, 0);
            let r = rect(881., y + 16., 112., 36.);
            let action = if configured {
                "管理权限  ›"
            } else if other {
                "交给 AI 配置"
            } else {
                "连接  ›"
            };
            if (on || configured) && !busy {
                self.round(r, 11., 0xe8f0ffff, 0.);
                self.button(r, &format!("mcp/client/{i}"), action, false);
            } else {
                self.text(r, action, 13., 550, 0x98a9c6ff, 1);
            }
        }
        self.text(
            rect(429., 589., 582., 25.),
            "助手可以把结果发给它使用的模型。可随时关闭访问或单独断开。",
            13.,
            450,
            GRAY,
            0,
        );
        self.text(
            rect(429., 615., 582., 24.),
            "仅限本机只读查询。关闭访问会保留配置，断开会撤销授权。",
            13.,
            450,
            GRAY,
            0,
        );
        if !busy {
            if any {
                self.button(rect(548., 707., 106., 37.), "mcp/all", "全部断开", false);
            }
            self.button(
                rect(777., 707., 101., 37.),
                "mcp/refresh",
                "刷新状态",
                false,
            );
            self.button(
                rect(889., 707., 123., 37.),
                "mcp/audit",
                "最近访问  ›",
                false,
            );
        }
    }

    pub(in crate::ui) fn choice(
        &mut self,
        r: Rect,
        id: &str,
        text: &str,
        selected: bool,
        active: bool,
    ) {
        let hot = active && self.surface.hover == id;
        self.round(
            r,
            10.,
            if selected {
                0xe0edffff
            } else if hot {
                0xffffffff
            } else {
                0xffffffbd
            },
            0.,
        );
        if selected || hot {
            self.round(r, 10., if selected { 0x7ca6faff } else { 0xc6d7ffff }, 1.);
        }
        self.text(
            r,
            text,
            13.,
            if selected { 600 } else { 450 },
            if selected { BLUE } else { INK },
            1,
        );
        if active {
            self.hit(r, id, false)
        }
    }

    fn assistantScope(&mut self) {
        let a = &self.model.cfg.links;
        let d = a.draft.clone();
        let active = a.enabled && !a.busy();
        let other = a.index == CLIENTS.len() - 1;
        let configured = a.grant(a.index).is_some();
        let revoke = configured && !a.busy();
        self.text(
            rect(428., 188., 584., 27.),
            if other {
                "请把复制的指令发给助手。每次新连接需在本机确认，10 分钟后需重新确认。"
            } else if configured {
                "修改后请保存。断开访问会撤销该助手的权限。"
            } else {
                "确认后会将 LifeOS 添加到本机助手的配置。请在助手中重新加载工具。"
            },
            13.5,
            450,
            GRAY,
            0,
        );
        self.text(
            rect(428., 230., 580., 28.),
            &format!(
                "查询最近 {} 的应用活动  ·  范围随时间滚动",
                RANGES[d.range].1
            ),
            15.,
            600,
            INK,
            0,
        );
        for (i, (_, label)) in RANGES.iter().enumerate() {
            self.choice(
                rect(428. + i as f32 * 84., 266., 78., 35.),
                &format!("mcp/range/{i}"),
                label,
                d.range == i,
                active,
            );
        }
        self.text(rect(428., 321., 134., 36.), "屏幕范围", 14., 550, INK, 0);
        for (i, label) in SCREENS.iter().enumerate() {
            self.choice(
                rect(644. + i as f32 * 125., 321., 118., 36.),
                &format!("mcp/screen/{i}"),
                label,
                d.screen == i,
                active,
            );
        }
        self.text(rect(428., 375., 211., 41.), "仅限应用", 14., 550, INK, 0);
        let field = self.fieldFrame(
            rect(644., 375., APP_WIDTH, 41.),
            "mcp/app",
            self.model.editingAssistant(),
            active,
        );
        self.lineContent(
            field,
            "留空允许全部，或填写精确进程名",
            &d.app,
            self.model.editingAssistant(),
            None,
        );
        self.round(rect(427., 436., 586., 121.), 17., 0xffffffc9, 0.);
        self.line(446., 496., 993., 496., 0x3a57931c, 1.);
        for (i, (label, detail, id, on)) in [
            (
                "屏幕文字",
                "允许检索并补读匹配时刻的文字。",
                "mcp/ocr",
                d.ocr,
            ),
            (
                "收藏",
                "允许查找范围内的收藏时刻。",
                "mcp/stars",
                d.bookmarks,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let y = 436. + i as f32 * 60.;
            self.text(rect(447., y + 6., 408., 25.), label, 14., 600, INK, 0);
            self.text(rect(447., y + 30., 470., 24.), detail, 12.5, 450, GRAY, 0);
            self.assistantToggle(rect(931., y + 7., 62., 46.), id, on, active);
        }
        self.text(
            rect(428., 580., 584., 26.),
            "按前台应用筛选，文字与图片可能包含其他窗口。请只授权你信任的助手。",
            13.,
            500,
            GRAY,
            0,
        );
        self.text(
            rect(428., 607., 584., 26.),
            "截图或回看原画面时需单独确认。助手可能将查询结果发送给模型服务。",
            13.,
            450,
            GRAY,
            0,
        );
        if revoke {
            self.button(
                rect(548., 707., 112., 37.),
                "mcp/disconnect",
                "断开访问",
                false,
            );
        }
        if active {
            self.button(
                rect(851., 707., 161., 37.),
                "mcp/save",
                if other {
                    "授权并复制指令"
                } else if configured {
                    "保存权限"
                } else {
                    "授权并一键连接"
                },
                true,
            );
        }
    }

    fn assistantLog(&mut self) {
        let a = &self.model.cfg.links;
        self.text(
            rect(428., 188., 584., 26.),
            "显示本次运行最近 32 条访问，不显示查询内容。退出 LifeOS 后清空。",
            13.5,
            450,
            GRAY,
            0,
        );
        self.round(rect(427., 230., 586., 401.), 17., 0xffffffc9, 0.);
        if a.recent.is_empty() {
            self.text(
                rect(428., 402., 584., 36.),
                if a.busy() {
                    "正在读取…"
                } else {
                    "还没有访问记录"
                },
                16.,
                550,
                GRAY,
                1,
            );
        } else {
            for (i, row) in a
                .recent
                .iter()
                .skip(a.page_index * PER_PAGE)
                .take(PER_PAGE)
                .enumerate()
            {
                let y = 235. + i as f32 * 56.;
                if i > 0 {
                    self.line(446., y, 993., y, 0x3a57931c, 1.);
                }
                let name = CLIENTS
                    .iter()
                    .find(|c| row["client"] == c.0)
                    .map_or("其他", |c| c.1);
                self.text(
                    rect(447., y + 10., 172., 36.),
                    &stamp(row["at"].num(0)),
                    13.,
                    450,
                    GRAY,
                    0,
                );
                self.text(rect(628., y + 10., 131., 36.), name, 14., 550, INK, 0);
                self.text(
                    rect(769., y + 10., 140., 36.),
                    operation(row["tool"].as_str().unwrap_or_default()),
                    13.5,
                    500,
                    INK,
                    0,
                );
                let ok = row["ok"] == true;
                self.text(
                    rect(917., y + 10., 76., 36.),
                    if !ok {
                        "未完成"
                    } else if row["tool"] == "open_moment" {
                        "已提交"
                    } else {
                        "成功"
                    },
                    13.,
                    550,
                    if ok { 0x16745cff } else { RED },
                    2,
                );
            }
        }
        let (index, pages, busy) = (a.page_index, a.pages(), a.busy());
        if !busy {
            self.button(rect(546., 707., 99., 37.), "mcp/refresh", "刷新", false);
            if index > 0 {
                self.button(rect(747., 707., 88., 37.), "mcp/prev", "上一页", false)
            }
            if index + 1 < pages {
                self.button(rect(923., 707., 89., 37.), "mcp/next", "下一页", false)
            }
            self.text(
                rect(835., 707., 88., 37.),
                &format!("{} / {}", index + 1, pages),
                13.,
                500,
                GRAY,
                1,
            );
        }
    }
}
