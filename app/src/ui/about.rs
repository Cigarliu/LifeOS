//! The host owns persisted settings, network requests and verified packages.
//! This view only edits a draft and sends actions for the current package.
use super::*;
use serde::Deserialize;

fn revision() -> Option<&'static str> {
    option_env!("LIFEOS_COMMIT")
        .filter(|s| s.len() == 40 && s.bytes().all(|c| c.is_ascii_hexdigit()))
        .map(|s| &s[..12])
}

#[derive(Clone, Copy, Default, PartialEq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
enum Status {
    #[default]
    Loading,
    Idle,
    Checking,
    Current,
    Available,
    Downloading,
    Ready,
    Installing,
    Error,
}

#[derive(Clone, Default, serde::Deserialize)]
struct Snapshot {
    status: Status,
    installed: bool,
    auto: bool,
    mirror: String,
    #[serde(default)]
    autoDownload: bool,
    #[serde(default)]
    idle: bool,
    #[serde(default)]
    idleBlocked: bool,
    #[serde(default)]
    route: String,
    #[serde(default)]
    routes: Vec<String>,
    #[serde(default)]
    source: String,
    #[serde(default)]
    bytes: u64,
    #[serde(default)]
    version: String,
    #[serde(default)]
    message: String,
    #[serde(default)]
    progress: u8,
    #[serde(default)]
    notes: String,
}

#[derive(Default, Clone)]
pub(super) struct About {
    latest: Snapshot,
    auto: bool,
    autoDownload: bool,
    idle: bool,
    route: String,
    pub mirror: String,
    saving: bool,
    pub issue: String,
    fromSettings: bool,
    pub choosing: bool,
    confirm: Option<String>,
}

impl About {
    fn sync(&mut self, s: &Snapshot) {
        self.auto = s.auto;
        self.autoDownload = s.autoDownload;
        self.idle = s.idle;
        self.route.clone_from(&s.route);
        self.mirror.clone_from(&s.mirror);
    }

    fn sameOptions(&self, s: &Snapshot) -> bool {
        self.auto == s.auto
            && self.idle == s.idle
            && self.autoDownload == s.autoDownload
            && self.route == s.route
    }
    fn dirty(&self) -> bool {
        !self.sameOptions(&self.latest) || self.mirror != self.latest.mirror
    }

    fn busy(&self) -> bool {
        use Status::*;
        self.saving
            || matches!(
                self.latest.status,
                Loading | Checking | Downloading | Installing
            )
    }

    fn canInstall(&self) -> bool {
        self.latest.status == Status::Ready
            && !self.latest.version.is_empty()
            && !self.saving
            && !self.dirty()
    }
    fn primary(&self) -> Option<(&'static str, &'static str)> {
        use Status::*;
        Some(match self.latest.status {
            Idle | Current => ("about/check", "检查更新"),
            Error if !self.latest.version.is_empty() => ("about/download", "重试下载"),
            Error => ("about/check", "重新检查"),
            Available if self.latest.installed => ("about/download", "下载安装包"),
            Available => ("about/download", "下载绿色版"),
            Ready if !self.latest.version.is_empty() => ("about/install", "安装新版本"),
            _ => return None,
        })
    }

    fn request(&self, action: &str) {
        // Only Save may include the contents of an unsaved editor.
        let s = &self.latest;
        let (auto, autoDownload, idle, route, mirror) = if action == "save" {
            (
                self.auto,
                self.autoDownload,
                self.idle,
                self.route.as_str(),
                self.mirror.trim(),
            )
        } else {
            (
                s.auto,
                s.autoDownload,
                s.idle,
                s.route.as_str(),
                s.mirror.as_str(),
            )
        };
        send(
            json!({"cmd":"update","action":action,"auto":auto,"autoDownload":autoDownload,
            "idle":idle,"mirror":mirror,"route":route,"version":s.version})
            .to_string(),
        );
    }

    fn choices(&self) -> impl Iterator<Item = &str> {
        ["auto", "direct"]
            .into_iter()
            .chain(self.latest.routes.iter().map(String::as_str))
            .chain(["custom"])
    }
}

impl Model {
    pub(super) fn editingMirror(&self) -> bool {
        self.sheet == "about" && self.focus == "about/mirror" && self.about.route == "custom"
    }

