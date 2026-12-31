//! Single-threaded rewind overlay. Model effects are drained by the host after
//! each event. No model borrow survives a synchronous Win32 callback.
#![allow(non_snake_case, non_upper_case_globals)]
use crate::calendar_native::{
    as_local as asLocal, month_length as monthLength, ui_clock as clockParts,
};
use crate::protocol::{AppCommand, AppEvent};
use lifeos_win::{intro, playback, shortcuts, telemetry};
use serde_json::{json, Value};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, HashMap, VecDeque},
    sync::OnceLock,
    time::{Instant, SystemTime, UNIX_EPOCH},
};
use windows::{
    core::{w, Interface, Result as WinResult, PCWSTR},
    Win32::{
        Foundation::*,
        Graphics::{
            Direct2D::Common::*, Direct2D::*, Direct3D11::*, DirectWrite::*, Dxgi::Common::*,
            Dxgi::*,
        },
        UI::{Shell::NOTIFYICONDATAW, WindowsAndMessaging::*},
    },
};
mod about;
mod ask;
mod ask_paint;
mod ask_region;
#[cfg(test)]
mod ask_regression;
mod assistant;
mod config;
mod config_paint;
mod diagnosis;
mod export;
mod follow;
mod graphics;
mod icon;
mod input;
mod paint;
mod presenter;
mod rich;
pub(crate) mod shell;
mod state;
mod tour;
mod watch;
mod watch_paint;
use ask::*;
use ask_paint::*;
use config::*;
use config_paint::*;

use graphics::*;

