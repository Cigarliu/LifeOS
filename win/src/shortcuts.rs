//! Global hotkeys retain the Windows VK and modifier mask in storage.
use windows::{
    core::{w, PCWSTR},
    Win32::{Foundation::*, System::Registry::*, UI::Input::KeyboardAndMouse::*},
};

pub const DEFAULTS: [u32; 2] = [0x320, 0x350];
pub const OK: i32 = 0;
pub const INVALID: i32 = 1;
pub const DUPLICATE: i32 = 2;
pub const OCCUPIED: i32 = 3;
pub const STORE_FAILED: i32 = 4;

fn named_key(key: u8) -> Option<&'static str> {
    Some(match key {
        0x03 => "Break",
        0x08 => "Backspace",
        0x09 => "Tab",
        0x0C => "Clear",
        0x0D => "Enter",
        0x13 => "Pause",
        0x14 => "CapsLock",
        0x20 => "Space",
        0x21 => "PgUp",
        0x22 => "PgDn",
        0x23 => "End",
        0x24 => "Home",
        0x25 => "←",
        0x26 => "↑",
        0x27 => "→",
        0x28 => "↓",
        0x2C => "PrtSc",
        0x2D => "Insert",
        0x2E => "Delete",
        0x5D => "Menu",
        0x6A => "Num *",
        0x6B => "Num +",
        0x6C => "Num ,",
        0x6D => "Num -",
        0x6E => "Num .",
        0x6F => "Num /",
        0x90 => "NumLock",
        0x91 => "ScrollLock",
        0xA6 => "浏览后退",
        0xA7 => "浏览前进",
        0xA8 => "刷新",
        0xA9 => "停止",
        0xAA => "搜索",
        0xAB => "收藏夹",
        0xAC => "主页",
        0xAD => "静音",
        0xAE => "音量 -",
        0xAF => "音量 +",
        0xB0 => "下一首",
        0xB1 => "上一首",
        0xB2 => "停止播放",
        0xB3 => "播放/暂停",
        0xB4 => "邮件",
        0xB5 => "媒体",
        0xB6 => "应用 1",
        0xB7 => "应用 2",
        0xBA => ";",
        0xBB => "=",
        0xBC => ",",
        0xBD => "-",
        0xBE => ".",
        0xBF => "/",
        0xC0 => "`",
        0xDB => "[",
        0xDC => "\\",
        0xDD => "]",
        0xDE => "'",
        0xDF => "OEM 8",
        0xE2 => "OEM 102",
        _ => return None,
    })
}

pub fn valid(value: u32) -> bool {
    let mods = value >> 8;
    let key = value as u8;
    if mods > 7 || mods & (MOD_CONTROL | MOD_ALT).0 == 0 {
        return false;
    }
    if (mods == MOD_ALT.0 && matches!(key, 0x73 | 0x20))
        || (mods == MOD_CONTROL.0 && matches!(key, b'K' | b'F' | b'J'))
        || key == VK_F12.0 as u8
        || (key == VK_DELETE.0 as u8 && mods & 3 == 3)
    {
        return false;
    }
    key.is_ascii_digit()
        || key.is_ascii_uppercase()
        || matches!(key,0x60..=0x69|0x70..=0x87)
        || named_key(key).is_some()
}

pub fn label(value: u32) -> String {
    let mut text = String::new();
    for (mask, name) in [
        (MOD_CONTROL, "Ctrl + "),
        (MOD_ALT, "Alt + "),
        (MOD_SHIFT, "Shift + "),
    ] {
        if (value >> 8) & mask.0 != 0 {
            text.push_str(name);
        }
    }
    let key = value as u8;
    if let Some(name) = named_key(key) {
        text.push_str(name);
    } else {
        match key {
            0x60..=0x69 => text.push_str(&format!("Num {}", key - 0x60)),
            0x70..=0x87 => text.push_str(&format!("F{}", key - 0x70 + 1)),
            _ => text.push(key as char),
        }
    }
    text
}