    pub(super) fn aboutMessage(&mut self, value: &Value) {
        let editing = self.editingMirror();
        let a = &mut self.about;
        let mut next = Snapshot::deserialize(value).unwrap_or_else(|_| Snapshot {
            status: Status::Error,
            message: "无法读取更新信息，请重试。".into(),
            ..a.latest.clone()
        });
        if next.route.is_empty() {
            next.route = if next.mirror.is_empty() {
                "auto"
            } else {
                "custom"
            }
            .into();
        }
        // Keep the badge current even when a different panel owns keyboard
        // focus and scrolling. Never overwrite a draft on an unrelated reply.
        if self.sheet == "about" {
            let saved = a.saving
                && a.sameOptions(&next)
                && crate::updater::prefix(&a.mirror).is_ok_and(|url| url == next.mirror);
            if (!a.dirty() && !editing) || saved {
                a.sync(&next);
            }
            if a.latest.notes != next.notes || a.latest.version != next.version {
                self.scroll = 0;
                self.scrollMax = 0;
            }
            if a.confirm.is_some()
                && (next.status != Status::Ready
                    || next.version != a.latest.version
                    || next.installed != a.latest.installed)
            {
                a.confirm = None;
                self.focus.clear();
            }
        }
        a.saving = false;
        a.latest = next;
        if a.busy() {
            a.choosing = false;
        }
    }

    fn leaveAbout(&mut self) {
        let settings = self.about.fromSettings;
        self.sheet = if settings { "settings" } else { "-" }.into();
        if settings {
            self.focus = "about/open".into();
        }
        self.about = About {
            latest: std::mem::take(&mut self.about.latest),
            ..Default::default()
        };
        self.caret = utf16_len(&self.ask.chatDraft);
        self.scroll = 0;
        self.scrollMax = 0;
    }

    pub(super) fn aboutAction(&mut self, op: &str) {
        use Status::*;
        let open = self.sheet == "settings" && op == "about/open";
        let badge = self.sheet == "-" && op == "about/badge";
        if (open || badge) && !self.prefs.watch && self.picker == "-" {
            self.sheet = "about".into();
            self.player.playing = false;
            self.scroll = 0;
            self.scrollMax = 0;
            self.selecting = false;
            self.composition.clear();
            self.pendingHigh = 0;
            let latest = std::mem::take(&mut self.about.latest);
            let mut a = About {
                fromSettings: open,
                ..Default::default()
            };
            a.sync(&latest);
            a.latest = latest;
            if badge && a.canInstall() {
                a.confirm = Some(a.latest.version.clone());
                self.focus = "about/later".into();
            }
            a.request("list");
            self.about = a;
            return;
        }
        if self.sheet != "about" {
            return;
        }
        self.selecting = false;
        self.pendingHigh = 0;
        self.composition.clear();
        let a = &mut self.about;
        if a.choosing {
            let selection = op
                .strip_prefix("about/route/")
                .filter(|key| a.choices().any(|v| v == *key));
            if let Some(key) = selection {
                a.route = key.into();
                a.issue.clear();
                if key != "custom" {
                    // Keep a previously saved URL, never submit a hidden, invalid draft.
                    a.mirror.clone_from(&a.latest.mirror);
                }
            }
            a.choosing = false;
            self.focus = "about/routes".into();
            return;
        }
        if let Some(version) = &a.confirm {
            match op {
                "esc" | "about/details" => {
                    a.confirm = None;
                    self.focus = "about/install".into();
                }
                "about/later" => {
                    a.request("later");
                    self.leaveAbout();
                }
                "about/confirm" if a.canInstall() && version == &a.latest.version => {
                    a.confirm = None;
                    a.latest.status = Installing;
                    a.request("install");
                }
                _ => (),
            }
            return;
        }
        match op {
            "esc" | "about/back" => self.leaveAbout(),
            "about/project" => a.request("project"),
            "about/commit" if revision().is_some() => a.request("commit"),
            "about/release" => a.request("release"),
            "about/folder" if a.latest.status == Ready => a.request("folder"),
            "about/later"
                if !a.dirty() && matches!(a.latest.status, Available | Downloading | Ready) =>
            {
                a.request("later");
                self.leaveAbout();
            }
            _ if a.busy() => (),
            "about/mirror" if a.route == "custom" => {
                self.focus = op.into();
                self.caret = utf16_len(&a.mirror);
            }
            "about/routes" => {
                a.choosing = true;
                self.focus = format!("about/route/{}", a.route);
            }
            "about/auto" => {
                self.focus = op.into();
                a.auto = !a.auto;
                if !a.auto {
                    a.autoDownload = false;
                    a.idle = false;
                }
            }
            "about/autoDownload" if a.auto => {
                self.focus = op.into();
                a.autoDownload = !a.autoDownload;
            }
            "about/idle" if a.auto => {
                self.focus = op.into();
                a.idle = !a.idle;
            }
            "about/save" if a.dirty() => {
                if let Err(message) = crate::updater::prefix(&a.mirror).and_then(|url| {
                    if a.route == "custom" && url.is_empty() {
                        Err("请填写可信的 HTTPS 镜像前缀。".into())
                    } else {
                        Ok(url)
                    }
                }) {
                    a.issue = message;
                    self.focus = "about/mirror".into();
                    self.caret = utf16_len(&a.mirror);
                    return;
                }
                a.saving = true;
                a.issue.clear();
                a.request("save");
            }
            _ if !a.dirty() && a.primary().is_some_and(|(id, _)| id == op) => {
                a.latest.message.clear();
                a.issue.clear();
                match op {
                    "about/check" => {
                        a.latest.status = Checking;
                        a.latest.notes.clear();
                        a.latest.version.clear();
                        a.latest.source.clear();
                        self.scroll = 0;
                        self.scrollMax = 0;
                        a.request("check");
                    }
                    "about/download" => {
                        a.latest.status = Downloading;
                        a.latest.progress = 0;
                        a.latest.source.clear();
                        a.request("download");
                    }
                    "about/install" if a.canInstall() => {
                        a.confirm = Some(a.latest.version.clone());
                        self.focus = "about/later".into();
                    }
                    _ => (),
                }
            }
            _ => (),
        }
    }
}

