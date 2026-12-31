//! Keyboard, clipboard, IME and pointer handling for the rewind window.
//! DirectWrite and IME offsets are UTF-16 code units. Rust buffer mutations
//! always use UTF-8 character boundaries.
use super::*;
use windows::{
    core::BOOL,
    Win32::{
        Graphics::Gdi::ScreenToClient,
        System::{
            DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard},
            Memory::{GlobalLock, GlobalSize, GlobalUnlock},
            Ole::CF_UNICODETEXT,
        },
        UI::Input::{Ime::*, KeyboardAndMouse::*},
    },
};

const WM_MOUSELEAVE: u32 = 0x02A3;
const MK_CONTROL: usize = 8;
const CHAT_SEARCH_TIMER: usize = 142;
const TOOLTIP_TIMER: usize = 141;

fn highUnit(c: u16) -> bool {
    (0xd800..=0xdbff).contains(&c)
}
fn lowUnit(c: u16) -> bool {
    (0xdc00..=0xdfff).contains(&c)
}

pub fn beforeCaret(s: &str, caret: usize) -> usize {
    let end = byte_at(s, caret);
    let prefix = &s[..end];
    let n = utf16_len(prefix);
    n - prefix.chars().next_back().map_or(0, char::len_utf16)
}
pub fn afterCaret(s: &str, caret: usize) -> usize {
    let start = byte_at(s, caret);
    utf16_len(&s[..start]) + s[start..].chars().next().map_or(0, char::len_utf16)
}

fn inputText(text: &str, limit: usize, multiline: bool) -> String {
    let mut normalized = String::new();
    let mut available = limit;
    let mut chars = text.chars().peekable();
    while let Some(mut c) = chars.next() {
        if multiline && c == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            c = '\n';
        }
        if c < ' ' && !(multiline && c == '\n') {
            c = ' ';
        }
        if c.len_utf16() > available {
            break;
        }
        available -= c.len_utf16();
        normalized.push(c);
    }
    normalized
}

unsafe fn clipboardText(window: HWND, limit: usize) -> Option<(String, usize)> {
    struct Clipboard;
    impl Drop for Clipboard {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseClipboard();
            }
        }
    }
    OpenClipboard(Some(window)).ok()?;
    let _clipboard = Clipboard;
    let data = HGLOBAL(GetClipboardData(CF_UNICODETEXT.0 as u32).ok()?.0);
    let raw = GlobalLock(data).cast::<u16>();
    if raw.is_null() {
        return None;
    }
    let units = std::slice::from_raw_parts(raw, (GlobalSize(data) / 2).min(limit));
    let count = units.iter().position(|&c| c == 0).unwrap_or(units.len());
    let mut end = count;
    if end != 0 && highUnit(units[end - 1]) {
        end -= 1;
    }
    let text = String::from_utf16_lossy(&units[..end]);
    let _ = GlobalUnlock(data);
    Some((text, count))
}

unsafe fn compositionString(im: HIMC, tag: IME_COMPOSITION_STRING) -> String {
    let bytes = ImmGetCompositionStringW(im, tag, None, 0);
    if !(1..=16384).contains(&bytes) || bytes % 2 != 0 {
        return String::new();
    }
    let mut units = vec![0u16; bytes as usize / 2];
    if ImmGetCompositionStringW(im, tag, Some(units.as_mut_ptr().cast()), bytes as u32) != bytes {
        return String::new();
    }
    String::from_utf16_lossy(&units)
}

fn hitCaret(layout: &IDWriteTextLayout, text: &str, x: f32, y: f32) -> Option<usize> {
    let (mut trailing, mut inside) = (BOOL::default(), BOOL::default());
    let mut hit = DWRITE_HIT_TEST_METRICS::default();
    unsafe {
        layout
            .HitTestPoint(x.max(0.), y, &mut trailing, &mut inside, &mut hit)
            .ok()?;
    }
    let offset = hit.textPosition as usize
        + if trailing.as_bool() {
            hit.length as usize
        } else {
            0
        };
    Some(utf16_len(&text[..byte_at(text, offset)]))
}

fn pressed(key: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(key.0 as i32) < 0 }
}
fn mousePoint(lp: LPARAM) -> POINT {
    POINT {
        x: lp.0 as i16 as i32,
        y: (lp.0 >> 16) as i16 as i32,
    }
}

impl Ui {
    pub fn controlAt(&self, x: f32, y: f32) -> String {
        self.surface
            .hits
            .iter()
            .rev()
            .find(|h| {
                let r = h.r;
                x >= r.left && x < r.right && y >= r.top && y < r.bottom
            })
            .map(|hit| hit.id.clone())
            .unwrap_or_default()
    }
    pub fn changedText(&mut self) {
        if self.model.historyField().is_some() {
            self.model.cfg.maintenance.status.clear();
        } else if self.model.editingAssistant() {
            self.model.assistantInputChanged();
        } else if self.model.editingMirror() {
            self.model.about.issue.clear();
        } else if self.model.editingProvider() {
            self.model.providerChanged();
        } else if self.model.chatFinding() {
            // Invalidate old tickets at the keystroke. DPAPI and SQLite stay
            // off the input path, and Enter cannot open a stale result.
            let ask = &mut self.model.ask;
            ask.chatList = 0;
            ask.chatRemove = 0;
            ask.chatTitles.clear();
            ask.chatListedMore = false;
            ask.chatDebounce = true;
            let owner = self.surface.windowOwner;
            if owner.is_invalid()
                || unsafe { SetTimer(Some(owner), CHAT_SEARCH_TIMER, 190, None) } == 0
            {
                self.model.chatBrowse(false);
            }
        } else if !self.model.chatEditing() {
            self.model.find(false);
        }
    }

    pub fn replaceQuery(&mut self, text: impl AsRef<str>) {
        let mut text = text.as_ref();
        let m = &mut self.model;
        if m.resultsView.appsOpen {
            if m.resultsView.appSelected {
                m.resultsView.appSelected = false;
                m.resultsView.appTerm.clear();
            }
            let limit = 120usize.saturating_sub(utf16_len(&m.resultsView.appTerm));
            m.resultsView
                .appTerm
                .push_str(&inputText(text, limit, false));
            m.composition.clear();
            m.matchApps();
            return;
        }
        if let Some(i) = m.historyField() {
            text = text.trim_end_matches(['\r', '\n']);
            let retained = if m.selecting {
                0
            } else {
                utf16_len(m.editBuffer())
            };
            if retained + utf16_len(text) > if i == 2 { 120 } else { 24 }
                || text.chars().any(char::is_control)
            {
                m.cfg.maintenance.status = "输入过长或包含换行符".into();
                return;
            }
        }
        if m.editingAssistant() && !m.assistantInputAllowed(text) {
            return;
        }
        if m.editingMirror() {
            // Reject the whole paste rather than silently changing the host.
            text = text.trim_end_matches(['\r', '\n']);
            let retained = if m.selecting { 0 } else { m.about.mirror.len() };
            if retained + text.len() > 256 {
                m.about.issue = "镜像前缀不能超过 256 字节。".into();
                return;
            }
        }
        let provider = m.editingProvider();
        let field = m.cfg.provider.field;
        if provider {
            if matches!(field, 3 | 4) && !text.bytes().all(|c| c.is_ascii_digit()) {
                return;
            }
            if field < 3 {
                text = text.trim_end_matches(|c: char| c < ' ');
            }
        }
        if m.selecting {
            m.editBufferMut().clear();
            m.selecting = false;
            m.caret = 0;
        }
        let multiline = m.chatEditing() || (provider && field == 5);
        let cap: usize = if provider {
            match field {
                5 => 2000,
                6 => 512,
                3 | 4 => 7,
                _ => 4096,
            }
        } else if m.chatEditing() {
            400
        } else {
            256
        };
        let buffer = m.editBuffer();
        let at = byte_at(buffer, m.caret);
        let caret = utf16_len(&buffer[..at]);
        let insert = inputText(text, cap.saturating_sub(utf16_len(buffer)), multiline);
        m.editBufferMut().insert_str(at, &insert);
        m.caret = caret + utf16_len(&insert);
        m.composition.clear();
        m.resultsView.appsOpen = false;
        self.changedText();
    }

    pub fn pasteQuery(&mut self, w: HWND) {
        let provider = self.model.editingProvider();
        if let Some((text, count)) = unsafe { clipboardText(w, if provider { 4097 } else { 400 }) }
        {
            if provider && count > 4096 {
                self.model.cfg.provider.note("输入过长，请检查内容。", true);
                return;
            }
            if !text.is_empty() {
                self.replaceQuery(text);
            }
        }
    }

    fn editFieldScale(&self, r: Rect) -> f32 {
        if self.model.editingMirror() {
            (r.right - r.left) / 578.
        } else if self.model.editingAssistant() {
            (r.right - r.left) / assistant::APP_WIDTH
        } else {
            1.
        }
    }