use paint::*;
use presenter::*;
use rich::*;
use state::*;
use watch::{WatchPage, WatchState};
#[cfg(feature = "acceptance")]
mod gestures;
#[cfg(feature = "acceptance")]
mod parity;
#[cfg(feature = "acceptance")]
mod qa;
#[cfg(feature = "acceptance")]
mod qa_follow;
const W: f32 = 1440.;
const H: f32 = 900.;
const TRAY: u32 = WM_APP + 1;
const SEND: u32 = WM_APP + 2;
const TOGGLE: u32 = WM_APP + 3;
const STATUS: u32 = WM_APP + 4;
const SHOW: u32 = WM_APP + 5;
const PICK: u32 = WM_APP + 9;
const FIRST: u32 = WM_APP + 11;
const CLOSEPAGE: u32 = WM_APP + 13;
const WATCHDOG: usize = 83;
const KEYWAIT: usize = 84;
const RETRY_SESSION: usize = 85;
fn ms() -> f64 {
    static BASE: OnceLock<Instant> = OnceLock::new();
    BASE.get_or_init(Instant::now).elapsed().as_secs_f64() * 1000.
}
fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}
fn byte_at(s: &str, mut caret: usize) -> usize {
    for (i, c) in s.char_indices() {
        if caret < c.len_utf16() {
            return i;
        }
        caret -= c.len_utf16();
    }
    s.len()
}
fn quote(s: &str) -> String {
    serde_json::to_string(s).unwrap()
}
fn dayLabel(t: i64) -> String {
    let d = clockParts(t);
    format!("{}月{}日", d.month, d.day)
}
fn clockLabel(t: i64, seconds: bool) -> String {
    let d = clockParts(t);
    let mut label = format!("{:02}:{:02}", d.hour, d.minute);
    if seconds {
        label += &format!(":{:02}", d.second);
    }
    label
}
fn dateLabel(t: i64) -> String {
    let d = clockParts(t);
    format!("{:04}-{:02}-{:02}", d.year, d.month, d.day)
}
trait ViewJson {
    fn num(&self, fallback: i64) -> i64;
    fn str(&self) -> String;
    fn boolean(&self) -> bool;
}
impl ViewJson for Value {
    fn num(&self, fallback: i64) -> i64 {
        self.as_i64()
            .or_else(|| self.as_bool().map(i64::from))
            .unwrap_or(fallback)
    }
    fn str(&self) -> String {
        self.as_str().unwrap_or_default().to_owned()
    }
    fn boolean(&self) -> bool {
        self.as_bool().unwrap_or_else(|| self.num(0) != 0)
    }
}
fn nativeStyle() -> &'static str {
    static LAYOUT: OnceLock<String> = OnceLock::new();
    LAYOUT.get_or_init(|| {
        let data = include_bytes!(concat!(env!("OUT_DIR"), "/layout.bin"));
        let size = env!("STYLE_LEN").parse::<usize>().unwrap();
        if size == data.len() {
            return std::str::from_utf8(data).unwrap().to_string();
        }
        #[link(name = "cabinet")]
        extern "system" {
            fn CreateDecompressor(alg: u32, opt: usize, out: *mut usize) -> i32;
            fn Decompress(
                h: usize,
                p: *const u8,
                n: usize,
                dst: *mut u8,
                len: usize,
                written: *mut usize,
            ) -> i32;
            fn CloseDecompressor(h: usize) -> i32;
        }
        let mut bytes = vec![0; size];
        let (mut h, mut n) = (0, 0);
        unsafe {
            assert_ne!(CreateDecompressor(4, 0, &mut h), 0, "layout codec");
            let ok = Decompress(
                h,
                data.as_ptr(),
                data.len(),
                bytes.as_mut_ptr(),
                size,
                &mut n,
            );
            CloseDecompressor(h);
            assert!(ok != 0 && n == size, "layout length");
        }
        String::from_utf8(bytes).expect("layout utf8")
    })
}
enum Effect {
    Export(export::Job),
    Request(AppCommand),
    Send(String),
    Forget,
}
thread_local! {
static COMMANDS:RefCell<VecDeque<Effect>>=const{RefCell::new(VecDeque::new())};
static DIRTY:Cell<bool>=const{Cell::new(false)};
static COMPLETE:Cell<bool>=const{Cell::new(true)};
static REQUEST:Cell<i64>=const{Cell::new(0)};
}
fn send(cmd: impl AsRef<str>) {
    COMMANDS.with_borrow_mut(|q| q.push_back(Effect::Send(cmd.as_ref().to_owned())))
}
fn dispatch(cmd: AppCommand) {
    COMMANDS.with_borrow_mut(|q| q.push_back(Effect::Request(cmd)))
}
fn repaint() {
    DIRTY.set(true)
}
fn forgetFrames() {
    COMMANDS.with_borrow_mut(|q| q.push_back(Effect::Forget))
}
fn complete() -> bool {
    COMPLETE.get()
}
fn setComplete(v: bool) {
    COMPLETE.set(v)
}
fn requestFrame(m: i32, at: i64, small: bool, fast: bool) -> i64 {
    let id = REQUEST.get() + 1;
    REQUEST.set(id);
    if !small {
        unsafe { playback::pb_ui_expect(m, id) }
    }
    dispatch(AppCommand::Frame(
        lifeos_core::search::Frame {
            lane: m as _,
            at,
            id,
            small,
            fast,
        },
        0,
    ));
    id
}
fn request(m: i32, at: i64, small: bool) -> i64 {
    requestFrame(m, at, small, false)
}
struct OpenTiming {
    reused: bool,
    graphics: f64,
    timeline: f64,
    requested: f64,
    decoded: f64,
    presented: f64,
    canvas: f64,
}
impl Default for OpenTiming {
    fn default() -> Self {
        Self {
            reused: false,
            graphics: -1.,
            timeline: -1.,
            requested: -1.,
            decoded: -1.,
            presented: -1.,
            canvas: -1.,
        }
    }
}
type Callback = fn(AppCommand);
type Complete = fn(u32, i32);
type Picked = fn(&[u16], bool);
#[derive(Default)]
struct Ui {
    host: HWND,
    model: Model,
    surface: Surface,
    presenter: Presenter,
    graphics: Graphics,
    gpu: Option<ID3D11Device>,
    sessionReady: bool,
    sessionLocked: bool,
    suspended: bool,
    disconnected: bool,
    icon: NOTIFYICONDATAW,
    trayRegistration: shell::TrayRegistration,
    windowIcons: icon::WindowIcons,
    testDir: String,
    receive: Option<Callback>,
    consent: Option<Complete>,
    selected: Option<Picked>,
    welcoming: bool,
    tourShown: bool,
    firstDestination: assistant::Welcome,
    assistantOpening: Option<(i64, i64, i64, u64)>,
    welcomeChoice: Option<(i32, i32)>,
    wantSettings: bool,
    dialogOpen: bool,
    modal: Option<shell::Modal>,
    exporting: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    entered: bool,
    changingArchive: bool,
    open: bool,
    paused: bool,
    locked: bool,
    recordingIssue: shell::RecordingIssue,
    notices: crate::notice::Inbox,
    authorizing: bool,
    generation: i32,
    lab: i32,
    bindings: shortcuts::Bindings,
    gate: shortcuts::Gate,
    listening: i32,
    rebuilds: i32,
    panel: String,
    reveal: f64,
    isolated: bool,
    opening: OpenTiming,
    presentCount: u64,
    lastPairReady: f64,
    coalesceUntil: f64,
    checkTransparency: bool,
    taskbar: u32,
    instrument: bool,
    lastStats: f64,
    baseDiagnostics: String,
    lastDraw: f64,
    #[cfg(feature = "acceptance")]
    qa: qa::Scenario,
}
