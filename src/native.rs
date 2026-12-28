//! Dedicated Win32 message pump. GPUI keeps ownership of the main window.
//! Its last tooltip sender going away is the worker's shutdown signal.
use crate::host;
use ::windows::{
    core::w,
    Win32::{
        Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM},
        System::{
            LibraryLoader::GetModuleHandleW,
            RemoteDesktop::{
                WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
                NOTIFY_FOR_THIS_SESSION,
            },
            Threading::GetCurrentProcessId,
        },
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
};
use std::{
    cell::{OnceCell, RefCell},
    sync::mpsc::{self, Receiver, Sender, TryRecvError},
    thread,
};

const TOGGLE: i32 = 1;
const PAUSE: i32 = 2;
const TRAY: u32 = WM_APP + 1;
const TIMER: usize = 1;
const SHOW_CMD: usize = 101;
const PAUSE_CMD: usize = 102;
const QUIT_CMD: usize = 103;

#[derive(Debug)]
pub enum Action {
    Pause,
    Quit,
    Status(String),
    Hidden,
    Shown,
}

struct Bridge {
    main: HWND,
    events: Sender<Action>,
    updates: Receiver<String>,
    current: RefCell<String>,
    taskbar_created: u32,
}

// Store no global raw pointer. OnceCell permits nested callbacks during a
// native popup menu without borrowing a mutable Rust reference across FFI.
thread_local! {
    static BRIDGE: OnceCell<Bridge> = const { OnceCell::new() };
}

impl Bridge {
    fn notify(&self, action: Action) {
        let _ = self.events.send(action);
    }

    fn status(&self, message: &str) {
        self.notify(Action::Status(message.to_owned()));
    }

    fn ours(&self) -> bool {
        let mut pid = 0;
        unsafe {
            GetWindowThreadProcessId(self.main, Some(&mut pid)) != 0 && pid == GetCurrentProcessId()
        }
    }

    fn display(&self, always_show: bool) {
        if !self.ours() {
            return;
        }
        unsafe {
            let visible = IsWindowVisible(self.main).as_bool() && !IsIconic(self.main).as_bool();
            if visible && !always_show {
                let _ = ShowWindow(self.main, SW_HIDE);
                self.notify(Action::Hidden);
            } else {
                if !visible {
                    let _ = ShowWindow(self.main, SW_RESTORE);
                }
                let _ = SetForegroundWindow(self.main);
                self.notify(Action::Shown);
            }
        }
    }

    fn tick(&self, window: HWND) {
        let mut latest = None;
        // Coalesce frequent UI updates. Keep one tick bounded even if the
        // window producer continuously sends messages.
        for _ in 0..128 {
            match self.updates.try_recv() {
                Ok(s) => latest = Some(s),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    unsafe {
                        let _ = EndMenu();
                        PostQuitMessage(0);
                    }
                    return;
                }
            }
        }
        if let Some(text) = latest {
            if *self.current.borrow() != text {
                self.current.replace(text.clone());
                host::tray(window.0 as isize, &text, false);
            }
        }
    }

    fn popup(&self, window: HWND) {
        unsafe {
            let mut pt = POINT::default();
            if GetCursorPos(&mut pt).is_err() {
                return;
            }
            let Ok(menu) = CreatePopupMenu() else { return };
            let ready = AppendMenuW(menu, MF_STRING, SHOW_CMD, w!("显示 LifeOS\tCtrl+Alt+Space"))
                .is_ok()
                && AppendMenuW(menu, MF_STRING, PAUSE_CMD, w!("暂停记录\tCtrl+Alt+P")).is_ok()
                && AppendMenuW(menu, MF_SEPARATOR, 0, None).is_ok()
                && AppendMenuW(menu, MF_STRING, QUIT_CMD, w!("退出 LifeOS")).is_ok();
            if !ready {
                let _ = DestroyMenu(menu);
                self.status("托盘菜单创建失败");
                return;
            }
            let _ = SetForegroundWindow(window);
            // With TPM_RETURNCMD the BOOL contains the chosen menu item id.
            let cmd = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN | TPM_RIGHTALIGN,
                pt.x,
                pt.y,
                None,
                window,
                None,
            )
            .0 as usize;
            let _ = DestroyMenu(menu);
            let _ = PostMessageW(Some(window), WM_NULL, WPARAM(0), LPARAM(0));
            match cmd {
                SHOW_CMD => self.display(true),
                PAUSE_CMD => self.notify(Action::Pause),
                QUIT_CMD => self.notify(Action::Quit),
                _ => {}
            }
        }
    }
}

fn should_pause(msg: u32, reason: u32) -> bool {
    match msg {
        WM_WTSSESSION_CHANGE => matches!(
            reason,
            WTS_SESSION_LOCK | WTS_SESSION_LOGOFF | WTS_CONSOLE_DISCONNECT | WTS_REMOTE_DISCONNECT
        ),
        WM_POWERBROADCAST => reason == PBT_APMSUSPEND,
        WM_QUERYENDSESSION => true,
        _ => false,
    }
}