    pub fn imePosition(&mut self, w: HWND) {
        let m = &self.model;
        if !m.editingText() || self.surface.dc.is_none() {
            return;
        }
        let field = if m.editingProvider() {
            m.cfg.provider.field
        } else {
            -1
        };
        let name = if field >= 0 {
            format!("cfg/field{field}")
        } else if m.historyField().is_some() || m.editingAssistant() {
            m.focus.clone()
        } else if m.editingMirror() {
            "about/mirror".into()
        } else if m.resultsView.appsOpen {
            "appFilter".into()
        } else if m.chatFinding() {
            "ask/find".into()
        } else if m.chatEditing() {
            "ask/input".into()
        } else {
            "query".into()
        };
        let Some(r) = self
            .surface
            .hits
            .iter()
            .find(|hit| hit.id == name)
            .map(|hit| hit.r)
        else {
            return;
        };
        let (x, y) = if field == 5 {
            let edit = self.soulEdit();
            (
                SoulLayout::px + edit.x,
                SoulLayout::py + edit.y - self.model.cfg.provider.soulScroll as f32 + 23.,
            )
        } else if m.chatEditing() {
            let edit = self.askEdit();
            (
                r.left + edit.x,
                self.model.ask.chatBottom - 99. - edit.extra + 31. + edit.y - edit.offset,
            )
        } else {
            let buffer = m.editBuffer();
            let mask;
            let text = if m.resultsView.appsOpen {
                m.resultsView.appTerm.as_str()
            } else if field == 1 {
                mask = "•".repeat(m.caret);
                &mask
            } else {
                &buffer[..byte_at(buffer, m.caret)]
            };
            let pad = if field >= 0
                || m.editingMirror()
                || m.editingAssistant()
                || m.historyField().is_some()
            {
                12.
            } else {
                0.
            };
            let inset = if matches!(field, 1 | 2) { 46. } else { 15. };
            let scale = self.editFieldScale(r);
            (
                (r.right - inset * scale)
                    .min(r.left + (pad + self.measure(text, 14., 400)) * scale),
                r.bottom,
            )
        };
        let p = POINT {
            x: ((x - self.surface.left) * self.surface.scale) as i32,
            y: ((y - self.surface.top) * self.surface.scale) as i32,
        };
        unsafe {
            let im = ImmGetContext(w);
            if im.is_invalid() {
                return;
            }
            let composition = COMPOSITIONFORM {
                dwStyle: CFS_POINT,
                ptCurrentPos: p,
                ..Default::default()
            };
            let candidate = CANDIDATEFORM {
                dwStyle: CFS_CANDIDATEPOS,
                ptCurrentPos: p,
                ..Default::default()
            };
            let _ = ImmSetCompositionWindow(im, &composition);
            let _ = ImmSetCandidateWindow(im, &candidate);
            let _ = ImmReleaseContext(w, im);
        }
    }

    pub fn queryIME(&mut self, w: HWND, msg: u32, lp: LPARAM) -> bool {
        match msg {
            WM_IME_STARTCOMPOSITION => {
                self.imePosition(w);
                return false;
            }
            WM_IME_ENDCOMPOSITION => {
                self.model.composition.clear();
                repaint();
                return false;
            }
            WM_IME_COMPOSITION => (),
            _ => return false,
        }
        let flags = lp.0 as u32;
        if flags & (GCS_RESULTSTR.0 | GCS_COMPSTR.0) == 0 {
            return false;
        }
        let (result, composition) = unsafe {
            let im = ImmGetContext(w);
            if im.is_invalid() {
                return false;
            }
            let read = |tag: IME_COMPOSITION_STRING| {
                if flags & tag.0 != 0 {
                    compositionString(im, tag)
                } else {
                    String::new()
                }
            };
            let pair = (read(GCS_RESULTSTR), read(GCS_COMPSTR));
            let _ = ImmReleaseContext(w, im);
            pair
        };
        if !result.is_empty() {
            self.replaceQuery(result);
        }
        self.model.composition = composition;
        self.imePosition(w);
        repaint();
        true
    }

    pub fn keyFocus(&mut self, reverse: bool) {
        let m = &mut self.model;
        let chat = m.ask.chatOpen && !m.player.large && m.sheet == "-";
        let mut overlay = chat && !m.ask.chatPop.is_empty();
        let mut options = Vec::new();
        for hit in &self.surface.hits {
            let id = hit.id.as_str();
            if id.is_empty() || matches!(id, "ask/inert" | ASK_SCROLLBAR) || id.starts_with("video")
            {
                continue;
            }
            if chat {
                if overlay {
                    if id == "ask/dismiss" {
                        overlay = false;
                    }
                    continue;
                }
                if !id.starts_with("ask/") && id != "prefs" {
                    continue;
                }
                // Inline markers and their source cards share an action.
                // Duplicating that ID traps Tab before the follow-up button.
                if options.contains(&id) {
                    continue;
                }
            }
            options.push(id);
        }
        if options.is_empty() {
            return;
        }
        if chat && m.focus.is_empty() && m.chatEditing() {
            m.focus = "ask/input".into();
        }
        let count = options.len();
        let index = match options.iter().position(|&id| id == m.focus) {
            None => {
                if reverse {
                    count - 1
                } else {
                    0
                }
            }
            Some(i) => (i + if reverse { count - 1 } else { 1 }) % count,
        };
        m.focus = options[index].to_owned();
        if m.sheet == "historyTools" || m.sheet == "mcp" {
            m.selecting = false;
            m.composition.clear();
            m.pendingHigh = 0;
            if m.historyField().is_some() || m.editingAssistant() {
                m.caret = utf16_len(m.editBuffer())
            }
        }
        if m.sheet == "about" {
            m.selecting = false;
            m.composition.clear();
            m.pendingHigh = 0;
            if m.editingMirror() {
                m.caret = utf16_len(&m.about.mirror);
            }
        }
        if m.sheet == "time" {
            m.calendarView.field = match m.focus.as_str() {
                "t0" => 0,
                "t1" => 1,
                "t2" => 2,
                _ => -1,
            };
            m.calendarView.digits = 0;
        }
    }