fn routeName(route: &str) -> &str {
    match route {
        "auto" | "" => "自动选择",
        "direct" => "直连 GitHub",
        "custom" => "自定义镜像",
        host => host,
    }
}

impl Ui {
    pub(super) fn updateBadge(&mut self) {
        use Status::*;
        // Search result navigation owns this same stretch of the title bar.
        if self.model.resultsView.saved.valid {
            return;
        }
        let s = &self.model.about.latest;
        let progress = s.progress.min(99);
        let (label, color, icon) = match s.status {
            Available => (format!("发现新版本  v{}", s.version), INDIGO, "latest"),
            Downloading => (format!("下载更新  {progress}%"), INDIGO, "latest"),
            Ready => ("安装新版本".into(), 0x175dbbff, "check"),
            Installing => ("准备安装…".into(), INDIGO, "clock"),
            Checking => ("检查更新中…".into(), INDIGO, "retry"),
            Error => ("更新未完成".into(), 0xa54b2eff, "retry"),
            _ => (format!("v{}", env!("CARGO_PKG_VERSION")), 0x39547eff, ""),
        };
        let label = self.fitLabel(&label, 218., 13., 550);
        let active = !icon.is_empty();
        let w = self.measure(&label, 13., 550).ceil() + if active { 48. } else { 24. };
        let r = rect(174., 26., w, 32.);
        self.round(
            r,
            16.,
            if self.surface.hover == "about/badge" {
                0xfffffff8
            } else if active {
                0xffffffd4
            } else {
                0xffffff68
            },
            0.,
        );
        if active {
            self.askIcon(194., 42., icon, color);
        }
        if s.status == Downloading {
            self.progress(209., 51., w - 49., 3., progress);
        }
        let left = if active { 209. } else { 186. };
        self.text(
            rect(
                left,
                if s.status == Downloading { 23. } else { 26. },
                r.right - left,
                32.,
            ),
            &label,
            13.,
            550,
            color,
            0,
        );
        self.hit(r, "about/badge", false);
    }

    fn progress(&self, x: f32, y: f32, w: f32, h: f32, n: u8) {
        self.round(rect(x, y, w, h), h / 2., 0xc3d5f6ff, 0.);
        if n > 0 {
            self.round(rect(x, y, w * n as f32 / 100., h), h / 2., 0x236ef6ff, 0.);
        }
    }