unsafe extern "system" fn callback(window: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    BRIDGE.with(|slot| {
        let Some(state) = slot.get() else {
            return DefWindowProcW(window, msg, w, l);
        };
        if should_pause(msg, w.0 as u32) {
            state.notify(Action::Pause);
            // DefWindowProc supplies the appropriate shutdown/power response.
            return DefWindowProcW(window, msg, w, l);
        }
        match msg {
            WM_HOTKEY if w.0 == TOGGLE as usize => {
                state.display(unsafe { GetForegroundWindow() } != state.main)
            }
            WM_HOTKEY if w.0 == PAUSE as usize => state.notify(Action::Pause),
            TRAY => match l.0 as u32 {
                WM_LBUTTONUP => state.display(false),
                WM_RBUTTONUP => state.popup(window),
                _ => {}
            },
            WM_TIMER if w.0 == TIMER => state.tick(window),
            WM_CLOSE => state.notify(Action::Quit),
            id if id != 0 && id == state.taskbar_created => {
                let text = state.current.borrow().clone();
                host::tray(window.0 as isize, &text, true);
            }
            _ => return DefWindowProcW(window, msg, w, l),
        }
        LRESULT(0)
    })
}

fn run(state: &Bridge) -> Result<(), &'static str> {
    if !state.ours() {
        return Err("未找到 LifeOS 主窗口");
    }
    unsafe {
        let module = GetModuleHandleW(None).map_err(|_| "无法加载 Windows 模块")?;
        let instance = HINSTANCE(module.0);
        let name = w!("LifeOS.NativeBridge");
        let class = WNDCLASSW {
            lpfnWndProc: Some(callback),
            hInstance: instance,
            lpszClassName: name,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err("无法注册 LifeOS 托盘窗口");
        }
        // Broadcasts such as TaskbarCreated are not delivered to HWND_MESSAGE.
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            name,
            w!("LifeOS"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        ) else {
            let _ = UnregisterClassW(name, Some(instance));
            return Err("无法创建 LifeOS 托盘窗口");
        };
        if SetTimer(Some(hwnd), TIMER, 250, None) == 0 {
            let _ = DestroyWindow(hwnd);
            let _ = UnregisterClassW(name, Some(instance));
            return Err("托盘计时器不可用");
        }
        let mods = MOD_CONTROL | MOD_ALT | MOD_NOREPEAT;
        let toggle = RegisterHotKey(Some(hwnd), TOGGLE, mods, VK_SPACE.0 as u32).is_ok();
        let pause = RegisterHotKey(Some(hwnd), PAUSE, mods, b'P' as u32).is_ok();
        match (toggle, pause) {
            (false, false) => state.status("全局快捷键注册失败，请使用托盘菜单"),
            (false, true) => state.status("Ctrl+Alt+Space 不可用，请点击托盘图标"),
            (true, false) => state.status("Ctrl+Alt+P 不可用，请从托盘菜单暂停"),
            _ => {}
        }
        let registered = WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION).is_ok();
        if !registered {
            state.notify(Action::Pause);
            state.status("锁屏消息注册失败，已请求暂停记录");
        }
        let initial = state.current.borrow().clone();
        let tray_ok = host::tray(hwnd.0 as isize, &initial, true);
        if !tray_ok && !toggle {
            let _ = DestroyWindow(hwnd);
            let _ = UnregisterClassW(name, Some(instance));
            return Err("托盘和显示快捷键均不可用，已禁用隐藏采集。");
        }
        let mut message = MSG::default();
        loop {
            let result = GetMessageW(&mut message, None, 0, 0).0;
            if result <= 0 {
                if result < 0 {
                    state.notify(Action::Pause);
                    state.status("托盘消息异常，已请求暂停记录");
                }
                break;
            }
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        host::remove_tray(hwnd.0 as isize);
        let _ = KillTimer(Some(hwnd), TIMER);
        if registered {
            let _ = WTSUnRegisterSessionNotification(hwnd);
        }
        if toggle {
            let _ = UnregisterHotKey(Some(hwnd), TOGGLE);
        }
        if pause {
            let _ = UnregisterHotKey(Some(hwnd), PAUSE);
        }
        let _ = DestroyWindow(hwnd);
        let _ = UnregisterClassW(name, Some(instance));
        Ok(())
    }
}

pub fn start(main: isize, events: Sender<Action>) -> Sender<String> {
    let (tx, updates) = mpsc::channel();
    let sink = events.clone();
    let worker = thread::Builder::new()
        .name("LifeOS-native".to_owned())
        .spawn(move || {
            BRIDGE.with(|slot| {
                let state = slot.get_or_init(|| Bridge {
                    main: HWND(main as _),
                    events: sink,
                    updates,
                    current: RefCell::new("LifeOS".to_owned()),
                    taskbar_created: unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) },
                });
                if let Err(reason) = run(state) {
                    state.notify(Action::Pause);
                    state.status(reason);
                }
            });
        });
    if worker.is_err() {
        let _ = events.send(Action::Pause);
        let _ = events.send(Action::Status("托盘线程启动失败".to_owned()));
    }
    tx
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lock_and_disconnect_pause_but_unlock_never_resumes() {
        for reason in [
            WTS_SESSION_LOCK,
            WTS_SESSION_LOGOFF,
            WTS_CONSOLE_DISCONNECT,
            WTS_REMOTE_DISCONNECT,
        ] {
            assert!(should_pause(WM_WTSSESSION_CHANGE, reason));
        }
        assert!(should_pause(WM_POWERBROADCAST, PBT_APMSUSPEND));
        assert!(!should_pause(WM_WTSSESSION_CHANGE, WTS_SESSION_UNLOCK));
        assert!(!should_pause(WM_WTSSESSION_CHANGE, WTS_REMOTE_CONNECT));
        assert!(!should_pause(WM_HOTKEY, WTS_SESSION_LOCK));
    }
}
