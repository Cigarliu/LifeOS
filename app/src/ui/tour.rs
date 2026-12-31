//! A local demonstration. It never loads a live archive, enables capture,
//! changes a permission, contacts a provider or edits a real conversation.
use super::*;

impl Model {
    pub(super) fn tourAction(&mut self, op: &str) -> bool {
        if !matches!(self.sheet.as_str(), "welcome" | "help") {
            self.tools.tour = 0;
            return false;
        }
        if self.tools.tour == 0 {
            if op != "tour" {
                return false;
            }
            self.tools.tour = 1;
        } else {
            self.tools.tour = match op {
                "tour/next" if self.tools.tour < 3 => self.tools.tour + 1,
                "tour/previous" if self.tools.tour > 1 => self.tools.tour - 1,
                "tour/close" | "esc" => 0,
                "tour/next" => 0,
                _ => self.tools.tour,
            };
        }
        true
    }
}
impl Ui {
    pub(super) fn tourPage(&mut self) {
        let step = self.model.tools.tour;
        let (title, shortcut, heading, detail, sample, result, footer) = match step {
            1 => (
                "搜回一句话",
                "Ctrl + K",
                "记得关键词，就能找到当时的画面",
                "打开回溯，输入在屏幕上看过的文字。可以加上日期、应用或屏幕条件。",
                "昨天下午  青松计划",
                "15:42    记事本       青松计划周五验收，周四前提交记录。",
                "开启本机文字索引后，新记录的文字才可搜索。点击结果可回到原画面。",
            ),
            2 => (
                "回看当时的操作",
                "←   →",
                "沿时间轴往回看",
                "拖动下方时间轴，或用方向键切换片段。按空格播放，按 Tab 切换屏幕。",
                "15:42    主屏  ·  记事本",
                "15:45    副屏  ·  日历       周五  10:00    青松计划验收",
                "右键画面可提取文字。用“导出画面”复制、框选或保存当时的截图。",
            ),
            _ => (
                "用 Ask 写工作回顾",
                "Ctrl + J",
                "先核对范围，再决定是否发送",
                "在设置中配置模型并启用工具调用。打开 Ask，点“＋ → 工作回顾”填入草稿。",
                "今天的验收安排有什么变动？",
                "验收定在周五 10:00。周四前需要提交记录。   15:42 · 15:45",
                "发送后，模型可收到授权范围内的文字或画面。请对照来源核实回答。",
            ),
        };
        self.surface.hits.clear();
        self.card(rect(436., 221., 568., 458.), title, true);
        self.text(
            rect(760., 241., 170., 32.),
            &format!("快速体验    {step} / 3"),
            13.,
            500,
            0x566e96ff,
            2,
        );
        self.text(
            rect(465., 303., 372., 29.),
            heading,
            16.,
            600,
            0x1d344fff,
            0,
        );
        self.round(rect(863., 303., 109., 29.), 9., 0xe4eeffff, 0.);
        self.text(
            rect(863., 303., 109., 29.),
            shortcut,
            13.,
            550,
            0x245eaaff,
            1,
        );
        self.text(rect(465., 344., 514., 25.), detail, 13., 400, 0x485e80ff, 0);
        self.round(rect(463., 388., 514., 123.), 16., 0xffffffff, 0.);
        self.text(
            rect(481., 401., 462., 22.),
            "示例    ·    不读取你的屏幕或历史",
            12.,
            500,
            0x657798ff,
            0,
        );
        self.text(rect(481., 432., 470., 28.), sample, 15., 600, 0x245eaaff, 0);
        self.text(rect(481., 468., 474., 24.), result, 13., 450, 0x253b5eff, 0);
        self.text(rect(465., 528., 514., 28.), footer, 13., 400, 0x455e85ff, 0);
        self.text(
            rect(465., 563., 514., 25.),
            &format!(
                "{}  打开回溯       {}  暂停记录",
                self.registeredChord(0),
                self.registeredChord(1)
            ),
            12.,
            500,
            0x586c91ff,
            0,
        );
        self.button(rect(463., 612., 99., 38.), "tour/close", "退出体验", false);
        if step > 1 {
            self.button(rect(739., 612., 92., 38.), "tour/previous", "上一步", false);
        }
        self.button(
            rect(841., 612., 136., 38.),
            "tour/next",
            if step == 3 {
                if self.model.sheet == "welcome" {
                    "返回记录设置"
                } else {
                    "返回快捷键"
                }
            } else {
                "下一步"
            },
            true,
        );
    }
}

#[test]
fn walkthrough_is_local_and_never_grants_or_submits() {
    for sheet in ["welcome", "help"] {
        COMMANDS.with_borrow_mut(VecDeque::clear);
        let mut m = Model::default();
        m.sheet = sheet.into();
        m.prefs.wgc = true;
        m.setDraft("原有草稿");
        for (op, page) in [
            ("tour", 1),
            ("start", 1),
            ("ask/send", 1),
            ("tour/next", 2),
            ("tour/previous", 1),
            ("tour/next", 2),
            ("tour/next", 3),
            ("tour/next", 0),
            ("tour", 1),
            ("esc", 0),
        ] {
            m.act(op, 0);
            assert_eq!(m.tools.tour, page);
            assert_eq!(m.sheet, sheet);
        }
        assert!(m.prefs.wgc && !m.ask.chatOpen);
        assert_eq!(m.ask.chatDraft, "原有草稿");
        assert!(COMMANDS.with_borrow(VecDeque::is_empty));
    }
}