// Use the timestamp of the original press, including DWORD tick rollover.
// Delayed repeats must not reopen a closed window or toggle the first frame.
#[repr(C)]
#[derive(Default)]
pub struct Gate {
    after: [u64; 2],
    opening: bool,
    pub ignored: u32,
}
impl Gate {
    pub fn hold(&mut self, action: u32, now: u64) {
        if let Some(deadline) = self.after.get_mut(action as usize) {
            *deadline = now.saturating_add(350);
        }
    }
    pub fn start(&mut self) {
        self.opening = true;
    }
    pub fn settle(&mut self, now: u64) {
        self.opening = false;
        self.hold(0, now);
    }
    pub fn accept(&mut self, action: u32, now: u64, stamp: u32) -> bool {
        let age = (now as u32).wrapping_sub(stamp) as u64;
        if action > 1
            || (action == 0 && self.opening)
            || age > 1000
            || age > now
            || now - age < self.after[action as usize]
        {
            self.ignored = self.ignored.wrapping_add(1);
            return false;
        }
        self.hold(action, now);
        true
    }
}

#[repr(C)]
pub struct Bindings {
    pub owner: HWND,
    pub root: HKEY,
    pub key: [u32; 2],
    pub id: [i32; 2],
}

impl Default for Bindings {
    fn default() -> Self {
        Self {
            owner: HWND::default(),
            root: HKEY::default(),
            key: DEFAULTS,
            id: [0; 2],
        }
    }
}