    fn installPrompt(&mut self) {
        let s = &self.model.about.latest;
        let title = format!("现在更新到 LifeOS v{}？", s.version);
        let installed = s.installed;
        let detail = if installed {
            "请先保存工作。LifeOS 将退出，自动安装新版本并重新启动。"
        } else {
            "LifeOS 将退出，替换绿色版程序并重新启动。请先保存工作。"
        };
        self.card(
            rect(456., 320., 528., 260.),
            &self.fitLabel(&title, 435., 19., 620),
            true,
        );
        self.text(rect(484., 384., 472., 28.), detail, 14., 450, INK, 0);
        self.round(rect(484., 426., 472., 62.), 13., 0xffeedbff, 0.);
        self.text(
            rect(500., 431., 440., 26.),
            "更新期间会中断屏幕采集",
            14.,
            600,
            0x91431bff,
            0,
        );
        self.text(
            rect(500., 456., 440., 24.),
            "恢复采集前的画面不会记录。选择“稍后”可暂缓本次自动更新。",
            13.,
            400,
            0x85502aff,
            0,
        );
        self.button(
            rect(484., 515., 112., 38.),
            "about/details",
            "查看更新详情",
            false,
        );
        self.button(rect(706., 515., 96., 38.), "about/later", "稍后", false);
        self.button(
            rect(814., 515., 142., 38.),
            "about/confirm",
            if installed {
                "退出并安装"
            } else {
                "退出并更新"
            },
            true,
        );
    }

    // Keep a readable 1:1 type size on small screens when the card fits.
    // The shared sheet transform also maps the hit rectangles.
    pub(super) fn aboutZoom(&self) -> f32 {
        let fit = (self.surface.height as f32 / 782.)
            .min(self.surface.width as f32 / 658.)
            .min(1.);
        (fit / self.surface.scale).max(1.)
    }

    fn aboutLink(&mut self, r: Rect, key: &str, label: &str) {
        self.hit(r, key, true);
        self.text(
            r,
            label,
            13.,
            450,
            if self.surface.hover == key {
                INDIGO
            } else {
                0x3c6094ff
            },
            1,
        );
    }

