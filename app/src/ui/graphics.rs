//! GPU lifecycle. Only device creation runs on a worker. COM factories,
//! composition bindings and all frame presentation stay on the UI thread.
use super::*;
use std::{
    os::windows::io::AsRawHandle,
    thread::{Builder, JoinHandle},
};
use windows::Win32::{
    Graphics::{
        Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP},
        DirectComposition::IDCompositionDevice,
    },
    System::{
        SystemInformation::GetTickCount64,
        Threading::{CreateEventW, WaitForSingleObject, INFINITE},
        WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED},
    },
};

pub const EXPIRE_DEVICE: usize = 86;
pub const KEEP_MS: u64 = 15_000;

#[derive(Default)]
pub struct RemovalSignal {
    pub event: HANDLE,
    source: Option<ID3D11Device4>,
    cookie: u32,
}
impl RemovalSignal {
    pub fn stop(&mut self) {
        if let Some(source) = self.source.take() {
            unsafe {
                source.UnregisterDeviceRemoved(self.cookie);
                let _ = CloseHandle(std::mem::take(&mut self.event));
            }
        }
    }
    pub fn start(&mut self, device: &ID3D11Device) -> bool {
        self.stop();
        let Ok(source) = device.cast::<ID3D11Device4>() else {
            return false;
        };
        unsafe {
            let Ok(event) = CreateEventW(None, true, false, None) else {
                return false;
            };
            if let Ok(cookie) = source.RegisterDeviceRemovedEvent(event) {
                self.event = event;
                self.cookie = cookie;
                self.source = Some(source);
                true
            } else {
                let _ = CloseHandle(event);
                false
            }
        }
    }
    pub fn lost(&self) -> bool {
        !self.event.is_invalid() && unsafe { WaitForSingleObject(self.event, 0) == WAIT_OBJECT_0 }
    }
}
impl Drop for RemovalSignal {
    fn drop(&mut self) {
        self.stop();
    }
}

#[derive(Default)]
pub struct Standby {
    pub device: Option<ID3D11Device>,
    pub binding: Binding,
    pub expiry: u64,
}

pub struct DeviceBuild {
    page: i32,
    thread: JoinHandle<WinResult<ID3D11Device>>,
}

#[derive(Default)]
pub struct Graphics {
    pub removal: RemovalSignal,
    pub standby: Standby,
    pub resuming: Binding,
    pub buildDevice: Option<DeviceBuild>,
    #[cfg(feature = "acceptance")]
    checked_transparency: bool,
}
impl Graphics {
    pub fn thread(&self) -> HANDLE {
        self.buildDevice
            .as_ref()
            .map_or(HANDLE::default(), |job| HANDLE(job.thread.as_raw_handle()))
    }
}

fn healthy(device: Option<&ID3D11Device>, comp: Option<&IDCompositionDevice>) -> bool {
    let (Some(device), Some(comp)) = (device, comp) else {
        return false;
    };
    unsafe {
        device.GetDeviceRemovedReason().is_ok()
            && comp.CheckDeviceState().is_ok_and(|v| v.as_bool())
    }
}

// The thread handle is the only wakeup. A stale launch can neither post to
// a destroyed HWND nor present anything before the generation check.
fn createDevice() -> WinResult<ID3D11Device> {
    unsafe {
        let init = RoInitialize(RO_INIT_MULTITHREADED);
        let make = |driver, flags| -> WinResult<ID3D11Device> {
            let mut device = None;
            D3D11CreateDevice(
                None,
                driver,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | flags,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            )?;
            device.ok_or_else(|| E_FAIL.into())
        };
        let device = make(D3D_DRIVER_TYPE_HARDWARE, D3D11_CREATE_DEVICE_VIDEO_SUPPORT)
            .or_else(|_| make(D3D_DRIVER_TYPE_HARDWARE, D3D11_CREATE_DEVICE_FLAG(0)))
            .or_else(|_| make(D3D_DRIVER_TYPE_WARP, D3D11_CREATE_DEVICE_FLAG(0)));
        if init.is_ok() {
            RoUninitialize();
        }
        device
    }
}

