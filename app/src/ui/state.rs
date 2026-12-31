//! Rewind view state. Keep only the currently loaded timeline window,
// visible search page and the user's explicit return location in memory.
use super::*;
use crate::calendar_native as calendar;
pub use crate::calendar_native::DayState;

pub use lifeos_core::view::*;
#[derive(Clone)]
pub struct Model {
    pub(super) tools: export::LocalTools,
    pub(super) about: about::About,
    pub(super) ask: AskState,
    pub(super) cfg: ConfigState,
    pub(super) watch: WatchState,
    pub(super) option: i32,
    pub(super) scroll: i32,
    pub(super) scrollMax: i32,
    pub(super) selecting: bool,
    pub(super) pendingHigh: u16,
    pub(super) caret: usize,
    pub(super) composition: String,
    pub(super) focus: String,
    pub(super) textId: i64,
    pub(super) expiry: f64,
    pub(super) ocrText: String,
    pub(super) message: String,
    pub(super) confirmation: String,
    pub(super) sheet: String,
    pub(super) picker: String,
    pub(super) toast: String,
    pub(super) confirmAction: String,
    pub(super) previousSheet: String,
    pub(super) statusLeft: bool,
    pub(super) menuReturn: String,
    pub(super) timeline: TimelineState,
    pub(super) player: PlaybackState,
    pub(super) resultsView: ResultsState,
    pub(super) prefs: PreferencesState,
    pub(super) calendarView: CalendarState,
    pub(super) probe: ProbeState,
    pub(super) pointer: PointerState,
}
impl Default for Model {
    fn default() -> Self {
        Self {
            tools: Default::default(),
            about: Default::default(),
            ask: Default::default(),
            cfg: Default::default(),
            watch: Default::default(),
            option: 0,
            scroll: 0,
            scrollMax: 0,
            selecting: false,
            pendingHigh: 0,
            caret: 0,
            composition: String::new(),
            focus: String::new(),
            textId: 0,
            expiry: 0.,
            ocrText: String::new(),
            message: String::new(),
            confirmation: String::new(),
            sheet: "-".into(),
            picker: "-".into(),
            toast: String::new(),
            confirmAction: String::new(),
            previousSheet: "-".into(),
            statusLeft: false,
            menuReturn: "-".into(),
            timeline: Default::default(),
            player: Default::default(),
            resultsView: Default::default(),
            prefs: Default::default(),
            calendarView: Default::default(),
            probe: Default::default(),
            pointer: Default::default(),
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
        self.timeline.outside(t)
    }
    pub fn thumbAt(&self, m: i32, t: i64) -> i64 {
        if !self.outside(t) {
            return self.frameAt(m, t);
        }
        self.timeline.thumbKeys.get(&(m, t)).copied().unwrap_or(t)
    }
    // A bookmark may point into a still frame. Reconcile its overlays with
    // the actual start key returned by the decoder.
    pub fn resolveThumb(&mut self, m: i32, t: i64, actual: i64) {
        if actual < 0 || actual >= t || !self.outside(t) {
            return;
        }
        if self.timeline.thumbKeys.len() >= 64 {
            self.timeline.thumbKeys.clear();
        }
        self.timeline.thumbKeys.insert((m, t), actual);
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
            self.resultsView
                .results
                .iter_mut()
                .skip(self.resultsView.resultOffset.max(0) as usize)
                .take(12)
                .for_each(resolve);
        } else if let Some(rows) = self.ask.chats.get_mut(self.ask.chatIndex as usize) {
            for row in rows {
                row.refs.iter_mut().for_each(resolve);
            }
        }
    }

    pub fn contentHeight(&self) -> f32 {
        self.resultsView.results.len().div_ceil(3) as f32 * Self::rowPitch + 6.
    }
    pub fn maxScroll(&self) -> f32 {
        (self.contentHeight() - (self.resultsView.clipBottom - Self::clipTop)).max(0.)
    }
    pub fn barSize(&self) -> f32 {
        let h = self.resultsView.clipBottom - Self::clipTop;
        (h * h / h.max(self.contentHeight())).max(36.)
    }
    pub fn barRange(&self) -> f32 {
        (self.resultsView.clipBottom - Self::clipTop - self.barSize()).max(1.)
    }
    pub fn barY(&self) -> f32 {
        Self::clipTop + self.barRange() * self.resultsView.scrollY / self.maxScroll().max(1.)
    }
    pub fn scrolling(&self) -> bool {
        self.editingSearch() && self.resultsView.scrollTarget != self.resultsView.scrollY
    }
    pub fn advanceScroll(&mut self) {
        if !self.onSearch() {
            return;
        }
        self.resultsView.scrollTarget = self.resultsView.scrollTarget.clamp(0., self.maxScroll());
        if self.scrolling() {
            let k = (((ms() - self.resultsView.scrollStarted) / 155.) as f32).clamp(0., 1.);
            self.resultsView.scrollY = self.resultsView.scrollTarget
                + (self.resultsView.scrollOrigin - self.resultsView.scrollTarget)
                    * (1. - k).powi(3);
        }
        self.resultsView.scrollY = self.resultsView.scrollY.clamp(0., self.maxScroll());
        let row = (((self.resultsView.scrollY + Self::clipTop - Self::firstRow + 21.)
            / Self::rowPitch) as i32)
            .max(0);
        self.resultsView.resultOffset = row * 3;
        let rows = ((self.resultsView.clipBottom + self.resultsView.scrollY - Self::firstRow)
            / Self::rowPitch)
            .ceil() as i32
            - row;
        self.resultsView.visibleResults = (rows * 3).clamp(3, 12);
    }
    pub fn scrollTo(&mut self, y: f32, animated: bool) {
        self.resultsView.scrollTarget = y.clamp(0., self.maxScroll());
        self.resultsView.scrollOrigin = self.resultsView.scrollY;
        self.resultsView.scrollStarted = ms();
        if !animated {
            self.resultsView.scrollY = self.resultsView.scrollTarget;
        }
        self.advanceScroll();
    }
    pub fn scrollBy(&mut self, dy: f32, animated: bool) {
        self.focus.clear();
        self.scrollTo(self.resultsView.scrollTarget + dy, animated);
        let row = (((self.resultsView.scrollTarget + Self::clipTop - Self::firstRow)
            / Self::rowPitch)
            .ceil() as i32)
            .max(0);
        self.resultsView.selected =
            (row * 3).min(self.resultsView.results.len().saturating_sub(1) as i32);
    }

