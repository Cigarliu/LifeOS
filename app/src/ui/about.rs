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
    pub mirror: String,
    saving: bool,
    pub issue: String,
}

impl About {
    fn dirty(&self) -> bool {
        self.auto != self.latest.auto || self.mirror != self.latest.mirror
    }

    fn busy(&self) -> bool {
        use Status::*;
        self.saving
            || matches!(
                self.latest.status,
                Loading | Checking | Downloading | Installing
            )
    }

    fn primary(&self) -> Option<(&'static str, &'static str)> {
        use Status::*;
        let action = match self.latest.status {
            Idle | Current => ("about/check", "检查更新"),
            Error => ("about/check", "重试"),
            Available if self.latest.installed => ("about/download", "下载安装包"),
            Available => ("about/download", "下载绿色版"),
            Ready => ("about/install", "退出并更新"),
            _ => return None,
        };
        Some(action)
    }

    fn request(&self, action: &str) {
        // A project link must never submit the unsaved contents of the editor.
        let (auto, mirror) = if action == "save" {
            (self.auto, self.mirror.trim())
        } else {
            (self.latest.auto, self.latest.mirror.as_str())
        };
        send(json!({"cmd":"update","action":action,"auto":auto,"mirror":mirror}).to_string());
    }
}

impl Model {
    pub(super) fn editingMirror(&self) -> bool {
        self.sheet == "about" && self.focus == "about/mirror"
    }

    pub(super) fn aboutMessage(&mut self, value: &Value) {
        if self.sheet != "about" {
            if value["auto"].boolean() && value["status"] == "available" && self.sheet == "-" {
                self.tell("发现新版 LifeOS，请在「设置 → 关于 LifeOS」中查看");
            }
            return;
        }
        let editing = self.editingMirror();
        let a = &mut self.about;
        let next = Snapshot::deserialize(value).unwrap_or_else(|_| Snapshot {
            status: Status::Error,
            message: "无法读取更新信息，请重试。".into(),
            ..a.latest.clone()
        });
        // Background progress may arrive during editing. Failed saves also leave
        // the draft intact so that the user can correct it without retyping.
        let saved = a.saving
            && next.auto == a.auto
            && crate::updater::prefix(&a.mirror).is_ok_and(|url| url == next.mirror);
        if (!a.dirty() && !editing) || saved {
            a.auto = next.auto;
            a.mirror.clone_from(&next.mirror);
        }
        if a.latest.notes != next.notes {
            self.scroll = 0;
            self.scrollMax = 0;
        }
        a.saving = false;
        a.latest = next;
    }

    pub(super) fn aboutAction(&mut self, op: &str) {
        use Status::*;
        if self.sheet == "settings" && op == "about/open" && !self.prefs.watch && self.picker == "-"
        {
            self.sheet = "about".into();
            self.about = About::default();
            self.scroll = 0;
            self.scrollMax = 0;
            self.about.request("list");
            return;
        }
        if self.sheet != "about" {
            return;
        }
        self.selecting = false;
        self.pendingHigh = 0;
        self.composition.clear();
        let a = &mut self.about;
        match op {
            "esc" | "about/back" => {
                self.sheet = "settings".into();
                self.focus = "about/open".into();
                self.about = About::default();
                self.caret = utf16_len(&self.ask.chatDraft);
                self.scroll = 0;
                self.scrollMax = 0;
            }
            "about/project" => a.request("project"),
            "about/commit" if revision().is_some() => a.request("commit"),
            "about/release" => a.request("release"),
            "about/folder" if a.latest.status == Ready => a.request("folder"),
            _ if a.busy() => (),
            "about/mirror" => {
                self.focus = op.into();
                self.caret = utf16_len(&a.mirror);
            }
            "about/auto" => {
                self.focus = op.into();
                a.auto = !a.auto;
            }
            "about/save" if a.dirty() => {
                if let Err(message) = crate::updater::prefix(&a.mirror) {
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
                        self.scroll = 0;
                        self.scrollMax = 0;
                        a.request("check");
                    }
                    "about/download" => {
                        a.latest.status = Downloading;
                        a.latest.progress = 0;
                        a.request("download");
                    }
                    "about/install" => {
                        a.latest.status = Installing;
                        a.request("install");
                    }
                    _ => (),
                }
            }
            _ => (),
        }
    }
}

impl Ui {
    pub(super) fn aboutPanel(&mut self) {
        use Status::*;
        let a = &self.model.about;
        let s = &a.latest;
        let extra = if s.notes.trim().is_empty() { 0. } else { 126. };
        let y = 205. - extra * 0.5;
        let kind = match s.status {
            Loading => "读取中…",
            _ if s.installed => "安装版",
            _ => "绿色版",
        };
        self.card(rect(436., y, 568., 490. + extra), "关于 LifeOS", true);
        self.button(
            rect(810., y + 20., 124., 32.),
            "about/project",
            "GitHub 项目  ↗",
            false,
        );
        self.text(
            rect(464., y + 67., 300., 34.),
            &format!(
                "v{}    ·    Windows x64    ·    {kind}",
                env!("CARGO_PKG_VERSION")
            ),
            15.,
            550,
            INK,
            0,
        );
        let commit = rect(780., y + 67., 196., 34.);
        if let Some(hash) = revision() {
            self.button(commit, "about/commit", &format!("提交  {hash}  ↗"), false);
        } else {
            self.text(commit, "本地构建 · 未记录提交号", 13., 450, MUTED, 2);
        }
        self.updatePanel(y + 116., extra);
        self.updatePreferences(y + extra + 274.);
    }

