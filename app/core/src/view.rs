//! State owned by a single view. No HWND, OS handles, wall clock or channel.
#![allow(non_snake_case)]
use std::collections::BTreeMap;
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
pub struct TimelineState {
    pub windowStart: i64,
    pub windowEnd: i64,
    pub windowId: i64,
    pub requestedAt: i64,
    pub failedWindowAt: i64,
    pub windowRequested: f64,
    pub earlier: bool,
    pub later: bool,
    pub waitingWindow: bool,
    pub first: i64,
    pub last: i64,
    pub times: [Vec<i64>; 2],
    pub runs: [Vec<Segment>; 2],
    pub gaps: Vec<Gap>,
    pub stars: Vec<(i32, i64)>,
    pub icons: BTreeMap<String, String>,
    pub apps: Vec<String>,
    pub timelineReady: bool,
    pub thumbKeys: BTreeMap<(i32, i64), i64>,
}
impl Default for TimelineState {
    fn default() -> Self {
        Self {
            windowStart: 0,
            windowEnd: 0,
            windowId: 0,
            requestedAt: -1,
            failedWindowAt: -1,
            windowRequested: 0.,
            earlier: false,
            later: false,
            waitingWindow: false,
            first: 0,
            last: 0,
            times: Default::default(),
            runs: Default::default(),
            gaps: Vec::new(),
            stars: Vec::new(),
            icons: Default::default(),
            apps: Vec::new(),
            timelineReady: false,
            thumbKeys: Default::default(),
        }
    }
}
#[derive(Clone)]
pub struct PlaybackState {
    pub playRun: u64,
    pub lane: i32,
    pub zoom: i32,
    pub rate: i32,
    pub pos: i64,
    pub large: bool,
    pub playing: bool,
    pub failed: [bool; 2],
    pub pinned: Vec<Mark>,
    pub lastTick: f64,
    pub remainder: f64,
    pub gliding: bool,
    pub glideOrigin: i64,
    pub glideTarget: i64,
    pub glideAt: f64,
    pub frameError: [String; 2],
}
impl Default for PlaybackState {
    fn default() -> Self {
        Self {
            playRun: 0,
            lane: 0,
            zoom: 1,
            rate: 30,
            pos: 0,
            large: false,
            playing: false,
            failed: Default::default(),
            pinned: Vec::new(),
            lastTick: 0.,
            remainder: 0.,
            gliding: false,
            glideOrigin: 0,
            glideTarget: 0,
            glideAt: 0.,
            frameError: Default::default(),
        }
    }
}
#[derive(Clone)]
pub struct PreferencesState {
    pub excludedCount: i32,
    pub days: i32,
    pub hot: i32,
    pub keys: [i32; 2],
    pub gib: i32,
    pub backend: i32,
    pub login: bool,
    pub ocr: bool,
    pub continuity: bool,
    pub watch: bool,
    pub wgc: bool,
    pub paused: bool,
    pub report: bool,
    pub busy: bool,
    pub transparency: i32,
    pub startup: i32,
    pub folder: String,
    pub border: String,
    pub restored: bool,
    pub estimate: String,
    pub privacyBlocked: bool,
    pub originalDays: i32,
    pub originalGib: i32,
    pub history: String,
    pub diag: String,
    pub diagnostics: String,
    pub error: String,
}
impl Default for PreferencesState {
    fn default() -> Self {
        Self {
            excludedCount: 0,
            days: 7,
            hot: 0,
            keys: [0x320, 0x350],
            gib: 2,
            backend: 3,
            login: false,
            ocr: true,
            continuity: false,
            watch: false,
            wgc: false,
            paused: false,
            report: false,
            busy: false,
            transparency: 0,
            startup: 0,
            folder: String::new(),
            border: String::new(),
            restored: false,
            estimate: String::new(),
            privacyBlocked: false,
            originalDays: 7,
            originalGib: 2,
            history: String::new(),
            diag: String::new(),
            diagnostics: String::new(),
            error: String::new(),
        }
    }
}
#[derive(Clone)]
pub struct ResultsState {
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
    pub appsOpen: bool,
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
    pub searching: bool,
    pub appTerm: String,
    pub appMatches: Vec<i32>,
    pub appSelected: bool,
    pub findId: i64,
    pub findDue: f64,
    pub results: Vec<SearchResult>,
    pub query: String,
    pub app: String,
    pub filter: String,
}
impl Default for ResultsState {
    fn default() -> Self {
        Self {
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
            appsOpen: false,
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
            searching: false,
            appTerm: String::new(),
            appMatches: Vec::new(),
            appSelected: false,
            findId: 0,
            findDue: 0.,
            results: Vec::new(),
            query: String::new(),
            app: String::new(),
            filter: String::new(),
        }
    }
}
#[derive(Clone)]
pub struct CalendarState {
    pub year: i32,
    pub month: i32,
    pub day: i32,
    pub entered: [i32; 3],
    pub field: i32,
    pub digits: i32,
}
impl Default for CalendarState {
    fn default() -> Self {
        Self {
            year: 1970,
            month: 1,
            day: 1,
            entered: Default::default(),
            field: -1,
            digits: 0,
        }
    }
}
#[derive(Clone)]
pub struct ProbeState {
    pub measuring: bool,
    pub probeList: Vec<(i32, i64)>,
    pub probeTimes: Vec<f64>,
    pub probeID: i64,
    pub probeStarted: f64,
    pub probeNote: String,
}
impl Default for ProbeState {
    fn default() -> Self {
        Self {
            measuring: false,
            probeList: Vec::new(),
            probeTimes: Vec::new(),
            probeID: 0,
            probeStarted: 0.,
            probeNote: String::new(),
        }
    }
}
#[derive(Clone)]
pub struct PointerState {
    pub dragging: bool,
    pub dragMoved: bool,
    pub tracking: bool,
    pub dragOrigin: i64,
    pub dragX: f32,
    pub pressed: String,
    pub hoverTime: i64,
    pub hoverLane: i32,
    pub hoverX: f32,
}
impl Default for PointerState {
    fn default() -> Self {
        Self {
            dragging: false,
            dragMoved: false,
            tracking: false,
            dragOrigin: 0,
            dragX: 0.,
            pressed: String::new(),
            hoverTime: -1,
            hoverLane: 0,
            hoverX: 0.,
        }
    }
}
impl TimelineState {
    pub fn outside(&self, t: i64) -> bool {
        (self.earlier && t < self.windowStart) || (self.later && t >= self.windowEnd)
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
}
#[test]
fn frame_key_stays_inside_its_visible_app_interval() {
    let mut t = TimelineState {
        windowStart: 40,
        windowEnd: 100,
        earlier: true,
        later: true,
        ..Default::default()
    };
    t.runs[0] = vec![
        Segment {
            a: 40,
            b: 70,
            app: "A".into(),
        },
        Segment {
            a: 85,
            b: 100,
            app: "B".into(),
        },
    ];
    t.times[0] = vec![10, 90];
    assert_eq!(t.frameAt(0, 40), 10);
    assert_eq!(t.frameAt(0, 70), -1);
    assert_eq!(t.frameAt(0, 85), -1);
    assert_eq!(t.frameAt(0, 99), 90);
    assert_eq!(t.frameAt(1, 99), -1);
    assert!(t.outside(100));
}
