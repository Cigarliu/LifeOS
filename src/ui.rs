use crate::{
    engine::{Cmd, Event, Link, Target},
    host,
    model::*,
    native,
    store::Entry,
};
use gpui::{
    div, img, prelude::*, px, relative, rgb, rgba, size, App, Application, Bounds, Context, Div,
    Entity, FocusHandle, FontWeight, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    RenderImage, ScrollEvent, Window, WindowBounds, WindowOptions,
};
use gpui_component::{
    input::{Input, InputEvent, InputState},
    Root, Theme, ThemeMode,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    collections::BTreeMap,
    rc::Rc,
    sync::{mpsc, Arc},
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::{FILETIME, HWND, SYSTEMTIME},
    System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime},
    UI::WindowsAndMessaging::{ShowWindow, SW_HIDE},
};
const INK: u32 = 0xedf2f6;
const MUTED: u32 = 0x94a3b5;
const ACCENT: u32 = 0x67e1c5;
const BASE: u32 = 0x101318;
const LINE: u32 = 0x2b313b;
const TILE: u32 = 0x1d232b;
const RED: u32 = 0xff9995;
fn stamp(t: u64) -> String {
    let x = t.saturating_add(11644473600000).saturating_mul(10000);
    let f = FILETIME {
        dwLowDateTime: x as u32,
        dwHighDateTime: (x >> 32) as u32,
    };
    let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    unsafe {
        if FileTimeToSystemTime(&f, &mut utc)
            .and_then(|_| SystemTimeToTzSpecificLocalTime(None, &utc, &mut local))
            .is_err()
        {
            return "---- -- --  --:--:--".into();
        }
    }
    format!(
        "{:04}-{:02}-{:02}  {:02}:{:02}:{:02}",
        local.wYear, local.wMonth, local.wDay, local.wHour, local.wMinute, local.wSecond
    )
}
fn row() -> Div {
    div().flex().items_center().gap_2()
}
fn col() -> Div {
    div().flex().flex_col()
}
fn label(t: impl Into<String>, s: f32, c: u32) -> Div {
    div().text_size(px(s)).text_color(rgb(c)).child(t.into())
}
fn title(t: &str) -> Div {
    label(t, 22., INK).font_weight(FontWeight::SEMIBOLD)
}
fn btn(
    id: &'static str,
    t: impl Into<String>,
    accent: bool,
    f: impl Fn(&mut View, &mut Window, &mut Context<View>) + 'static,
    cx: &mut Context<View>,
) -> impl IntoElement {
    div()
        .id(id)
        .flex_none()
        .px_3()
        .h(px(32.))
        .flex()
        .items_center()
        .rounded_lg()
        .cursor_pointer()
        .text_size(px(13.))
        .text_color(rgb(if accent { 0x0e2c28 } else { INK }))
        .bg(rgb(if accent { ACCENT } else { TILE }))
        .hover(move |s| s.bg(rgb(if accent { 0xa3f6e4 } else { 0x303947 })))
        .child(t.into())
        .on_click(cx.listener(move |v, _, w, c| {
            f(v, w, c);
            c.notify()
        }))
}
fn texture(w: u32, h: u32, b: Vec<u8>) -> Option<Arc<RenderImage>> {
    let img = image::RgbaImage::from_raw(w, h, b)?;
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(img)])))
}
struct Item {
    data: Entry,
    when: String,
    search: String,
}
impl Item {
    fn new(data: Entry) -> Self {
        let when = stamp(data.id);
        let search = canonical(&format!(
            "{}\n{}\n{}\n{}",
            data.app, data.title, data.text, when
        ));
        Self { data, when, search }
    }
}
#[derive(PartialEq, Eq, Clone, Copy)]
enum Pane {
    Timeline,
    Choose,
    Hardware,
    Text,
    Confirm,
}
struct View {
    probe: Option<u8>,
    renders: u64,
    last_render: u64,
    link: Link,
    ui_rx: mpsc::Receiver<native::Action>,
    tip: mpsc::Sender<String>,
    raw: isize,
    focus: FocusHandle,
    search: Entity<InputState>,
    query: String,
    stars: bool,
    panel: Pane,
    active: bool,
    ocr: bool,
    hidden: bool,
    all: Vec<Item>,
    ids: Vec<usize>,
    at: usize,
    total: u64,
    targets: Vec<Target>,
    delete: Vec<u64>,
    selected: Option<(u64, Arc<RenderImage>)>,
    thumbs: BTreeMap<u64, Arc<RenderImage>>,
    pending: u64,
    status: String,
    gpu: String,
    readout: String,
    error: String,
    stats: String,
    updated: Instant,
    drag: bool,
    scroll: f32,
    motion: f32,
    clock: Instant,
    fullscreen: bool,
    diagnostic: String,
}
impl View {
    fn new(
        test_home: Option<std::path::PathBuf>,
        raw: isize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        w.focus(&focus, cx);
        let search = cx.new(|cx| InputState::new(w, cx).placeholder("搜索文字、应用、日期…"));
        cx.subscribe_in(&search, w, |v, s, e: &InputEvent, win, cx| {
            match e {
                InputEvent::Change => {
                    v.query = s.read(cx).value().to_string();
                    v.panel = Pane::Timeline;
                    v.reindex(win, true);
                }
                InputEvent::PressEnter { .. } => {
                    win.focus(&v.focus, cx);
                }
                _ => {}
            }
            cx.notify();
        })
        .detach();
        let (ev, ui_rx) = mpsc::channel();
        let tip = if test_home.is_some() {
            mpsc::channel().0
        } else {
            native::start(raw, ev)
        };
        cx.spawn_in(w, async move |view, cx| {
            let mut delay = 30;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(delay))
                    .await;
                let Ok(next) = view.update_in(cx, |v, win, cx| v.pump(win, cx)) else {
                    break;
                };
                delay = next;
            }
        })
        .detach();
        let gpu = w
            .gpu_specs()
            .map(|s| {
                format!(
                    "{} · {}",
                    s.device_name,
                    if software_adapter(&s.device_name, s.is_software_emulated) {
                        "软件渲染"
                    } else if s.device_name.trim().is_empty() {
                        "渲染设备未知"
                    } else {
                        "硬件渲染"
                    }
                )
            })
            .unwrap_or_else(|| "设备信息不可用".into());
        Self {
            probe: test_home.is_some().then_some(0),
            renders: 0,
            last_render: 0,
            link: Link::open(test_home),
            ui_rx,
            tip,
            raw,
            focus,
            search,
            query: String::new(),
            stars: false,
            panel: Pane::Timeline,
            active: false,
            ocr: true,
            hidden: false,
            all: vec![],
            ids: vec![],
            at: 0,
            total: 0,
            targets: vec![],
            delete: vec![],
            selected: None,
            thumbs: BTreeMap::new(),
            pending: 0,
            status: "已暂停".into(),
            gpu: "尚未采集".into(),
            readout: "等待采集".into(),
            error: String::new(),
            stats: host::stats(),
            updated: Instant::now(),
            drag: false,
            scroll: 0.,
            motion: 0.,
            clock: Instant::now(),
            fullscreen: false,
            diagnostic: gpu,
        }
    }
    fn entry(&self) -> Option<&Item> {
        self.all.get(*self.ids.get(self.at)?)
    }
    fn key(&self) -> u64 {
        self.entry().map(|e| e.data.id).unwrap_or(0)
    }
    fn accepts(&self, i: &Item) -> bool {
        (!self.stars || i.data.star) && matching(&self.query, &i.search)
    }
    fn reindex(&mut self, w: &mut Window, last: bool) {
        let old = self.key();
        self.ids = self
            .all
            .iter()
            .enumerate()
            .filter_map(|(i, e)| self.accepts(e).then_some(i))
            .collect();
        let pos = if last || old == 0 {
            self.ids.len().saturating_sub(1)
        } else {
            self.ids.partition_point(|i| self.all[*i].data.id < old)
        };
        self.go(pos, w);
        self.motion = self.at as f32;
    }
    fn discard(&mut self, w: &mut Window) {
        if let Some((_, img)) = self.selected.take() {
            let _ = w.drop_image(img);
        }
        for (_, img) in std::mem::take(&mut self.thumbs) {
            let _ = w.drop_image(img);
        }
        self.pending = 0;
        self.link.send(Cmd::Read(0));
    }
    fn go(&mut self, pos: usize, w: &mut Window) {
        self.at = pos.min(self.ids.len().saturating_sub(1));
        if self.hidden
            || unsafe {
                windows::Win32::UI::WindowsAndMessaging::IsIconic(HWND(self.raw as _)).as_bool()
            }
        {
            return;
        }
        let id = self.key();
        if id == 0 {
            self.discard(w);
            return;
        }
        if self.selected.as_ref().is_some_and(|f| f.0 != id) {
            if let Some((_, old)) = self.selected.take() {
                let _ = w.drop_image(old);
            }
        }
        let around = span(self.ids.len(), self.at, 11)
            .map(|i| self.all[self.ids[i]].data.id)
            .collect::<Vec<_>>();
        self.thumbs.retain(|k, t| {
            if around.contains(k) {
                true
            } else {
                let _ = w.drop_image(t.clone());
                false
            }
        });
        if self.pending != id && self.selected.is_none() {
            self.pending = id;
            self.link.send(Cmd::Read(id));
        }
        for k in around {
            if !self.thumbs.contains_key(&k) {
                self.link.send(Cmd::Thumb(id, k));
            }
        }
    }
    fn shift(&mut self, d: isize, w: &mut Window) {
        let pos = step(self.ids.len(), self.at, d);
        if self.at != pos {
            self.go(pos, w)
        }
    }
    fn pause(&mut self) {
        self.link.send(Cmd::Pause);
        self.active = false;
        self.status = "已暂停".into();
        let _ = self.tip.send("LifeOS · 已暂停".into());
    }
    fn hide(&mut self, w: &mut Window) {
        if self.tip.send(format!("LifeOS · {}", self.status)).is_err() {
            self.pause();
            self.error = "托盘不可用，已暂停记录".into();
            return;
        }
        self.hidden = true;
        self.drag = false;
        self.discard(w);
        unsafe {
            let _ = ShowWindow(HWND(self.raw as _), SW_HIDE);
        }
    }
    fn choose(&mut self) {
        self.panel = Pane::Choose;
        self.targets.clear();
        self.link.send(Cmd::Windows);
    }
    fn confirm(&mut self, ids: Vec<u64>) {
        if !ids.is_empty() {
            self.delete = ids;
            self.panel = Pane::Confirm;
        }
    }
    fn pump(&mut self, w: &mut Window, cx: &mut Context<Self>) -> u64 {
        let mut dirty = false;
        if !self.hidden
            && self.probe.is_none()
            && unsafe {
                windows::Win32::UI::WindowsAndMessaging::IsIconic(HWND(self.raw as _)).as_bool()
            }
            && self.selected.is_some()
        {
            self.discard(w);
        } else if !self.hidden
            && self.key() != 0
            && self.pending == 0
            && self.selected.is_none()
            && self.error.is_empty()
            && !unsafe {
                windows::Win32::UI::WindowsAndMessaging::IsIconic(HWND(self.raw as _)).as_bool()
            }
        {
            self.go(self.at, w);
        }
        while let Ok(a) = self.ui_rx.try_recv() {
            dirty = true;
            match a {
                native::Action::Pause => self.pause(),
                native::Action::Status(s) => self.error = s,
                native::Action::Quit => {
                    self.pause();
                    cx.quit();
                }
                native::Action::Hidden => {
                    self.hidden = true;
                    self.drag = false;
                    self.discard(w);
                }
                native::Action::Shown => {
                    self.hidden = false;
                    self.go(self.at, w);
                    w.activate_window();
                }
            }
        }
        let mut reflow = false;
        for _ in 0..40 {
            let Ok(e) = self.link.rx.try_recv() else {
                break;
            };
            dirty = true;
            match e {
                Event::List(list, bytes) => {
                    let old = self.key();
                    self.total = bytes;
                    self.all = list.into_iter().map(Item::new).collect();
                    self.ids.clear();
                    self.ids = self
                        .all
                        .iter()
                        .enumerate()
                        .filter_map(|(i, e)| self.accepts(e).then_some(i))
                        .collect();
                    self.at = if old == 0 {
                        self.ids.len().saturating_sub(1)
                    } else {
                        self.ids.partition_point(|i| self.all[*i].data.id < old)
                    };
                    reflow = true;
                }
                Event::Saved(e, bytes) => {
                    self.total = bytes;
                    let end = self.at + 1 >= self.ids.len();
                    let it = Item::new(e);
                    if self.accepts(&it) {
                        self.ids.push(self.all.len());
                        if end {
                            self.at = self.ids.len() - 1;
                        }
                        reflow = true;
                    }
                    self.all.push(it);
                }
                Event::Frame(k, x, y, b) => {
                    if !self.hidden && k == self.key() {
                        self.pending = 0;
                        if let Some((_, old)) = self.selected.take() {
                            let _ = w.drop_image(old);
                        }
                        if let Some(im) = texture(x, y, b) {
                            self.selected = Some((k, im));
                        }
                    }
                }
                Event::Preview(k, x, y, b) => {
                    if !self.hidden
                        && span(self.ids.len(), self.at, 11)
                            .any(|i| self.all[self.ids[i]].data.id == k)
                        && !self.thumbs.contains_key(&k)
                    {
                        if let Some(im) = texture(x, y, b) {
                            self.thumbs.insert(k, im);
                        }
                    }
                }
                Event::Windows(t) => self.targets = t,
                Event::Status(s) => {
                    let _ = self.tip.send(format!("LifeOS · {s}"));
                    self.status = s;
                }
                Event::Gpu(s) => self.gpu = s,
                Event::Ocr(s) => self.readout = s,
                Event::Error(s) => {
                    self.error = s;
                    self.pending = 0;
                }
                Event::Stopped => self.active = false,
            }
        }
        if reflow {
            self.go(self.at, w);
            self.motion = self.at as f32;
        }
        if self.panel == Pane::Hardware
            && !self.hidden
            && self.updated.elapsed() >= Duration::from_secs(2)
        {
            self.stats = host::stats();
            self.updated = Instant::now();
            dirty = true
        }
        if self.probe.is_some() {
            self.probe_tick(w, cx);
        }
        if dirty && !self.hidden {
            cx.notify();
        }
        if self.hidden {
            180
        } else if self.pending != 0 {
            12
        } else {
            70
        }
    }
    fn probe_tick(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.renders <= self.last_render {
            return;
        }
        let step = self.probe.unwrap();
        let ready = self
            .selected
            .as_ref()
            .is_some_and(|(id, _)| *id == self.key());
        match step {
            0 if self.all.len() == 4 && self.thumbs.len() == 4 && ready => {
                crate::probe::write(&format!(
                    "GPUI initial draw · {} · four thumbnails · {}",
                    self.diagnostic,
                    host::stats()
                ));
                self.shift(-2, w);
            }
            1 if self.at == 1 && ready => {
                self.search
                    .update(cx, |s, c| s.replace_all("视觉 test_2", w, c));
            }
            2 if self.ids.len() == 1
                && ready
                && self
                    .entry()
                    .is_some_and(|e| e.data.text.ends_with("test_2")) =>
            {
                crate::probe::write("Navigation and Chinese query matched the expected frame.");
                self.link.send(Cmd::Star(self.key()));
            }
            3 if self.entry().is_some_and(|e| e.data.star) => {
                self.panel = Pane::Hardware;
            }
            4 if self.panel == Pane::Hardware => {
                self.panel = Pane::Text;
            }
            5 if self.panel == Pane::Text => {
                self.confirm(vec![self.key()]);
            }
            6 if self.panel == Pane::Confirm => {
                self.link
                    .send(Cmd::Remove(std::mem::take(&mut self.delete)));
                self.panel = Pane::Timeline;
            }
            7 if self.all.len() == 3 && self.ids.is_empty() && self.selected.is_none() => {
                crate::probe::write(&format!("Favourite, diagnostics, text, confirmation and deletion · {} renders · {}\nUI CHECK PASS",self.renders,host::stats()));
                self.probe = None;
                cx.quit();
                return;
            }
            _ => return,
        }
        crate::probe::write(&format!("Stage {} completed", step + 1));
        self.last_render = self.renders;
        self.probe = Some(step + 1);
        cx.notify();
    }
    fn keydown(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let key = e.keystroke.key.as_str();
        let ctrl = e.keystroke.modifiers.control;
        if key == "escape" {
            if self.panel != Pane::Timeline {
                self.panel = Pane::Timeline;
            } else if self.fullscreen {
                w.toggle_fullscreen();
                self.fullscreen = false;
            } else {
                self.hide(w);
            }
        } else if key == "f" && ctrl {
            self.search.update(cx, |s, c| s.focus(w, c));
        } else if self.panel == Pane::Timeline && self.focus.is_focused(w) {
            match key {
                "left" => self.shift(-1, w),
                "right" => self.shift(1, w),
                "home" => self.go(0, w),
                "end" => self.go(self.ids.len(), w),
                "f11" => {
                    self.fullscreen = !self.fullscreen;
                    w.toggle_fullscreen();
                }
                "space" if self.key() > 0 => self.link.send(Cmd::Star(self.key())),
                _ => return,
            }
        }
        cx.notify()
    }
    fn locate(&mut self, x: f32, w: &mut Window) {
        let width = w.viewport_size().width.as_f32() - 48.;
        let i = seek(self.ids.len(), (x - 24.) / width);
        if i != self.at {
            self.go(i, w);
        }
        self.motion = self.at as f32;
    }
}
impl View {
    fn body(&self, _w: &Window, cx: &mut Context<Self>) -> Div {
        let pane = col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .mx_6()
            .my_2()
            .rounded_xl()
            .overflow_hidden()
            .bg(rgb(0x0a0c10));
        let back = || "返回时间轴";
        match self.panel {
            Pane::Timeline => {
                if let Some(e) = self.entry() {
                    let k = e.data.id;
                    let visual = self
                        .selected
                        .as_ref()
                        .filter(|f| f.0 == k)
                        .map(|f| f.1.clone())
                        .or_else(|| self.thumbs.get(&k).cloned());
                    return pane
                        .relative()
                        .items_center()
                        .justify_center()
                        .when_some(visual, |s, i| s.child(img(i).size_full()))
                        .when(self.pending != 0, |s| {
                            s.child(
                                label("正在载入原图", 12., ACCENT)
                                    .absolute()
                                    .right_3()
                                    .top_3()
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .bg(rgba(0x101318dd)),
                            )
                        });
                }
                let empty = self.all.is_empty();
                let marks = row().gap_1().h(px(76.)).children((0..35).map(|i: i32| {
                    let d = (i - 17).unsigned_abs() as f32;
                    div()
                        .w(px(if d < 1. { 3. } else { 2. }))
                        .h(px(if d < 1. {
                            66.
                        } else {
                            7. + (17. - d) * ((i as f32 * 2.8).cos() + 1.4)
                        }))
                        .rounded_full()
                        .bg(rgb(if d < 1. {
                            ACCENT
                        } else if d < 9. {
                            0x407068
                        } else {
                            0x253539
                        }))
                }));
                pane.items_center()
                    .justify_center()
                    .gap_3()
                    .child(marks)
                    .child(title(if empty {
                        "从一个窗口开始"
                    } else {
                        "没有找到匹配的时刻"
                    }))
                    .child(label(
                        if empty {
                            "只记录你选中的前台窗口。切到其他应用时自动等待。"
                        } else {
                            "尝试应用名、日期或屏幕上出现过的一小段文字。"
                        },
                        14.,
                        MUTED,
                    ))
                    .when(empty, |s| {
                        s.child(btn(
                            "choose-first",
                            if self.active {
                                "更换记录窗口"
                            } else {
                                "选择记录窗口"
                            },
                            true,
                            |v, _, _| v.choose(),
                            cx,
                        ))
                    })
                    .when(!empty, |s| {
                        s.child(btn(
                            "clear",
                            "清除筛选",
                            true,
                            |v, w, c| {
                                v.stars = false;
                                v.search.update(c, |s, c| s.set_value("", w, c));
                                v.query.clear();
                                v.reindex(w, true)
                            },
                            cx,
                        ))
                    })
                    .child(
                        label(
                            if empty {
                                "Ctrl + Alt + Space   呼出或隐藏      ·      Ctrl + Alt + P   暂停"
                            } else {
                                "也可以关闭收藏筛选"
                            },
                            12.,
                            0x738695,
                        )
                        .mt_2(),
                    )
            }
            Pane::Choose => {
                let mut list = col()
                    .id("targets")
                    .overflow_y_scroll()
                    .min_h_0()
                    .gap_2()
                    .flex_1();
                for (i, t) in self.targets.iter().cloned().enumerate() {
                    let name = t.1.clone();
                    let caption = t.2.clone();
                    list = list.child(
                        row()
                            .id(("target", i))
                            .flex_none()
                            .h(px(48.))
                            .px_4()
                            .rounded_lg()
                            .cursor_pointer()
                            .bg(rgb(TILE))
                            .hover(|s| s.bg(rgb(0x283832)))
                            .child(label(name, 14., ACCENT).w(px(180.)).truncate())
                            .child(label(caption, 14., INK).flex_1().min_w_0().truncate())
                            .child(label("开始记录  →", 13., MUTED))
                            .on_click(cx.listener(move |v, _, win, c| {
                                v.error.clear();
                                v.link.start(t.clone(), v.ocr);
                                v.active = true;
                                v.status = "等待前台窗口".into();
                                v.targets.clear();
                                v.panel = Pane::Timeline;
                                v.hide(win);
                                c.notify();
                            })),
                    );
                }
                pane.p_6().gap_3().child(row().child(title("选择一个窗口")).child(div().flex_1()).child(btn("ocr",if self.ocr{"本地 OCR  ·  开"}else{"本地 OCR  ·  关"},self.ocr,|v,_,_|v.ocr=!v.ocr,cx)).child(btn("reload","刷新",false,|v,_,_|v.choose(),cx)).child(btn("cancel",back(),false,|v,_,_|v.panel=Pane::Timeline,cx)))
     .child(label("点击下方窗口授权并隐藏 LifeOS。切回目标窗口开始记录。仅标题过滤无法保证隐私标签或敏感正文被排除。",13.,MUTED))
     .child(label("画面与文字仅保存在本机，7 天或 2 GiB 自动清理，收藏除外。Ctrl + Alt + P 随时暂停。",13.,MUTED))
     .when(self.targets.is_empty(),|s|s.child(label("暂无可选窗口。请打开非最小化的普通应用后刷新。",14.,INK)))
     .child(list)
            }
            Pane::Hardware => {
                let rows = [
                    ("界面 · D3D11", self.diagnostic.clone()),
                    ("最近一次采集", self.gpu.clone()),
                    ("本地文字识别", self.readout.clone()),
                    (
                        "画面存储",
                        "JPEG 4:4:4 · CPU 编解码 · 未启用视频硬编或硬解".into(),
                    ),
                    ("数据保护", "Windows DPAPI · 当前用户 · 无网络上传".into()),
                    ("进程实测", self.stats.clone()),
                    (
                        "历史容量",
                        format!(
                            "{} 个时刻   ·   {:.1} MiB / 2048 MiB   ·   7 天，保留收藏",
                            self.all.len(),
                            self.total as f64 / 1048576.
                        ),
                    ),
                    (
                        "版本",
                        format!(
                            "LifeOS {}  ·  Windows x64  ·  GPUI",
                            env!("CARGO_PKG_VERSION")
                        ),
                    ),
                ];
                let details = rows
                    .iter()
                    .map(|(k, v)| format!("{k}  {v}"))
                    .collect::<Vec<_>>()
                    .join("\n");
                pane.p_6()
                    .gap_3()
                    .child(
                        row()
                            .child(title("硬件加速诊断"))
                            .child(div().flex_1())
                            .child(btn(
                                "copy-info",
                                "复制诊断",
                                false,
                                move |v, _, _| {
                                    v.error = if host::copy(&details) {
                                        "诊断已复制"
                                    } else {
                                        "剪贴板不可用"
                                    }
                                    .into()
                                },
                                cx,
                            ))
                            .child(btn(
                                "close-info",
                                back(),
                                true,
                                |v, _, _| v.panel = Pane::Timeline,
                                cx,
                            )),
                    )
                    .child(
                        col()
                            .id("diagnostics")
                            .flex_1()
                            .overflow_y_scroll()
                            .children(rows.into_iter().map(|(k, v)| {
                                row()
                                    .flex_none()
                                    .py_3()
                                    .border_b_1()
                                    .border_color(rgb(LINE))
                                    .child(label(k, 13., MUTED).w(px(160.)).flex_none())
                                    .child(label(v, 14., INK).flex_1())
                            })),
                    )
                    .child(
                        row()
                            .child(btn(
                                "recent",
                                "删除最近 15 分钟",
                                false,
                                |v, _, _| {
                                    v.confirm(
                                        v.all
                                            .iter()
                                            .filter(|x| x.data.id >= now().saturating_sub(900000))
                                            .map(|x| x.data.id)
                                            .collect(),
                                    );
                                },
                                cx,
                            ))
                            .child(btn(
                                "clean",
                                "清空可读历史",
                                false,
                                |v, _, _| v.confirm(v.all.iter().map(|x| x.data.id).collect()),
                                cx,
                            )),
                    )
            }
            Pane::Text => {
                let text = self
                    .entry()
                    .map(|x| x.data.text.clone())
                    .unwrap_or_default();
                pane.gap_3()
                    .p_6()
                    .child(
                        row()
                            .child(title("画面文字"))
                            .child(div().flex_1())
                            .when(!text.is_empty(), |s| {
                                s.child(btn(
                                    "copytext",
                                    "复制全文",
                                    true,
                                    {
                                        let t = text.clone();
                                        move |v, _, _| {
                                            v.error = if host::copy(&t) {
                                                "文字已复制，请核对识别内容"
                                            } else {
                                                "无法复制"
                                            }
                                            .into()
                                        }
                                    },
                                    cx,
                                ))
                            })
                            .child(btn(
                                "textback",
                                back(),
                                false,
                                |v, _, _| v.panel = Pane::Timeline,
                                cx,
                            )),
                    )
                    .child(
                        col()
                            .id("ocr-text")
                            .overflow_y_scroll()
                            .flex_1()
                            .child(label(
                                if text.is_empty() {
                                    "此画面没有可用的识别文字。可在硬件诊断查看最近一次 OCR 状态。"
                                        .into()
                                } else {
                                    text
                                },
                                16.,
                                INK,
                            )),
                    )
            }
            Pane::Confirm => pane
                .items_center()
                .justify_center()
                .gap_4()
                .child(title(&format!("永久删除这 {} 个时刻？", self.delete.len())))
                .child(label(
                    "所选范围中的收藏和识别文字将一同删除，无法撤销。删除会暂停记录。",
                    14.,
                    MUTED,
                ))
                .child(
                    row()
                        .child(btn(
                            "keep",
                            "取消",
                            false,
                            |v, _, _| {
                                v.delete.clear();
                                v.panel = Pane::Timeline
                            },
                            cx,
                        ))
                        .child(btn(
                            "remove",
                            "确认永久删除",
                            true,
                            |v, win, _| {
                                v.pause();
                                v.discard(win);
                                v.link.send(Cmd::Remove(std::mem::take(&mut v.delete)));
                                v.panel = Pane::Timeline;
                            },
                            cx,
                        )),
                ),
        }
    }
    fn strip(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Div {
        let n = self.ids.len();
        let width = w.viewport_size().width.as_f32() - 48.;
        self.motion = smooth(
            self.motion,
            self.at as f32,
            self.clock.elapsed().as_secs_f32().clamp(0.001, 0.020),
        );
        self.clock = Instant::now();
        if self.motion != self.at as f32 {
            w.request_animation_frame();
        }
        let mut film = div().h(px(57.)).w_full().relative().overflow_hidden();
        for i in span(n, self.at, 11) {
            let e = &self.all[self.ids[i]];
            let active = i == self.at;
            let x = width / 2. - 46. + (i as f32 - self.motion) * 99.;
            let id = e.data.id;
            let mut cell = div()
                .id(("moment", i))
                .absolute()
                .left(px(x))
                .top_0()
                .w(px(92.))
                .h(px(55.))
                .bg(rgb(TILE))
                .border_2()
                .border_color(rgb(if active { ACCENT } else { LINE }))
                .rounded_md()
                .overflow_hidden()
                .cursor_pointer()
                .hover(|s| s.border_color(rgb(ACCENT)))
                .on_click(cx.listener(move |v, _, win, c| {
                    v.go(i, win);
                    c.notify();
                }));
            if let Some(im) = self.thumbs.get(&id) {
                cell = cell.child(img(im.clone()).size_full());
            } else {
                cell = cell.child(label(&e.data.app, 11., MUTED).truncate().p_1());
            }
            film = film.child(
                cell.child(
                    label(&e.when[12..], 10., INK)
                        .absolute()
                        .bottom_0()
                        .left_0()
                        .bg(rgba(0x091015cf))
                        .px_1(),
                )
                .when(e.data.star, |s| {
                    s.child(label("★", 13., ACCENT).absolute().right_1().top_0())
                }),
            );
        }
        let u = if n > 1 {
            self.motion / (n - 1) as f32
        } else {
            0.5
        };
        let ticks = div()
            .id("rail")
            .relative()
            .w_full()
            .h(px(26.))
            .cursor_pointer()
            .child(
                div()
                    .absolute()
                    .h(px(1.))
                    .bg(rgb(LINE))
                    .w_full()
                    .top(px(13.)),
            )
            .children((0..=80).map(|i| {
                div()
                    .absolute()
                    .left(relative(i as f32 / 80.))
                    .top(px(if i % 10 == 0 { 5. } else { 10. }))
                    .w(px(1.))
                    .h(px(if i % 10 == 0 { 16. } else { 6. }))
                    .bg(rgb(0x4a5869))
            }))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .rounded_full()
                    .left(relative(u))
                    .h(px(26.))
                    .w(px(3.))
                    .bg(rgb(ACCENT)),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|v, e: &MouseDownEvent, win, c| {
                    v.drag = true;
                    v.locate(e.position.x.as_f32(), win);
                    c.notify();
                }),
            );
        col().mx_6().gap_1().child(film).child(ticks)
    }
}
impl Render for View {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.renders = self.renders.wrapping_add(1);
        let main = self.panel == Pane::Timeline;
        let k = self.key();
        let n = self.ids.len();
        let mut page = col()
            .track_focus(&self.focus)
            .size_full()
            .bg(rgb(BASE))
            .text_color(rgb(INK))
            .font_family("Microsoft YaHei UI")
            .on_key_down(cx.listener(Self::keydown))
            .on_mouse_move(cx.listener(|v, e: &MouseMoveEvent, win, c| {
                if v.drag {
                    if e.pressed_button == Some(MouseButton::Left) {
                        v.locate(e.position.x.as_f32(), win);
                        c.notify()
                    } else {
                        v.drag = false
                    }
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|v, _, _, _| v.drag = false))
            .on_scroll(cx.listener(|v, e: &ScrollEvent, win, c| {
                if v.panel != Pane::Timeline {
                    return;
                }
                let d = e.delta.pixel_delta(px(24.));
                v.scroll -= (d.y.as_f32() + d.x.as_f32()) / 54.;
                let count = v.scroll.trunc() as isize;
                if count != 0 {
                    v.scroll -= count as f32;
                    v.shift(count.clamp(-40, 40), win);
                    c.notify();
                }
            }));
        page = page.child(
            row()
                .flex_none()
                .h(px(64.))
                .px_6()
                .child(label("◀◀", 15., ACCENT))
                .child(
                    label("LifeOS", 19., INK)
                        .font_weight(FontWeight::BOLD)
                        .mr_3(),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .max_w(px(450.))
                        .child(Input::new(&self.search)),
                )
                .child(btn(
                    "stars",
                    if self.stars {
                        "★ 收藏"
                    } else {
                        "☆ 收藏"
                    },
                    self.stars,
                    |v, w, _| {
                        v.stars = !v.stars;
                        v.panel = Pane::Timeline;
                        v.reindex(w, true);
                    },
                    cx,
                ))
                .child(div().flex_1().min_w_0().truncate().child(
                    label(&self.status, 12., if self.active { ACCENT } else { MUTED }).truncate(),
                ))
                .child(btn(
                    "hardware",
                    "硬件诊断",
                    self.panel == Pane::Hardware,
                    |v, _, _| {
                        v.panel = if v.panel == Pane::Hardware {
                            Pane::Timeline
                        } else {
                            Pane::Hardware
                        }
                    },
                    cx,
                ))
                .child(btn(
                    "toggle",
                    if self.active {
                        "暂停记录"
                    } else {
                        "选择窗口"
                    },
                    !self.active,
                    |v, _, _| if v.active { v.pause() } else { v.choose() },
                    cx,
                ))
                .child(btn("hide", "收起", false, |v, w, _| v.hide(w), cx)),
        );
        if !self.error.is_empty() {
            page = page.child(
                row()
                    .px_6()
                    .child(label(&self.error, 13., RED).truncate().flex_1())
                    .child(btn(
                        "dismiss",
                        "关闭提示",
                        false,
                        |v, _, _| v.error.clear(),
                        cx,
                    )),
            );
        }
        page = page.child(self.body(w, cx).on_mouse_down(
            MouseButton::Left,
            cx.listener(|v, _, win, c| win.focus(&v.focus, c)),
        ));
        if main && n > 0 {
            let item = self.entry().unwrap();
            let toolbar = row()
                .flex_none()
                .mx_6()
                .h(px(48.))
                .child(label(&item.when, 15., ACCENT).font_weight(FontWeight::MEDIUM))
                .child(
                    label(
                        format!("{}  ·  {}", item.data.app, item.data.title),
                        13.,
                        MUTED,
                    )
                    .truncate()
                    .min_w_0()
                    .flex_1(),
                )
                .child(btn("prev", "‹", false, |v, w, _| v.shift(-1, w), cx))
                .child(label(format!("{} / {}", self.at + 1, n), 12., MUTED))
                .child(btn("next", "›", false, |v, w, _| v.shift(1, w), cx))
                .child(btn(
                    "star",
                    if item.data.star {
                        "★ 已收藏"
                    } else {
                        "☆ 收藏此刻"
                    },
                    item.data.star,
                    move |v, _, _| v.link.send(Cmd::Star(k)),
                    cx,
                ))
                .child(btn(
                    "text",
                    "画面文字",
                    false,
                    |v, _, _| v.panel = Pane::Text,
                    cx,
                ))
                .child(btn(
                    "delete",
                    "删除",
                    false,
                    move |v, _, _| v.confirm(vec![k]),
                    cx,
                ));
            page = page.child(toolbar).child(self.strip(w, cx));
        }
        page.child(
            row()
                .px_6()
                .h(px(32.))
                .justify_between()
                .child(label(
                    if n > 0 && main {
                        "滚轮或 ← → 浏览   ·   拖动刻度跳转   ·   F11 全屏   ·   Esc 收起"
                    } else {
                        "本机存储   /   Windows DPAPI"
                    },
                    11.,
                    MUTED,
                ))
                .child(label(
                    format!(
                        "{} 个时刻    ·    {:.1} MiB     /     2 GiB",
                        self.all.len(),
                        self.total as f64 / 1048576.
                    ),
                    11.,
                    MUTED,
                )),
        )
    }
}
pub fn run(test_home: Option<std::path::PathBuf>) -> Result<(), String> {
    let platform = gpui_platform_windows::WindowsPlatform::new(false).map_err(|e| e.to_string())?;
    Application::with_platform(Rc::new(platform)).run(move |cx: &mut App| {
        gpui_component::init(cx);
        Theme::change(ThemeMode::Dark, None, cx);
        let bounds = Bounds::centered(None, size(px(1100.), px(740.)), cx);
        let opt = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(840.), px(520.))),
            ..Default::default()
        };
        let task = cx.open_window(opt, move |win, c| {
            win.set_window_title("LifeOS    /    时光回溯");
            let handle = match HasWindowHandle::window_handle(&*win)
                .ok()
                .map(|h| h.as_raw())
            {
                Some(RawWindowHandle::Win32(h)) => h.hwnd.get(),
                _ => 0,
            };
            win.on_window_should_close(c, |_, cx| {
                cx.quit();
                true
            });
            let view = c.new(|cx| View::new(test_home, handle, win, cx));
            c.new(|cx| Root::new(view, win, cx))
        });
        cx.spawn(async move |cx| {
            if let Err(e) = task.await {
                if crate::probe::enabled() {
                    crate::probe::write(&e.to_string());
                    let _ = cx.update(|cx| cx.quit());
                    return;
                }
                unsafe {
                    use windows::{
                        core::{w, HSTRING},
                        Win32::UI::WindowsAndMessaging::*,
                    };
                    MessageBoxW(
                        None,
                        &HSTRING::from(format!("无法创建 D3D11 窗口 · {e}")),
                        w!("LifeOS"),
                        MB_ICONERROR,
                    );
                };
                let _ = cx.update(|cx| cx.quit());
            } else {
                let _ = cx.update(|cx| cx.activate(true));
            }
        })
        .detach();
    });
    Ok(())
}