impl Ui {
    pub fn discardWarm(&mut self) {
        if self.graphics.standby.expiry != 0 {
            unsafe {
                let _ = KillTimer(Some(self.host), EXPIRE_DEVICE);
            }
            self.graphics.removal.stop();
        }
        self.graphics.standby = Standby::default();
    }

    pub fn expireWarm(&mut self, now: u64) {
        let expiry = self.graphics.standby.expiry;
        if expiry != 0 && now >= expiry {
            self.discardWarm();
        }
    }

    pub fn releaseGraphics(&mut self, keep: bool) {
        self.discardWarm();
        self.graphics.resuming = Binding::default();
        telemetry::telemetry_stop();
        self.forgetFrames();
        unsafe {
            playback::pb_ui_detach();
        }
        if keep
            && !self.graphics.removal.event.is_invalid()
            && !self.graphics.removal.lost()
            && healthy(self.gpu.as_ref(), self.surface.comp.as_ref())
        {
            // Clear state held by the immediate context as well as our own
            // frame references before retaining a disconnected HWND binding.
            let ctx = self.surface.ctx.clone();
            let binding = self.surface.close(true);
            if let Some(ctx) = ctx {
                unsafe {
                    ctx.ClearState();
                    ctx.Flush();
                }
            }
            let expiry = unsafe { GetTickCount64() } + KEEP_MS;
            if binding.target.is_some()
                && unsafe { SetTimer(Some(self.host), EXPIRE_DEVICE, KEEP_MS as u32, None) } != 0
            {
                self.graphics.standby = Standby {
                    device: self.gpu.take(),
                    binding,
                    expiry,
                };
                return;
            }
        } else {
            self.surface.close(false);
        }
        self.graphics.removal.stop();
        self.gpu = None;
    }

    fn attachDevice(&mut self, device: ID3D11Device) -> bool {
        if !unsafe { playback::pb_ui_attach(device.as_raw()) } {
            return false;
        }
        self.graphics.removal.start(&device);
        self.gpu = Some(device);
        if !self.entered {
            self.opening.graphics = intro::elapsed();
        }
        repaint();
        true
    }

    pub fn beginDevice(&mut self) {
        self.expireWarm(unsafe { GetTickCount64() });
        if let Some(device) = self.graphics.standby.device.take() {
            let binding = std::mem::take(&mut self.graphics.standby.binding);
            self.discardWarm();
            if healthy(Some(&device), binding.comp.as_ref()) {
                if self.attachDevice(device) {
                    self.graphics.resuming = binding;
                    self.opening.reused = true;
                    return;
                }
                unsafe {
                    playback::pb_ui_detach();
                }
            }
        }
        // Closing and reopening can overtake a cold launch. Wait for the old
        // job to exit before starting the next one in finishDevice.
        if self.graphics.buildDevice.is_some() {
            return;
        }
        match Builder::new()
            .name("D3D11 initialization".into())
            .spawn(createDevice)
        {
            Ok(thread) => {
                self.graphics.buildDevice = Some(DeviceBuild {
                    page: self.generation,
                    thread,
                })
            }
            Err(_) => assert!(
                self.attachDevice(createDevice().expect("create graphics device")),
                "multithreaded graphics device"
            ),
        }
    }

    pub fn finishDevice(&mut self, exiting: bool) {
        let handle = self.graphics.thread();
        if handle.is_invalid() {
            return;
        }
        let status = unsafe { WaitForSingleObject(handle, if exiting { INFINITE } else { 0 }) };
        if status == WAIT_TIMEOUT {
            return;
        }
        assert_eq!(status, WAIT_OBJECT_0, "graphics creation wait");
        let job = self.graphics.buildDevice.take().unwrap();
        let device = job.thread.join();
        if exiting || !self.open || self.locked {
            return;
        }
        if self.generation != job.page {
            drop(device);
            self.beginDevice();
            return;
        }
        assert!(
            self.attachDevice(
                device
                    .expect("graphics worker")
                    .expect("create graphics device")
            ),
            "multithreaded graphics device"
        );
    }