    // Six complete DirectWrite rows. Use the post-wrap line count and move
    // the layout by full baselines, including the very last page.
    fn updateNotes(&mut self, y: f32, notes: &str) {
        const ROW: f32 = 21.;
        const ROWS: i32 = 6;
        let r = rect(449., y, 542., ROW * ROWS as f32);
        let lines = self.layout(notes, 14.5, 400, 532., 60000., true);
        unsafe {
            lines
                .SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, ROW, 16.)
                .unwrap();
        }
        let count = self.textMetrics(&lines).lineCount as i32;
        self.model.scrollMax = (count - ROWS).max(0);
        self.model.scroll = self.model.scroll.clamp(0, self.model.scrollMax);
        self.clip(r);
        self.drawAskLayout(
            r.left,
            r.top - ROW * self.model.scroll as f32,
            &lines,
            0x283954ff,
        );
        self.unclip();
        if self.model.scrollMax > 0 {
            let h = r.bottom - r.top;
            let thumb = (h * ROWS as f32 / count as f32).max(12.);
            let offset = (h - thumb) * self.model.scroll as f32 / self.model.scrollMax as f32;
            self.round(
                rect(r.right - 3., r.top + offset, 3., thumb),
                1.5,
                0x37477766,
                0.,
            );
        }
    }

    pub(super) fn aboutPanel(&mut self) {
        if self.model.about.confirm.is_some() {
            self.installPrompt();
            return;
        }
        let a = &self.model.about;
        let s = &a.latest;
        let extra = if s.notes.trim().is_empty() { 0. } else { 166. };
        let custom = if a.route == "custom" { 56. } else { 0. };
        let h = 536. + extra + custom;
        let y = (900. - h) / 2.;
        let kind = match s.status {
            Status::Loading => "读取中…",
            _ if s.installed => "安装版",
            _ => "绿色版",
        };
        self.card(rect(403., y, 634., h), "关于 LifeOS", true);
        self.text(
            rect(606., y + 12., 371., 30.),
            "© 2026 Cigarliu 与 LifeOS 贡献者",
            12.,
            450,
            MUTED,
            2,
        );
        self.aboutLink(
            rect(698., y + 60., 114., 34.),
            "about/project",
            "GitHub 项目  ↗",
        );
        self.text(
            rect(431., y + 60., 267., 34.),
            &format!(
                "v{}    ·    Windows x64    ·    {kind}",
                env!("CARGO_PKG_VERSION")
            ),
            15.,
            550,
            INK,
            0,
        );
        let commit = rect(813., y + 60., 196., 34.);
        if let Some(hash) = revision() {
            self.aboutLink(commit, "about/commit", &format!("提交  {hash}  ↗"));
        } else {
            self.text(commit, "本地构建 · 未记录提交号", 13., 450, MUTED, 2);
        }
        self.updatePanel(y + 110., extra);
        self.updatePreferences(y + 266. + extra, custom);
    }

    fn updatePanel(&mut self, y: f32, extra: f32) {
        use Status::*;
        let a = &self.model.about;
        let s = &a.latest;
        let status = s.status;
        let title = match status {
            Loading => "正在读取更新设置…".into(),
            Idle => "版本更新".into(),
            Checking => "正在检查更新…".into(),
            Current => "已是最新版本".into(),
            Available => format!("发现新版本 v{}", s.version),
            Downloading => format!("正在下载 v{}", s.version),
            Ready => format!("v{} 已就绪", s.version),
            Installing => "正在准备安装…".into(),
            Error if !s.version.is_empty() => format!("下载 v{} 失败", s.version),
            Error => "更新未完成".into(),
        };
        let source = if s.source.is_empty() {
            routeName(&s.route)
        } else {
            &s.source
        };
        let size = if s.bytes > 0 {
            format!("    ·    {:.1} MiB", s.bytes as f64 / 1048576.)
        } else {
            String::new()
        };
        let detail = match status {
            Checking if s.source.is_empty() && s.route == "auto" => "正在选择可用线路…".into(),
            Checking => format!("正在通过 {source} 检查稳定版本…"),
            Downloading => format!("下载来源    {source}{size}    ·    关闭窗口后仍会继续下载"),
            Ready if s.idleBlocked => "本次运行已暂缓自动安装，你仍可手动安装。".into(),
            Ready => format!("大小和 SHA-256 校验通过{size}    ·    安装期间会中断屏幕采集"),
            Available => format!(
                "{}更新包{size}    ·    下载后将自动校验文件",
                if s.installed {
                    "安装版"
                } else {
                    "绿色版"
                }
            ),
            Installing => "即将退出 LifeOS，更新期间会中断屏幕采集。".into(),
            _ if !s.message.is_empty() => s.message.clone(),
            Error => "请检查网络连接和下载来源，或在 GitHub 发布页手动下载。".into(),
            _ => "从 GitHub Releases 检查适用于本机的稳定版本。".into(),
        };
        let deferred = s.idleBlocked;
        let idle = s.idle;
        let notes = s.notes.clone();
        let progress = s.progress.min(99);
        let blocked = a.dirty() || a.saving;
        let primary = a.primary();
        let color = if status == Error { 0xa44726ff } else { INK };
        self.round(
            rect(431., y, 578., 141. + extra),
            16.,
            if status == Error {
                0xffefe8ff
            } else {
                0xe7effff0
            },
            0.,
        );
        self.text(
            rect(449., y + 12., 385., 36.),
            &self.fitLabel(&title, 385., 17., 600),
            17.,
            600,
            color,
            0,
        );
        self.text(
            rect(449., y + 50., 542., 26.),
            &self.fitLabel(&detail, 542., 13.5, 450),
            13.5,
            450,
            0x4e6283ff,
            0,
        );
        if let Some((id, label)) = primary {
            let button = rect(851., y + 13., 140., 36.);
            if blocked {
                self.round(button, 11., 0xd7e2f7ff, 0.);
                self.text(button, label, 13., 550, MUTED, 1);
            } else {
                self.button(button, id, label, true);
            }
        }
        if status == Downloading {
            self.text(
                rect(851., y + 12., 140., 36.),
                &format!("{progress}%"),
                17.,
                600,
                INDIGO,
                2,
            );
            self.progress(449., y + 81., 542., 6., progress);
        }
        if extra > 0. {
            self.text(rect(449., y + 92., 542., 24.), "更新日志", 14., 600, INK, 0);
            self.updateNotes(y + 122., &notes);
        }
        let footer = y + extra + 96.;
        self.aboutLink(
            rect(440., footer, 120., 31.),
            "about/release",
            "GitHub 发布页  ↗",
        );
        if status == Ready {
            self.button(
                rect(574., footer, 121., 31.),
                "about/folder",
                "打开下载目录",
                false,
            );
        }
        if !blocked && !deferred && matches!(status, Available | Downloading | Ready) {
            self.button(
                rect(897., footer, 94., 31.),
                "about/later",
                match status {
                    Downloading if idle => "暂缓安装",
                    Downloading => "后台下载",
                    _ => "稍后",
                },
                false,
            );
        }
    }

    fn updatePreferences(&mut self, y: f32, custom: f32) {
        let a = &self.model.about;
        let enabled = !a.busy();
        let auto = a.auto;
        let download = if !a.autoDownload && a.idle {
            "平时不下载，空闲安装时会下载"
        } else {
            "发现新版本后在后台下载并校验"
        };
        let idle = if a.idle {
            "锁屏或暂停采集，连续 5 分钟无输入后安装"
        } else {
            "开启后，仅在锁屏或暂停采集且空闲 5 分钟时安装"
        };
        for (i, (label, hint, key, on)) in [
            (
                "自动检查更新",
                "启动后检查，此后每 6 小时检查一次",
                "about/auto",
                auto,
            ),
            (
                "自动下载更新",
                download,
                "about/autoDownload",
                a.autoDownload,
            ),
            ("空闲时自动安装", idle, "about/idle", a.idle),
        ]
        .into_iter()
        .enumerate()
        {
            let top = y + i as f32 * 41.;
            let canEdit = enabled && (auto || i == 0);
            if canEdit {
                self.hit(rect(425., top, 590., 38.), key, true);
            }
            self.text(
                rect(431., top, 137., 38.),
                label,
                14.5,
                550,
                if canEdit { INK } else { MUTED },
                0,
            );
            self.text(rect(572., top, 382., 38.), hint, 13., 400, MUTED, 0);
            self.round(
                rect(967., top + 7., 42., 24.),
                12.,
                match (on, canEdit) {
                    (true, true) => 0x2176f7ff,
                    (true, false) => 0x80aaf2ff,
                    (false, true) => 0xa6b6ceff,
                    _ => 0xd0d9e8ff,
                },
                0.,
            );
            self.round(
                rect(if on { 988. } else { 970. }, top + 10., 18., 18.),
                9.,
                0xffffffff,
                0.,
            );
        }
        self.line(431., y + 127., 1009., y + 127., 0x415f971f, 1.);
        let top = y + 141.;
        self.text(rect(431., top, 130., 38.), "下载来源", 14.5, 550, INK, 0);
        let menu = rect(739., top, 270., 38.);
        if enabled {
            let field = self.fieldFrame(menu, "about/routes", false, true);
            let a = &self.model.about;
            self.text(
                field,
                &self.fitLabel(routeName(&a.route), 219., 14., 500),
                14.,
                500,
                INK,
                0,
            );
            self.chevron(988., top + 19., a.choosing, MUTED);
        } else {
            self.text(
                menu,
                &format!("{}    ·    暂不可更改", routeName(&self.model.about.route)),
                13.5,
                450,
                MUTED,
                2,
            );
        }
        self.text(
            rect(572., top, 161., 38.),
            "检查版本和下载更新包",
            13.,
            400,
            MUTED,
            0,
        );
        if custom > 0. && !enabled {
            self.text(
                rect(431., top + 49., 578., 41.),
                &self.fitLabel(&self.model.about.mirror, 578., 13.5, 400),
                13.5,
                400,
                MUTED,
                0,
            );
        } else if custom > 0. {
            let active = self.model.editingMirror();
            let field = self.fieldFrame(
                rect(431., top + 49., 578., 41.),
                "about/mirror",
                active,
                enabled,
            );
            self.lineContent(
                field,
                "HTTPS 镜像前缀，例如 https://mirror.example.com/",
                &self.model.about.mirror,
                active,
                None,
            );
        }
        let a = &self.model.about;
        let hint = if !a.issue.is_empty() {
            a.issue.as_str()
        } else if a.saving {
            "正在保存…"
        } else if a.choosing || !matches!(a.route.as_str(), "auto" | "direct") {
            "仅使用可信的 HTTPS 镜像。镜像会收到更新清单和安装包地址。"
        } else if a.dirty() {
            "保存后生效，按 Esc 放弃本次更改。"
        } else if a.idle && !a.latest.idleBlocked {
            "只在托盘后台且无任务时自动安装。安装会中断采集。"
        } else if a.route == "direct" {
            "直接从 GitHub 下载更新包。"
        } else {
            "自动选择直连或内置镜像。镜像会收到更新清单和安装包地址。"
        };
        let footer = y + 206. + custom;
        self.text(
            rect(431., footer, 449., 38.),
            &self.fitLabel(hint, 449., 13., 450),
            13.,
            450,
            if a.issue.is_empty() {
                MUTED
            } else {
                0xac4525ff
            },
            0,
        );
        let button = rect(890., footer, 119., 38.);
        if a.dirty() && enabled {
            self.button(button, "about/save", "保存设置", true);
        } else {
            let title = if a.fromSettings && !a.latest.idleBlocked {
                "返回设置"
            } else {
                "关闭"
            };
            self.button(button, "about/back", title, false);
        }
        if self.model.about.choosing {
            self.routePopup(menu);
        }
    }

    fn routePopup(&mut self, menu: Rect) {
        let choices: Vec<_> = self.model.about.choices().map(str::to_owned).collect();
        let h = choices.len() as f32 * 36. + 12.;
        let y = menu.top - h - 6.;
        let r = rect(menu.left, y, 270., h);
        self.shadow(r, 15.);
        self.round(r, 15., 0xfafcffff, 0.);
        self.surface.hits.clear();
        for (i, key) in choices.iter().enumerate() {
            let row = rect(r.left + 6., y + 6. + i as f32 * 36., 258., 36.);
            let selected = key == &self.model.about.route;
            if selected {
                self.round(row, 9., 0xe8efffff, 0.);
            }
            let label = if matches!(key.as_str(), "auto" | "direct" | "custom") {
                routeName(key).to_owned()
            } else {
                format!("内置镜像    {key}")
            };
            self.hit(row, &format!("about/route/{key}"), true);
            self.text(
                rect(row.left + 12., row.top, 212., 36.),
                &self.fitLabel(&label, 212., 13.5, 500),
                13.5,
                500,
                if selected { INDIGO } else { INK },
                0,
            );
            if selected {
                self.askIcon(row.right - 18., row.top + 18., "check", INDIGO);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(action: &str) -> Value {
        let Some(Effect::Send(input)) = COMMANDS.with_borrow_mut(VecDeque::pop_front) else {
            panic!("missing {action}")
        };
        let value: Value = serde_json::from_str(&input).unwrap();
        assert_eq!(value["cmd"], "update");
        assert_eq!(value["action"], action);
        assert!(COMMANDS.with_borrow(VecDeque::is_empty));
        value
    }

    fn snapshot(m: &mut Model, status: &str, installed: bool) {
        m.update(&json!({"type":"update","update":{
            "status":status,"installed":installed,"auto":false,"mirror":"","version":if matches!(status,"idle"|"current"|"checking"|"error"){""}else{"2.0.0"}
        }}))
    }

    fn open(m: &mut Model, installed: bool) {
        COMMANDS.with_borrow_mut(VecDeque::clear);
        m.sheet = "settings".into();
        m.act("about/open", 0);
        assert!(m.modal() && m.sheet == "about");
        let request = command("list");
        assert_eq!(request["auto"], false);
        m.act("about/check", 0);
        assert!(COMMANDS.with_borrow(VecDeque::is_empty));
        snapshot(m, "idle", installed);
    }

    #[test]
    fn retry_and_update_require_distinct_user_actions_and_ready_package() {
        for installed in [true, false] {
            let mut m = Model::default();
            open(&mut m, installed);
            for status in ["idle", "error", "current"] {
                snapshot(&mut m, status, installed);
                m.act("about/check", 0);
                m.act("about/check", 0);
                m.act("about/download", 0);
                m.act("about/install", 0);
                command("check");
            }
            snapshot(&mut m, "available", installed);
            let label = m.about.primary().unwrap().1;
            assert_eq!(
                label,
                if installed {
                    "下载安装包"
                } else {
                    "下载绿色版"
                }
            );
            m.act("about/install", 0);
            m.act("about/folder", 0);
            m.act("about/download", 0);
            m.act("about/download", 0);
            command("download");
            snapshot(&mut m, "downloading", installed);
            m.act("about/install", 0);
            snapshot(&mut m, "ready", installed);
            assert!(COMMANDS.with_borrow(VecDeque::is_empty));
            m.act("about/folder", 0);
            command("folder");
            m.act("about/install", 0);
            m.act("about/install", 0);
            assert!(COMMANDS.with_borrow(VecDeque::is_empty));
            m.act("about/confirm", 0);
            m.act("about/confirm", 0);
            assert_eq!(command("install")["version"], "2.0.0");
        }
    }

    #[test]
    fn badge_confirmation_binds_version_and_later_never_installs() {
        COMMANDS.with_borrow_mut(VecDeque::clear);
        let mut m = Model::default();
        m.scroll = 4;
        snapshot(&mut m, "ready", false);
        assert_eq!(m.scroll, 4);
        m.act("about/badge", 0);
        command("list");
        assert_eq!(m.focus, "about/later");
        m.update(&json!({"type":"update","update":{
            "status":"ready","installed":false,"auto":false,"mirror":"","version":"2.0.1"
        }}));
        m.act("about/confirm", 0);
        assert!(m.about.confirm.is_none() && COMMANDS.with_borrow(VecDeque::is_empty));
        m.act("about/install", 0);
        m.act("about/later", 0);
        assert_eq!(command("later")["version"], "2.0.1");
        assert_eq!(m.sheet, "-");
    }

    #[test]
    fn switching_sources_discards_hidden_edits_and_retries_the_package() {
        let mut m = Model::default();
        open(&mut m, false);
        m.update(&json!({"type":"update","update":{
            "status":"error","installed":false,"auto":true,"autoDownload":true,
            "route":"auto","routes":["fastgit.cc","gh.gh-proxy.cn","wget.la"],
            "mirror":"https://example.com/","version":"2.0.0"
        }}));
        m.act("about/routes", 0);
        m.act("about/route/custom", 0);
        assert_eq!(m.about.mirror, "https://example.com/");
        m.about.mirror = "http://bad.example".into();
        m.act("about/routes", 0);
        m.act("about/route/auto", 0);
        assert_eq!(m.about.mirror, "https://example.com/");
        m.act("about/download", 0);
        assert_eq!(command("download")["version"], "2.0.0");
    }

    #[test]
    fn reject_invalid_prefix_and_preserve_unsaved_input_during_background_checks() {
        let mut ui = Ui::default();
        open(&mut ui.model, false);
        ui.model.act("about/auto", 0);
        ui.model.act("about/routes", 0);
        ui.model.act("about/route/custom", 0);
        ui.model.act("about/mirror", 0);
        for value in [
            "http://mirror.example/",
            "https://guest@mirror.example/",
            "https://mirror.example/?q=a",
            "https://mirror.example/#fragment",
            "https://mirror.example/%2f",
            "https:///mirror.example/",
            "https://mirror.example/../unsafe",
        ] {
            ui.model.selecting = true;
            ui.replaceQuery(value);
            ui.model.act("about/save", 0);
            assert!(ui.model.editingMirror() && !ui.model.about.issue.is_empty());
        }
        ui.model.selecting = true;
        let good = "https://mirror.example/github";
        ui.replaceQuery(good);
        ui.replaceQuery("界".repeat(88));
        assert!(!ui.model.about.issue.is_empty());
        assert!(ui.model.resultsView.query.is_empty() && ui.model.ask.chatDraft.is_empty());
        snapshot(&mut ui.model, "current", false);
        assert_eq!(ui.model.editBuffer(), good);
        ui.model.act("about/check", 0);
        ui.model.act("about/project", 0);
        let project = command("project");
        assert_eq!(project["mirror"], "");
        assert_eq!(project["auto"], false);
        ui.model.act("about/save", 0);
        let save = command("save");
        assert_eq!(save["mirror"], good);
        assert_eq!(save["auto"], true);
        // A scheduled check may start before the host processes Save.
        snapshot(&mut ui.model, "checking", false);
        assert_eq!(ui.model.about.mirror, good);
        assert!(ui.model.about.auto && ui.model.about.dirty());
        snapshot(&mut ui.model, "error", false);
        assert!(ui.model.about.dirty());
        ui.model.act("about/save", 0);
        command("save");
        ui.model.update(&json!({"type":"update","update":{
            "status":"idle","installed":false,"auto":true,"mirror":format!("{good}/")
        }}));
        assert!(!ui.model.about.dirty());
        ui.model.act("about/check", 0);
        assert_eq!(command("check")["mirror"], format!("{good}/"));
        ui.model.act("esc", 0);
        snapshot(&mut ui.model, "available", false);
        assert_eq!(ui.model.sheet, "settings");
        assert!(!ui.model.editingText() && ui.model.about.mirror.is_empty());
    }
}