    pub fn shortHistory(&self) -> bool {
        self.timeline.last - self.timeline.first < 600000
    }
    pub fn haveFrames(&self) -> bool {
        self.timeline.earlier
            || self.timeline.later
            || self.timeline.runs.iter().any(|line| !line.is_empty())
    }
    pub fn calendarDay(&self, a: i64, b: i64) -> DayState {
        let window = calendar::Window {
            first: self.timeline.first,
            last: self.timeline.last,
            start: self.timeline.windowStart,
            end: self.timeline.windowEnd,
            earlier: self.timeline.earlier,
            later: self.timeline.later,
            count: self.timeline.runs.each_ref().map(Vec::len),
        };
        calendar::day_state(&window, a, b, |lane, index| {
            let segment = &self.timeline.runs[lane][index];
            calendar::Interval {
                start: segment.a,
                end: segment.b,
            }
        })
    }
    pub fn panel(&self) -> &str {
        if self.prefs.watch {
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
        calendar::ui_month_allowed(
            self.calendarView.year,
            self.calendarView.month,
            step,
            self.timeline.first,
            self.timeline.last,
        )
    }
    pub fn enabled(&self, id: &str) -> bool {
        match id {
            "previous" => self.player.pos > self.timeline.first,
            "next" => self.player.pos < self.timeline.last,
            "in" => self.player.zoom > 0,
            "out" => self.player.zoom < 3,
            "monthPrev" | "earlier" => self.monthAllowed(-1),
            "monthNext" | "later" => self.monthAllowed(1),
            "@1" | "@2" => !self.timeline.runs[1].is_empty(),
            "play" | "star" | "fit" | "when" => self.haveFrames(),
            _ => true,
        }
    }
    pub fn adjustTime(&mut self, delta: i32) {
        calendar::ui_adjust_time(
            &mut self.calendarView.entered,
            self.calendarView.field,
            &mut self.calendarView.digits,
            delta,
        );
    }
    pub fn modal(&self) -> bool {
        matches!(
            self.sheet.as_str(),
            "line"
                | "frameExport"
                | "model"
                | "watch"
                | "about"
                | "mcp"
                | "settings"
                | "help"
                | "text"
                | "confirm"
                | "diag"
                | "historyTools"
        )
    }
    pub fn moving(&self) -> bool {
        self.probe.measuring
            || self.player.gliding
            || self.player.playing
            || (self.timeline.waitingWindow && !self.onSearch())
            || self.resultsView.findDue != 0.
            || !self.toast.is_empty()
    }
    pub fn span(&self) -> i64 {
        const SHORT: [i64; 4] = [30000, 120000, 300000, 600000];
        const LONG: [i64; 3] = [600000, 1800000, 3600000];
        let zoom = self.player.zoom.clamp(0, 3) as usize;
        if self.shortHistory() {
            SHORT[zoom]
        } else if zoom == 3 {
            7_200_000.max((self.timeline.last - self.timeline.first) * 105 / 100)
        } else {
            LONG[zoom]
        }
    }
    pub fn segment(&self, m: i32, t: i64) -> Option<&Segment> {
        self.timeline.segment(m, t)
    }
    pub fn frameAt(&self, m: i32, t: i64) -> i64 {
        self.timeline.frameAt(m, t)
    }
    pub fn gap(&self, m: i32, t: i64) -> String {
        let Some(runs) = self.timeline.runs.get(m as usize) else {
            return "屏幕不可用".into();
        };
        if !self.haveFrames() {
            return if !self.prefs.error.is_empty() {
                "记录未就绪 · 请查看硬件诊断"
            } else if self.prefs.paused {
                "已暂停记录"
            } else if self.prefs.privacyBlocked {
                "隐私保护已暂停双屏记录"
            } else {
                "还没有记录 · 返回桌面后自动开始"
            }
            .into();
        }
        if self.outside(t) {
            return if self.timeline.failedWindowAt == t {
                "历史定位超时，请重新选择时刻"
            } else {
                "正在定位…"
            }
            .into();
        }
        if self.segment(m, t).is_some() {
            return self.player.frameError[m as usize].clone();
        }
        if let Some(i) = self
            .timeline
            .gaps
            .partition_point(|g| g.a <= t)
            .checked_sub(1)
        {
            let g = self.timeline.gaps[i];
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
        } else if !self.timeline.earlier && t < runs[0].a {
            "早于本屏首条记录"
        } else if !self.timeline.later && t >= runs[runs.len() - 1].b {
            "晚于本屏最后一条记录"
        } else {
            "此时段没有保留画面"
        }
        .into()
    }
    pub fn glide(&mut self, target: i64, animated: bool) {
        self.pauseFollow();
        self.player.pinned.clear();
        let bounded = target.clamp(self.timeline.first, self.timeline.last);
        if !animated
            || bounded == self.player.pos
            || (bounded - self.player.pos).abs() > self.span() * 3 / 4
        {
            self.moveTo(bounded);
            return;
        }
        self.player.playing = false;
        self.pointer.hoverTime = -1;
        self.player.gliding = true;
        self.player.glideOrigin = self.player.pos;
        self.player.glideTarget = bounded;
        self.player.glideAt = ms();
    }
    pub fn moveTo(&mut self, t: i64) {
        self.pauseFollow();
        self.seekWithoutInput(t);
    }
    pub(super) fn seekWithoutInput(&mut self, t: i64) {
        self.player.pinned.clear();
        self.player.gliding = false;
        self.player.playing = false;
        self.player.pos = t.clamp(self.timeline.first, self.timeline.last);
        self.timeline.failedWindowAt = -1;
        self.pointer.hoverTime = -1;
    }
    pub fn starred(&self) -> bool {
        let start = self
            .timeline
            .stars
            .partition_point(|&(_, at)| at > self.player.pos + 849);
        self.timeline.stars[start..]
            .iter()
            .take_while(|&&(_, at)| at > self.player.pos - 850)
            .any(|&(lane, _)| lane == self.player.lane)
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
        if self.probe.measuring {
            self.stopProbe("历史已更新，自测已停止");
        }
        let window = j["windowId"].num(0) > 0;
        let reset = !self.timeline.timelineReady || !self.haveFrames();
        self.timeline.waitingWindow = false;
        self.timeline.failedWindowAt = -1;
        self.timeline.earlier = j["hasEarlier"].boolean();
        self.timeline.later = j["hasLater"].boolean();
        self.timeline.windowStart = j["windowStart"].num(0);
        self.timeline.windowEnd = j["windowEnd"].num(0);
        if !window {
            self.timeline.windowId += 1;
            self.resultsView.saved = SavedSearch::default();
            self.timeline.thumbKeys.clear();
            self.timeline.requestedAt = -1;
            self.prefs.excludedCount = rows_of(&j["excluded"]).len() as i32;
            if self.onSearch() {
                self.clearSearch();
                self.sheet = "-".into();
            }
            self.prefs.paused = j["paused"].boolean();
            self.prefs.ocr = j["ocr"].num(1) != 0;
            self.prefs.continuity = j["continuity"].boolean();
            self.prefs.report = j["report"].boolean();
            self.prefs.backend = j["backend"].num(3) as i32;
            self.prefs.border = if j["border"]["pending"].boolean() {
                "pending"
            } else if j["border"]["allowed"].boolean() {
                "allowed"
            } else {
                ""
            }
            .into();
            self.prefs.folder = j["prefs"]["folder"].str();
            self.prefs.transparency = j["prefs"]["transparency"].num(0).clamp(0, 35) as i32;
            self.prefs.days = j["prefs"]["days"].num(7) as i32;
            self.prefs.restored = j["prefs"]["restored"].boolean();
            self.prefs.originalDays = self.prefs.days;
            self.prefs.gib = j["prefs"]["gib"].num(2) as i32;
            self.prefs.originalGib = self.prefs.gib;
            self.prefs.privacyBlocked = j["privacyBlocked"].boolean();
            self.prefs.error = j["error"].str();
            self.prefs.history = j["diag"]["历史库"].str();
            self.prefs.diag = j["diag"].to_string();
            self.prefs.diagnostics.clear();
            if let Some(fields) = j["diag"].as_object() {
                use std::fmt::Write;
                for (k, v) in fields {
                    let value = v
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .unwrap_or_else(|| v.to_string());
                    let _ = writeln!(&mut self.prefs.diagnostics, "{k}    {value}");
                }
            }
            if !self.prefs.error.is_empty() {
                self.prefs
                    .diagnostics
                    .push_str(&format!("异常    {}\n", self.prefs.error));
            }
        }
        for m in 0..2 {
            self.timeline.runs[m].clear();
            self.player.frameError[m].clear();
            let line = rows_of(&j["times"][m]);
            let times = &mut self.timeline.times[m];
            times.clear();
            times.reserve(line.len());
            for t in line {
                let t = t.num(0);
                if t >= 0 && times.last().is_none_or(|last| t > *last) {
                    times.push(t);
                }
            }
        }
        self.timeline.gaps.clear();
        self.timeline.apps.clear();
        self.timeline.icons.clear();
        let mut latest = BTreeMap::<String, i64>::new();
        self.timeline.first = i64::MAX;
        self.timeline.last = 0;
        for row in rows_of(&j["runs"]) {
            let (a, b, m) = (row[0].num(0), row[1].num(0), row[2].num(-1));
            let Some(line) = self.timeline.runs.get_mut(m as usize) else {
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
            self.timeline.first = self.timeline.first.min(a);
            self.timeline.last = self.timeline.last.max(b - 1);
        }
        let (start, end) = (j["minTime"].num(0), j["maxTime"].num(0));
        if end > start && start >= 0 && end <= 32_503_680_000_000 {
            self.timeline.first = start;
            self.timeline.last = end - 1;
        }
        if !self.haveFrames() || self.timeline.first > self.timeline.last {
            self.timeline.first = now_ms() / 1000 * 1000;
            self.timeline.last = self.timeline.first;
        }
        self.timeline
            .gaps
            .extend(rows_of(&j["gaps"]).iter().map(|row| Gap {
                a: row[0].num(0),
                b: row[1].num(0),
                reason: row[2].num(0) as i32,
            }));
        if let Some(icons) = j["icons"].as_object() {
            for (name, v) in icons {
                latest.entry(name.clone()).or_default();
                if let Some(icon) = v.as_str().filter(|s| !s.is_empty()) {
                    self.timeline.icons.insert(name.clone(), icon.to_owned());
                }
            }
        }
        self.timeline.apps.extend(latest.keys().cloned());
        self.timeline
            .apps
            .sort_by_key(|name| std::cmp::Reverse(latest[name]));
        if window {
            if !self.outside(self.player.pos)
                && self.resultsView.saved.valid
                && self
                    .resultsView
                    .saved
                    .results
                    .get(self.resultsView.saved.selected as usize)
                    .is_some_and(|r| r.t == self.player.pos)
            {
                let at = [
                    self.frameAt(0, self.player.pos),
                    self.frameAt(1, self.player.pos),
                ];
                for mark in &mut self.player.pinned {
                    mark.at = at.get(mark.lane as usize).copied().unwrap_or(-1);
                }
            }
            if self.resultsView.appsOpen {
                self.matchApps();
            }
            return;
        }
        if reset {
            self.player.zoom = i32::from(!self.shortHistory());
            self.player.lane = i32::from(
                self.frameAt(0, self.timeline.last) < 0 && self.frameAt(1, self.timeline.last) >= 0,
            );
        }
        if !self.timeline.earlier && !self.timeline.later && self.timeline.runs[1].is_empty() {
            self.player.lane = 0;
        }
        self.moveTo(if reset {
            self.timeline.last
        } else {
            self.player.pos
        });
        self.timeline.timelineReady = true;
        if !self.prefs.error.is_empty() {
            self.tell("记录未就绪 · 请查看硬件诊断");
        } else if self.prefs.privacyBlocked && !self.prefs.paused {
            self.tell("隐私保护已暂停双屏记录");
        }
    }

    pub(super) fn readHits(&mut self, id: i64, reply: lifeos::Res<lifeos_core::search::Page>) {
        if !self.onSearch() || id != self.resultsView.findId {
            return;
        }
        self.resultsView.searchError.clear();
        let page = reply.unwrap_or_else(|e| {
            self.resultsView.searchError = e;
            Default::default()
        });
        if !self.resultsView.appending {
            self.resultsView.results.clear();
        }
        self.resultsView.appending = false;
        self.resultsView.searching = false;
        self.resultsView.nextPage = page
            .next
            .map(|[a, b]| format!("[{a},{b}]"))
            .unwrap_or_default();
        for hit in page.rows {
            let (lane, thumb, t) = (hit.lane, hit.thumbnail, hit.at);
            if !(0..=1).contains(&thumb)
                || !(0..=2).contains(&lane)
                || t < self.timeline.first
                || t > self.timeline.last
            {
                continue;
            }
            let mut item = SearchResult {
                lane: lane as i32,
                t,
                text: hit.text,
                thumbLane: thumb as i32,
                line: hit.line,
                count: hit.count as i32,
                oldest: hit.oldest,
                app: hit.app,
                ..Default::default()
            };
            for [k, x, y, r, b] in hit.boxes {
                if item.marks.len() >= 32 {
                    break;
                }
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
            self.resultsView.results.push(item);
        }
        repaint();
    }

    pub fn update(&mut self, j: &Value) {
        let kind = j["type"].as_str().unwrap_or("");
        let id = j["windowId"].num(0);
        if kind == "timeline" && id > 0 {
            self.checkAssistantWindow(true);
            if id != self.timeline.windowId || !self.timeline.waitingWindow {
                return;
            }
        }
        match kind {
            "update" => {
                self.aboutMessage(&j["update"]);
                repaint();
                return;
            }
            "historyTools" | "historyProgress" => {
                self.historyMessage(j);
                repaint();
                return;
            }
            "mcp" => {
                self.assistantMessage(j);
                return;
            }
            "watch" => {
                self.watchMessage(j);
                repaint();
                return;
            }
            "modelConfig" | "modelSaved" | "modelError" | "modelResult" => {
                let first = !self.cfg.providerLoaded && j["type"] == "modelConfig";
                self.providerMessage(j);
                if first && self.cfg.historyTools && self.ask.chatState == "working" {
                    // The live snapshot and initial model settings can arrive in either order.
                    let revision = self.cfg.configRevision;
                    if let Some(t) = self.turnMut().filter(|t| t.resumedViewRevision.is_some()) {
                        t.resumedViewRevision = Some(revision);
                        if let Some(step) = t.visibleStep() {
                            self.offerFollow(step);
                        }
                    }
                }
                repaint();
                return;
            }
            "copied" if j["return"].boolean() && self.previewing() => {
                send("close");
                return;
            }
            "continuity" => self.prefs.continuity = j["enabled"].boolean(),
            "privacy" => self.prefs.excludedCount = rows_of(&j["excluded"]).len() as i32,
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
                    self.prefs.keys[m] = j["values"][m].num(self.prefs.keys[m] as i64) as i32;
                    self.player.failed[m] = j["active"][m].num(1) == 0;
                }
                let result = j["result"].num(-1);
                if result >= 0 {
                    self.prefs.watch = false;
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
            "timeline" => {
                self.readTimeline(j);
                self.finishWatchSeek(id > 0);
                self.finishAssistantSeek(id);
            }
            "enter" => {
                self.prefs.diagnostics.push_str(&format!(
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
            #[cfg(any(test, feature = "acceptance"))]
            "hits" => self.readHits(j["id"].num(0), Ok(crate::fixtures::search_page(j))),
            "text" if self.sheet == "text" && self.textId == j["id"].num(0) => {
                self.ocrText = j["text"].str();
                if self.ocrText.is_empty() {
                    self.ocrText = "未识别到文字".into();
                }
            }
            "startup" => {
                self.prefs.startup = j["code"].num(-1) as i32;
                self.prefs.login = matches!(self.prefs.startup, 1 | 3);
                match self.prefs.startup {
                    -2 => self.tell("程序路径过长，请移到较短的本机路径再开启"),
                    -1 => self.tell("无法访问启动项，请检查路径或系统策略"),
                    _ => (),
                }
            }
            "storageEstimate" if matches!(self.sheet.as_str(),"privacy"|"historyTools") => self.prefs.estimate=j["text"].str(),
            "move" => self.prefs.busy = j["busy"].boolean(),
            "target" if j["backup"] == true => self.ask(
                format!("备份历史、对话和关注规则，保留原库。仅当前账户可恢复，请勿选共享目录。退出后可用 RESTORE.cmd 或 LifeOS Restore 恢复。\n{}",j["path"].str()),
                "backupApproved"),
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
            self.timeline.stars.clear();
            self.timeline.stars.extend(
                rows_of(&j["stars"])
                    .iter()
                    .map(|pair| (pair[0].num(0) as i32, pair[1].num(0))),
            );
            self.timeline.stars.sort_by(|a, b| b.1.cmp(&a.1));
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
        self.resultsView.appMatches.clear();
        self.resultsView.appOffset = 0;
        self.focus.clear();
        let needle = folded(&self.resultsView.appTerm);
        for (i, name) in self.timeline.apps.iter().enumerate() {
            if needle.is_empty()
                || folded(name).contains(&needle)
                || folded(&Self::title(name)).contains(&needle)
            {
                self.resultsView.appMatches.push(i as i32);
            }
        }
        if let Some(i) = self.resultsView.appMatches.first() {
            self.focus = format!("app/{i}");
        }
    }
    pub fn clearSearch(&mut self) {
        self.menuReturn = "-".into();
        self.resultsView.period = 0;
        self.resultsView.literal = false;
        self.resultsView.textOnly = false;
        self.resultsView.rangeLabel.clear();
        self.resultsView.searchError.clear();
        self.resultsView.fullLine.clear();
        self.resultsView.findId += 1;
        self.resultsView.findDue = 0.;
        self.resultsView.searching = false;
        self.resultsView.appending = false;
        self.resultsView.nextPage.clear();
        self.resultsView.query.clear();
        self.composition.clear();
        self.pendingHigh = 0;
        self.caret = 0;
        self.selecting = false;
        self.resultsView.filter.clear();
        self.resultsView.app.clear();
        self.resultsView.appMatches.clear();
        self.resultsView.appTerm.clear();
        self.resultsView.appSelected = false;
        self.resultsView.scrollY = 0.;
        self.resultsView.scrollTarget = 0.;
        self.resultsView.slidingBar = false;
        self.resultsView.results.clear();
        self.resultsView.appsOpen = false;
        self.resultsView.resultOffset = 0;
        self.resultsView.appOffset = 0;
        self.resultsView.selected = 0;
        send(modelCommand("cancelFind", ""));
    }
    pub fn selectResult(&mut self, i: i32) {
        if i < 0 || i >= self.resultsView.results.len() as i32 {
            return;
        }
        self.resultsView.selected = i;
        self.focus = "results".into();
        let y = Self::firstRow + (i / self.resultsView.cols.max(1)) as f32 * Self::rowPitch;
        let high = y - Self::clipTop - 10.;
        self.scrollTo(
            self.resultsView
                .scrollTarget
                .max(y + 260. - self.resultsView.clipBottom)
                .min(high),
            intro::motion(),
        );
    }
    pub fn find(&mut self, immediate: bool) {
        self.player.pinned.clear();
        self.resultsView.scrollY = 0.;
        self.resultsView.scrollTarget = 0.;
        self.resultsView.slidingBar = false;
        self.resultsView.findId += 1;
        self.resultsView.results.clear();
        self.resultsView.searchError.clear();
        self.resultsView.appending = false;
        self.resultsView.nextPage.clear();
        self.resultsView.resultOffset = 0;
        self.resultsView.selected = 0;
        self.resultsView.searching = true;
        self.focus.clear();
        send(modelCommand("cancelFind", ""));
        self.resultsView.findDue = ms() + 130.;
        if immediate {
            self.schedule();
        }
    }

    fn dateResults(&mut self, a: i64, b: i64) {
        if self.resultsView.filter == "star" {
            for &(lane, t) in &self.timeline.stars {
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
                    if !self.resultsView.app.is_empty() && self.resultsView.app != segment.app {
                        continue;
                    }
                    self.resultsView.results.push(SearchResult {
                        lane,
                        t,
                        text: "收藏".into(),
                        thumbLane: k,
                        ..Default::default()
                    });
                    break;
                }
                if self.resultsView.results.len() >= 60 {
                    break;
                }
            }
        } else {
            for (k, line) in self.timeline.runs.iter().enumerate() {
                if !self.resultsView.filter.is_empty()
                    && self.resultsView.filter != "all"
                    && self.resultsView.filter != k.to_string()
                {
                    continue;
                }
                let end = line.partition_point(|s| s.a < b);
                let matching = line[..end]
                    .iter()
                    .rev()
                    .take_while(|s| s.b > a)
                    .filter(|s| self.resultsView.app.is_empty() || self.resultsView.app == s.app)
                    .take(60);
                for segment in matching {
                    self.resultsView.results.push(SearchResult {
                        lane: k as i32,
                        t: segment.a.max(a),
                        text: "时间定位".into(),
                        thumbLane: k as i32,
                        ..Default::default()
                    });
                }
            }
            self.resultsView.results.sort_by(|x, y| y.t.cmp(&x.t));
            self.resultsView.results.truncate(60);
        }
        self.resultsView.searching = false;
    }
    pub fn schedule(&mut self) {
        self.resultsView.findDue = 0.;
        if !self.onSearch() {
            return;
        }
        let query = self.resultsView.query.encode_utf16().collect::<Vec<_>>();
        let selection = calendar::search(
            &query,
            self.player.pos,
            self.resultsView.period,
            self.resultsView.literal,
            now_ms() / 1000 * 1000,
        );
        let part = |start: usize, n: usize| String::from_utf16_lossy(&query[start..start + n]);
        self.resultsView.rangeLabel = part(selection.label_start, selection.label_len);
        let term = part(selection.term_start, selection.term_len);
        let date = selection.until > selection.from;
        if !self.resultsView.appending {
            self.resultsView.from = selection.from;
            self.resultsView.until = selection.until;
        }
        if date && !self.timeline.earlier && !self.timeline.later && self.timeline.windowEnd == 0 {
            self.dateResults(self.resultsView.from, self.resultsView.until);
            return;
        }
        let needle = folded(&term);
        let aliases = self
            .timeline
            .apps
            .iter()
            .filter(|name| !needle.is_empty() && folded(&Self::title(name)).contains(&needle))
            .collect::<Vec<_>>();
        let filter = if self.resultsView.textOnly {
            format!("text{}", self.resultsView.filter)
        } else {
            self.resultsView.filter.clone()
        };
        dispatch(AppCommand::Find(
            lifeos_core::search::Query {
                id: self.resultsView.findId,
                text: needle,
                filter,
                app: folded(&self.resultsView.app),
                aliases: aliases.into_iter().cloned().collect(),
                from: if date { self.resultsView.from } else { 0 },
                until: if date {
                    self.resultsView.until
                } else {
                    i64::MAX
                },
                before: if self.resultsView.appending {
                    serde_json::from_str(&self.resultsView.nextPage).ok()
                } else {
                    None
                },
            },
            0,
        ));
    }

    pub fn previewLine(&mut self, i: i32) {
        let rows = if self.editingSearch() {
            &self.resultsView.results
        } else {
            &self.resultsView.saved.results
        };
        let Some(item) = rows.get(i as usize).filter(|item| !item.line.is_empty()) else {
            self.tell("无法确定唯一命中行，请查看原画面");
            return;
        };
        self.resultsView.fullLine = item.line.clone();
        self.previousSheet = self.sheet.clone();
        self.sheet = "line".into();
        self.focus = "copyLine".into();
        self.scroll = 0;
        self.player.playing = false;
        self.player.gliding = false;
    }
    pub fn groupMove(&mut self, dir: i32) {
        if !self.resultsView.saved.valid || self.outside(self.player.pos) {
            return;
        }
        let Some(r) = self
            .resultsView
            .saved
            .results
            .get(self.resultsView.saved.selected as usize)
        else {
            return;
        };
        if r.count <= 1 || r.oldest > r.t {
            return;
        }
        let Some(list) = self.timeline.times.get(r.thumbLane as usize) else {
            return;
        };
        let mut index = list.partition_point(|&time| time < self.player.pos);
        if dir < 0 {
            let Some(previous) = index.checked_sub(1) else {
                return;
            };
            index = previous;
        } else if list.get(index) == Some(&self.player.pos) {
            index += 1;
        }
        let Some(&target) = list.get(index) else {
            return;
        };
        if target < r.oldest || target > r.t {
            return;
        }
        self.player.lane = r.lane;
        let pinned = (target == r.t).then(|| r.marks.clone());
        self.moveTo(target);
        if let Some(marks) = pinned {
            self.player.pinned = marks;
        }
    }
    pub fn moreResults(&mut self) {
        if self.resultsView.nextPage.is_empty()
            || self.resultsView.searching
            || self.resultsView.findDue != 0.
            || !self.editingSearch()
            || self.resultsView.scrollTarget + Self::rowPitch < self.maxScroll()
        {
            return;
        }
        self.resultsView.appending = true;
        self.resultsView.searching = true;
        self.resultsView.findId += 1;
        self.schedule();
    }
    pub fn checkWindow(&mut self) {
        if self.checkAssistantWindow(false) {
            return;
        }
        if self.watch.locating.is_some() {
            if ms() - self.timeline.windowRequested >= 10000. {
                self.finishWatchSeek(false);
                repaint();
            }
            return;
        }
        if !self.timeline.timelineReady
            || (!self.timeline.earlier && !self.timeline.later)
            || self.probe.measuring
            || self.onSearch()
            || self.timeline.failedWindowAt == self.player.pos
        {
            return;
        }
        if self.timeline.waitingWindow {
            if ms() - self.timeline.windowRequested < 10000. {
                return;
            }
            self.timeline.waitingWindow = false;
            self.timeline.failedWindowAt = self.timeline.requestedAt;
            self.tell("历史定位超时，请重新选择时刻");
            repaint();
            if self.timeline.requestedAt == self.player.pos {
                return;
            }
        }
        let margin = (self
            .timeline
            .windowEnd
            .saturating_sub(self.timeline.windowStart)
            / 8)
        .clamp(0, 90000);
        if !self.outside(self.player.pos) {
            if !(self.timeline.earlier
                && self.player.pos < self.timeline.windowStart.saturating_add(margin))
                && !(self.timeline.later
                    && self.player.pos >= self.timeline.windowEnd.saturating_sub(margin))
            {
                return;
            }
            // A long idle gap should not trigger an identical query on every repaint.
            if self.timeline.requestedAt >= 0
                && (self.player.pos - self.timeline.requestedAt).abs() < (margin / 2).max(1)
            {
                return;
            }
        }
        self.requestWindow(self.player.pos);
    }

    pub(super) fn requestWindow(&mut self, at: i64) {
        self.timeline.waitingWindow = true;
        self.timeline.failedWindowAt = -1;
        self.timeline.requestedAt = at;
        self.timeline.windowRequested = ms();
        self.timeline.windowId += 1;
        send(json!({"cmd":"window","id":self.timeline.windowId,"at":at}).to_string());
    }
}

impl Model {
    // Issue one decode at a time. Only the elapsed intervals survive a probe.
    pub fn startProbe(&mut self) {
        if self.probe.measuring {
            self.stopProbe("已停止自测");
            return;
        }
        if !self.timeline.timelineReady || !complete() {
            self.tell("等待当前画面就绪，再开始自测");
            return;
        }
        let lanes = self.timeline.times.iter().filter(|v| !v.is_empty()).count();
        if lanes == 0 {
            self.tell("当前历史没有画面");
            return;
        }
        if self
            .timeline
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
        self.probe.probeTimes.clear();
        self.probe.probeList.clear();
        let groups = 20 / lanes;
        for (m, samples) in self
            .timeline
            .times
            .iter()
            .enumerate()
            .filter(|(_, v)| !v.is_empty())
        {
            for k in 0..groups {
                let start = k * samples.len() / groups;
                let end = (k + 1) * samples.len() / groups;
                self.probe
                    .probeList
                    .push((m as i32, samples[start + pick(end - start)]));
            }
        }
        for n in (2..=self.probe.probeList.len()).rev() {
            self.probe.probeList.swap(n - 1, pick(n));
        }
        self.probe.measuring = true;
        self.player.playing = false;
        self.player.gliding = false;
        self.nextProbe();
    }
    pub fn nextProbe(&mut self) {
        let i = self.probe.probeTimes.len();
        if i == 20 {
            self.probe.probeTimes.sort_by(f64::total_cmp);
            self.stopProbe(format!(
                "随机定位 20 次 · P50 {} ms · P95 {} ms",
                self.probe.probeTimes[9].round() as i32,
                self.probe.probeTimes[18].round() as i32
            ));
            return;
        }
        let Some(&(m, t)) = self.probe.probeList.get(i) else {
            return;
        };
        self.probe.probeNote = format!("正在定位  {} / 20", i + 1);
        self.probe.probeStarted = ms();
        self.probe.probeID = request(m, t, false);
    }
    pub fn stopProbe(&mut self, note: impl Into<String>) {
        if !self.probe.measuring {
            return;
        }
        self.probe.measuring = false;
        self.probe.probeID = 0;
        self.probe.probeNote = note.into();
        self.probe.probeList.clear();
        self.probe.probeTimes.clear();
        forgetFrames();
        repaint();
    }
    pub fn measured(&mut self, result: &Value) -> bool {
        if !self.probe.measuring || self.probe.probeID != result["id"].num(0) {
            return false;
        }
        let Some(&(m, t)) = self.probe.probeList.get(self.probe.probeTimes.len()) else {
            return false;
        };
        if result["at"].num(-1) != t
            || result["m"].num(-1) != m as i64
            || !result["error"].str().is_empty()
        {
            self.stopProbe("自测未通过 · 未收到目标画面");
            return true;
        }
        self.probe.probeTimes.push(ms() - self.probe.probeStarted);
        self.nextProbe();
        repaint();
        true
    }
    pub fn tick(&mut self) -> bool {
        let now = ms();
        let mut changed = false;
        if self.probe.measuring && now - self.probe.probeStarted > 8000. {
            self.stopProbe("自测未通过 · 定位超时");
            changed = true;
        }
        if !self.toast.is_empty() && now >= self.expiry {
            self.toast.clear();
            changed = true;
        }
        if self.resultsView.findDue != 0. && now >= self.resultsView.findDue {
            self.schedule();
            changed = true;
        }
        if self.player.gliding {
            let remaining = 1. - ((now - self.player.glideAt) / 155.).clamp(0., 1.);
            self.player.pos = self.player.glideTarget
                + ((self.player.glideOrigin - self.player.glideTarget) as f64 * remaining.powi(3))
                    as i64;
            if self.player.pos == self.player.glideTarget {
                self.player.gliding = false;
            }
            changed = true;
        }
        if self.player.playing {
            let elapsed = (now - self.player.lastTick).clamp(0., 140.) * self.player.rate as f64
                + self.player.remainder;
            let jump = elapsed as i64;
            self.player.lastTick = now;
            self.player.remainder = elapsed - jump as f64;
            self.player.pos = self.timeline.last.min(self.player.pos + jump);
            if self.player.pos >= self.timeline.last {
                self.player.playing = false;
            }
            changed = true;
        }
        changed
    }
    pub fn bindKey(&mut self, k: i32) {
        if !self.prefs.watch {
            return;
        }
        if !shortcuts::valid(k as u32) {
            self.notice("reserved");
            return;
        }
        self.prefs.watch = false;
        send(format!("keySet{}:{k}", self.prefs.hot));
    }
    pub fn choose(&mut self, i: i32) {
        match std::mem::replace(&mut self.picker, "-".into()).as_str() {
            "range" => {
                self.resultsView.period = i.clamp(0, 5);
                self.resultsView.literal = false;
                self.find(true);
            }
            "days" => self.prefs.days = Self::dayOptions[i.clamp(0, Self::dayCount - 1) as usize],
            "gib" => self.prefs.gib = 1 << i.clamp(0, Self::capacityCount - 1),
            "backend" => send(json!({"cmd":"backend","path":3-i.clamp(0,2)}).to_string()),
            _ => (),
        }
    }
    pub fn changeMonth(&mut self, step: i32) {
        calendar::ui_change_month(
            &mut self.calendarView.year,
            &mut self.calendarView.month,
            &mut self.calendarView.day,
            step,
            self.timeline.first,
            self.timeline.last,
        );
    }
    pub fn digit(&mut self, digit: i32) {
        if calendar::ui_time_digit(
            &mut self.calendarView.entered,
            &mut self.calendarView.field,
            &mut self.calendarView.digits,
            digit,
        ) {
            self.focus = format!("t{}", self.calendarView.field);
        }
    }
    pub fn jump(&mut self) {
        let [hh, mm, ss] = self.calendarView.entered;
        let t = asLocal(
            self.calendarView.year,
            self.calendarView.month,
            self.calendarView.day,
            hh,
            mm,
            ss,
        );
        if t < 0 {
            self.tell("此时间不存在，请检查日期和时区");
            return;
        }
        if t < self.timeline.first - 999 || t > self.timeline.last {
            self.tell("超出记录范围");
            return;
        }
        self.moveTo(t);
        self.sheet = "-".into();
        self.calendarView.field = -1;
    }
    pub fn ask(&mut self, body: impl Into<String>, action: impl Into<String>) {
        self.player.playing = false;
        self.player.gliding = false;
        self.scroll = 0;
        self.previousSheet = self.sheet.clone();
        self.confirmation = body.into();
        self.confirmAction = action.into();
        self.sheet = "confirm".into();
        self.focus = "cancel".into();
        self.picker = "-".into();
    }

    fn escape(&mut self) {
        if self.prefs.watch {
            self.prefs.watch = false;
            send("keyCancel");
        } else if self.picker != "-" {
            self.picker = "-".into();
        } else if self.resultsView.appsOpen {
            self.resultsView.appsOpen = false;
            self.composition.clear();
        } else if self.sheet != "-" {
            if self.onSearch() {
                self.clearSearch();
                if self.ask.chatOpen {
                    self.caret = utf16_len(&self.ask.chatDraft);
                }
            }
            if self.sheet == "settings" {
                self.prefs.days = self.prefs.originalDays;
                self.prefs.gib = self.prefs.originalGib;
            }
            self.sheet = "-".into();
            self.calendarView.field = -1;
            self.scroll = 0;
        } else if self.player.large {
            self.player.large = false;
        } else if !self.ask.chatOpen && self.returnToHits() {
            return;
        } else if self.ask.chatOpen
            && self.ask.chatState == "confirm"
            && self.ask.chatPop.is_empty()
        {
            self.cancelAsk();
        } else if self.resultsView.saved.valid {
            let saved = std::mem::take(&mut self.resultsView.saved);
            self.sheet = if saved.app.is_empty() {
                "search"
            } else {
                "filter"
            }
            .into();
            self.resultsView.query = saved.query;
            self.caret = saved.caret.min(utf16_len(&self.resultsView.query));
            self.resultsView.period = saved.period;
            self.resultsView.literal = saved.literal;
            self.resultsView.textOnly = saved.textOnly;
            self.resultsView.rangeLabel = saved.label;
            self.resultsView.from = saved.a;
            self.resultsView.until = saved.b;
            self.resultsView.filter = saved.filter;
            self.resultsView.app = saved.app;
            self.resultsView.nextPage = saved.next;
            self.resultsView.selected = saved.selected;
            self.resultsView.results = saved.results;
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
        let Some(item) = self.resultsView.results.get(i as usize) else {
            return;
        };
        self.player.lane = item.lane;
        self.moveTo(item.t);
        self.player.pinned = self.resultsView.results[i as usize].marks.clone();
        self.resultsView.saved = SavedSearch {
            valid: true,
            query: std::mem::take(&mut self.resultsView.query),
            filter: std::mem::take(&mut self.resultsView.filter),
            app: std::mem::take(&mut self.resultsView.app),
            next: std::mem::take(&mut self.resultsView.nextPage),
            selected: i,
            y: self.resultsView.scrollY,
            results: std::mem::take(&mut self.resultsView.results),
            caret: self.caret,
            period: self.resultsView.period,
            literal: self.resultsView.literal,
            textOnly: self.resultsView.textOnly,
            label: std::mem::take(&mut self.resultsView.rangeLabel),
            a: self.resultsView.from,
            b: self.resultsView.until,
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
            self.player.lane
        };
        let mut target = if forward {
            if self.timeline.later {
                self.timeline.windowEnd
            } else {
                self.timeline.last
            }
        } else if self.timeline.earlier {
            self.timeline.windowStart.saturating_sub(1)
        } else {
            self.timeline.first
        };
        for (i, line) in self.timeline.runs.iter().enumerate() {
            if pick != 2 && pick != i as i32 {
                continue;
            }
            if forward {
                let index = line.partition_point(|s| s.a <= self.player.pos);
                if let Some(next) = line.get(index) {
                    target = target.min(next.a);
                }
            } else if let Some(index) = line
                .partition_point(|s| s.a < self.player.pos)
                .checked_sub(1)
            {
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
        self.pointer.hoverTime = -1;
        self.focus.clear();
        self.player.gliding = false;
        let op = if matches!(op, "cancel" | "searchEnd") {
            "esc"
        } else {
            op
        };
        if self.tourAction(op) || self.frameAction(op) {
            return;
        }
        if self.sheet == "main" {
            self.sheet = std::mem::replace(&mut self.menuReturn, "-".into());
            self.statusLeft = false;
            if matches!(op, "esc" | "status" | "more") {
                return;
            }
        }
        if self.probe.measuring && !matches!(op, "measure" | "diagCopy" | "copy") {
            self.stopProbe("已停止自测");
        }
        if self.sheet == "historyTools" || (self.sheet == "privacy" && op == "history/open") {
            self.historyAction(op);
            return;
        }
        if self.sheet == "mcp" || op.starts_with("mcp/") {
            self.assistantAction(op);
            return;
        }
        if self.sheet == "about" || op.starts_with("about/") {
            self.aboutAction(op);
            return;
        }
        if self.sheet == "watch" || op.starts_with("watch/") {
            self.watchAction(op);
            return;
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
                "mode2" | "wgc" => self.prefs.wgc = true,
                "mode3" => self.prefs.wgc = false,
                "start" => send(if self.prefs.wgc {
                    "startWGC"
                } else {
                    "startDDA"
                }),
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
                if action.contains("\"cmd\":\"continuity\"") {
                    self.cancelAsk();
                    send(action);
                } else if action == "discardNote" {
                    self.historyAction("history/discard");
                } else if action == "backupApproved" {
                    send(json!({"cmd":"moveApproved","backup":true}).to_string());
                } else if action == "moveApproved" {
                    send(modelCommand(&action, ""));
                } else {
                    send(action);
                }
            } else if self.sheet == "historyTools" && action != "discardNote" {
                self.historyAction("history/cancelPreview");
            } else if matches!(action.as_str(), "moveApproved" | "backupApproved") {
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
                self.resultsView.fullLine.clear();
                self.scroll = 0;
            } else if op == "copyLine" && !self.resultsView.fullLine.is_empty() {
                send(
                    json!({"cmd":"clip","return":true,"text":self.resultsView.fullLine})
                        .to_string(),
                );
            }
            return;
        }
        if op == "esc" {
            self.escape();
            return;
        }
        if self.prefs.watch {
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
        if matches!(
            op,
            "tab"
                | "backtab"
                | "screens"
                | "view"
                | "play"
                | "space"
                | "in"
                | "out"
                | "wheel"
                | "scale"
                | "fit"
                | "dbl"
                | "when"
                | "search"
                | "ocrtext"
                | "more"
                | "status"
        ) || op.starts_with('@')
        {
            self.pauseFollow();
        }
        match op {
            "closeView" => send("close"),
            "tab" | "backtab" => {
                if !self.timeline.runs[1].is_empty() {
                    self.player.lane = (self.player.lane + if op == "tab" { 1 } else { 2 }) % 3;
                }
            }
            "screens" => {
                self.player.playing = false;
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
                if value == 0 || (matches!(value, 1 | 2) && !self.timeline.runs[1].is_empty()) {
                    self.player.lane = value;
                }
                self.sheet = "-".into();
            }
            "latest" | "oldest" => {
                if self.onSearch() {
                    self.clearSearch();
                }
                self.moveTo(if op == "latest" {
                    self.timeline.last
                } else {
                    self.timeline.first
                });
                self.sheet = "-".into();
            }
            "seek" => self.moveTo(n),
            "slide" => self.moveTo(self.player.pos.saturating_add(n)),
            "next2" | "prev2" => {
                self.moveTo(self.player.pos + if op == "next2" { 2000 } else { -2000 })
            }
            _ if matches!(op, "next" | "previous") || op.starts_with("gap") => self.adjacent(op),
            "fav" | "star" => {
                self.player.playing = false;
                if !self.haveFrames() {
                    return;
                }
                let existing = self.timeline.stars.iter().find(|&&(m, at)| {
                    m == self.player.lane
                        && at > self.player.pos - 850
                        && at < self.player.pos + 850
                });
                send(json!({"cmd":"star","m":self.player.lane,"t":existing.map_or(self.player.pos,|&(_,at)|at),"add":existing.is_none()}).to_string());
            }
            "speed" => {
                self.player.rate = match self.player.rate {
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
                self.player.playing = !self.player.playing;
                if self.player.playing {
                    self.player.playRun += 1;
                    self.player.pinned.clear();
                    if self.player.pos >= self.timeline.last - 1 {
                        self.player.pos = self.timeline.first;
                    }
                    self.player.lastTick = ms();
                    self.player.remainder = 0.;
                }
            }
            "in" | "out" | "wheel" => {
                self.player.zoom = self
                    .player
                    .zoom
                    .saturating_add(match op {
                        "in" => -1,
                        "out" => 1,
                        _ => n as i32,
                    })
                    .clamp(0, 3)
            }
            "scale" => self.player.zoom = (self.player.zoom + 1) % 4,
            "dbl" if self.player.lane == 2 => self.player.lane = i32::from(n != 0),
            "fit" | "dbl" if self.haveFrames() => self.player.large = !self.player.large,
            "when" if self.haveFrames() => {
                self.player.playing = false;
                self.sheet = if self.sheet == "time" { "-" } else { "time" }.into();
                let clock = clockParts(self.player.pos);
                self.calendarView.year = clock.year;
                self.calendarView.month = clock.month;
                self.calendarView.day = clock.day;
                self.calendarView.entered = [clock.hour, clock.minute, clock.second];
                self.calendarView.field = -1;
                self.calendarView.digits = 0;
            }
            "t0" | "t1" | "t2" => {
                self.calendarView.field = (op.as_bytes()[1] - b'0') as i32;
                self.calendarView.digits = 0;
                self.focus = op.into();
            }
            "jumpGo" => self.jump(),
            "monthPrev" | "earlier" => self.changeMonth(-1),
            "monthNext" | "later" => self.changeMonth(1),
            _ if op.starts_with("date") => {
                self.calendarView.day = itemIndex(op, 4).clamp(
                    1,
                    monthLength(self.calendarView.year, self.calendarView.month),
                )
            }
            "more" | "status" => {
                self.player.playing = false;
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
                self.player.large = false;
                self.player.playing = false;
                self.scroll = 0;
                self.sheet = match op {
                    "keys" => "help",
                    "prefs" => "settings",
                    _ => op,
                }
                .into();
                if op == "privacy" {
                    self.prefs.estimate.clear();
                    send(modelCommand("storageEstimate", ""));
                }
                if op == "prefs" {
                    self.prefs.days = self.prefs.originalDays;
                    self.prefs.gib = self.prefs.originalGib;
                    self.prefs.startup = -3;
                    self.prefs.login = false;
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
                    (self.prefs.transparency + if op == "glassLess" { -7 } else { 7 }).clamp(0, 35);
                if value != self.prefs.transparency {
                    send(json!({"cmd":"transparency","value":value}).to_string());
                }
            }
            "login" | "loginAction" if self.sheet == "settings" => match self.prefs.startup {
                0 | 1 | 4 => {
                    let on = self.prefs.startup != 1;
                    self.prefs.startup = -3;
                    send(json!({"cmd":"startup","enable":on}).to_string());
                }
                2 | 5 => send("openStartupSettings"),
                3 => self.tell("已由系统策略启用"),
                -3 => (),
                _ => send(modelCommand("startup", "")),
            },
            "continuity" if self.sheet == "privacy" && !self.prefs.busy => {
                if self.prefs.continuity {
                    self.cancelAsk();
                    send(json!({"cmd":"continuity","enabled":false}).to_string());
                } else if self.prefs.excludedCount > 0 || self.prefs.privacyBlocked {
                    self.tell("启用排除保护时不收集操作线索");
                } else if self.prefs.backend == 0 || self.prefs.paused {
                    self.tell("请先确认记录方式并恢复记录");
                } else {
                    self.ask("仅本次运行，允许记录前台应用名、切换时间和 DDA 变化区域。仅在内存中保留近 30 分钟。暂停或锁屏清空，恢复后继续。Ask 可按需发送给当前模型，回答可能保存在对话中。外部助手每次读取需另行确认。不会增加截图。",
                    json!({"cmd":"continuity","enabled":true,"confirm":true}).to_string());
                }
            }
            "backup" if self.sheet == "privacy" && !self.prefs.busy => send("chooseFolder"),
            "choose" | "folder" if !self.prefs.busy => send("chooseFolder"),
            "access" | "requestBorder" | "keepBorder" => {
                if self.prefs.backend == 3 {
                    self.act("prefs", 0);
                } else if self.prefs.border == "pending" {
                    self.tell("等待 Windows 授权");
                } else if self.prefs.border == "allowed" {
                    send(modelCommand("keepBorder", ""));
                } else {
                    self.ask(
                        "允许后，所有活动屏幕都将请求关闭系统采集黄边。仍可使用快捷键或托盘暂停。",
                        modelCommand("requestBorder", ""),
                    );
                }
            }
            "apply" => {
                let reduce = self.prefs.restored
                    || self.prefs.days < self.prefs.originalDays
                    || self.prefs.gib < self.prefs.originalGib;
                let command =
                    json!({"cmd":"retention","days":self.prefs.days,"gib":self.prefs.gib,"confirm":reduce})
                        .to_string();
                if reduce {
                    self.ask(
                        if self.prefs.restored {"应用后将结束恢复核对，立即按所选天数和容量清理过期记录。继续吗？"}else{"缩短保留范围会立即清理较早的画面和文字。收藏所在的视频段会保留。继续吗？"},
                        command,
                    );
                } else {
                    send(command);
                }
            }
            "eraseCursor" if self.sheet == "privacy" => {
                let cut = self.player.pos;
                if cut <= 0 || cut < self.timeline.first || cut > self.timeline.last {
                    self.tell("请先定位到要清理的起点");
                    return;
                }
                let d = clockParts(cut);
                self.ask(&format!("永久删除从 {} 年{} {} 起至今的双屏画面、文字和收藏？此前的相同画面、已有对话与偏好保留。无法撤销。",d.year,dayLabel(cut),clockLabel(cut,true)),
                    json!({"cmd":"erase","all":false,"from":cut}).to_string());
            }
            "eraseAll" | "eraseRecent" => {
                let all = op == "eraseAll";
                self.ask(if all{"永久删除当前库的全部画面、文字、收藏和对话？个人偏好、其他库和备份保留。无法撤销。"}
                    else{"永久删除最近 15 分钟的双屏画面、文字和收藏？已有对话和偏好保留。无法撤销。"},
                    json!({"cmd":"erase","all":all}).to_string());
            }
            "lab" | "labRun" => {
                if self.prefs.privacyBlocked {
                    self.tell("隐私保护已暂停双屏记录，暂时无法对比采集方式");
                    return;
                }
                if self.prefs.paused || self.prefs.backend == 0 || self.prefs.border == "pending" {
                    self.tell("请先确认采集方式并恢复记录");
                    return;
                }
                self.ask("请关闭敏感内容。将暂停个人历史并在两块屏幕上依次测试三种采集方式，每组 60 秒。临时加密库会自动清理，报告仅含设备与统计信息。打开回溯可中止。",modelCommand("labRun",""));
            }
            "labOpen" if self.prefs.report => send(modelCommand("labOpen", "")),
            "measure" if self.sheet == "diag" => self.startProbe(),
            "diagCopy" | "copy" => {
                if self.probe.probeNote.is_empty() {
                    self.copy(&self.prefs.diagnostics);
                } else {
                    self.copy(&format!(
                        "{}\n{}",
                        self.prefs.diagnostics, self.probe.probeNote
                    ));
                }
            }
            "backend" if self.prefs.backend == 0 => {
                self.tell("请先从托盘选择恢复记录，在欢迎页确认记录方式。");
            }
            "backend" | "days" | "gib" => {
                self.picker = op.into();
                self.option = match op {
                    "days" => (Self::dayOptions.partition_point(|&v| v < self.prefs.days) as i32)
                        .min(Self::dayCount - 1),
                    "gib" => {
                        (self.prefs.gib.max(1).ilog2() as i32).clamp(0, Self::capacityCount - 1)
                    }
                    _ => (3 - self.prefs.backend).clamp(0, 2),
                };
            }
            "resetKey0" | "resetKey1" => {
                self.prefs.hot = i32::from(op.ends_with('1'));
                self.prefs.watch = true;
                self.bindKey(shortcuts::DEFAULTS[self.prefs.hot as usize] as i32);
            }
            "hot0" | "hot1" => {
                self.prefs.hot = i32::from(op.ends_with('1'));
                self.prefs.watch = true;
                send(format!("keyWatch{}", self.prefs.hot));
            }
            "dismissNotice" => self.toast.clear(),
            "query" if self.onSearch() => {
                self.resultsView.appsOpen = false;
                self.focus.clear();
            }
            "search" | "query" | "stars" => {
                self.resultsView.saved = SavedSearch::default();
                self.resultsView.period = 0;
                self.resultsView.literal = false;
                self.resultsView.textOnly = false;
                self.resultsView.rangeLabel.clear();
                self.composition.clear();
                self.player.playing = false;
                self.player.large = false;
                self.sheet = "search".into();
                self.resultsView.app.clear();
                self.resultsView.query.clear();
                self.caret = 0;
                self.selecting = false;
                self.resultsView.filter = if op == "stars" { "star" } else { "" }.into();
                self.find(true);
            }
            "appSelect" => {
                self.resultsView.appsOpen = !self.resultsView.appsOpen;
                self.resultsView.appOffset = 0;
                self.resultsView.appTerm.clear();
                self.composition.clear();
                self.resultsView.appSelected = false;
                self.selecting = false;
                if self.resultsView.appsOpen {
                    self.matchApps();
                }
            }
            _ if op == "all" || op.starts_with("app/") => {
                let choice = self
                    .timeline
                    .apps
                    .get(itemIndex(op, 4) as usize)
                    .cloned()
                    .unwrap_or_default();
                self.resultsView.app = if self.resultsView.app == choice {
                    String::new()
                } else {
                    choice
                };
                self.resultsView.appsOpen = false;
                self.composition.clear();
                self.sheet = if self.resultsView.app.is_empty() {
                    "search"
                } else {
                    "filter"
                }
                .into();
                self.find(true);
            }
            "timeSearch" => {
                self.picker = "range".into();
                self.option = self.resultsView.period;
            }
            "literal" => {
                self.resultsView.literal = !self.resultsView.literal;
                self.resultsView.period = 0;
                self.find(true);
            }
            "textOnly" => {
                self.resultsView.textOnly = !self.resultsView.textOnly;
                self.find(true);
            }
            "favoriteFilter" => {
                self.resultsView.filter = self
                    .resultsView
                    .filter
                    .strip_prefix("star")
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("star{}", self.resultsView.filter));
                self.find(true);
            }
            _ if op.starts_with("filter") => {
                let i = itemIndex(op, 6);
                let prefix = if i == 3 || (i > 0 && self.resultsView.filter.starts_with("star")) {
                    "star"
                } else {
                    ""
                };
                self.resultsView.filter = format!(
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
            "previewLine" if self.resultsView.saved.valid => {
                self.previewLine(self.resultsView.saved.selected)
            }
            "groupBack" | "groupForward" => self.groupMove(if op == "groupBack" { -1 } else { 1 }),
            _ if op == "result" || op.starts_with("hit") => self.visitResult(if op == "result" {
                n as i32
            } else {
                itemIndex(op, 3)
            }),
            "ocrtext" => {
                let lane = if self.player.lane == 2 {
                    n as i32
                } else {
                    self.player.lane
                };
                let at = self.frameAt(lane, self.player.pos);
                if at < 0 {
                    self.tell("此刻没有可识别的画面");
                    return;
                }
                self.player.playing = false;
                self.player.large = false;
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
    fn privacy_pause_and_unconfigured_capture_have_distinct_actions() {
        let mut m = Model::default();
        m.update(&json!({"type":"timeline","runs":[],"times":[[],[]],
            "backend":0,"privacyBlocked":true}));
        assert!(m.message.contains("隐私保护"));
        assert!(m.gap(0, 0).contains("隐私保护"));
        assert!(m.prefs.error.is_empty());
        m.act("backend", 0);
        assert_eq!(m.picker, "-");
        assert!(m.message.contains("欢迎页"));
        m.update(&json!({"type":"timeline","runs":[],"times":[[],[]],
            "backend":3,"error":"encoder"}));
        assert!(!m.prefs.privacyBlocked && m.gap(0, 0).contains("硬件诊断"));
    }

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
        assert_eq!(m.timeline.times[0], [10, 15, 31]);
        assert_eq!(m.timeline.apps, ["notepad", "Photos", "Code", "explorer"]);
        assert_eq!(
            (
                m.timeline.first,
                m.player.pos,
                m.timeline.last,
                m.player.lane
            ),
            (10, 44, 44, 1)
        );
        assert_eq!(m.frameAt(0, 19), 15);
        assert_eq!(m.frameAt(0, 20), -1);
        assert_eq!(m.frameAt(0, 30), -1);
        assert_eq!(m.frameAt(0, 31), 31);
        assert_eq!(m.frameAt(1, 20), 10);
        assert!(m.gap(0, 23).contains("隐私保护"));
        m.resultsView.appTerm = "资源".into();
        m.matchApps();
        assert_eq!(m.resultsView.appMatches, [3]);
        m.resultsView.appTerm = "vs CODE".into();
        m.matchApps();
        assert_eq!(m.resultsView.appMatches, [2]);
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
        let ticket = m.timeline.windowId;
        assert!(m.timeline.waitingWindow);
        let mut older = json!({"type":"timeline","windowId":ticket+1,"runs":[[10,150,0,"editor"]],
            "minTime":10,"maxTime":300,"hasLater":true,"windowStart":10,"windowEnd":150,
            "times":[[10,70],[]]});
        m.update(&older);
        assert!(m.timeline.waitingWindow && m.outside(m.player.pos));
        older["windowId"] = ticket.into();
        m.update(&older);
        assert!(!m.timeline.waitingWindow && !m.outside(m.player.pos));
        assert_eq!(
            (
                m.player.pos,
                m.frameAt(0, m.player.pos),
                m.prefs.days,
                m.prefs.gib
            ),
            (80, 70, 14, 8)
        );
        assert_eq!(m.timeline.stars, [(0, 220)]);
        older["stars"] = json!([]);
        m.update(&older);
        assert_eq!(m.timeline.stars, [(0, 220)]);
    }

    #[test]
    fn offscreen_search_marks_follow_the_resolved_thumbnail_and_result_return() {
        let mut m = Model {
            sheet: "search".into(),
            caret: 4,
            timeline: TimelineState {
                first: 1,
                last: 1000,
                earlier: true,
                windowStart: 500,
                ..Default::default()
            },
            resultsView: ResultsState {
                query: "查找😀".into(),
                findId: 12,
                searching: true,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut reply = json!({"type":"hits","id":11,"next":[88,0],"rows":[
            [0,90,"查找",0,[[0,100,200,900,450],[1,100,200,900,450],[0,0,20,0,30]],"完整",3,60,"Code"],
            [2,120,"双屏",2],[-1,30,"无效",0]
        ]});
        m.update(&reply);
        assert!(m.resultsView.searching && m.resultsView.results.is_empty());
        reply["id"] = 12.into();
        m.update(&reply);
        assert_eq!(m.resultsView.results.len(), 1);
        assert_eq!(m.resultsView.results[0].marks.len(), 1);
        assert_eq!(m.resultsView.results[0].marks[0].at, 90);
        m.resolveThumb(0, 90, 70);
        assert_eq!(m.thumbAt(0, 90), 70);
        m.act("result", 0);
        assert_eq!((m.player.pos, m.player.pinned[0].at), (90, 70));
        assert!(m.resultsView.saved.valid && m.resultsView.results.is_empty());
        m.act("esc", 0);
        assert_eq!(
            (
                m.resultsView.query.as_str(),
                m.caret,
                m.resultsView.nextPage.as_str()
            ),
            ("查找😀", 4, "[88,0]")
        );
        assert_eq!(m.resultsView.results[0].line, "完整");
        assert_eq!(m.resultsView.results[0].marks[0].at, 70);
    }

    #[test]
    fn operation_clues_are_off_and_require_fresh_consent() {
        COMMANDS.with_borrow_mut(VecDeque::clear);
        let mut m = Model {
            sheet: "privacy".into(),
            ..Default::default()
        };
        assert!(!m.prefs.continuity);
        m.act("continuity", 0);
        assert_eq!((m.sheet.as_str(), m.focus.as_str()), ("confirm", "cancel"));
        m.act("esc", 0);
        assert!(COMMANDS.with_borrow(VecDeque::is_empty));
        m.prefs.excludedCount = 1;
        m.act("continuity", 0);
        assert_ne!(m.sheet, "confirm");
        m.prefs.excludedCount = 0;
        m.act("continuity", 0);
        m.act("confirm", 0);
        let Some(Effect::Send(text)) = COMMANDS.with_borrow_mut(VecDeque::pop_front) else {
            panic!("missing opt-in")
        };
        assert_eq!(
            serde_json::from_str::<Value>(&text).unwrap(),
            json!({"cmd":"continuity","enabled":true,"confirm":true})
        );
        assert!(!m.prefs.continuity);
        m.update(&json!({"type":"continuity","enabled":true}));
        assert!(m.prefs.continuity);
        m.act("continuity", 0);
        assert!(COMMANDS.with_borrow_mut(|cmds|cmds.drain(..).any(|cmd|matches!(cmd,Effect::Send(text) if text.contains("continuity") && text.contains("false")))));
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