    pub fn scrollAsk(&mut self, delta: i32) {
        let ask = &mut self.model.ask;
        if ask.chatPop.is_empty() {
            ask.queueChatScroll(delta, ms(), intro::motion());
        } else if !matches!(ask.chatPop.as_str(), "scope" | "attach") {
            ask.chatMenuScroll = (ask.chatMenuScroll + delta).clamp(0, ask.chatMenuLimit.max(0));
        }
    }
    pub fn positionAskCaret(&mut self, edit: &AskEdit, x: f32, y: f32) {
        self.model.selecting = false;
        let text = &self.model.ask.chatDraft;
        let Some(layout) = edit.lines.as_ref().filter(|_| !text.is_empty()) else {
            self.model.caret = 0;
            return;
        };
        if let Some(offset) = hitCaret(layout, text, x, y) {
            self.model.caret = offset;
        }
    }
    pub fn keyStep(&mut self, shift: bool, next: bool) {
        let m = &mut self.model;
        let from = m.player.pos;
        if m.player.gliding {
            m.player.pos = m.player.glideTarget;
        }
        let op = match (shift, next) {
            (true, true) => "next2",
            (true, false) => "prev2",
            (false, true) => "next",
            _ => "previous",
        };
        m.act(op, 0);
        let target = m.player.pos;
        m.player.pos = from;
        m.glide(target, intro::motion() && !shift);
    }
    fn optionCount(&self) -> i32 {
        match self.model.picker.as_str() {
            "backend" => 3,
            "range" => 6,
            "days" => Model::dayCount,
            _ => Model::capacityCount,
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Keys {
    ctrl: bool,
    alt: bool,
    shift: bool,
    win: bool,
    repeat: bool,
}

impl Ui {
    // Return false for keys that still need ordinary editor handling.
    fn providerKey(&mut self, key: VIRTUAL_KEY, keys: Keys) -> bool {
        let c = &self.model.cfg.provider;
        if c.saving {
            return true;
        }
        if !c.popup.is_empty() {
            let image = matches!(c.popup.as_str(), "visual" | "quality");
            match key {
                VK_HOME | VK_END | VK_UP | VK_DOWN | VK_PRIOR | VK_NEXT => {
                    self.surface.hover.clear();
                    let index = match key {
                        VK_HOME => 0,
                        VK_END => c.menuCount() - 1,
                        VK_UP => c.index - 1,
                        VK_DOWN => c.index + 1,
                        VK_NEXT => c.index + 6,
                        _ => c.index - 6,
                    };
                    self.model.cfg.provider.browse(index);
                }
                _ if (key == VK_RETURN || (image && key == VK_SPACE)) && !keys.repeat => {
                    if image && keys.ctrl {
                        return true;
                    }
                    let previous = c.popup.clone();
                    self.model.act(&format!("cfg/choice{}", c.index), 0);
                    if previous != "models" {
                        self.model.focus = format!("cfg/{previous}");
                    }
                }
                VK_TAB => self.model.act("cfg/esc", 0),
                _ => (),
            }
            return true;
        }
        if self.model.sheet == "model"
            && c.loaded
            && !c.soulPage
            && !c.memoryPage
            && ((keys.ctrl && key == VK_TAB)
                || (self.model.focus.starts_with("cfg/tab") && matches!(key, VK_LEFT | VK_RIGHT)))
        {
            let tabs = ProviderPage::TABS;
            let reverse = key == VK_LEFT || (key == VK_TAB && keys.shift);
            let current = tabs
                .iter()
                .position(|(page, id, _)| {
                    if key == VK_TAB {
                        *page == c.page
                    } else {
                        *id == self.model.focus
                    }
                })
                .unwrap_or_default();
            let next = (current + if reverse { tabs.len() - 1 } else { 1 }) % tabs.len();
            let id = tabs[next].1;
            self.model.act(id, 0);
            self.model.focus = id.into();
            return true;
        }
        if c.memoryPage && key == VK_RETURN && (keys.ctrl || c.field == 6) {
            if !keys.repeat {
                self.model.act("cfg/memoSave", 0);
            }
            return true;
        }
        if keys.ctrl && key == VK_RETURN {
            if !keys.repeat {
                self.model.act(
                    if c.soulPage {
                        "cfg/soulDone"
                    } else {
                        "cfg/save"
                    },
                    0,
                );
            }
            return true;
        }
        if key == VK_TAB {
            self.keyFocus(keys.shift);
            if self.model.focus.starts_with("cfg/field") {
                self.model.providerFocus(itemIndex(&self.model.focus, 9));
            } else {
                self.model.cfg.provider.field = -1;
                self.model.cfg.provider.showKey = false;
                self.model.selecting = false;
            }
            return true;
        }
        if !self.model.editingProvider() {
            if matches!(key, VK_RETURN | VK_SPACE) && !keys.repeat && !self.model.focus.is_empty() {
                let id = self.model.focus.clone();
                if self.surface.hits.iter().any(|h| h.id == id) {
                    self.model.act(&id, 0);
                    if id.starts_with("cfg/tab") {
                        self.model.focus = id;
                    }
                }
            }
            return true;
        }
        if c.soulPage {
            self.model.cfg.provider.soulFollow = true;
            if key == VK_RETURN {
                if !keys.repeat {
                    self.replaceQuery("\n");
                }
                return true;
            }
            if matches!(key, VK_UP | VK_DOWN | VK_PRIOR | VK_NEXT) {
                let edit = self.soulEdit();
                let dy = if matches!(key, VK_PRIOR | VK_NEXT) {
                    336.
                } else {
                    24.
                };
                self.placeSoulCaret(
                    edit.x,
                    edit.y
                        + 12.
                        + if matches!(key, VK_PRIOR | VK_UP) {
                            -dy
                        } else {
                            dy
                        },
                );
                return true;
            }
        }
        let c = &self.model.cfg.provider;
        if key == VK_RETURN {
            if !keys.repeat {
                let next = match c.field {
                    0..=2 => (c.field + 1) % 3,
                    3 => 4,
                    _ => 3,
                };
                self.model.providerFocus(next);
            }
            return true;
        }
        if matches!(key, VK_DOWN | VK_UP | VK_PRIOR | VK_NEXT) {
            if c.field == 2 && key == VK_DOWN && !c.models.is_empty() {
                self.model.act("cfg/models", 0);
            }
            return true;
        }
        c.field == 1 && keys.ctrl && matches!(key, VK_C | VK_X)
    }

    fn chatKey(&mut self, w: HWND, key: VIRTUAL_KEY, keys: Keys) -> bool {
        if keys.ctrl && key == VK_K {
            self.model.act("search", 0);
            return true;
        }
        let chooser = matches!(self.model.ask.chatPop.as_str(), "scope" | "attach");
        if chooser && matches!(key, VK_UP | VK_DOWN) {
            self.keyFocus(key == VK_UP);
            return true;
        }
        if key == VK_TAB {
            self.keyFocus(keys.shift);
            return true;
        }
        if key == VK_RETURN
            && !keys.repeat
            && !matches!(self.model.focus.as_str(), "" | "ask/input" | "ask/find")
        {
            // A streamed reply may have replaced the focused control.
            if self
                .surface
                .hits
                .iter()
                .any(|hit| hit.id == self.model.focus)
            {
                self.model.act(&self.model.focus.clone(), 0);
            } else {
                self.model.focus.clear();
            }
            return true;
        }
        if matches!(key, VK_PRIOR | VK_NEXT) {
            self.scrollAsk(if key == VK_PRIOR { -220 } else { 220 });
            return true;
        }
        if !self.model.chatEditing() && !self.model.chatFinding() {
            return true;
        }
        self.model.focus.clear();
        if key == VK_RETURN {
            if !keys.repeat {
                if self.model.chatFinding() {
                    if !self.model.ask.chatTitles.is_empty() {
                        self.model.act(
                            if self.model.ask.chatPop == "tasks" {
                                "ask/task/0"
                            } else {
                                "ask/history/0"
                            },
                            0,
                        );
                    } else {
                        self.model.chatBrowse(false);
                    }
                } else if keys.shift {
                    self.replaceQuery("\n");
                    self.imePosition(w);
                } else {
                    self.model.act(
                        if keys.ctrl && self.model.ask.chatState == "working" {
                            "ask/queue"
                        } else {
                            "ask/send"
                        },
                        0,
                    );
                }
            }
            return true;
        }
        if matches!(key, VK_UP | VK_DOWN) {
            if self.model.chatFinding() {
                self.scrollAsk(if key == VK_UP { -59 } else { 59 });
                return true;
            }
            let edit = self.askEdit();
            self.positionAskCaret(
                &edit,
                edit.x,
                edit.y + if key == VK_UP { -11. } else { 31. },
            );
            self.imePosition(w);
            return true;
        }
        false
    }

    fn appFilterKey(&mut self, w: HWND, key: VIRTUAL_KEY, keys: Keys) {
        let m = &mut self.model;
        if keys.ctrl && key == VK_A {
            m.resultsView.appSelected = true;
        } else if keys.ctrl && key == VK_V {
            self.pasteQuery(w);
        } else if matches!(key, VK_BACK | VK_DELETE) {
            if m.resultsView.appSelected || key == VK_DELETE {
                m.resultsView.appTerm.clear();
            } else {
                m.resultsView.appTerm.pop();
            }
            m.resultsView.appSelected = false;
            m.matchApps();
        } else if !m.resultsView.appMatches.is_empty() {
            let matches = &m.resultsView.appMatches;
            let id = itemIndex(&m.focus, 4);
            let current = matches
                .iter()
                .position(|&i| i == id)
                .map(|i| i as i32)
                .unwrap_or(m.resultsView.appOffset)
                .clamp(0, matches.len() as i32 - 1);
            if key == VK_RETURN && !keys.repeat {
                m.act(&format!("app/{}", matches[current as usize]), 0);
            } else if matches!(key, VK_UP | VK_DOWN | VK_TAB | VK_PRIOR | VK_NEXT) {
                let step = match key {
                    VK_PRIOR => -m.resultsView.visibleApps,
                    VK_NEXT => m.resultsView.visibleApps,
                    VK_UP => -1,
                    VK_TAB if keys.shift => -1,
                    _ => 1,
                };
                let index = (current + step).clamp(0, matches.len() as i32 - 1);
                m.focus = format!("app/{}", matches[index as usize]);
                m.resultsView.appOffset = m
                    .resultsView
                    .appOffset
                    .clamp(index - m.resultsView.visibleApps.max(1) + 1, index);
            }
        }
        self.imePosition(w);
    }

    fn editorKey(&mut self, w: HWND, key: VIRTUAL_KEY, keys: Keys) {
        let m = &mut self.model;
        let len = utf16_len(m.editBuffer());
        let at = m.caret.min(len);
        m.caret = at;
        match key {
            VK_K | VK_F | VK_A if keys.ctrl => {
                m.selecting = true;
                m.caret = len;
            }
            VK_V if keys.ctrl => self.pasteQuery(w),
            VK_C | VK_X if keys.ctrl && m.selecting => {
                m.copy(m.editBuffer());
                if key == VK_X {
                    self.replaceQuery("");
                }
            }
            VK_C if keys.ctrl
                && m.editingSearch()
                && m.resultsView.selected < m.resultsView.results.len() as i32 =>
            {
                m.act(&format!("line/{}", m.resultsView.selected), 0);
            }
            VK_DELETE | VK_BACK => {
                if m.selecting {
                    self.replaceQuery("");
                } else if (at > 0 && key == VK_BACK) || (at < len && key == VK_DELETE) {
                    let text = m.editBuffer();
                    let (start, end) = if key == VK_BACK {
                        (beforeCaret(text, at), at)
                    } else {
                        (at, afterCaret(text, at))
                    };
                    let range = byte_at(text, start)..byte_at(text, end);
                    m.editBufferMut().replace_range(range, "");
                    m.caret = start;
                    self.changedText();
                }
            }
            VK_LEFT | VK_RIGHT | VK_HOME | VK_END => {
                let left = matches!(key, VK_LEFT | VK_HOME);
                m.caret = if m.selecting || matches!(key, VK_HOME | VK_END) {
                    if left {
                        0
                    } else {
                        len
                    }
                } else if left {
                    beforeCaret(m.editBuffer(), at)
                } else {
                    afterCaret(m.editBuffer(), at)
                };
                m.selecting = false;
            }
            VK_UP | VK_DOWN | VK_TAB => {
                let step = if key == VK_UP || (key == VK_TAB && keys.shift) {
                    -1
                } else {
                    1
                };
                m.selectResult(m.resultsView.selected + step);
            }
            VK_PRIOR | VK_NEXT => m.act(
                if key == VK_PRIOR {
                    "prevPage"
                } else {
                    "nextPage"
                },
                0,
            ),
            VK_RETURN if !keys.repeat => m.act("result", m.resultsView.selected as i64),
            _ => (),
        }
        if self.model.editingText() {
            self.imePosition(w);
        }
    }

    fn panelKey(&mut self, key: VIRTUAL_KEY, keys: Keys) {
        if key == VK_TAB {
            self.keyFocus(keys.shift);
            return;
        }
        let m = &mut self.model;
        if m.sheet == "watch" && matches!(key, VK_PRIOR | VK_NEXT) {
            m.act(
                if key == VK_PRIOR {
                    "watch/prev"
                } else {
                    "watch/next"
                },
                0,
            );
            return;
        }
        if m.sheet == "time" {
            let digit = match key.0 {
                0x60..=0x69 => Some(key.0 - VK_NUMPAD0.0),
                0x30..=0x39 => Some(key.0 - VK_0.0),
                _ => None,
            };
            if let Some(digit) = digit {
                if m.calendarView.field < 0 {
                    m.calendarView.field = 0;
                }
                m.digit(digit as i32);
                return;
            }
            if key == VK_RETURN && m.calendarView.field >= 0 {
                m.jump();
                return;
            }
            if matches!(key, VK_UP | VK_DOWN) && m.calendarView.field >= 0 {
                m.adjustTime(if key == VK_UP { 1 } else { -1 });
                return;
            }
            if matches!(key, VK_LEFT | VK_RIGHT) {
                let i = if m.calendarView.field < 0 {
                    if key == VK_RIGHT {
                        0
                    } else {
                        2
                    }
                } else {
                    (m.calendarView.field + if key == VK_RIGHT { 1 } else { 2 }) % 3
                };
                m.act(&format!("t{i}"), 0);
                return;
            }
            if matches!(key, VK_PRIOR | VK_NEXT) {
                m.changeMonth(if key == VK_PRIOR { -1 } else { 1 });
                return;
            }
        }
        if m.tools.tour != 0 && matches!(key, VK_LEFT | VK_RIGHT) {
            if !keys.repeat {
                m.act(
                    if key == VK_LEFT {
                        "tour/previous"
                    } else {
                        "tour/next"
                    },
                    0,
                );
            }
            return;
        }
        if m.sheet == "welcome"
            && m.tools.tour == 0
            && matches!(key, VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN)
        {
            m.act(
                if matches!(key, VK_LEFT | VK_UP) {
                    "mode3"
                } else {
                    "mode2"
                },
                0,
            );
            m.focus = if m.prefs.wgc { "mode2" } else { "mode3" }.into();
            return;
        }
        if keys.ctrl && key == VK_C && matches!(m.sheet.as_str(), "diag" | "text") {
            m.act(
                if m.sheet == "diag" {
                    "diagCopy"
                } else {
                    "textCopy"
                },
                0,
            );
            return;
        }
        if (matches!(m.sheet.as_str(), "diag" | "text" | "line")
            || (m.sheet == "about" && !m.about.choosing && m.scrollMax > 0))
            && matches!(key, VK_PRIOR | VK_NEXT | VK_UP | VK_DOWN)
        {
            let step = match key {
                VK_UP => -1,
                VK_DOWN => 1,
                VK_PRIOR => -10,
                _ => 10,
            };
            m.scroll = (m.scroll + step).clamp(0, m.scrollMax.max(0));
            return;
        }
        if matches!(key, VK_UP | VK_DOWN) {
            self.keyFocus(key == VK_UP);
        } else if matches!(key, VK_RETURN | VK_SPACE) && !keys.repeat {
            if !m.focus.is_empty() {
                let focused = m.focus.clone();
                m.act(&focused, 0);
                // A scope can require several keyboard selections in a row.
                // Keep the next Tab adjacent instead of going back to Close.
                if m.sheet == "mcp"
                    && (focused.starts_with("mcp/range/")
                        || focused.starts_with("mcp/screen/")
                        || matches!(focused.as_str(), "mcp/ocr" | "mcp/stars" | "mcp/power"))
                {
                    m.focus = focused;
                }
            } else if m.sheet == "time" {
                m.jump();
            }
        }
    }

    pub fn inputKeys(&mut self, w: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> bool {
        let keys = Keys {
            ctrl: pressed(VK_CONTROL),
            alt: pressed(VK_MENU),
            shift: pressed(VK_SHIFT),
            win: pressed(VK_LWIN) || pressed(VK_RWIN),
            repeat: lp.0 & (1 << 30) != 0,
        };
        let key = VIRTUAL_KEY(wp.0 as u16);
        if self.model.prefs.watch {
            if keys.repeat {
                return true;
            }
            if key == VK_ESCAPE || (key == VK_TAB && !keys.ctrl && !keys.alt) {
                self.model.act("esc", 0);
            } else if !matches!(key, VK_CONTROL | VK_MENU | VK_SHIFT | VK_LWIN | VK_RWIN) {
                if keys.win || (!keys.ctrl && !keys.alt) || wp.0 > 255 {
                    self.model.tell("请按住 Ctrl 或 Alt，再按一个键。Esc 取消");
                } else {
                    let mods =
                        i32::from(keys.ctrl) * 2 + i32::from(keys.alt) + i32::from(keys.shift) * 4;
                    self.model.bindKey(wp.0 as i32 | (mods << 8));
                }
            }
            return true;
        }
        if msg == WM_SYSKEYDOWN || keys.win || keys.alt {
            return false;
        }
        if !self.model.composition.is_empty() && key == VK_ESCAPE {
            unsafe {
                let im = ImmGetContext(w);
                if !im.is_invalid() {
                    let _ = ImmNotifyIME(im, NI_COMPOSITIONSTR, CPS_CANCEL, 0);
                    let _ = ImmReleaseContext(w, im);
                }
            }
            self.model.composition.clear();
            return true;
        }
        if key == VK_PROCESSKEY || !self.model.composition.is_empty() {
            return false;
        }
        if key == VK_ESCAPE {
            if !keys.repeat {
                let m = &mut self.model;
                let popup = m.ask.chatOpen
                    && m.sheet == "-"
                    && !m.player.large
                    && !m.ask.chatPop.is_empty();
                m.act(if popup { "ask/dismiss" } else { "esc" }, 0);
            }
            return true;
        }
        if self.model.picker != "-" {
            let count = self.optionCount();
            let m = &mut self.model;
            match key {
                VK_UP | VK_DOWN => {
                    m.option = (m.option + count + if key == VK_UP { -1 } else { 1 }) % count
                }
                VK_HOME | VK_END => m.option = if key == VK_HOME { 0 } else { count - 1 },
                VK_RETURN | VK_SPACE => m.choose(m.option),
                VK_TAB => m.act("esc", 0),
                _ => (),
            }
            return true;
        }
        if keys.ctrl && key == VK_J && (self.model.sheet == "-" || self.model.editingSearch()) {
            if !keys.repeat {
                self.model.act("ask/toggle", 0);
            }
            return true;
        }
        if (self.model.sheet == "model" || self.model.watchService()) && self.providerKey(key, keys)
        {
            return true;
        }
        if keys.ctrl && key == VK_RETURN && !keys.repeat {
            let m = &mut self.model;
            if m.previewing() {
                m.act("copyLine", 0);
                return true;
            }
            if m.editingSearch() {
                m.act(&format!("line/{}", m.resultsView.selected), 0);
                return true;
            }
            if m.resultsView.saved.valid && m.sheet == "-" && !m.ask.chatOpen {
                m.act("previewLine", 0);
                return true;
            }
        }
        if self.model.ask.chatOpen
            && !self.model.player.large
            && self.model.sheet == "-"
            && self.chatKey(w, key, keys)
        {
            return true;
        }
        if self.model.editingSearch() && self.model.resultsView.appsOpen {
            self.appFilterKey(w, key, keys);
            return true;
        }
        if self.model.historyField().is_some() || self.model.editingAssistant() {
            match key {
                VK_TAB => self.panelKey(key, keys),
                VK_RETURN if !keys.repeat => self.keyFocus(false),
                VK_RETURN | VK_PRIOR | VK_NEXT | VK_UP | VK_DOWN => (),
                _ => self.editorKey(w, key, keys),
            }
            return true;
        }
        if self.model.editingMirror() {
            match key {
                VK_TAB | VK_PRIOR | VK_NEXT | VK_UP | VK_DOWN => self.panelKey(key, keys),
                VK_RETURN if !keys.repeat => self.model.act("about/save", 0),
                VK_RETURN => (),
                _ => self.editorKey(w, key, keys),
            }
            return true;
        }
        if self.model.editingText() {
            self.editorKey(w, key, keys);
            return true;
        }
        if self.model.sheet != "-" {
            self.panelKey(key, keys);
            return true;
        }
        if keys.ctrl && matches!(key, VK_K | VK_F) {
            self.model.act("search", 0);
            return true;
        }
        if keys.ctrl {
            return false;
        }
        if keys.repeat && !matches!(key, VK_LEFT | VK_RIGHT | VK_ADD | VK_SUBTRACT) {
            return true;
        }
        match key {
            VK_TAB => self
                .model
                .act(if keys.shift { "backtab" } else { "tab" }, 0),
            VK_LEFT | VK_RIGHT => self.keyStep(keys.shift, key == VK_RIGHT),
            VK_SPACE => self.model.act("space", 0),
            VK_HOME => self.model.act("oldest", 0),
            VK_END => self.model.act("latest", 0),
            VK_RETURN => self.model.act("fit", 0),
            VK_F => self.model.act("star", 0),
            VK_ADD | VK_OEM_PLUS => self.model.act("in", 0),
            VK_SUBTRACT | VK_OEM_MINUS => self.model.act("out", 0),
            VK_F1 => self.model.act("keys", 0),
            VK_OEM_2 if keys.shift => self.model.act("keys", 0),
            VK_OEM_2 => {
                self.model.act("search", 0);
                self.model.pendingHigh = b'/' as u16;
            }
            _ => return false,
        }
        true
    }
}

impl Ui {
    fn updateCursor(&self) -> bool {
        let hover = self.surface.hover.as_str();
        let cursor = if self.model.ask.region.armed && hover.starts_with("video") {
            IDC_CROSS
        } else if self.model.ask.chatGrab.is_some() || hover == ASK_SCROLLBAR {
            IDC_ARROW
        } else if self.model.pointer.dragging {
            IDC_SIZEWE
        } else if matches!(
            hover,
            "query"
                | "appFilter"
                | "ask/input"
                | "ask/find"
                | "about/mirror"
                | "mcp/app"
                | "history/from"
                | "history/until"
                | "history/note"
        ) || hover.starts_with("cfg/field")
        {
            IDC_IBEAM
        } else if !matches!(hover, "" | "cfg/dismiss" | "ask/inert") && !hover.starts_with("video")
        {
            IDC_HAND
        } else {
            return false;
        };
        unsafe {
            SetCursor(LoadCursorW(None, cursor).ok());
        }
        true
    }

    fn character(&mut self, w: HWND, unit: u16) {
        if highUnit(unit) {
            self.model.pendingHigh = unit;
            return;
        }
        let pending = std::mem::take(&mut self.model.pendingHigh);
        if unit == b'/' as u16 && pending == unit {
            return;
        }
        if lowUnit(unit) {
            if highUnit(pending) {
                self.replaceQuery(String::from_utf16_lossy(&[pending, unit]));
            }
        } else if let Some(c) = char::from_u32(unit as u32) {
            self.replaceQuery(c.to_string());
        }
        self.imePosition(w);
        repaint();
    }

    fn wheelInput(&mut self, w: HWND, msg: u32, wp: WPARAM, lp: LPARAM) {
        let delta = (wp.0 >> 16) as i16 as i32;
        let mut direction = if delta > 0 { -1 } else { 1 };
        if msg == WM_MOUSEHWHEEL {
            direction = -direction;
        }
        if self.model.sheet == "watch" {
            self.model.act(
                if direction < 0 {
                    "watch/prev"
                } else {
                    "watch/next"
                },
                0,
            );
            return;
        }
        if self.model.sheet == "model" {
            let provider = &mut self.model.cfg.provider;
            if provider.soulPage {
                provider.soulScroll =
                    (provider.soulScroll + direction * 72).clamp(0, provider.soulLimit.max(0));
                provider.soulFollow = false;
            } else if !provider.popup.is_empty() {
                self.surface.hover.clear();
                provider.browse(provider.index + direction);
            }
            return;
        }
        if self.model.ask.chatOpen && self.model.sheet == "-" && !self.model.player.large {
            let mut point = mousePoint(lp);
            unsafe {
                let _ = ScreenToClient(w, &mut point);
            }
            let p = self.surface.point(point.x, point.y);
            let ask = &self.model.ask;
            if p.X >= ask.chatLeft
                && p.X < ask.chatLeft + 458.
                && p.Y >= ask.chatTop
                && p.Y < ask.chatBottom
            {
                self.scrollAsk(direction * (58 * delta.abs() / WHEEL_DELTA as i32).max(1));
                return;
            }
        }
        if self.model.picker != "-" {
            self.model.option = (self.model.option + direction).clamp(0, self.optionCount() - 1);
        } else if self.model.editingSearch() {
            let m = &mut self.model;
            if m.resultsView.appsOpen {
                let max =
                    (m.resultsView.appMatches.len() as i32 - m.resultsView.visibleApps).max(0);
                m.resultsView.appOffset = (m.resultsView.appOffset + direction).clamp(0, max);
                if let Some(index) = m
                    .resultsView
                    .appMatches
                    .get(m.resultsView.appOffset as usize)
                {
                    m.focus = format!("app/{index}");
                }
            } else {
                self.surface.hover.clear();
                let units = delta.abs() as f32 / WHEEL_DELTA as f32;
                m.scrollBy(
                    direction as f32 * units * 111.,
                    intro::motion() && units >= 0.5,
                );
            }
        } else if matches!(
            self.model.sheet.as_str(),
            "text" | "diag" | "line" | "about"
        ) {
            self.model.scroll =
                (self.model.scroll + direction * 3).clamp(0, self.model.scrollMax.max(0));
        } else if self.model.sheet == "-" && !self.model.pointer.dragging {
            if wp.0 & MK_CONTROL != 0 {
                self.model.act("wheel", direction as i64);
            } else {
                let units = delta.abs().min(300) as i64;
                let target = if self.model.player.gliding {
                    self.model.player.glideTarget
                } else {
                    self.model.player.pos
                };
                self.model.glide(
                    target + direction as i64 * self.model.span() * units / 2600,
                    intro::motion(),
                );
            }
        }
    }

    fn movePointer(
        &mut self,
        w: HWND,
        x: f32,
        y: f32,
        rail: f32,
        step: f64,
        inRail: bool,
        id: String,
    ) {
        let m = &mut self.model;
        if !m.pointer.tracking {
            let mut track = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: w,
                dwHoverTime: 0,
            };
            m.pointer.tracking = unsafe { TrackMouseEvent(&mut track).is_ok() };
        }
        if m.pointer.dragging {
            if (x - m.pointer.dragX).abs() > 3. {
                m.pointer.dragMoved = true;
            }
            if m.pointer.dragMoved {
                m.moveTo(
                    m.pointer
                        .dragOrigin
                        .saturating_add(((m.pointer.dragX - x) as f64 * step) as i64),
                );
                repaint();
            }
            return;
        }
        let at = m
            .player
            .pos
            .saturating_add(((x - W * 0.5) as f64 * step) as i64);
        let hover = inRail && !m.player.playing && at >= m.timeline.first && at <= m.timeline.last;
        if self.surface.hover != id || hover || m.pointer.hoverTime >= 0 {
            m.pointer.hoverTime = if hover { at } else { -1 };
            m.pointer.hoverX = x;
            self.surface.hoverPoint = (x, y);
            m.pointer.hoverLane = if m.player.lane == 2 {
                i32::from(y > rail + 25.)
            } else {
                m.player.lane
            };
            self.surface.hover = id;
            repaint();
        }
    }

    pub(super) fn cancelAskDrag(&mut self, w: HWND, release: bool) {
        if self.model.ask.chatGrab.take().is_none() && self.model.pointer.pressed != ASK_SCROLLBAR {
            return;
        }
        self.model.pointer.pressed.clear();
        if self.surface.hover == ASK_SCROLLBAR {
            self.surface.hover.clear();
        }
        if release && !w.is_invalid() && unsafe { GetCapture() } == w {
            unsafe {
                let _ = ReleaseCapture();
            }
        }
        repaint();
    }

    // Native capture continues outside the window. Never forward the final
    // release to the button or text field that happens to lie under the pointer.
    fn dragAskScrollbar(&mut self, w: HWND, msg: u32, x: f32, y: f32) {
        let Some(bar) = self.askScrollbar() else {
            self.cancelAskDrag(w, true);
            return;
        };
        self.model.ask.moveScrollDrag(bar, y);
        if msg == WM_LBUTTONUP {
            self.cancelAskDrag(w, true);
            self.surface.hover = self.controlAt(x, y);
        }
        repaint();
    }

    fn pressPointer(&mut self, w: HWND, x: f32, y: f32, inRail: bool, id: String) {
        if id == ASK_SCROLLBAR {
            if let Some(bar) = self.askScrollbar() {
                // Scrolling is independent of input focus, selection and IME.
                self.model.ask.startScrollDrag(bar, y);
                self.model.pointer.pressed = id;
                self.model.pointer.hoverTime = -1;
                self.surface.hover = ASK_SCROLLBAR.into();
                if !w.is_invalid() {
                    unsafe {
                        SetCapture(w);
                    }
                    if unsafe { GetCapture() } != w {
                        self.cancelAskDrag(w, false);
                    }
                }
                repaint();
            }
            return;
        }
        let m = &mut self.model;
        // Keep the horizontal offset until fieldCaret maps the click into
        // a scrolled mirror URL. Leaving the editor cancels its transient IME text.
        if (m.editingMirror() && id != "about/mirror")
            || ((m.historyField().is_some() || m.editingAssistant()) && m.focus != id)
        {
            m.selecting = false;
            m.composition.clear();
            m.pendingHigh = 0;
        }
        if id != "about/mirror"
            && !((m.historyField().is_some() || m.editingAssistant()) && m.focus == id)
        {
            m.focus.clear();
        }
        m.pointer.pressed = id;
        if m.editingSearch() {
            m.scrollTo(m.resultsView.scrollY, false);
            if m.pointer.pressed == "resultBar" {
                let y0 = m.barY();
                m.resultsView.grabY = if y >= y0 && y <= y0 + m.barSize() {
                    y - y0
                } else {
                    m.barSize() / 2.
                };
                m.resultsView.slidingBar = true;
                unsafe {
                    SetCapture(w);
                }
                m.scrollTo(
                    (y - m.resultsView.grabY - Model::clipTop) * m.maxScroll() / m.barRange(),
                    false,
                );
                repaint();
                return;
            }
        }
        if m.prefs.watch {
            m.act("esc", 0);
            if m.pointer.pressed == format!("hot{}", m.prefs.hot) {
                m.pointer.pressed.clear();
            }
        }
        if inRail {
            m.pauseFollow();
            m.player.gliding = false;
            m.pointer.dragging = true;
            m.pointer.dragMoved = false;
            m.pointer.dragX = x;
            m.pointer.dragOrigin = m.player.pos;
            m.player.playing = false;
            m.pointer.hoverTime = -1;
            unsafe {
                SetCapture(w);
            }
        }
        repaint();
    }

    fn fieldCaret(&mut self, id: &str, x: f32, y: f32, previous: usize) {
        if self.surface.dc.is_none() {
            return;
        }
        let field = if self.model.editingMirror()
            || self.model.editingAssistant()
            || self.model.historyField().is_some()
        {
            -1
        } else {
            self.model.cfg.provider.field
        };
        if field == 5 {
            self.placeSoulCaret(
                x - SoulLayout::px,
                y - SoulLayout::py + self.model.cfg.provider.soulScroll as f32,
            );
            return;
        }
        // Never query layout metrics for the hidden key.
        if field == 1 || self.model.editBuffer().is_empty() {
            return;
        }
        let Some(r) = self.surface.hits.iter().find(|h| h.id == id).map(|h| h.r) else {
            return;
        };
        let data = self.model.editBuffer();
        let entry = self.privateLayout(data.encode_utf16().collect(), 14., 131072., 41.);
        let (mut advance, mut dy) = (0., 0.);
        let mut caret = DWRITE_HIT_TEST_METRICS::default();
        unsafe {
            let _ = entry.HitTestTextPosition(
                previous.min(utf16_len(data)) as u32,
                false,
                &mut advance,
                &mut dy,
                &mut caret,
            );
        }
        let scale = self.editFieldScale(r);
        let width = (r.right - r.left) / scale
            - if field == 2 && !self.model.watchService() {
                54.
            } else {
                24.
            };
        let point = ((x - r.left) / scale - 12. + (advance - width + 4.).max(0.)).max(0.);
        if let Some(offset) = hitCaret(&entry, data, point, 20.) {
            self.model.caret = offset;
        }
    }

    fn searchCaret(&mut self, id: &str, x: f32) {
        if self.surface.dc.is_none() {
            return;
        }
        let value = if self.model.chatFinding() {
            &self.model.ask.chatFind
        } else {
            &self.model.resultsView.query
        };
        if value.is_empty() {
            return;
        }
        let Some(r) = self.surface.hits.iter().find(|h| h.id == id).map(|h| h.r) else {
            return;
        };
        let after = self.measure(&value[..byte_at(value, self.model.caret)], 14., 400);
        let point = (x - r.left + (after - (r.right - r.left) + 6.).max(0.)).max(0.);
        let mut offset = 0;
        for (index, c) in value.char_indices() {
            let end = index + c.len_utf8();
            if self.measure(&value[..end], 14., 400) > point + 3.5 {
                break;
            }
            offset += c.len_utf16();
        }
        self.model.caret = offset;
        self.model.selecting = false;
    }

    fn releaseControl(&mut self, w: HWND, id: &str, x: f32, y: f32) {
        if id.is_empty() {
            if self.model.picker != "-"
                || self.model.resultsView.appsOpen
                || (self.model.sheet == "about" && self.model.about.choosing)
                || matches!(self.model.sheet.as_str(), "main" | "time" | "screens")
            {
                self.model.act("esc", 0);
            }
            return;
        }
        let previous = if (self.model.editingProvider()
            && id == format!("cfg/field{}", self.model.cfg.provider.field))
            || (self.model.editingMirror() && id == "about/mirror")
            || ((self.model.historyField().is_some() || self.model.editingAssistant())
                && id == self.model.focus)
        {
            self.model.caret
        } else {
            0
        };
        if self.model.sheet == "-" && matches!(id, "previous" | "next") {
            self.keyStep(false, id == "next");
        } else {
            self.model.act(id, 0);
        }
        if self.model.resultsView.appsOpen {
            self.imePosition(w);
        }
        if (self.model.editingProvider() && id.starts_with("cfg/field"))
            || (self.model.editingMirror() && id == "about/mirror")
            || ((self.model.historyField().is_some() || self.model.editingAssistant())
                && id == self.model.focus)
        {
            self.fieldCaret(id, x, y, previous);
            self.imePosition(w);
        }
        if self.model.chatEditing()
            && id == "ask/input"
            && self.surface.dc.is_some()
            && self.model.composition.is_empty()
        {
            let edit = self.askEdit();
            if let Some(r) = self.surface.hits.iter().find(|h| h.id == id).map(|h| h.r) {
                self.positionAskCaret(&edit, x - r.left, y - r.top - 10. + edit.offset);
            }
            self.imePosition(w);
        }
        if (self.model.editingSearch() && id == "query")
            || (self.model.chatFinding() && id == "ask/find")
        {
            self.searchCaret(id, x);
            self.imePosition(w);
        }
    }

    fn pointerInput(&mut self, w: HWND, msg: u32, lp: LPARAM) {
        let point = mousePoint(lp);
        let p = self.surface.point(point.x, point.y);
        let (x, y, rail) = (p.X, p.Y, 820. - self.surface.top);
        if self.regionPointer(w, msg, x, y) {
            return;
        }
        if self.model.ask.chatGrab.is_some() {
            if matches!(msg, WM_MOUSEMOVE | WM_LBUTTONUP) {
                self.dragAskScrollbar(w, msg, x, y);
            }
            return;
        }
        if self.model.resultsView.slidingBar && matches!(msg, WM_MOUSEMOVE | WM_LBUTTONUP) {
            let m = &mut self.model;
            if m.editingSearch() {
                m.scrollTo(
                    (y - m.resultsView.grabY - Model::clipTop) * m.maxScroll() / m.barRange(),
                    false,
                );
            }
            if msg == WM_LBUTTONUP {
                m.resultsView.slidingBar = false;
                unsafe {
                    let _ = ReleaseCapture();
                }
            }
            repaint();
            return;
        }
        let inRail = self.model.sheet == "-"
            && !self.model.player.large
            && self.model.haveFrames()
            && y >= rail;
        let id = self.controlAt(x, y);
        let step = self.model.span() as f64 / (W - 2. * self.surface.left).max(1.) as f64;
        match msg {
            WM_MOUSEMOVE => self.movePointer(w, x, y, rail, step, inRail, id),
            WM_RBUTTONUP | WM_LBUTTONDBLCLK => {
                if self.model.sheet == "-" && matches!(id.as_str(), "video0" | "video1") {
                    self.model.act(
                        if msg == WM_RBUTTONUP {
                            "ocrtext"
                        } else {
                            "dbl"
                        },
                        i64::from(id == "video1"),
                    );
                    repaint();
                }
            }
            WM_LBUTTONDOWN => self.pressPointer(w, x, y, inRail, id),
            WM_LBUTTONUP => {
                if self.model.pointer.dragging {
                    let m = &mut self.model;
                    m.pointer.dragging = false;
                    if !m.pointer.dragMoved {
                        m.glide(
                            m.pointer
                                .dragOrigin
                                .saturating_add(((x - W * 0.5) as f64 * step) as i64),
                            intro::motion(),
                        );
                    } else {
                        m.moveTo(
                            m.pointer
                                .dragOrigin
                                .saturating_add(((m.pointer.dragX - x) as f64 * step) as i64),
                        );
                    }
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                } else if self.model.pointer.pressed == id {
                    self.releaseControl(w, &id, x, y);
                }
                self.model.pointer.pressed.clear();
                repaint();
            }
            _ => (),
        }
    }

    pub fn input(&mut self, w: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> bool {
        match msg {
            WM_TIMER if wp.0 == TOOLTIP_TIMER => {
                unsafe {
                    let _ = KillTimer(Some(w), TOOLTIP_TIMER);
                }
                repaint();
            }
            WM_TIMER if wp.0 == CHAT_SEARCH_TIMER => {
                unsafe {
                    let _ = KillTimer(Some(w), CHAT_SEARCH_TIMER);
                }
                if self.model.ask.chatDebounce && self.model.chatFinding() {
                    self.model.chatBrowse(false);
                    repaint();
                }
            }
            WM_SETCURSOR if lp.0 as u16 as u32 == HTCLIENT => return self.updateCursor(),
            WM_IME_COMPOSITION | WM_IME_STARTCOMPOSITION | WM_IME_ENDCOMPOSITION
                if self.model.editingText() =>
            {
                return self.queryIME(w, msg, lp);
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                if self.model.ask.region.armed {
                    self.cancelRegion(w, true);
                    if wp.0 == VK_ESCAPE.0 as usize {
                        return true;
                    }
                }
                if self.model.ask.chatGrab.is_some() {
                    self.cancelAskDrag(w, true);
                    if wp.0 == VK_ESCAPE.0 as usize {
                        return true;
                    }
                }
                if !self.inputKeys(w, msg, wp, lp) {
                    return false;
                }
                repaint();
            }
            WM_CHAR | WM_SYSCHAR => {
                if self.model.picker == "-"
                    && self.model.editingText()
                    && msg == WM_CHAR
                    && wp.0 >= 32
                    && wp.0 != 127
                {
                    self.character(w, wp.0 as u16);
                }
            }
            WM_CAPTURECHANGED | WM_CANCELMODE | WM_KILLFOCUS => {
                if self.model.ask.region.armed {
                    self.cancelRegion(w, msg != WM_CAPTURECHANGED);
                }
                self.cancelAskDrag(w, msg != WM_CAPTURECHANGED);
                self.model.resultsView.slidingBar = false;
                self.model.pointer.dragging = false;
                self.model.pointer.pressed.clear();
                if msg == WM_KILLFOCUS {
                    self.model.cfg.provider.showKey = false;
                    self.model.pointer.hoverTime = -1;
                    self.model.composition.clear();
                    self.model.pendingHigh = 0;
                    if self.model.prefs.watch
                        || self.model.picker != "-"
                        || self.model.resultsView.appsOpen
                    {
                        self.model.act("esc", 0);
                    }
                    repaint();
                }
                return false;
            }
            WM_MOUSELEAVE => {
                self.model.pointer.tracking = false;
                self.model.pointer.hoverTime = -1;
                self.surface.hover.clear();
                repaint();
            }
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL
                if self.model.ask.chatGrab.is_some() || self.model.ask.region.armed =>
            {
                ()
            }
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                self.wheelInput(w, msg, wp, lp);
                repaint();
            }
            WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONUP | WM_LBUTTONDBLCLK => {
                self.pointerInput(w, msg, lp)
            }
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_limits_count_utf16_units_and_keep_whole_characters() {
        assert_eq!(inputText("a\r\nb\rc\t", 8, true), "a\nb\nc ");
        assert_eq!(inputText("a\r\nb", 8, false), "a  b");
        assert_eq!(inputText("中😀b", 2, false), "中");
        assert_eq!(inputText("中😀b", 3, false), "中😀");
        for (left, right) in [(0, 1), (1, 3), (3, 4)] {
            assert_eq!(beforeCaret("中😀b", right), left);
            assert_eq!(afterCaret("中😀b", left), right);
        }
    }

    #[test]
    fn query_accepts_a_surrogate_pair_once_and_backspace_removes_it_whole() {
        let mut ui = Ui::default();
        ui.model.sheet = "search".into();
        let w = HWND::default();
        let input = |ui: &mut Ui, unit| assert!(ui.input(w, WM_CHAR, WPARAM(unit), LPARAM(0)));
        ui.model.pendingHigh = b'/' as _;
        input(&mut ui, b'/' as _);
        assert!(ui.model.resultsView.query.is_empty());
        ui.replaceQuery("中");
        input(&mut ui, 0xd83d);
        assert_eq!(ui.model.resultsView.query, "中");
        input(&mut ui, 0xde00);
        input(&mut ui, b'b' as _);
        assert_eq!(ui.model.resultsView.query, "中😀b");
        assert_eq!(ui.model.caret, 4);
        ui.editorKey(w, VK_LEFT, Keys::default());
        ui.editorKey(w, VK_BACK, Keys::default());
        assert_eq!(
            (ui.model.resultsView.query.as_str(), ui.model.caret),
            ("中b", 1)
        );
        ui.editorKey(w, VK_DELETE, Keys::default());
        assert_eq!(ui.model.resultsView.query, "中");
        ui.model.selecting = true;
        ui.replaceQuery("补充");
        assert_eq!(
            (ui.model.resultsView.query.as_str(), ui.model.caret),
            ("补充", 2)
        );
        assert!(!ui.model.selecting);
    }

    #[test]
    fn chat_provider_and_search_keep_distinct_input_rules() {
        let mut ui = Ui::default();
        ui.model.ask.chatOpen = true;
        ui.replaceQuery("a\r\nb");
        assert_eq!(ui.model.ask.chatDraft, "a\nb");
        ui.replaceQuery("😀".repeat(200));
        assert_eq!(utf16_len(&ui.model.ask.chatDraft), 399);
        ui.model.sheet = "model".into();
        ui.model.cfg.provider.loaded = true;
        ui.model.cfg.provider.page = ProviderPage::Capabilities;
        ui.model.cfg.provider.field = 3;
        ui.model.selecting = true;
        ui.replaceQuery("10000000");
        assert_eq!(ui.model.editBuffer(), "1000000");
        ui.model.selecting = true;
        ui.replaceQuery("1a");
        assert_eq!(ui.model.editBuffer(), "1000000");
        assert!(ui.model.selecting);
        ui.model.cfg.provider.page = ProviderPage::Connection;
        ui.model.cfg.provider.field = 1;
        let ctrl = Keys {
            ctrl: true,
            ..Default::default()
        };
        assert!(ui.providerKey(VK_C, ctrl));
        assert!(ui.providerKey(VK_X, ctrl));
        ui.model.cfg.provider.showKey = true;
        ui.model.composition = "ni".into();
        ui.model.pendingHigh = 0xd83d;
        ui.model.pointer.dragging = true;
        ui.model.pointer.pressed = "cfg/field1".into();
        assert!(!ui.input(HWND::default(), WM_KILLFOCUS, WPARAM(0), LPARAM(0)));
        assert!(!ui.model.cfg.provider.showKey && !ui.model.pointer.dragging);
        assert!(ui.model.composition.is_empty() && ui.model.pointer.pressed.is_empty());
        assert_eq!(ui.model.pendingHigh, 0);
        assert!(ui.model.resultsView.query.is_empty());
    }

    #[test]
    fn model_pages_keep_input_focus_and_pending_replies_on_their_own_page() {
        let mut ui = Ui::default();
        ui.model.sheet = "model".into();
        ui.model.cfg.provider.loaded = true;
        ui.model.providerFocus(1);
        ui.replaceQuery("synthetic");
        ui.model.act("cfg/eye", 0);
        assert!(ui.model.cfg.provider.showKey);
        let ctrl = Keys {
            ctrl: true,
            ..Default::default()
        };
        assert!(ui.providerKey(VK_TAB, ctrl));
        assert_eq!(ui.model.cfg.provider.page, ProviderPage::Capabilities);
        assert!(!ui.model.cfg.provider.showKey && !ui.model.editingProvider());
        assert_eq!(ui.model.cfg.provider.input[1], "synthetic");
        ui.model.providerFocus(1);
        assert!(!ui.model.editingProvider());
        ui.model.providerFocus(3);
        for expected in [4, 3] {
            assert!(ui.providerKey(VK_RETURN, Keys::default()));
            assert_eq!(ui.model.cfg.provider.field, expected);
        }
        ui.model.cfg.provider.input[3] = "200".into();
        ui.providerKey(VK_TAB, ctrl);
        assert_eq!(ui.model.cfg.provider.page, ProviderPage::Privacy);
        ui.providerKey(VK_RETURN, ctrl);
        assert_eq!(ui.model.cfg.provider.page, ProviderPage::Capabilities);
        assert_eq!(ui.model.focus, "cfg/field3");
        assert!(ui.model.cfg.provider.error);
        ui.model.cfg.provider.input[3] = "32768".into();
        ui.model.cfg.provider.enabled = true;
        ui.providerKey(VK_RETURN, ctrl);
        assert_eq!(ui.model.cfg.provider.page, ProviderPage::Connection);
        assert_eq!(ui.model.focus, "cfg/field0");
        ui.model.providerFocus(2);
        ui.providerKey(VK_RETURN, Keys::default());
        assert_eq!(ui.model.cfg.provider.field, 0);
        ui.model.cfg.provider.pending = "list".into();
        let id = ui.model.cfg.providerId;
        ui.providerKey(
            VK_TAB,
            Keys {
                shift: true,
                ..ctrl
            },
        );
        ui.model
            .providerMessage(&json!({"type":"modelResult","id":id,"ok":true,"models":["late"]}));
        assert_eq!(ui.model.cfg.provider.page, ProviderPage::Privacy);
        assert!(ui.model.cfg.provider.models.is_empty() && ui.model.cfg.provider.popup.is_empty());
        ui.providerKey(VK_LEFT, Keys::default());
        assert_eq!(ui.model.cfg.provider.page, ProviderPage::Capabilities);
    }

    #[test]
    fn model_subpage_tab_reaches_done_and_close_returns_to_privacy() {
        let mut ui = Ui::default();
        ui.model.sheet = "model".into();
        ui.model.cfg.provider.loaded = true;
        ui.model.cfg.provider.page = ProviderPage::Privacy;
        ui.model.act("cfg/soul", 0);
        ui.replaceQuery("简短回答");
        for id in [
            "esc",
            "cfg/field5",
            "cfg/soulReset",
            "cfg/soulBack",
            "cfg/soulDone",
        ] {
            ui.hit(rect(0., 0., 10., 10.), id, false);
        }
        for id in ["cfg/soulReset", "cfg/soulBack", "cfg/soulDone"] {
            assert!(ui.providerKey(VK_TAB, Keys::default()));
            assert_eq!(ui.model.focus, id);
        }
        assert!(ui.providerKey(VK_RETURN, Keys::default()));
        assert!(ui.model.cfg.provider.soulEdited && !ui.model.cfg.provider.soulPage);
        ui.model.act("cfg/soul", 0);
        ui.replaceQuery("草稿");
        ui.model.act("esc", 0);
        assert_eq!(ui.model.cfg.provider.input[5], "简短回答");
        assert_eq!(ui.model.focus, "cfg/soul");
        ui.model.cfg.provider.memoryPage = true;
        ui.model.act("esc", 0);
        assert_eq!(ui.model.focus, "cfg/memory");
        assert_eq!(ui.model.sheet, "model");
        assert_eq!(ui.model.cfg.provider.page, ProviderPage::Privacy);
    }

    #[test]
    fn model_save_waits_for_connection_and_sends_only_once() {
        let ctrl = Keys {
            ctrl: true,
            ..Default::default()
        };
        for action in ["list", "test"] {
            let mut ui = Ui::default();
            ui.model.sheet = "model".into();
            ui.model.providerMessage(&json!({
                "type":"modelConfig", "enabled":true,
                "base":"https://example.invalid/v1", "model":"example"
            }));
            COMMANDS.with_borrow_mut(VecDeque::clear);
            ui.model.providerAction(action);
            let id = ui.model.cfg.providerId;
            assert_eq!(ui.model.cfg.provider.pending, action);
            assert_eq!(COMMANDS.with_borrow(VecDeque::len), 1);
            assert!(ui.providerKey(VK_RETURN, ctrl));
            assert!(ui.model.cfg.provider.status.contains("再保存"));
            ui.model.act("cfg/save", 0);
            assert_eq!(ui.model.cfg.providerId, id);
            assert!(!ui.model.cfg.provider.saving);
            ui.model
                .providerMessage(&json!({"type":"modelResult","id":id,"ok":true}));
            assert!(ui.model.cfg.provider.pending.is_empty());
            assert_eq!(COMMANDS.with_borrow(VecDeque::len), 1);
            assert!(ui.providerKey(VK_RETURN, ctrl));
            ui.model.act("cfg/save", 0);
            assert!(ui.providerKey(VK_RETURN, ctrl));
            assert!(ui.model.cfg.provider.saving);
            assert_eq!(ui.model.cfg.providerId, id + 1);
            let mut commands = COMMANDS.with_borrow_mut(std::mem::take);
            assert_eq!(commands.len(), 2);
            let Some(Effect::Send(raw)) = commands.pop_back() else {
                panic!("missing save")
            };
            assert_eq!(
                serde_json::from_str::<Value>(&raw).unwrap()["cmd"],
                "modelSave"
            );
        }
    }

    #[test]
    fn last_hit_wins_and_dialog_focus_stays_above_the_backdrop() {
        let mut ui = Ui::default();
        ui.model.ask.chatOpen = true;
        ui.model.ask.chatPop = "scope".into();
        for id in [
            "video0",
            "ask/input",
            "ask/dismiss",
            "ask/scope",
            "ask/inert",
            "ask/attach",
        ] {
            ui.surface.hits.push(Hit {
                r: rect(1., 2., 10., 20.),
                id: id.into(),
            });
        }
        assert_eq!(ui.controlAt(1., 2.), "ask/attach");
        assert!(ui.controlAt(11., 2.).is_empty());
        assert!(ui.controlAt(1., 22.).is_empty());
        ui.keyFocus(false);
        assert_eq!(ui.model.focus, "ask/scope");
        ui.keyFocus(true);
        assert_eq!(ui.model.focus, "ask/attach");
        ui.keyFocus(false);
        assert_eq!(ui.model.focus, "ask/scope");
    }

    #[test]
    fn keyboard_can_pass_a_repeated_citation_and_continue_from_its_card() {
        let mut ui = Ui::default();
        ui.model.ask.chatOpen = true;
        for id in ["ask/input", "ask/ref0", "ask/ref0", "ask/continue/0"] {
            ui.surface.hits.push(Hit {
                r: rect(1., 2., 10., 20.),
                id: id.into(),
            });
        }
        ui.keyFocus(false);
        assert_eq!(ui.model.focus, "ask/ref0");
        ui.keyFocus(false);
        assert_eq!(ui.model.focus, "ask/continue/0");
        ui.keyFocus(true);
        assert_eq!(ui.model.focus, "ask/ref0");
    }

    fn scroll_fixture() -> Ui {
        let mut ui = Ui::default();
        ui.model.ask.chatOpen = true;
        ui.model.ask.chatScroll = 600;
        ui.model.ask.chatLimit = 1200;
        ui.model.ask.chatDraft = "正在编辑".into();
        ui.model.caret = 3;
        ui.model.focus = "ask/input".into();
        ui.model.selecting = true;
        ui.model.composition = "ni".into();
        ui.hit(rect(40., 640., 398., 40.), "ask/input", false);
        ui.hit(rect(439., 200., 19., 400.), ASK_SCROLLBAR, false);
        ui
    }

    fn send_pointer(ui: &mut Ui, msg: u32, x: i16, y: i16) {
        let lp = LPARAM((x as u16 as isize) | ((y as u16 as isize) << 16));
        assert!(ui.input(HWND::default(), msg, WPARAM(0), lp));
    }

    #[test]
    fn dual_scrub_reverses_and_releases_on_the_matching_pair() {
        let mut ui = Ui::default();
        ui.model.readTimeline(&json!({
            "runs":[[1,1200001,0,"A"],[1,1200001,1,"B"]],
            "times":[[1,6001,12001],[1,6001,12001]]
        }));
        ui.model.player.lane = 2;
        ui.model.player.zoom = 0;
        ui.model.moveTo(1);
        send_pointer(&mut ui, WM_LBUTTONDOWN, 720, 850);
        assert!(ui.model.pointer.dragging);
        for (x, at) in [(705, 6001), (690, 12001), (705, 6001)] {
            send_pointer(&mut ui, WM_MOUSEMOVE, x, 850);
            for m in 0..2 {
                assert_eq!(ui.model.frameAt(m, ui.model.player.pos), at);
            }
        }
        send_pointer(&mut ui, WM_LBUTTONUP, 705, 850);
        assert!(!ui.model.pointer.dragging && !ui.model.player.playing);
        assert_eq!(ui.model.player.lane, 2);
        assert_eq!(ui.model.frameAt(1, ui.model.player.pos), 6001);
    }

    #[test]
    fn ask_drag_owns_pointer_outside_and_retains_the_composer_selection() {
        let mut ui = scroll_fixture();
        let pos = ui.model.player.pos;
        // Press the wider gutter, not the three-pixel thumb itself.
        send_pointer(&mut ui, WM_MOUSEMOVE, 440, 375);
        assert_eq!(ui.surface.hover, ASK_SCROLLBAR);
        send_pointer(&mut ui, WM_LBUTTONDOWN, 440, 375);
        assert_eq!(ui.model.ask.chatScroll, 600);
        send_pointer(&mut ui, WM_MOUSELEAVE, 0, 0);
        assert!(ui.model.ask.chatGrab.is_some());
        send_pointer(&mut ui, WM_MOUSEMOVE, -80, 250);
        assert_eq!(ui.model.ask.chatScroll, 100);
        send_pointer(&mut ui, WM_MOUSEMOVE, -10, -55);
        assert_eq!(ui.model.ask.chatScroll, 0);
        send_pointer(&mut ui, WM_LBUTTONUP, 80, 650);
        assert!(ui.model.ask.chatGrab.is_none() && ui.model.pointer.pressed.is_empty());
        assert!(ui.model.ask.chatTail && ui.model.ask.chatScroll == 1200);
        assert_eq!(ui.model.caret, 3);
        assert!(ui.model.selecting && ui.model.focus == "ask/input");
        assert_eq!(ui.model.composition, "ni");
        assert_eq!(ui.model.ask.chatDraft, "正在编辑");
        assert_eq!(ui.model.player.pos, pos);
        // Click the track above the thumb, then release outside the window.
        send_pointer(&mut ui, WM_LBUTTONDOWN, 450, 350);
        assert_eq!(ui.model.ask.chatScroll, 400);
        send_pointer(&mut ui, WM_LBUTTONUP, -36, -28);
        assert!(!ui.model.ask.chatTail && ui.model.ask.chatScroll == 0);
        assert!(ui.model.ask.chatGrab.is_none());
    }

    #[test]
    fn ask_capture_loss_and_overlays_do_not_redirect_drag_events() {
        for msg in [WM_CAPTURECHANGED, WM_CANCELMODE, WM_KILLFOCUS] {
            let mut ui = scroll_fixture();
            send_pointer(&mut ui, WM_LBUTTONDOWN, 452, 375);
            assert!(ui.model.ask.chatGrab.is_some());
            assert!(!ui.input(HWND::default(), msg, WPARAM(0), LPARAM(0)));
            assert!(ui.model.ask.chatGrab.is_none() && ui.model.pointer.pressed.is_empty());
            send_pointer(&mut ui, WM_LBUTTONUP, 452, 590);
            assert_eq!(ui.model.ask.chatScroll, 600);
        }
        let mut ui = scroll_fixture();
        send_pointer(&mut ui, WM_LBUTTONDOWN, 450, 375);
        assert!(ui.input(
            HWND::default(),
            WM_KEYDOWN,
            WPARAM(VK_ESCAPE.0 as usize),
            LPARAM(0)
        ));
        assert!(ui.model.ask.chatGrab.is_none() && ui.model.ask.chatOpen);
        for popup in ["history", "scope", "attach", "context", "tasks"] {
            ui.model.ask.chatPop = popup.into();
            assert!(ui.askScrollbar().is_none());
        }
        ui.model.ask.chatPop.clear();
        ui.model.sheet = "settings".into();
        assert!(ui.askScrollbar().is_none());
        ui.model.sheet = "-".into();
        send_pointer(&mut ui, WM_LBUTTONDOWN, 450, 375);
        ui.model.ask.chatCid += 1;
        send_pointer(&mut ui, WM_MOUSEMOVE, 450, 510);
        assert!(ui.model.ask.chatGrab.is_none());
        assert_eq!(ui.model.ask.chatScroll, 600);
    }

    #[test]
    fn rail_drag_threshold_and_wheel_direction_follow_win32_coordinates() {
        let mut ui = Ui::default();
        let w = HWND::default();
        ui.model.timeline.first = 1000;
        ui.model.timeline.last = 5000;
        ui.model.pointer.tracking = true;
        ui.model.pointer.dragging = true;
        ui.model.pointer.dragOrigin = 3000;
        ui.model.pointer.dragX = 700.;
        ui.model.player.pos = 3000;
        ui.movePointer(w, 703., 850., 820., 20., true, String::new());
        assert!(!ui.model.pointer.dragMoved);
        ui.movePointer(w, 704., 850., 820., 20., true, String::new());
        assert_eq!(ui.model.player.pos, 2920);
        assert!(ui.model.pointer.dragMoved);
        ui.model.picker = "range".into();
        ui.model.option = 2;
        let up = WPARAM(120 << 16);
        ui.wheelInput(w, WM_MOUSEWHEEL, up, LPARAM(0));
        assert_eq!(ui.model.option, 1);
        ui.wheelInput(w, WM_MOUSEHWHEEL, up, LPARAM(0));
        assert_eq!(ui.model.option, 2);
        let p = mousePoint(LPARAM(0xfffe_ffff));
        assert_eq!((p.x, p.y), (-1, -2));
    }
}