    #[cfg(feature = "acceptance")]
    pub fn exerciseTransparency(&mut self) {
        if self.graphics.checked_transparency
            || self.testDir != "bridge"
            || !self.entered
            || intro::cover()
            || !self.complete()
            || DIRTY.get()
            || self.presenter.displays[0].front.is_none()
        {
            return;
        }
        self.graphics.checked_transparency = true;
        assert!(
            self.surface.alpha
                && unsafe { GetWindowLongPtrW(self.host, GWL_EXSTYLE) }
                    & WS_EX_NOREDIRECTIONBITMAP.0 as isize
                    != 0,
            "missing per-pixel composition"
        );
        let saved = self.model.prefs.transparency;
        let sheet = self.model.sheet.clone();
        self.checkTransparency = true;
        let mut original = [0u8; 3];
        // Read the synthetic render target before desktop composition. Neither
        // transparency nor the sheet may affect an interior video pixel.
        for (amount, expected, menu) in [
            (0, 255, false),
            (14, 219, false),
            (35, 166, false),
            (35, 255, true),
        ] {
            if menu {
                self.model.sheet = "main".to_owned();
            }
            self.model.prefs.transparency = amount;
            self.native(1.);
            let pixels = self.read(false);
            let (w, h) = (self.surface.width as usize, self.surface.height as usize);
            let edge = &pixels[4 * (4 * w + 4)..];
            let center = &pixels[4 * ((h / 2) * w + w / 2)..];
            assert!(
                (edge[3] as i32 - expected).abs() <= 2 && center[3] == 255,
                "desktop alpha leaked to video or sheet"
            );
            if amount == 0 {
                original.copy_from_slice(&center[..3]);
            }
            for i in 0..3 {
                assert!(
                    edge[i] as i32 <= edge[3] as i32 + 1 && center[i].abs_diff(original[i]) <= 1,
                    "video color changed"
                );
            }
        }
        self.model.sheet = sheet;
        self.model.prefs.transparency = saved;
        self.checkTransparency = false;
        self.native(1.);
        eprintln!("Backdrop: opaque, 14%, 35%, menu, video alpha and RGB verified");
    }

    #[cfg(feature = "acceptance")]
    pub fn exerciseStandby(&mut self) {
        use std::sync::Arc;
        assert!(self.attachDevice(createDevice().expect("test D3D11 device")));
        self.openSurface();
        let original = self.gpu.as_ref().unwrap().as_raw();
        self.layout("test", 13., 400, 200., 20., false);
        self.surface
            .badges
            .insert("test".into(), self.surface.wash.clone());
        let frame = Arc::new(self.surface.frame.as_ref().unwrap().clone());
        self.presenter.displays[0].front = Some(frame.clone());
        self.presenter.displays[1].next = Some(frame);
        self.releaseGraphics(true);
        let mut stats = playback::Stats::default();
        unsafe {
            playback::pb_stats(&mut stats);
        }
        assert!(
            self.gpu.is_none()
                && self.surface.chain.is_none()
                && self.surface.frame.is_none()
                && self.surface.dc.is_none()
                && self.surface.buffer.is_none()
                && self.surface.pace.is_invalid()
                && self.surface.layouts.borrow().is_empty()
                && self.surface.badges.is_empty()
                && self.presenter.displays[0].front.is_none()
                && self.presenter.displays[1].next.is_none()
                && stats.bytes == 0,
            "standby leaked foreground content"
        );
        let standby = &self.graphics.standby;
        assert!(
            standby.device.as_ref().map(Interface::as_raw) == Some(original)
                && standby.binding.target.is_some()
                && standby.expiry != 0,
            "standby not retained"
        );
        self.beginDevice();
        assert!(
            self.opening.reused
                && self.gpu.as_ref().map(Interface::as_raw) == Some(original)
                && self.graphics.resuming.target.is_some()
                && self.graphics.standby.expiry == 0,
            "standby reuse"
        );
        self.openSurface();
        self.releaseGraphics(true);
        let expiry = self.graphics.standby.expiry;
        assert!(expiry > 0, "standby deadline");
        self.expireWarm(expiry - 1);
        assert!(
            self.graphics.standby.device.is_some(),
            "premature standby release"
        );
        self.expireWarm(expiry);
        let standby = &self.graphics.standby;
        assert!(
            standby.device.is_none() && standby.binding.target.is_none() && standby.expiry == 0,
            "expired standby"
        );
        DIRTY.set(false);
        eprintln!("Standby: content released, device reused, expiry released");
    }
}