impl Bindings {
    fn name(i: usize) -> PCWSTR {
        if i == 0 {
            w!("RewindKey")
        } else {
            w!("PauseKey")
        }
    }
    unsafe fn reserve(&self, value: u32) -> i32 {
        let mut id = 1;
        while self.id.contains(&id) {
            id += 1;
        }
        let mods = HOT_KEY_MODIFIERS(value >> 8) | MOD_NOREPEAT;
        if RegisterHotKey(Some(self.owner), id, mods, value & 255).is_ok() {
            id
        } else {
            0
        }
    }
    pub unsafe fn init(&mut self, owner: HWND, root: HKEY) {
        self.owner = owner;
        self.root = root;
        self.key = DEFAULTS;
        for (i, key) in self.key.iter_mut().enumerate() {
            let mut value = 0u32;
            let mut bytes = 4;
            if !root.is_invalid()
                && RegGetValueW(
                    root,
                    None,
                    Self::name(i),
                    RRF_RT_REG_DWORD,
                    None,
                    Some(std::ptr::addr_of_mut!(value).cast()),
                    Some(&mut bytes),
                )
                .is_ok()
                && valid(value)
            {
                *key = value;
            }
        }
        if self.key[0] == self.key[1] {
            self.key = DEFAULTS;
        }
        for i in 0..2 {
            self.id[i] = self.reserve(self.key[i]);
        }
    }
    pub unsafe fn stop(&mut self) {
        for id in &mut self.id {
            if *id != 0 {
                let _ = UnregisterHotKey(Some(self.owner), *id);
                *id = 0;
            }
        }
    }
    pub unsafe fn change(&mut self, index: i32, value: u32, temporary: bool) -> i32 {
        if !(0..=1).contains(&index) || !valid(value) {
            return INVALID;
        }
        let i = index as usize;
        if value == self.key[1 - i] {
            return DUPLICATE;
        }
        if self.id[i] != 0 && value == self.key[i] {
            return OK;
        }
        // Keep the previous registration until the replacement is both
        // reserved and persisted. Roll back only the new one on failure.
        let next = self.reserve(value);
        if next == 0 {
            return OCCUPIED;
        }
        if !temporary
            && (self.root.is_invalid()
                || RegSetValueExW(
                    self.root,
                    Self::name(i),
                    None,
                    REG_DWORD,
                    Some(&value.to_le_bytes()),
                )
                .is_err())
        {
            let _ = UnregisterHotKey(Some(self.owner), next);
            return STORE_FAILED;
        }
        if self.id[i] != 0 {
            let _ = UnregisterHotKey(Some(self.owner), self.id[i]);
        }
        self.id[i] = next;
        self.key[i] = value;
        OK
    }
    pub fn lookup(&self, id: WPARAM, data: LPARAM) -> i32 {
        let value = ((data.0 as u32 & 7) << 8) | ((data.0 as u32) >> 16);
        (0..2)
            .find(|&i| self.id[i] != 0 && self.id[i] as usize == id.0 && self.key[i] == value)
            .map_or(-1, |i| i as i32)
    }
    pub fn text(&self, i: usize) -> String {
        if i < 2 && self.id[i] != 0 {
            label(self.key[i])
        } else {
            "未注册".into()
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn gate_hold(g: &mut Gate, action: u32, now: u64) {
    g.hold(action, now)
}
#[no_mangle]
pub unsafe extern "C" fn gate_start(g: &mut Gate) {
    g.start()
}
#[no_mangle]
pub unsafe extern "C" fn gate_settle(g: &mut Gate, now: u64) {
    g.settle(now)
}
#[no_mangle]
pub unsafe extern "C" fn gate_accept(g: &mut Gate, action: u32, now: u64, stamp: u32) -> bool {
    g.accept(action, now, stamp)
}
#[no_mangle]
pub unsafe extern "C" fn bindings_init(b: &mut Bindings, owner: HWND, root: HKEY) {
    b.init(owner, root)
}
#[no_mangle]
pub unsafe extern "C" fn bindings_stop(b: &mut Bindings) {
    b.stop()
}
#[no_mangle]
pub unsafe extern "C" fn bindings_change(
    b: &mut Bindings,
    index: i32,
    value: u32,
    temporary: bool,
) -> i32 {
    b.change(index, value, temporary)
}
#[no_mangle]
pub unsafe extern "C" fn bindings_lookup(b: &Bindings, id: WPARAM, data: LPARAM) -> i32 {
    b.lookup(id, data)
}
#[no_mangle]
pub unsafe extern "C" fn bindings_text(b: &Bindings, index: u32, dst: *mut u16, cap: usize) {
    if cap == 0 || dst.is_null() {
        return;
    }
    let mut n = 0;
    for ch in b.text(index as usize).encode_utf16().take(cap - 1) {
        *dst.add(n) = ch;
        n += 1;
    }
    *dst.add(n) = 0;
}

#[cfg(any(test, feature = "qa"))]
mod qa {
    use super::*;
    use windows::Win32::{
        System::Threading::{GetCurrentProcessId, GetCurrentThreadId},
        UI::WindowsAndMessaging::*,
    };

    fn logic() -> i32 {
        let mut g = Gate::default();
        if !g.accept(0, 10000, 10000) {
            return 1;
        }
        g.start();
        for i in 1..=500 {
            if g.accept(0, 10000 + i * 10, (10000 + i * 10) as u32) {
                return 2;
            }
        }
        if !g.accept(1, 11000, 11000) || g.accept(1, 11070, 11070) {
            return 3;
        }
        g.settle(15000);
        if g.accept(0, 15500, 14999) || g.accept(0, 15500, 15250) || g.accept(0, 15500, 13400) {
            return 4;
        }
        if !g.accept(0, 15500, 15500) {
            return 5;
        }
        g.settle(15510);
        if g.accept(0, 15600, 15600) || !g.accept(0, 15900, 15900) {
            return 6;
        }
        if !g.accept(0, 0x100000100, 0xFF) {
            return 7;
        }
        if [b'A' as u32, 0x37B, 0x120, 0x842].into_iter().any(valid) {
            return 8;
        }
        if valid(0x24A) || !valid(0x34A) || label(0x34A) != "Ctrl + Alt + J" {
            return 25;
        }
        if !valid(0x77A) || label(0x77A) != "Ctrl + Alt + Shift + F11" {
            return 9;
        }
        for key in 0x70..=0x87 {
            if valid(0x300 | key) != (key != 0x7B) {
                return 20;
            }
        }
        if !(0x60..=0x6F).all(|key| valid(0x300 | key)) {
            return 21;
        }
        if ![0x325, 0x309, 0x30D, 0x308].into_iter().all(valid) || label(0x325) != "Ctrl + Alt + ←"
        {
            return 22;
        }
        if [0x31B, 0x311, 0x32E, 0x35B, 0x3FF].into_iter().any(valid) {
            return 23;
        }
        if !valid(0x3BA) || label(0x3BA) != "Ctrl + Alt + ;" || label(0x36B) != "Ctrl + Alt + Num +"
        {
            return 24;
        }
        0
    }
    unsafe fn round_trip(b: &mut Bindings, w: HWND, reg: HKEY) -> i32 {
        if b.change(0, 0x778, false) != OK || b.change(1, 0x779, false) != OK {
            return 12;
        }
        let old = b.id[0];
        if b.change(1, 0x778, false) != DUPLICATE || b.change(0, 0x37B, false) != INVALID {
            return 13;
        }
        if RegisterHotKey(
            Some(w),
            70,
            HOT_KEY_MODIFIERS(7) | MOD_NOREPEAT,
            VK_F11.0 as u32,
        )
        .is_err()
        {
            return 14;
        }
        let occupied = b.change(0, 0x77A, false);
        let _ = UnregisterHotKey(Some(w), 70);
        if occupied != OCCUPIED || b.id[0] != old || b.key[0] != 0x778 {
            return 15;
        }
        b.root = HKEY::default();
        if b.change(0, 0x77A, false) != STORE_FAILED || b.id[0] != old {
            return 16;
        }
        b.root = reg;
        if b.change(0, 0x77A, false) != OK
            || b.lookup(WPARAM(old as usize), LPARAM((0x78 << 16) | 7)) != -1
        {
            return 17;
        }
        if b.lookup(WPARAM(b.id[0] as usize), LPARAM((0x7A << 16) | 7)) != 0 {
            return 18;
        }
        b.stop();
        b.init(w, reg);
        if b.id.contains(&0) || b.key != [0x77A, 0x779] {
            return 19;
        }
        0
    }
    #[no_mangle]
    pub unsafe extern "C" fn test_shortcuts() -> i32 {
        let status = logic();
        if status != 0 {
            return status;
        }
        let Ok(w) = CreateWindowExW(
            Default::default(),
            w!("STATIC"),
            w!(""),
            Default::default(),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            None,
            None,
        ) else {
            return 10;
        };
        // Keep this isolated from the startup test running concurrently.
        let path: Vec<u16> = format!("Software\\LifeOS-QA-Keys-{}\0", GetCurrentProcessId())
            .encode_utf16()
            .collect();
        let key = PCWSTR(path.as_ptr());
        let mut reg = HKEY::default();
        let mut disposition = REG_CREATE_KEY_DISPOSITION::default();
        let status = if RegCreateKeyExW(
            HKEY_CURRENT_USER,
            key,
            None,
            None,
            REG_OPTION_VOLATILE,
            KEY_QUERY_VALUE | KEY_SET_VALUE,
            None,
            &mut reg,
            Some(&mut disposition),
        )
        .is_err()
        {
            11
        } else if disposition != REG_CREATED_NEW_KEY {
            let _ = RegCloseKey(reg);
            11
        } else {
            let mut b = Bindings::default();
            b.init(w, reg);
            let result = round_trip(&mut b, w, reg);
            b.stop();
            let _ = RegCloseKey(reg);
            let _ = RegDeleteKeyW(HKEY_CURRENT_USER, key);
            result
        };
        let _ = DestroyWindow(w);
        status
    }
    // Only the isolated UI test window's queue, never system input.
    #[no_mangle]
    pub unsafe extern "C" fn post_hotkey_burst() -> i32 {
        let Ok(w) = FindWindowW(w!("LifeOS.Rewind.4"), None) else {
            return 0;
        };
        let mut pid = 0;
        if GetWindowThreadProcessId(w, Some(&mut pid)) != GetCurrentThreadId()
            || pid != GetCurrentProcessId()
        {
            return 0;
        }
        for _ in 0..64 {
            if PostMessageW(Some(w), WM_HOTKEY, WPARAM(1), LPARAM((0x20 << 16) | 3)).is_err() {
                return 0;
            }
        }
        1
    }
    #[test]
    fn key_labels_and_message_debouncing() {
        assert_eq!(logic(), 0);
    }
    #[test]
    fn registration_is_transactional() {
        assert_eq!(unsafe { test_shortcuts() }, 0);
    }
}

#[no_mangle]
pub static shortcut_defaults: [u32; 2] = DEFAULTS;
#[no_mangle]
pub unsafe extern "C" fn shortcut_valid(value: u32) -> bool {
    valid(value)
}
#[no_mangle]
pub unsafe extern "C" fn shortcut_label(value: u32, dst: *mut u16, cap: usize) {
    if dst.is_null() || cap == 0 {
        return;
    }
    let mut n = 0;
    for ch in label(value).encode_utf16().take(cap - 1) {
        *dst.add(n) = ch;
        n += 1;
    }
    *dst.add(n) = 0;
}
