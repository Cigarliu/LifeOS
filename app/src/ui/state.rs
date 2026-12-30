//! Rewind view state. Keep only the currently loaded timeline window,
// visible search page and the user's explicit return location in memory.
use super::*;
use crate::calendar_native as calendar;
pub use crate::calendar_native::DayState;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Segment {
    pub a: i64,
    pub b: i64,
    pub app: String,
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Gap {
    pub a: i64,
    pub b: i64,
    pub reason: i32,
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Mark {
    pub lane: i32,
    pub at: i64,
    pub x: f32,
    pub y: f32,
    pub right: f32,
    pub bottom: f32,
}
#[derive(Clone, Debug, PartialEq)]
pub struct SearchResult {
    pub lane: i32,
    pub t: i64,
    pub text: String,
    pub thumbLane: i32,
    pub marks: Vec<Mark>,
    pub line: String,
    pub count: i32,
    pub oldest: i64,
    pub app: String,
}
impl Default for SearchResult {
    fn default() -> Self {
        Self {
            lane: 0,
            t: 0,
            text: String::new(),
            thumbLane: 0,
            marks: Vec::new(),
            line: String::new(),
            count: 1,
            oldest: 0,
            app: String::new(),
        }
    }
}

#[derive(Clone, Default)]
pub struct SavedSearch {
    pub valid: bool,
    pub query: String,
    pub filter: String,
    pub app: String,
    pub next: String,
    pub selected: i32,
    pub y: f32,
    pub results: Vec<SearchResult>,
    pub caret: usize,
    pub period: i32,
    pub literal: bool,
    pub textOnly: bool,
    pub label: String,
    pub a: i64,
    pub b: i64,
}

#[derive(Clone)]
pub struct Model {
    pub ask: AskState,
    pub cfg: ConfigState,
    pub excludedCount: i32,
    pub windowStart: i64,
    pub windowEnd: i64,
    pub windowId: i64,
    pub requestedAt: i64,
    pub failedWindowAt: i64,
    pub windowRequested: f64,
    pub earlier: bool,
    pub later: bool,
    pub waitingWindow: bool,
    pub appending: bool,
    pub nextPage: String,
    pub saved: SavedSearch,
    pub period: i32,
    pub literal: bool,
    pub textOnly: bool,
    pub from: i64,
    pub until: i64,
    pub rangeLabel: String,
    pub searchError: String,
    pub fullLine: String,
    pub thumbKeys: BTreeMap<(i32, i64), i64>,
    pub playRun: u64,
    pub lane: i32,
    pub zoom: i32,
    pub rate: i32,
    pub days: i32,
    pub hot: i32,
    pub pos: i64,
    pub first: i64,
    pub last: i64,
    pub keys: [i32; 2],
    pub gib: i32,
    pub backend: i32,
    pub option: i32,
    pub large: bool,
    pub login: bool,
    pub ocr: bool,
    pub watch: bool,
    pub wgc: bool,
    pub playing: bool,
    pub paused: bool,
    pub report: bool,
    pub failed: [bool; 2],
    pub busy: bool,
    pub appsOpen: bool,
    pub timelineReady: bool,
    pub transparency: i32,
    pub pinned: Vec<Mark>,
    pub clipBottom: f32,
    pub scrollY: f32,
    pub scrollTarget: f32,
    pub scrollOrigin: f32,
    pub scrollStarted: f64,
    pub slidingBar: bool,
    pub grabY: f32,
    pub resultOffset: i32,
    pub appOffset: i32,
    pub selected: i32,
    pub visibleResults: i32,
    pub visibleApps: i32,
    pub cols: i32,
    pub scroll: i32,
    pub scrollMax: i32,
    pub startup: i32,
    pub selecting: bool,
    pub searching: bool,
    pub measuring: bool,
    pub probeList: Vec<(i32, i64)>,
    pub probeTimes: Vec<f64>,
    pub probeID: i64,
    pub probeStarted: f64,
    pub probeNote: String,
    pub gliding: bool,
    pub glideOrigin: i64,
    pub glideTarget: i64,
    pub glideAt: f64,
    pub dragging: bool,
    pub dragMoved: bool,
    pub tracking: bool,
    pub dragOrigin: i64,
    pub dragX: f32,
    pub pendingHigh: u16,
    pub pressed: String,
    pub caret: usize,
    pub composition: String,
    pub appTerm: String,
    pub appMatches: Vec<i32>,
    pub appSelected: bool,
    pub diag: String,
    pub focus: String,
    pub hoverTime: i64,
    pub hoverLane: i32,
    pub hoverX: f32,
    pub year: i32,
    pub month: i32,
    pub day: i32,
    pub entered: [i32; 3],
    pub field: i32,
    pub digits: i32,
    pub textId: i64,
    pub findId: i64,
    pub expiry: f64,
    pub lastTick: f64,
    pub findDue: f64,
    pub remainder: f64,
    pub times: [Vec<i64>; 2],
    pub runs: [Vec<Segment>; 2],
    pub gaps: Vec<Gap>,
    pub stars: Vec<(i32, i64)>,
    pub icons: BTreeMap<String, String>,
    pub apps: Vec<String>,
    pub results: Vec<SearchResult>,
    pub ocrText: String,
    pub folder: String,
    pub message: String,
    pub query: String,
    pub history: String,
    pub error: String,
    pub confirmation: String,
    pub diagnostics: String,
    pub frameError: [String; 2],
    pub sheet: String,
    pub picker: String,
    pub app: String,
    pub filter: String,
    pub toast: String,
    pub confirmAction: String,
    pub previousSheet: String,
    pub border: String,
    pub originalDays: i32,
    pub originalGib: i32,
    pub statusLeft: bool,
    pub menuReturn: String,
}

impl Default for Model {
    fn default() -> Self {
        Self {
            ask: Default::default(),
            cfg: Default::default(),
            excludedCount: 0,
            windowStart: 0,
            windowEnd: 0,
            windowId: 0,
            requestedAt: -1,
            failedWindowAt: -1,
            windowRequested: 0.,
            earlier: false,
            later: false,
            waitingWindow: false,
            appending: false,
            nextPage: String::new(),
            saved: Default::default(),
            period: 0,
            literal: false,
            textOnly: false,
            from: 0,
            until: 0,
            rangeLabel: String::new(),
            searchError: String::new(),
            fullLine: String::new(),
            thumbKeys: Default::default(),
            playRun: 0,
            lane: 0,
            zoom: 1,
            rate: 30,
            days: 7,
            hot: 0,
            pos: 0,
            first: 0,
            last: 0,
            keys: [0x320, 0x350],
            gib: 2,
            backend: 3,
            option: 0,
            large: false,
            login: false,
            ocr: true,
            watch: false,
            wgc: false,
            playing: false,
            paused: false,
            report: false,
            failed: Default::default(),
            busy: false,
            appsOpen: false,
            timelineReady: false,
            transparency: 0,
            pinned: Vec::new(),
            clipBottom: 882.,
            scrollY: 0.,
            scrollTarget: 0.,
            scrollOrigin: 0.,
            scrollStarted: 0.,
            slidingBar: false,
            grabY: 0.,
            resultOffset: 0,
            appOffset: 0,
            selected: 0,
            visibleResults: 6,
            visibleApps: 8,
            cols: 3,
            scroll: 0,
            scrollMax: 0,
            startup: 0,
            selecting: false,
            searching: false,
            measuring: false,
            probeList: Vec::new(),
            probeTimes: Vec::new(),
            probeID: 0,
            probeStarted: 0.,
            probeNote: String::new(),
            gliding: false,
            glideOrigin: 0,
            glideTarget: 0,
            glideAt: 0.,
            dragging: false,
            dragMoved: false,
            tracking: false,
            dragOrigin: 0,
            dragX: 0.,
            pendingHigh: 0,
            pressed: String::new(),
            caret: 0,
            composition: String::new(),
            appTerm: String::new(),
            appMatches: Vec::new(),
            appSelected: false,
            diag: String::new(),
            focus: String::new(),
            hoverTime: -1,
            hoverLane: 0,
            hoverX: 0.,
            year: 1970,
            month: 1,
            day: 1,
            entered: Default::default(),
            field: -1,
            digits: 0,
            textId: 0,
            findId: 0,
            expiry: 0.,
            lastTick: 0.,
            findDue: 0.,
            remainder: 0.,
            times: Default::default(),
            runs: Default::default(),
            gaps: Vec::new(),
            stars: Vec::new(),
            icons: Default::default(),
            apps: Vec::new(),
            results: Vec::new(),
            ocrText: String::new(),
            folder: String::new(),
            message: String::new(),
            query: String::new(),
            history: String::new(),
            error: String::new(),
            confirmation: String::new(),
            diagnostics: String::new(),
            frameError: Default::default(),
            sheet: "-".into(),
            picker: "-".into(),
            app: String::new(),
            filter: String::new(),
            toast: String::new(),
            confirmAction: String::new(),
            previousSheet: "-".into(),
            border: String::new(),
            originalDays: 7,
            originalGib: 2,
            statusLeft: false,
            menuReturn: "-".into(),
        }
    }
}

pub fn folded(name: &str) -> String {
    // Use the same Windows casing rules as the native search field. A full
    // Unicode lowercase mapping can expand one character into several.
    let mut units: Vec<u16> = name.encode_utf16().collect();
    if !units.is_empty() {
        unsafe {
            CharLowerBuffW(&mut units);
        }
    }
    String::from_utf16_lossy(&units)
}

pub fn itemIndex(id: &str, at: usize) -> i32 {
    let Some(s) = id.get(at..) else {
        return -1;
    };
    if s.is_empty() {
        return -1;
    }
    let mut value = 0;
    for digit in s.bytes() {
        if !digit.is_ascii_digit() || value > 100_000 {
            return -1;
        }
        value = value * 10 + (digit - b'0') as i32;
    }
    value
}

pub fn modelCommand(cmd: &str, extra: &str) -> String {
    if extra.is_empty() {
        json!({"cmd":cmd}).to_string()
    } else {
        format!("{{\"cmd\":{},{extra}}}", quote(cmd))
    }
}

#[allow(non_upper_case_globals)]
impl Model {
    pub const dayOptions: [i32; 8] = [1, 3, 7, 14, 30, 90, 365, 1095];
    pub const dayCount: i32 = 8;
    pub const capacityCount: i32 = 10;
    pub const periods: [&'static str; 6] = [
        "全部时间",
        "今天",
        "昨天",
        "当前时刻 ±15 分钟",
        "当前日期",
        "近 7 天",
    ];
    pub const rowPitch: f32 = 270.13;
    pub const firstRow: f32 = 211.14;
    pub const clipTop: f32 = 197.;

    pub fn title(name: &str) -> String {
        match folded(name).as_str() {
            "msedge" => "Microsoft Edge",
            "code" => "VS Code",
            "explorer" => "文件资源管理器",
            "wechat" | "weixin" => "微信",
            "chrome" => "Chrome",
            "notepad" => "记事本",
            "photos" => "照片",
            "firefox" => "Firefox",
            _ => name,
        }
        .into()
    }
    pub fn previewing(&self) -> bool {
        self.sheet == "line"
    }
    pub fn outside(&self, t: i64) -> bool {
        (self.earlier && t < self.windowStart) || (self.later && t >= self.windowEnd)
    }
    pub fn thumbAt(&self, m: i32, t: i64) -> i64 {
        if !self.outside(t) {
            return self.frameAt(m, t);
        }
        self.thumbKeys.get(&(m, t)).copied().unwrap_or(t)
    }
    // A bookmark may point into a still frame. Reconcile its overlays with
    // the actual start key returned by the decoder.
    pub fn resolveThumb(&mut self, m: i32, t: i64, actual: i64) {
        if actual < 0 || actual >= t || !self.outside(t) {
            return;
        }
        if self.thumbKeys.len() >= 64 {
            self.thumbKeys.clear();
        }
        self.thumbKeys.insert((m, t), actual);
        let resolve = |r: &mut SearchResult| {
            if r.thumbLane == m && r.t == t {
                for mark in &mut r.marks {
                    if mark.lane == m {
                        mark.at = actual;
                    }
                }
            }
        };
        if self.onSearch() {
            self.results
                .iter_mut()
                .skip(self.resultOffset.max(0) as usize)
                .take(12)
                .for_each(resolve);
        } else if let Some(rows) = self.ask.chats.get_mut(self.ask.chatIndex as usize) {
            for row in rows {
                row.refs.iter_mut().for_each(resolve);
            }
        }
    }

    pub fn contentHeight(&self) -> f32 {
        self.results.len().div_ceil(3) as f32 * Self::rowPitch + 6.
    }
    pub fn maxScroll(&self) -> f32 {
        (self.contentHeight() - (self.clipBottom - Self::clipTop)).max(0.)
    }
    pub fn barSize(&self) -> f32 {
        let h = self.clipBottom - Self::clipTop;
        (h * h / h.max(self.contentHeight())).max(36.)
    }
    pub fn barRange(&self) -> f32 {
        (self.clipBottom - Self::clipTop - self.barSize()).max(1.)
    }
    pub fn barY(&self) -> f32 {
        Self::clipTop + self.barRange() * self.scrollY / self.maxScroll().max(1.)
    }
    pub fn scrolling(&self) -> bool {
        self.editingSearch() && self.scrollTarget != self.scrollY
    }
    pub fn advanceScroll(&mut self) {
        if !self.onSearch() {
            return;
        }
        self.scrollTarget = self.scrollTarget.clamp(0., self.maxScroll());
        if self.scrolling() {
            let k = (((ms() - self.scrollStarted) / 155.) as f32).clamp(0., 1.);
            self.scrollY =
                self.scrollTarget + (self.scrollOrigin - self.scrollTarget) * (1. - k).powi(3);
        }
        self.scrollY = self.scrollY.clamp(0., self.maxScroll());
        let row = (((self.scrollY + Self::clipTop - Self::firstRow + 21.) / Self::rowPitch) as i32)
            .max(0);
        self.resultOffset = row * 3;
        let rows = ((self.clipBottom + self.scrollY - Self::firstRow) / Self::rowPitch).ceil()
            as i32
            - row;
        self.visibleResults = (rows * 3).clamp(3, 12);
    }
    pub fn scrollTo(&mut self, y: f32, animated: bool) {
        self.scrollTarget = y.clamp(0., self.maxScroll());
        self.scrollOrigin = self.scrollY;
        self.scrollStarted = ms();
        if !animated {
            self.scrollY = self.scrollTarget;
        }
        self.advanceScroll();
    }
    pub fn scrollBy(&mut self, dy: f32, animated: bool) {
        self.focus.clear();
        self.scrollTo(self.scrollTarget + dy, animated);
        let row = (((self.scrollTarget + Self::clipTop - Self::firstRow) / Self::rowPitch).ceil()
            as i32)
            .max(0);
        self.selected = (row * 3).min(self.results.len().saturating_sub(1) as i32);
    }

    pub fn shortHistory(&self) -> bool {
        self.last - self.first < 600000
    }
    pub fn haveFrames(&self) -> bool {
        self.earlier || self.later || self.runs.iter().any(|line| !line.is_empty())
    }
    pub fn calendarDay(&self, a: i64, b: i64) -> DayState {
        let window = calendar::Window {
            first: self.first,
            last: self.last,
            start: self.windowStart,
            end: self.windowEnd,
            earlier: self.earlier,
            later: self.later,
            count: self.runs.each_ref().map(Vec::len),
        };
        calendar::day_state(&window, a, b, |lane, index| {
            let segment = &self.runs[lane][index];
            calendar::Interval {
                start: segment.a,
                end: segment.b,
            }
        })
    }
    pub fn panel(&self) -> &str {
        if self.watch {
            "hot"
        } else if self.picker != "-" {
            &self.picker
        } else {
            &self.sheet
        }
    }
    pub fn editingSearch(&self) -> bool {
        matches!(self.sheet.as_str(), "search" | "filter")
    }
    pub fn onSearch(&self) -> bool {
        self.editingSearch()
            || (self.sheet == "main" && self.menuReturn != "-")
            || (self.previewing() && self.previousSheet != "-")
    }
    pub fn monthAllowed(&self, step: i32) -> bool {
        calendar::ui_month_allowed(self.year, self.month, step, self.first, self.last)
    }
    pub fn enabled(&self, id: &str) -> bool {
        match id {
            "previous" => self.pos > self.first,
            "next" => self.pos < self.last,
            "in" => self.zoom > 0,
            "out" => self.zoom < 3,
            "monthPrev" | "earlier" => self.monthAllowed(-1),
            "monthNext" | "later" => self.monthAllowed(1),
            "@1" | "@2" => !self.runs[1].is_empty(),
            "play" | "star" | "fit" | "when" => self.haveFrames(),
            _ => true,
        }
    }
    pub fn adjustTime(&mut self, delta: i32) {
        calendar::ui_adjust_time(&mut self.entered, self.field, &mut self.digits, delta);
    }
    pub fn modal(&self) -> bool {
        matches!(
            self.sheet.as_str(),
            "line" | "model" | "settings" | "help" | "text" | "confirm" | "diag"
        )
    }
    pub fn moving(&self) -> bool {
        self.measuring
            || self.gliding
            || self.playing
            || (self.waitingWindow && !self.onSearch())
            || self.findDue != 0.
            || !self.toast.is_empty()
    }
    pub fn span(&self) -> i64 {
        const SHORT: [i64; 4] = [30000, 120000, 300000, 600000];
        const LONG: [i64; 3] = [600000, 1800000, 3600000];
        let zoom = self.zoom.clamp(0, 3) as usize;
        if self.shortHistory() {
            SHORT[zoom]
        } else if zoom == 3 {
            7_200_000.max((self.last - self.first) * 105 / 100)
        } else {
            LONG[zoom]
        }
    }
    pub fn segment(&self, m: i32, t: i64) -> Option<&Segment> {
        let line = self.runs.get(m as usize)?;
        let index = line.partition_point(|s| s.a <= t).checked_sub(1)?;
        line.get(index).filter(|s| t < s.b)
    }
    pub fn frameAt(&self, m: i32, t: i64) -> i64 {
        let Some(segment) = self.segment(m, t) else {
            return -1;
        };
        let times = &self.times[m as usize];
        let Some(index) = times.partition_point(|&time| time <= t).checked_sub(1) else {
            return -1;
        };
        let candidate = times[index];
        if candidate >= segment.a
            || (self.earlier && segment.a == self.windowStart && candidate < self.windowStart)
        {
            candidate
        } else {
            -1
        }
    }
    pub fn gap(&self, m: i32, t: i64) -> String {
        let Some(runs) = self.runs.get(m as usize) else {
            return "屏幕不可用".into();
        };
        if !self.haveFrames() {
            return if !self.error.is_empty() {
                "记录未就绪 · 请查看硬件诊断"
            } else if self.paused {
                "已暂停记录"
            } else {
                "还没有记录 · 返回桌面后自动开始"
            }
            .into();
        }
        if self.outside(t) {
            return if self.failedWindowAt == t {
                "历史定位超时，请重新选择时刻"
            } else {
                "正在定位…"
            }
            .into();
        }
        if self.segment(m, t).is_some() {
            return self.frameError[m as usize].clone();
        }
        if let Some(i) = self.gaps.partition_point(|g| g.a <= t).checked_sub(1) {
            let g = self.gaps[i];
            const CAUSES: [&str; 11] = [
                "",
                "当时正在查看回溯",
                "当时已暂停记录",
                "当时已锁屏、休眠或断开会话",
                "当时采集中断，正在重连",
                "当时 LifeOS 已退出",
                "当时正在进行采集对比",
                "当时在等待采集就绪",
                "隐私保护 · 已排除应用正在运行",
                "此时段记录不完整",
                "当时显示器配置发生变化",
            ];
            if (g.b == 0 || t < g.b) && (1..CAUSES.len() as i32).contains(&g.reason) {
                return CAUSES[g.reason as usize].into();
            }
        }
        if runs.is_empty() {
            "此屏幕没有保留记录"
        } else if !self.earlier && t < runs[0].a {
            "早于本屏首条记录"
        } else if !self.later && t >= runs[runs.len() - 1].b {
            "晚于本屏最后一条记录"
        } else {
            "此时段没有保留画面"
        }
        .into()
    }
    pub fn glide(&mut self, target: i64, animated: bool) {
        self.pinned.clear();
        let bounded = target.clamp(self.first, self.last);
        if !animated || bounded == self.pos || (bounded - self.pos).abs() > self.span() * 3 / 4 {
            self.moveTo(bounded);
            return;
        }
        self.playing = false;
        self.hoverTime = -1;
        self.gliding = true;
        self.glideOrigin = self.pos;
        self.glideTarget = bounded;
        self.glideAt = ms();
    }
    pub fn moveTo(&mut self, t: i64) {
        self.pinned.clear();
        self.gliding = false;
        self.playing = false;
        self.pos = t.clamp(self.first, self.last);
        self.failedWindowAt = -1;
        self.hoverTime = -1;
    }
    pub fn starred(&self) -> bool {
        let start = self.stars.partition_point(|&(_, at)| at > self.pos + 849);
        self.stars[start..]
            .iter()
            .take_while(|&&(_, at)| at > self.pos - 850)
            .any(|&(lane, _)| lane == self.lane)
    }
    pub fn notice(&mut self, name: &str) {
        self.toast = name.into();
        self.expiry = ms() + 1850.;
    }
    pub fn tell(&mut self, body: impl Into<String>) {
        self.message = body.into();
        self.notice("message");
    }
}

fn rows_of(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

impl Model {
    pub fn readTimeline(&mut self, j: &Value) {
        if self.measuring {
            self.stopProbe("历史已更新，自测已停止");
        }
        let window = j["windowId"].num(0) > 0;
        let reset = !self.timelineReady || !self.haveFrames();
        self.waitingWindow = false;
        self.failedWindowAt = -1;
        self.earlier = j["hasEarlier"].boolean();
        self.later = j["hasLater"].boolean();
        self.windowStart = j["windowStart"].num(0);
        self.windowEnd = j["windowEnd"].num(0);
        if !window {
            self.windowId += 1;
            self.saved = SavedSearch::default();
            self.thumbKeys.clear();
            self.requestedAt = -1;
            self.excludedCount = rows_of(&j["excluded"]).len() as i32;
            if self.onSearch() {
                self.clearSearch();
                self.sheet = "-".into();
            }
            self.paused = j["paused"].boolean();
            self.ocr = j["ocr"].num(1) != 0;
            self.report = j["report"].boolean();
            self.backend = j["backend"].num(3) as i32;
            self.border = if j["border"]["pending"].boolean() {
                "pending"
            } else if j["border"]["allowed"].boolean() {
                "allowed"
            } else {
                ""
            }
            .into();
            self.folder = j["prefs"]["folder"].str();
            self.transparency = j["prefs"]["transparency"].num(0).clamp(0, 35) as i32;
            self.days = j["prefs"]["days"].num(7) as i32;
            self.originalDays = self.days;
            self.gib = j["prefs"]["gib"].num(2) as i32;
            self.originalGib = self.gib;
            self.error = j["error"].str();
            self.history = j["diag"]["历史库"].str();
            self.diag = j["diag"].to_string();
            self.diagnostics.clear();
            if let Some(fields) = j["diag"].as_object() {
                use std::fmt::Write;
                for (k, v) in fields {
                    let value = v
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .unwrap_or_else(|| v.to_string());
                    let _ = writeln!(&mut self.diagnostics, "{k}    {value}");
                }
            }
            if !self.error.is_empty() {
                self.diagnostics
                    .push_str(&format!("异常    {}\n", self.error));
            }
        }
        for m in 0..2 {
            self.runs[m].clear();
            self.frameError[m].clear();
            let line = rows_of(&j["times"][m]);
            let times = &mut self.times[m];
            times.clear();
            times.reserve(line.len());
            for t in line {
                let t = t.num(0);
                if t >= 0 && times.last().is_none_or(|last| t > *last) {
                    times.push(t);
                }
            }
        }
        self.gaps.clear();
        self.apps.clear();
        self.icons.clear();
        let mut latest = BTreeMap::<String, i64>::new();
        self.first = i64::MAX;
        self.last = 0;
        for row in rows_of(&j["runs"]) {
            let (a, b, m) = (row[0].num(0), row[1].num(0), row[2].num(-1));
            let Some(line) = self.runs.get_mut(m as usize) else {
                continue;
            };
            if a < 0 || b <= a || b > 32_503_680_000_000 || line.last().is_some_and(|s| a < s.a) {
                continue;
            }
            let app = row[3].str();
            latest
                .entry(app.clone())
                .and_modify(|last| *last = (*last).max(b))
                .or_insert(b);
            line.push(Segment { a, b, app });
            self.first = self.first.min(a);
            self.last = self.last.max(b - 1);
        }
        let (start, end) = (j["minTime"].num(0), j["maxTime"].num(0));
        if end > start && start >= 0 && end <= 32_503_680_000_000 {
            self.first = start;
            self.last = end - 1;
        }
        if !self.haveFrames() || self.first > self.last {
            self.first = now_ms() / 1000 * 1000;
            self.last = self.first;
        }
        self.gaps.extend(rows_of(&j["gaps"]).iter().map(|row| Gap {
            a: row[0].num(0),
            b: row[1].num(0),
            reason: row[2].num(0) as i32,
        }));
        if let Some(icons) = j["icons"].as_object() {
            for (name, v) in icons {
                latest.entry(name.clone()).or_default();
                if let Some(icon) = v.as_str().filter(|s| !s.is_empty()) {
                    self.icons.insert(name.clone(), icon.to_owned());
                }
            }
        }
        self.apps.extend(latest.keys().cloned());
        self.apps
            .sort_by_key(|name| std::cmp::Reverse(latest[name]));
        if window {
            if !self.outside(self.pos)
                && self.saved.valid
                && self
                    .saved
                    .results
                    .get(self.saved.selected as usize)
                    .is_some_and(|r| r.t == self.pos)
            {
                let at = [self.frameAt(0, self.pos), self.frameAt(1, self.pos)];
                for mark in &mut self.pinned {
                    mark.at = at.get(mark.lane as usize).copied().unwrap_or(-1);
                }
            }
            if self.appsOpen {
                self.matchApps();
            }
            return;
        }
        if reset {
            self.zoom = i32::from(!self.shortHistory());
            self.lane =
                i32::from(self.frameAt(0, self.last) < 0 && self.frameAt(1, self.last) >= 0);
        }
        if !self.earlier && !self.later && self.runs[1].is_empty() {
            self.lane = 0;
        }
        self.moveTo(if reset { self.last } else { self.pos });
        self.timelineReady = true;
        if !self.error.is_empty() {
            self.tell("记录未就绪 · 请查看硬件诊断");
        }
    }

    fn readHits(&mut self, j: &Value) {
        self.searchError = j["error"].str();
        if !self.appending {
            self.results.clear();
        }
        self.appending = false;
        self.searching = false;
        self.nextPage = if rows_of(&j["next"]).len() == 2 {
            j["next"].to_string()
        } else {
            String::new()
        };
        for v in rows_of(&j["rows"]) {
            let lane = v[0].num(-1);
            let thumb = v[3].num(if lane == 2 { 0 } else { lane });
            let t = v[1].num(-1);
            if !(0..=1).contains(&thumb)
                || !(0..=2).contains(&lane)
                || t < self.first
                || t > self.last
            {
                continue;
            }
            let mut item = SearchResult {
                lane: lane as i32,
                t,
                text: v[2].str(),
                thumbLane: thumb as i32,
                line: v[5].str(),
                count: v[6].num(1) as i32,
                oldest: v[7].num(0),
                app: v[8].str(),
                ..Default::default()
            };
            for mark in rows_of(&v[4]) {
                if rows_of(mark).len() != 5 || item.marks.len() >= 32 {
                    break;
                }
                let [k, x, y, r, b] = [0, 1, 2, 3, 4].map(|i: usize| mark[i].num(-1));
                if !(0..=1).contains(&k)
                    || (lane != 2 && k != lane)
                    || x < 0
                    || y < 0
                    || r > 10000
                    || b > 10000
                    || r <= x
                    || b <= y
                {
                    continue;
                }
                let at = self.thumbAt(k as i32, t);
                if at < 0 {
                    continue;
                }
                item.marks.push(Mark {
                    lane: k as i32,
                    at,
                    x: x as f32 / 10000.,
                    y: y as f32 / 10000.,
                    right: r as f32 / 10000.,
                    bottom: b as f32 / 10000.,
                });
            }
            self.results.push(item);
        }
    }

    pub fn update(&mut self, j: &Value) {
        let kind = j["type"].as_str().unwrap_or("");
        let id = j["windowId"].num(0);
        if kind == "timeline" && id > 0 && (id != self.windowId || !self.waitingWindow) {
            return;
        }
        match kind {
            "modelConfig" | "modelSaved" | "modelError" | "modelResult" => {
                self.providerMessage(j);
                repaint();
                return;
            }
            "copied" if j["return"].boolean() && self.previewing() => {
                send("close");
                return;
            }
            "privacy" => self.excludedCount = rows_of(&j["excluded"]).len() as i32,
            "ask" => {
                self.readAsk(j);
                return;
            }
            "chatStore" => {
                if !self.memoryMessage(j) {
                    self.readChatStore(j);
                }
                return;
            }
            "askRejected" => {
                self.rejectAskInput(j);
                return;
            }
            "keys" => {
                for m in 0..2 {
                    self.keys[m] = j["values"][m].num(self.keys[m] as i64) as i32;
                    self.failed[m] = j["active"][m].num(1) == 0;
                }
                let result = j["result"].num(-1);
                if result >= 0 {
                    self.watch = false;
                    match result {
                        0 => self.notice("saved"),
                        2 => self.notice("duplicate"),
                        3 => self.tell("该组合已被其他应用或系统占用，原设置未变"),
                        4 => self.tell("未能保存，原设置未变"),
                        5 => self.tell("已停止录入快捷键"),
                        _ => self.notice("reserved"),
                    }
                }
            }
            _ if self.sheet == "welcome" => return,
            "timeline" => self.readTimeline(j),
            "enter" => {
                self.diagnostics.push_str(&format!(
                    "回溯呼出    原生首绘 {} ms · 就绪 {} ms\n",
                    j["feedback"].num(0),
                    j["ready"].num(0)
                ));
                if j["settings"].num(0) != 0 {
                    self.act("prefs", 0);
                }
            }
            "settings" => self.act("prefs", 0),
            "beginLab" => send("close"),
            "hits" => {
                if !self.onSearch() || j["id"].num(0) != self.findId {
                    return;
                }
                self.readHits(j);
            }
            "text" if self.sheet == "text" && self.textId == j["id"].num(0) => {
                self.ocrText = j["text"].str();
                if self.ocrText.is_empty() {
                    self.ocrText = "未识别到文字".into();
                }
            }
            "startup" => {
                self.startup = j["code"].num(-1) as i32;
                self.login = matches!(self.startup, 1 | 3 | 4);
                match self.startup {
                    ..0 => self.tell("无法访问启动项，请检查路径或系统策略"),
                    2 => self.tell("已被 Windows 禁用，请在系统启动应用中检查"),
                    3 => self.tell("系统策略要求启动"),
                    4 => self.tell("启动项指向其他位置，可关闭后重新开启"),
                    _ => (),
                }
            }
            "move" => self.busy = j["busy"].boolean(),
            "target" => self.ask(
                format!(
                    "迁移本地历史、文字索引和收藏，校验通过后移除原库。请使用个人本地目录。\n{}",
                    j["path"].str()
                ),
                "moveApproved",
            ),
            _ => (),
        }
        if (kind == "timeline" && j.get("stars").is_some()) || kind == "stars" {
            self.stars.clear();
            self.stars.extend(
                rows_of(&j["stars"])
                    .iter()
                    .map(|pair| (pair[0].num(0) as i32, pair[1].num(0))),
            );
            self.stars.sort_by(|a, b| b.1.cmp(&a.1));
        }
        if let Some(message) = j["message"].as_str().filter(|s| !s.is_empty()) {
            self.tell(message);
        }
        repaint();
    }

    pub fn copy(&self, text: &str) {
        if !text.is_empty() {
            send(json!({"cmd":"clip","text":text}).to_string());
        }
    }
    pub fn matchApps(&mut self) {
        self.appMatches.clear();
        self.appOffset = 0;
        self.focus.clear();
        let needle = folded(&self.appTerm);
        for (i, name) in self.apps.iter().enumerate() {
            if needle.is_empty()
                || folded(name).contains(&needle)
                || folded(&Self::title(name)).contains(&needle)
            {
                self.appMatches.push(i as i32);
            }
        }
        if let Some(i) = self.appMatches.first() {
            self.focus = format!("app/{i}");
        }
    }
    pub fn clearSearch(&mut self) {
        self.menuReturn = "-".into();
        self.period = 0;
        self.literal = false;
        self.textOnly = false;
        self.rangeLabel.clear();
        self.searchError.clear();
        self.fullLine.clear();
        self.findId += 1;
        self.findDue = 0.;
        self.searching = false;
        self.appending = false;
        self.nextPage.clear();
        self.query.clear();
        self.composition.clear();
        self.pendingHigh = 0;
        self.caret = 0;
        self.selecting = false;
        self.filter.clear();
        self.app.clear();
        self.appMatches.clear();
        self.appTerm.clear();
        self.appSelected = false;
        self.scrollY = 0.;
        self.scrollTarget = 0.;
        self.slidingBar = false;
        self.results.clear();
        self.appsOpen = false;
        self.resultOffset = 0;
        self.appOffset = 0;
        self.selected = 0;
        send(modelCommand("cancelFind", ""));
    }
    pub fn selectResult(&mut self, i: i32) {
        if i < 0 || i >= self.results.len() as i32 {
            return;
        }
        self.selected = i;
        self.focus = "results".into();
        let y = Self::firstRow + (i / self.cols.max(1)) as f32 * Self::rowPitch;
        let high = y - Self::clipTop - 10.;
        self.scrollTo(
            self.scrollTarget.max(y + 260. - self.clipBottom).min(high),
            intro::motion(),
        );
    }
    pub fn find(&mut self, immediate: bool) {
        self.pinned.clear();
        self.scrollY = 0.;
        self.scrollTarget = 0.;
        self.slidingBar = false;
        self.findId += 1;
        self.results.clear();
        self.searchError.clear();
        self.appending = false;
        self.nextPage.clear();
        self.resultOffset = 0;
        self.selected = 0;
        self.searching = true;
        self.focus.clear();
        send(modelCommand("cancelFind", ""));
        self.findDue = ms() + 130.;
        if immediate {
            self.schedule();
        }
    }

    fn dateResults(&mut self, a: i64, b: i64) {
        if self.filter == "star" {
            for &(lane, t) in &self.stars {
                if t < a || t >= b {
                    continue;
                }
                for k in 0..2 {
                    if lane != k && lane != 2 {
                        continue;
                    }
                    let Some(segment) = self.segment(k, t) else {
                        continue;
                    };
                    if !self.app.is_empty() && self.app != segment.app {
                        continue;
                    }
                    self.results.push(SearchResult {
                        lane,
                        t,
                        text: "收藏".into(),
                        thumbLane: k,
                        ..Default::default()
                    });
                    break;
                }
                if self.results.len() >= 60 {
                    break;
                }
            }
        } else {
            for (k, line) in self.runs.iter().enumerate() {
                if !self.filter.is_empty() && self.filter != "all" && self.filter != k.to_string() {
                    continue;
                }
                let end = line.partition_point(|s| s.a < b);
                let matching = line[..end]
                    .iter()
                    .rev()
                    .take_while(|s| s.b > a)
                    .filter(|s| self.app.is_empty() || self.app == s.app)
                    .take(60);
                for segment in matching {
                    self.results.push(SearchResult {
                        lane: k as i32,
                        t: segment.a.max(a),
                        text: "时间定位".into(),
                        thumbLane: k as i32,
                        ..Default::default()
                    });
                }
            }
            self.results.sort_by(|x, y| y.t.cmp(&x.t));
            self.results.truncate(60);
        }
        self.searching = false;
    }
    pub fn schedule(&mut self) {
        self.findDue = 0.;
        if !self.onSearch() {
            return;
        }
        let query = self.query.encode_utf16().collect::<Vec<_>>();
        let selection = calendar::search(
            &query,
            self.pos,
            self.period,
            self.literal,
            now_ms() / 1000 * 1000,
        );
        let part = |start: usize, n: usize| String::from_utf16_lossy(&query[start..start + n]);
        self.rangeLabel = part(selection.label_start, selection.label_len);
        let term = part(selection.term_start, selection.term_len);
        let date = selection.until > selection.from;
        if !self.appending {
            self.from = selection.from;
            self.until = selection.until;
        }
        if date && !self.earlier && !self.later && self.windowEnd == 0 {
            self.dateResults(self.from, self.until);
            return;
        }
        let needle = folded(&term);
        let aliases = self
            .apps
            .iter()
            .filter(|name| !needle.is_empty() && folded(&Self::title(name)).contains(&needle))
            .collect::<Vec<_>>();
        let filter = if self.textOnly {
            format!("text{}", self.filter)
        } else {
            self.filter.clone()
        };
        let mut command = json!({"cmd":"find","id":self.findId,"q":needle,"filter":filter,"app":folded(&self.app),"aliases":aliases});
        if date {
            command["from"] = self.from.into();
            command["until"] = self.until.into();
        }
        if self.appending {
            command["before"] = serde_json::from_str(&self.nextPage).unwrap_or(Value::Null);
        }
        send(command.to_string());
    }

    pub fn previewLine(&mut self, i: i32) {
        let rows = if self.editingSearch() {
            &self.results
        } else {
            &self.saved.results
        };
        let Some(item) = rows.get(i as usize).filter(|item| !item.line.is_empty()) else {
            self.tell("无法确定唯一命中行，请查看原画面");
            return;
        };
        self.fullLine = item.line.clone();
        self.previousSheet = self.sheet.clone();
        self.sheet = "line".into();
        self.focus = "copyLine".into();
        self.scroll = 0;
        self.playing = false;
        self.gliding = false;
    }
    pub fn groupMove(&mut self, dir: i32) {
        if !self.saved.valid || self.outside(self.pos) {
            return;
        }
        let Some(r) = self.saved.results.get(self.saved.selected as usize) else {
            return;
        };
        if r.count <= 1 || r.oldest > r.t {
            return;
        }
        let Some(list) = self.times.get(r.thumbLane as usize) else {
            return;
        };
        let mut index = list.partition_point(|&time| time < self.pos);
        if dir < 0 {
            let Some(previous) = index.checked_sub(1) else {
                return;
            };
            index = previous;
        } else if list.get(index) == Some(&self.pos) {
            index += 1;
        }
        let Some(&target) = list.get(index) else {
            return;
        };
        if target < r.oldest || target > r.t {
            return;
        }
        self.lane = r.lane;
        let pinned = (target == r.t).then(|| r.marks.clone());
        self.moveTo(target);
        if let Some(marks) = pinned {
            self.pinned = marks;
        }
    }
    pub fn moreResults(&mut self) {
        if self.nextPage.is_empty()
            || self.searching
            || self.findDue != 0.
            || !self.editingSearch()
            || self.scrollTarget + Self::rowPitch < self.maxScroll()
        {
            return;
        }
        self.appending = true;
        self.searching = true;
        self.findId += 1;
        self.schedule();
    }
    pub fn checkWindow(&mut self) {
        if !self.timelineReady
            || (!self.earlier && !self.later)
            || self.measuring
            || self.onSearch()
            || self.failedWindowAt == self.pos
        {
            return;
        }
        if self.waitingWindow {
            if ms() - self.windowRequested < 10000. {
                return;
            }
            self.waitingWindow = false;
            self.failedWindowAt = self.requestedAt;
            self.tell("历史定位超时，请重新选择时刻");
            repaint();
            if self.requestedAt == self.pos {
                return;
            }
        }
        let margin = (self.windowEnd.saturating_sub(self.windowStart) / 8).clamp(0, 90000);
        if !self.outside(self.pos) {
            if !(self.earlier && self.pos < self.windowStart.saturating_add(margin))
                && !(self.later && self.pos >= self.windowEnd.saturating_sub(margin))
            {
                return;
            }
            // A long idle gap should not trigger an identical query on every repaint.
            if self.requestedAt >= 0 && (self.pos - self.requestedAt).abs() < (margin / 2).max(1) {
                return;
            }
        }
        self.waitingWindow = true;
        self.failedWindowAt = -1;
        self.requestedAt = self.pos;
        self.windowRequested = ms();
        self.windowId += 1;
        send(json!({"cmd":"window","id":self.windowId,"at":self.pos}).to_string());
    }
}

impl Model {
    // Issue one decode at a time. Only the elapsed intervals survive a probe.
    pub fn startProbe(&mut self) {
        if self.measuring {
            self.stopProbe("已停止自测");
            return;
        }
        if !self.timelineReady || !complete() {
            self.tell("等待当前画面就绪，再开始自测");
            return;
        }
        let lanes = self.times.iter().filter(|v| !v.is_empty()).count();
        if lanes == 0 {
            self.tell("当前历史没有画面");
            return;
        }
        if self
            .times
            .iter()
            .any(|times| !times.is_empty() && times.len() < 20)
        {
            self.tell("每个屏幕至少需要 20 个录制时刻");
            return;
        }
        let mut seed =
            unsafe { windows::Win32::System::SystemInformation::GetTickCount64() } as u32;
        let mut pick = |n: usize| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            seed as usize % n
        };
        self.probeTimes.clear();
        self.probeList.clear();
        let groups = 20 / lanes;
        for (m, samples) in self.times.iter().enumerate().filter(|(_, v)| !v.is_empty()) {
            for k in 0..groups {
                let start = k * samples.len() / groups;
                let end = (k + 1) * samples.len() / groups;
                self.probeList
                    .push((m as i32, samples[start + pick(end - start)]));
            }
        }
        for n in (2..=self.probeList.len()).rev() {
            self.probeList.swap(n - 1, pick(n));
        }
        self.measuring = true;
        self.playing = false;
        self.gliding = false;
        self.nextProbe();
    }
    pub fn nextProbe(&mut self) {
        let i = self.probeTimes.len();
        if i == 20 {
            self.probeTimes.sort_by(f64::total_cmp);
            self.stopProbe(format!(
                "随机定位 20 次 · P50 {} ms · P95 {} ms",
                self.probeTimes[9].round() as i32,
                self.probeTimes[18].round() as i32
            ));
            return;
        }
        let Some(&(m, t)) = self.probeList.get(i) else {
            return;
        };
        self.probeNote = format!("正在定位  {} / 20", i + 1);
        self.probeStarted = ms();
        self.probeID = request(m, t, false);
    }
    pub fn stopProbe(&mut self, note: impl Into<String>) {
        if !self.measuring {
            return;
        }
        self.measuring = false;
        self.probeID = 0;
        self.probeNote = note.into();
        self.probeList.clear();
        self.probeTimes.clear();
        forgetFrames();
        repaint();
    }
    pub fn measured(&mut self, result: &Value) -> bool {
        if !self.measuring || self.probeID != result["id"].num(0) {
            return false;
        }
        let Some(&(m, t)) = self.probeList.get(self.probeTimes.len()) else {
            return false;
        };
        if result["at"].num(-1) != t
            || result["m"].num(-1) != m as i64
            || !result["error"].str().is_empty()
        {
            self.stopProbe("自测未通过 · 未收到目标画面");
            return true;
        }
        self.probeTimes.push(ms() - self.probeStarted);
        self.nextProbe();
        repaint();
        true
    }
    pub fn tick(&mut self) -> bool {
        let now = ms();
        let mut changed = false;
        if self.measuring && now - self.probeStarted > 8000. {
            self.stopProbe("自测未通过 · 定位超时");
            changed = true;
        }
        if !self.toast.is_empty() && now >= self.expiry {
            self.toast.clear();
            changed = true;
        }
        if self.findDue != 0. && now >= self.findDue {
            self.schedule();
            changed = true;
        }
        if self.gliding {
            let remaining = 1. - ((now - self.glideAt) / 155.).clamp(0., 1.);
            self.pos = self.glideTarget
                + ((self.glideOrigin - self.glideTarget) as f64 * remaining.powi(3)) as i64;
            if self.pos == self.glideTarget {
                self.gliding = false;
            }
            changed = true;
        }
        if self.playing {
            let elapsed = (now - self.lastTick).clamp(0., 140.) * self.rate as f64 + self.remainder;
            let jump = elapsed as i64;
            self.lastTick = now;
            self.remainder = elapsed - jump as f64;
            self.pos = self.last.min(self.pos + jump);
            if self.pos >= self.last {
                self.playing = false;
            }
            changed = true;
        }
        changed
    }
    pub fn bindKey(&mut self, k: i32) {
        if !self.watch {
            return;
        }
        if !shortcuts::valid(k as u32) {
            self.notice("reserved");
            return;
        }
        self.watch = false;
        send(format!("keySet{}:{k}", self.hot));
    }
    pub fn choose(&mut self, i: i32) {
        match std::mem::replace(&mut self.picker, "-".into()).as_str() {
            "range" => {
                self.period = i.clamp(0, 5);
                self.literal = false;
                self.find(true);
            }
            "days" => self.days = Self::dayOptions[i.clamp(0, Self::dayCount - 1) as usize],
            "gib" => self.gib = 1 << i.clamp(0, Self::capacityCount - 1),
            "backend" => send(json!({"cmd":"backend","path":3-i.clamp(0,2)}).to_string()),
            _ => (),
        }
    }
    pub fn changeMonth(&mut self, step: i32) {
        calendar::ui_change_month(
            &mut self.year,
            &mut self.month,
            &mut self.day,
            step,
            self.first,
            self.last,
        );
    }
    pub fn digit(&mut self, digit: i32) {
        if calendar::ui_time_digit(&mut self.entered, &mut self.field, &mut self.digits, digit) {
            self.focus = format!("t{}", self.field);
        }
    }
    pub fn jump(&mut self) {
        let [hh, mm, ss] = self.entered;
        let t = asLocal(self.year, self.month, self.day, hh, mm, ss);
        if t < 0 {
            self.tell("此时间不存在，请检查日期和时区");
            return;
        }
        if t < self.first - 999 || t > self.last {
            self.tell("超出记录范围");
            return;
        }
        self.moveTo(t);
        self.sheet = "-".into();
        self.field = -1;
    }
    pub fn ask(&mut self, body: impl Into<String>, action: impl Into<String>) {
        self.playing = false;
        self.gliding = false;
        self.scroll = 0;
        self.previousSheet = self.sheet.clone();
        self.confirmation = body.into();
        self.confirmAction = action.into();
        self.sheet = "confirm".into();
        self.focus = "cancel".into();
        self.picker = "-".into();
    }

    fn escape(&mut self) {
        if self.watch {
            self.watch = false;
            send("keyCancel");
        } else if self.picker != "-" {
            self.picker = "-".into();
        } else if self.appsOpen {
            self.appsOpen = false;
            self.composition.clear();
        } else if self.sheet != "-" {
            if self.onSearch() {
                self.clearSearch();
                if self.ask.chatOpen {
                    self.caret = utf16_len(&self.ask.chatDraft);
                }
            }
            if self.sheet == "settings" {
                self.days = self.originalDays;
                self.gib = self.originalGib;
            }
            self.sheet = "-".into();
            self.field = -1;
            self.scroll = 0;
        } else if self.large {
            self.large = false;
        } else if self.ask.chatOpen
            && self.ask.chatState == "confirm"
            && self.ask.chatPop.is_empty()
        {
            self.cancelAsk();
        } else if self.saved.valid {
            let saved = std::mem::take(&mut self.saved);
            self.sheet = if saved.app.is_empty() {
                "search"
            } else {
                "filter"
            }
            .into();
            self.query = saved.query;
            self.caret = saved.caret.min(utf16_len(&self.query));
            self.period = saved.period;
            self.literal = saved.literal;
            self.textOnly = saved.textOnly;
            self.rangeLabel = saved.label;
            self.from = saved.a;
            self.until = saved.b;
            self.filter = saved.filter;
            self.app = saved.app;
            self.nextPage = saved.next;
            self.selected = saved.selected;
            self.results = saved.results;
            self.scrollTo(saved.y, false);
            self.focus = "results".into();
        } else if self.ask.chatOpen {
            self.askAction(if self.ask.chatPop.is_empty() {
                "toggle"
            } else {
                "dismiss"
            });
        } else {
            send("close");
        }
    }

    fn visitResult(&mut self, i: i32) {
        let Some(item) = self.results.get(i as usize) else {
            return;
        };
        self.lane = item.lane;
        self.moveTo(item.t);
        self.pinned = self.results[i as usize].marks.clone();
        self.saved = SavedSearch {
            valid: true,
            query: std::mem::take(&mut self.query),
            filter: std::mem::take(&mut self.filter),
            app: std::mem::take(&mut self.app),
            next: std::mem::take(&mut self.nextPage),
            selected: i,
            y: self.scrollY,
            results: std::mem::take(&mut self.results),
            caret: self.caret,
            period: self.period,
            literal: self.literal,
            textOnly: self.textOnly,
            label: std::mem::take(&mut self.rangeLabel),
            a: self.from,
            b: self.until,
        };
        self.clearSearch();
        self.sheet = "-".into();
    }

    fn adjacent(&mut self, op: &str) {
        let forward = op == "next" || op.starts_with("gapNext");
        let gap = op.starts_with("gap");
        let pick = if gap {
            op.as_bytes()
                .last()
                .map_or(-1, |&last| last as i32 - b'0' as i32)
        } else {
            self.lane
        };
        let mut target = if forward {
            if self.later {
                self.windowEnd
            } else {
                self.last
            }
        } else if self.earlier {
            self.windowStart.saturating_sub(1)
        } else {
            self.first
        };
        for (i, line) in self.runs.iter().enumerate() {
            if pick != 2 && pick != i as i32 {
                continue;
            }
            if forward {
                let index = line.partition_point(|s| s.a <= self.pos);
                if let Some(next) = line.get(index) {
                    target = target.min(next.a);
                }
            } else if let Some(index) = line.partition_point(|s| s.a < self.pos).checked_sub(1) {
                target = target.max(if gap {
                    line[index].b - 1
                } else {
                    line[index].a
                });
            }
        }
        self.moveTo(target);
    }

    // Modal surfaces consume commands before the timeline or search controls.
    pub fn act(&mut self, op: &str, n: i64) {
        self.hoverTime = -1;
        self.focus.clear();
        self.gliding = false;
        let op = if matches!(op, "cancel" | "searchEnd") {
            "esc"
        } else {
            op
        };
        if self.sheet == "main" {
            self.sheet = std::mem::replace(&mut self.menuReturn, "-".into());
            self.statusLeft = false;
            if matches!(op, "esc" | "status" | "more") {
                return;
            }
        }
        if self.measuring && !matches!(op, "measure" | "diagCopy" | "copy") {
            self.stopProbe("已停止自测");
        }
        if let Some(command) = op.strip_prefix("cfg/") {
            self.providerAction(command);
            return;
        }
        if self.sheet == "model" {
            if op == "esc" {
                self.providerAction("esc");
            }
            return;
        }
        if op == "excludeApps" && matches!(self.sheet.as_str(), "settings" | "welcome") {
            self.cancelAsk();
            send(modelCommand("privacy", ""));
            return;
        }
        if self.sheet == "welcome" {
            match op {
                "mode2" | "wgc" => self.wgc = true,
                "mode3" => self.wgc = false,
                "start" => send(if self.wgc { "startWGC" } else { "startDDA" }),
                "esc" | "closeView" => send("close"),
                _ => (),
            }
            return;
        }
        if self.sheet == "confirm" {
            if !matches!(op, "esc" | "confirm") {
                return;
            }
            let action = std::mem::take(&mut self.confirmAction);
            self.sheet = self.previousSheet.clone();
            if op == "confirm" {
                if action == "moveApproved" {
                    send(modelCommand(&action, ""));
                } else {
                    send(action);
                }
            } else if action == "moveApproved" {
                send(modelCommand("moveCancel", ""));
            }
            return;
        }
        if let Some(command) = op
            .strip_prefix("ask/")
            .filter(|_| self.sheet == "-" || self.editingSearch())
        {
            self.askAction(command);
            return;
        }
        if self.previewing() {
            if op == "esc" {
                self.sheet = self.previousSheet.clone();
                self.fullLine.clear();
                self.scroll = 0;
            } else if op == "copyLine" && !self.fullLine.is_empty() {
                send(json!({"cmd":"clip","return":true,"text":self.fullLine}).to_string());
            }
            return;
        }
        if op == "esc" {
            self.escape();
            return;
        }
        if self.watch {
            if op == "chord" {
                self.bindKey(n as i32 | 0x300);
            }
            return;
        }
        if self.picker != "-" {
            if op == "select" {
                self.choose(n as i32);
            } else if op.starts_with("opt") {
                self.choose(itemIndex(op, 3));
            } else {
                self.picker = "-".into();
            }
            return;
        }
        match op {
            "closeView" => send("close"),
            "tab" | "backtab" => {
                if !self.runs[1].is_empty() {
                    self.lane = (self.lane + if op == "tab" { 1 } else { 2 }) % 3;
                }
            }
            "screens" => {
                self.playing = false;
                self.sheet = if self.sheet == "screens" {
                    "-"
                } else {
                    "screens"
                }
                .into();
            }
            _ if op == "view" || op.starts_with('@') => {
                let value = if op == "view" {
                    n as i32
                } else {
                    itemIndex(op, 1)
                };
                if value == 0 || (matches!(value, 1 | 2) && !self.runs[1].is_empty()) {
                    self.lane = value;
                }
                self.sheet = "-".into();
            }
            "latest" | "oldest" => {
                if self.onSearch() {
                    self.clearSearch();
                }
                self.moveTo(if op == "latest" {
                    self.last
                } else {
                    self.first
                });
                self.sheet = "-".into();
            }
            "seek" => self.moveTo(n),
            "slide" => self.moveTo(self.pos.saturating_add(n)),
            "next2" | "prev2" => self.moveTo(self.pos + if op == "next2" { 2000 } else { -2000 }),
            _ if matches!(op, "next" | "previous") || op.starts_with("gap") => self.adjacent(op),
            "fav" | "star" => {
                self.playing = false;
                if !self.haveFrames() {
                    return;
                }
                let existing = self
                    .stars
                    .iter()
                    .find(|&&(m, at)| m == self.lane && at > self.pos - 850 && at < self.pos + 850);
                send(json!({"cmd":"star","m":self.lane,"t":existing.map_or(self.pos,|&(_,at)|at),"add":existing.is_none()}).to_string());
            }
            "speed" => {
                self.rate = match self.rate {
                    30 => 60,
                    60 => 120,
                    120 => 1,
                    1 => 10,
                    _ => 30,
                }
            }
            "play" | "space" => {
                if !self.haveFrames() {
                    return;
                }
                self.playing = !self.playing;
                if self.playing {
                    self.playRun += 1;
                    self.pinned.clear();
                    if self.pos >= self.last - 1 {
                        self.pos = self.first;
                    }
                    self.lastTick = ms();
                    self.remainder = 0.;
                }
            }
            "in" | "out" | "wheel" => {
                self.zoom = self
                    .zoom
                    .saturating_add(match op {
                        "in" => -1,
                        "out" => 1,
                        _ => n as i32,
                    })
                    .clamp(0, 3)
            }
            "scale" => self.zoom = (self.zoom + 1) % 4,
            "dbl" if self.lane == 2 => self.lane = i32::from(n != 0),
            "fit" | "dbl" if self.haveFrames() => self.large = !self.large,
            "when" if self.haveFrames() => {
                self.playing = false;
                self.sheet = if self.sheet == "time" { "-" } else { "time" }.into();
                let clock = clockParts(self.pos);
                self.year = clock.year;
                self.month = clock.month;
                self.day = clock.day;
                self.entered = [clock.hour, clock.minute, clock.second];
                self.field = -1;
                self.digits = 0;
            }
            "t0" | "t1" | "t2" => {
                self.field = (op.as_bytes()[1] - b'0') as i32;
                self.digits = 0;
                self.focus = op.into();
            }
            "jumpGo" => self.jump(),
            "monthPrev" | "earlier" => self.changeMonth(-1),
            "monthNext" | "later" => self.changeMonth(1),
            _ if op.starts_with("date") => {
                self.day = itemIndex(op, 4).clamp(1, monthLength(self.year, self.month))
            }
            "more" | "status" => {
                self.playing = false;
                self.statusLeft = op == "status";
                self.menuReturn = if self.editingSearch() {
                    self.sheet.clone()
                } else {
                    "-".into()
                };
                self.sheet = "main".into();
            }
            "keys" | "diag" | "privacy" | "prefs" => {
                if self.onSearch() {
                    self.clearSearch();
                }
                self.large = false;
                self.playing = false;
                self.scroll = 0;
                self.sheet = match op {
                    "keys" => "help",
                    "prefs" => "settings",
                    _ => op,
                }
                .into();
                if op == "prefs" {
                    self.days = self.originalDays;
                    self.gib = self.originalGib;
                    send(modelCommand("startup", ""));
                }
            }
            "pause" | "ocr" | "indexing" => {
                if op != "indexing" && !self.editingSearch() {
                    self.sheet = "-".into();
                }
                send(modelCommand(
                    if op == "pause" { "pause" } else { "ocr" },
                    "",
                ));
            }
            "glassLess" | "glassMore" if self.sheet == "settings" => {
                let value =
                    (self.transparency + if op == "glassLess" { -7 } else { 7 }).clamp(0, 35);
                if value != self.transparency {
                    send(json!({"cmd":"transparency","value":value}).to_string());
                }
            }
            "login" => {
                if !matches!(self.startup, 0 | 1 | 4) {
                    self.tell("请在 Windows 启动应用中检查");
                    return;
                }
                send(json!({"cmd":"startup","enable":!self.login}).to_string());
            }
            "choose" | "folder" if !self.busy => send("chooseFolder"),
            "access" | "requestBorder" | "keepBorder" => {
                if self.backend == 3 {
                    self.act("prefs", 0);
                } else if self.border == "pending" {
                    self.tell("等待 Windows 授权");
                } else if self.border == "allowed" {
                    send(modelCommand("keepBorder", ""));
                } else {
                    self.ask(
                        "允许后，所有活动屏幕都将请求关闭系统采集黄边。仍可使用快捷键或托盘暂停。",
                        modelCommand("requestBorder", ""),
                    );
                }
            }
            "apply" => {
                let reduce = self.days < self.originalDays || self.gib < self.originalGib;
                let command =
                    json!({"cmd":"retention","days":self.days,"gib":self.gib,"confirm":reduce})
                        .to_string();
                if reduce {
                    self.ask(
                        "缩短保留范围会立即清理较早的画面和文字。收藏所在的视频段会保留。继续吗？",
                        command,
                    );
                } else {
                    send(command);
                }
            }
            "eraseAll" | "eraseRecent" => {
                let all = op == "eraseAll";
                self.ask(if all{"永久删除全部画面、文字、收藏和对话？已保存的个人偏好仍会保留。此操作无法撤销。"}
                    else{"永久删除最近 15 分钟的画面、文字及对应收藏？此操作无法撤销。"},
                    json!({"cmd":"erase","all":all}).to_string());
            }
            "lab" | "labRun" => {
                if self.paused || self.backend == 0 || self.border == "pending" {
                    self.tell("请先确认采集方式并恢复记录");
                    return;
                }
                self.ask("请关闭敏感内容。将暂停个人历史并在两块屏幕上依次测试三种采集方式，每组 60 秒。临时加密库会自动清理，报告仅含设备与统计信息。打开回溯可中止。",modelCommand("labRun",""));
            }
            "labOpen" if self.report => send(modelCommand("labOpen", "")),
            "measure" if self.sheet == "diag" => self.startProbe(),
            "diagCopy" | "copy" => {
                if self.probeNote.is_empty() {
                    self.copy(&self.diagnostics);
                } else {
                    self.copy(&format!("{}\n{}", self.diagnostics, self.probeNote));
                }
            }
            "backend" | "days" | "gib" => {
                self.picker = op.into();
                self.option = match op {
                    "days" => (Self::dayOptions.partition_point(|&v| v < self.days) as i32)
                        .min(Self::dayCount - 1),
                    "gib" => (self.gib.max(1).ilog2() as i32).clamp(0, Self::capacityCount - 1),
                    _ => (3 - self.backend).clamp(0, 2),
                };
            }
            "resetKey0" | "resetKey1" => {
                self.hot = i32::from(op.ends_with('1'));
                self.watch = true;
                self.bindKey(shortcuts::DEFAULTS[self.hot as usize] as i32);
            }
            "hot0" | "hot1" => {
                self.hot = i32::from(op.ends_with('1'));
                self.watch = true;
                send(format!("keyWatch{}", self.hot));
            }
            "dismissNotice" => self.toast.clear(),
            "query" if self.onSearch() => {
                self.appsOpen = false;
                self.focus.clear();
            }
            "search" | "query" | "stars" => {
                self.saved = SavedSearch::default();
                self.period = 0;
                self.literal = false;
                self.textOnly = false;
                self.rangeLabel.clear();
                self.composition.clear();
                self.playing = false;
                self.large = false;
                self.sheet = "search".into();
                self.app.clear();
                self.query.clear();
                self.caret = 0;
                self.selecting = false;
                self.filter = if op == "stars" { "star" } else { "" }.into();
                self.find(true);
            }
            "appSelect" => {
                self.appsOpen = !self.appsOpen;
                self.appOffset = 0;
                self.appTerm.clear();
                self.composition.clear();
                self.appSelected = false;
                self.selecting = false;
                if self.appsOpen {
                    self.matchApps();
                }
            }
            _ if op == "all" || op.starts_with("app/") => {
                let choice = self
                    .apps
                    .get(itemIndex(op, 4) as usize)
                    .cloned()
                    .unwrap_or_default();
                self.app = if self.app == choice {
                    String::new()
                } else {
                    choice
                };
                self.appsOpen = false;
                self.composition.clear();
                self.sheet = if self.app.is_empty() {
                    "search"
                } else {
                    "filter"
                }
                .into();
                self.find(true);
            }
            "timeSearch" => {
                self.picker = "range".into();
                self.option = self.period;
            }
            "literal" => {
                self.literal = !self.literal;
                self.period = 0;
                self.find(true);
            }
            "textOnly" => {
                self.textOnly = !self.textOnly;
                self.find(true);
            }
            "favoriteFilter" => {
                self.filter = self
                    .filter
                    .strip_prefix("star")
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("star{}", self.filter));
                self.find(true);
            }
            _ if op.starts_with("filter") => {
                let i = itemIndex(op, 6);
                let prefix = if i == 3 || (i > 0 && self.filter.starts_with("star")) {
                    "star"
                } else {
                    ""
                };
                self.filter = format!(
                    "{prefix}{}",
                    match i {
                        1 => "0",
                        2 => "1",
                        _ => "",
                    }
                );
                self.find(true);
            }
            "nextPage" | "prevPage" => self.scrollBy(
                if op == "nextPage" { 2. } else { -2. } * Self::rowPitch,
                intro::motion(),
            ),
            _ if op.starts_with("line/") => self.previewLine(itemIndex(op, 5)),
            "previewLine" if self.saved.valid => self.previewLine(self.saved.selected),
            "groupBack" | "groupForward" => self.groupMove(if op == "groupBack" { -1 } else { 1 }),
            _ if op == "result" || op.starts_with("hit") => self.visitResult(if op == "result" {
                n as i32
            } else {
                itemIndex(op, 3)
            }),
            "ocrtext" => {
                let lane = if self.lane == 2 { n as i32 } else { self.lane };
                let at = self.frameAt(lane, self.pos);
                if at < 0 {
                    self.tell("此刻没有可识别的画面");
                    return;
                }
                self.playing = false;
                self.large = false;
                self.sheet = "text".into();
                self.ocrText = "正在识别屏幕文字…".into();
                self.scroll = 0;
                self.textId += 1;
                send(json!({"cmd":"text","m":lane,"t":at,"id":self.textId}).to_string());
            }
            "copyText" | "textCopy" => self.copy(&self.ocrText),
            _ => (),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeline_rejects_invalid_runs_and_frames_from_before_a_gap() {
        let mut m = Model::default();
        m.update(&json!({
            "type":"timeline",
            "runs":[[10,20,0,"Code"],[20,20,0,"zero"],[30,40,0,"Photos"],
                    [9,11,0,"late"],[10,45,1,"notepad"],[5,90,2,"invalid"]],
            "times":[[-1,10,10,9,15,31],[10]],
            "gaps":[[20,30,8]], "icons":{"explorer":"abc"}
        }));
        assert_eq!(m.times[0], [10, 15, 31]);
        assert_eq!(m.apps, ["notepad", "Photos", "Code", "explorer"]);
        assert_eq!((m.first, m.pos, m.last, m.lane), (10, 44, 44, 1));
        assert_eq!(m.frameAt(0, 19), 15);
        assert_eq!(m.frameAt(0, 20), -1);
        assert_eq!(m.frameAt(0, 30), -1);
        assert_eq!(m.frameAt(0, 31), 31);
        assert_eq!(m.frameAt(1, 20), 10);
        assert!(m.gap(0, 23).contains("隐私保护"));
        m.appTerm = "资源".into();
        m.matchApps();
        assert_eq!(m.appMatches, [3]);
        m.appTerm = "vs CODE".into();
        m.matchApps();
        assert_eq!(m.appMatches, [2]);
    }

    #[test]
    fn stale_window_cannot_override_location_or_restore_expired_bookmarks() {
        let mut m = Model::default();
        m.update(&json!({"type":"timeline","runs":[[200,300,0,"editor"]],
            "minTime":10,"maxTime":300,"hasEarlier":true,"windowStart":200,"windowEnd":300,
            "times":[[150],[]],"stars":[[0,220]],"prefs":{"days":14,"gib":8}}));
        assert_eq!(m.frameAt(0, 230), 150);
        m.moveTo(80);
        m.checkWindow();
        let ticket = m.windowId;
        assert!(m.waitingWindow);
        let mut older = json!({"type":"timeline","windowId":ticket+1,"runs":[[10,150,0,"editor"]],
            "minTime":10,"maxTime":300,"hasLater":true,"windowStart":10,"windowEnd":150,
            "times":[[10,70],[]]});
        m.update(&older);
        assert!(m.waitingWindow && m.outside(m.pos));
        older["windowId"] = ticket.into();
        m.update(&older);
        assert!(!m.waitingWindow && !m.outside(m.pos));
        assert_eq!((m.pos, m.frameAt(0, m.pos), m.days, m.gib), (80, 70, 14, 8));
        assert_eq!(m.stars, [(0, 220)]);
        older["stars"] = json!([]);
        m.update(&older);
        assert_eq!(m.stars, [(0, 220)]);
    }

    #[test]
    fn offscreen_search_marks_follow_the_resolved_thumbnail_and_result_return() {
        let mut m = Model {
            first: 1,
            last: 1000,
            earlier: true,
            windowStart: 500,
            sheet: "search".into(),
            query: "查找😀".into(),
            caret: 4,
            findId: 12,
            searching: true,
            ..Default::default()
        };
        let mut reply = json!({"type":"hits","id":11,"next":[88,0],"rows":[
            [0,90,"查找",0,[[0,100,200,900,450],[1,100,200,900,450],[0,0,20,0,30]],"完整",3,60,"Code"],
            [2,120,"双屏",2],[-1,30,"无效",0]
        ]});
        m.update(&reply);
        assert!(m.searching && m.results.is_empty());
        reply["id"] = 12.into();
        m.update(&reply);
        assert_eq!(m.results.len(), 1);
        assert_eq!(m.results[0].marks.len(), 1);
        assert_eq!(m.results[0].marks[0].at, 90);
        m.resolveThumb(0, 90, 70);
        assert_eq!(m.thumbAt(0, 90), 70);
        m.act("result", 0);
        assert_eq!((m.pos, m.pinned[0].at), (90, 70));
        assert!(m.saved.valid && m.results.is_empty());
        m.act("esc", 0);
        assert_eq!(
            (m.query.as_str(), m.caret, m.nextPage.as_str()),
            ("查找😀", 4, "[88,0]")
        );
        assert_eq!(m.results[0].line, "完整");
        assert_eq!(m.results[0].marks[0].at, 70);
    }

    #[test]
    fn archive_actions_require_confirmation_before_any_command_is_queued() {
        COMMANDS.with_borrow_mut(VecDeque::clear);
        let mut m = Model {
            sheet: "settings".into(),
            ..Default::default()
        };
        for op in ["eraseRecent", "eraseAll"] {
            m.act(op, 0);
            assert_eq!((m.sheet.as_str(), m.focus.as_str()), ("confirm", "cancel"));
            m.act("esc", 0);
            assert!(COMMANDS.with_borrow(VecDeque::is_empty));
            m.act(op, 0);
            m.act("confirm", 0);
            let Some(Effect::Send(text)) = COMMANDS.with_borrow_mut(VecDeque::pop_front) else {
                panic!("missing command")
            };
            assert_eq!(
                serde_json::from_str::<Value>(&text).unwrap(),
                json!({"cmd":"erase","all":op=="eraseAll"})
            );
        }
        m.update(&json!({"type":"target","path":"fake\\history.db"}));
        m.act("confirm", 0);
        let Some(Effect::Send(text)) = COMMANDS.with_borrow_mut(VecDeque::pop_front) else {
            panic!("missing command")
        };
        assert_eq!(
            serde_json::from_str::<Value>(&text).unwrap(),
            json!({"cmd":"moveApproved"})
        );
        assert!(COMMANDS.with_borrow(VecDeque::is_empty));
    }
}