    fn updatePanel(&mut self, y: f32, extra: f32) {
        use Status::*;
        let a = &self.model.about;
        let s = &a.latest;
        let title = match s.status {
            Loading => "正在读取更新设置…".into(),
            Idle => "版本更新".into(),
            Checking => "正在检查更新…".into(),
            Current => "已是最新版本".into(),
            Available => format!("发现新版本 v{}", s.version),
            Downloading => format!("正在下载 v{}    {}%", s.version, s.progress.min(100)),
            Ready => format!("v{} 已准备就绪", s.version),
            Installing => "正在启动更新…".into(),
            Error => "更新未完成".into(),
        };
        let detail = if !s.message.is_empty() {
            s.message.as_str()
        } else {
            match s.status {
                Ready if s.installed => {
                    "更新会退出 LifeOS 并启动安装程序。请先保存正在进行的工作。"
                }
                Ready => "更新会退出 LifeOS，替换绿色版程序并重新启动。",
                Available => "下载完成并校验通过后，可在这里确认更新。",
                Downloading => "正在下载更新包，完成后会自动校验文件。",
                Installing => "即将退出 LifeOS，更新期间将暂停记录。",
                Error => "请检查网络连接和镜像地址，或打开 GitHub 发布页手动下载。",
                _ => "从 GitHub Releases 检查适用于本机的稳定版本。",
            }
        };
        let notes = s.notes.clone();
        let progress = s.progress.min(100);
        let downloading = s.status == Downloading;
        let ready = s.status == Ready;
        let blocked = a.dirty() || a.saving;
        let primary = a.primary();
        self.round(rect(464., y, 512., 141. + extra), 16., 0xe7effff0, 0.);
        self.text(
            rect(482., y + 13., 324., 35.),
            &self.fitLabel(&title, 324., 16., 600),
            16.,
            600,
            if s.status == Error { 0xac4525ff } else { INK },
            0,
        );
        self.text(
            rect(482., y + 52., 476., 26.),
            &self.fitLabel(detail, 476., 13., 450),
            13.,
            450,
            0x4e6283ff,
            0,
        );
        if let Some((id, label)) = primary {
            let button = rect(818., y + 13., 140., 36.);
            if blocked {
                self.round(button, 11., 0xd7e2f7ff, 0.);
                self.text(button, label, 13., 550, MUTED, 1);
            } else {
                self.button(button, id, label, true);
            }
        }
        if downloading {
            self.round(rect(482., y + 82., 476., 5.), 2.5, 0xc6d6f4ff, 0.);
            if progress > 0 {
                self.round(
                    rect(482., y + 82., 4.76 * progress as f32, 5.),
                    2.5,
                    0x236ef6ff,
                    0.,
                );
            }
        }
        if extra > 0. {
            self.text(
                rect(482., y + 94., 476., 23.),
                "更新说明",
                13.,
                550,
                MUTED,
                0,
            );
            self.paragraph(rect(482., y + 122., 476., 90.), &notes, 13.5, true);
        }
        self.button(
            rect(482., y + extra + 96., 142., 31.),
            "about/release",
            "GitHub 发布页  ↗",
            false,
        );
        if ready {
            self.button(
                rect(818., y + extra + 96., 140., 31.),
                "about/folder",
                "打开下载目录",
                false,
            );
        }
    }

    fn updatePreferences(&mut self, y: f32) {
        let a = &self.model.about;
        let on = a.auto;
        let enabled = !a.busy();
        self.text(rect(464., y, 156., 36.), "自动检查更新", 14.5, 550, INK, 0);
        self.text(
            rect(595., y, 308., 36.),
            "每 6 小时检查一次，下载前由你确认",
            13.,
            400,
            MUTED,
            0,
        );
        if enabled {
            self.hit(rect(464., y, 512., 36.), "about/auto", true);
        }
        self.round(
            rect(934., y + 6., 42., 24.),
            12.,
            if !enabled {
                0xc6d1e3ff
            } else if on {
                0x2176f7ff
            } else {
                0xa6b6ceff
            },
            0.,
        );
        self.round(
            rect(if on { 955. } else { 937. }, y + 9., 18., 18.),
            9.,
            0xffffffff,
            0.,
        );
        self.text(
            rect(464., y + 47., 512., 24.),
            "下载镜像前缀",
            14.5,
            550,
            INK,
            0,
        );
        self.text(
            rect(595., y + 47., 381., 24.),
            "仅用于下载更新包。留空时直连 GitHub。",
            13.,
            400,
            MUTED,
            0,
        );
        let active = self.model.editingMirror();
        let field = self.fieldFrame(
            rect(464., y + 80., 512., 41.),
            "about/mirror",
            active,
            enabled,
        );
        let a = &self.model.about;
        self.lineContent(
            field,
            "例如 https://mirror.example.com/",
            &a.mirror,
            active,
            None,
        );
        let hint = if !a.issue.is_empty() {
            a.issue.as_str()
        } else if a.saving {
            "正在保存…"
        } else if a.dirty() {
            "请先保存更改，按 Esc 返回并放弃更改。"
        } else {
            "请使用可信的 HTTPS 镜像，镜像会收到下载地址。"
        };
        self.text(
            rect(464., y + 145., 384., 38.),
            hint,
            13.,
            450,
            if a.issue.is_empty() {
                MUTED
            } else {
                0xac4525ff
            },
            0,
        );
        let save = rect(857., y + 145., 119., 38.);
        if a.dirty() && enabled {
            self.button(save, "about/save", "保存设置", true);
        } else {
            self.button(save, "about/back", "返回设置", false);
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
            "status":status,"installed":installed,"auto":false,"mirror":"","version":"2.0.0"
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
            command("install");
        }
    }

    #[test]
    fn reject_invalid_prefix_and_preserve_unsaved_input_during_background_checks() {
        let mut ui = Ui::default();
        open(&mut ui.model, false);
        ui.model.act("about/auto", 0);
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
