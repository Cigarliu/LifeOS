//! Windows-only capture setup, pump limits, identity and diagnostic probes.
use super::System;
use crate::{
    archive::{Archive, Size},
    border::Border,
    native,
    platform::{Capture, Telemetry},
};
use lifeos::Res;
use lifeos_win::{
    bridge::{battery_watts, monitors, resident_memory},
    consent::check_border_access,
};
use serde_json::{json, Value};
use std::time::Duration;

impl Capture for System {
    type Foreground = native::AppSnapshot;
    fn devices(&path: &i32) -> Res<(Self::Device, Option<Self::Device>)> {
        let device = if path == 3 {
            native::Device::for_display(0)?
        } else {
            native::Device::open(false)?
        };
        let second = if path == 3 && unsafe { monitors() } == 2 && !device.shares() {
            Some(native::Device::for_display(1)?)
        } else {
            None
        };
        Ok((device, second))
    }
    fn recheck(&path: &i32, border: &mut Border) {
        if path != 3 {
            border.recheck(|| unsafe { check_border_access() });
        }
    }
    fn sizes(display: &Self::Display) -> &[Size] {
        &display.sizes
    }
    fn pump_budget(display: &Self::Display) -> Option<Duration> {
        match display.path {
            3 => None,
            2 => Some(Duration::from_millis(100)),
            _ => Some(Duration::from_millis(35)),
        }
    }
    fn pump(display: &Self::Display, wait: Duration) -> Res<()> {
        display.pump(wait.as_nanos().div_ceil(1_000_000) as i32)
    }
    fn guard() -> Res<u64> {
        crate::privacy::check()
    }
    fn track(display: &Self::Display, enabled: bool) {
        display.track(enabled);
    }
    fn signals(display: &Self::Display, from: i64, until: i64) -> crate::platform::Signals {
        display.signals(from, until)
    }
    fn cancelled() -> bool {
        crate::cancelled()
    }
    fn foreground(lane: usize) -> Self::Foreground {
        native::foreground(lane)
    }
    fn save_app(db: &mut Archive, foreground: Self::Foreground) -> Res<i64> {
        native::save_app(db, foreground)
    }
    fn rgb(surface: &Self::Surface, size: Size) -> Res<Vec<u8>> {
        surface.rgb(size)
    }
    fn limit_idle_drain(encoder: &mut Self::Encoder) {
        encoder.limit_idle_drain()
    }
    fn wall_ms() -> i64 {
        crate::now()
    }
}

impl Telemetry for System {
    fn device_name(device: &Self::Device) -> &str {
        &device.name
    }
    fn describe(desktop: &Self::Display, encoder: &Self::Encoder, diag: &mut Value) {
        let method = match desktop.path {
            1 => "A · WGC ReportOnly",
            2 => "B · WGC 限频",
            _ => "C · DXGI Desktop Duplication",
        };
        diag["采集"] = json!(format!("{method} · {} 屏 · 2 秒", desktop.sizes.len()));
        if desktop.path == 2 {
            diag["WGC 最小间隔"] = json!(format!("{} ms", desktop.stats(0)[10] / 1000))
        } else {
            diag.as_object_mut().unwrap().remove("WGC 最小间隔");
        }
        diag["资源复用"] = json!(if encoder.shared() {
            "双屏共用 NV12 转换目标 · 每屏独立硬编 · OCR 直读 RGB24"
        } else {
            "各屏独立转换与硬编 · OCR 直读 RGB24"
        });
    }
    fn encoder_name(encoder: &Self::Encoder) -> &str {
        &encoder.info
    }
    fn encoder_details(encoder: &Self::Encoder) -> Value {
        let e = encoder.telemetry();
        json!({
            "name": e.name, "hardware": e.hardware, "hevc":e.hevc,
            "adapterPinned": e.adapter_pinned, "dxgi": e.dxgi,
            "requestedBitrate": e.requested_bitrate, "qualityModeSet": e.quality_mode_set,
            "requestedQuality": e.requested_quality, "qualitySet": e.quality_set,
            "confirmedQuality": e.confirmed_quality, "gopSet": e.gop_set, "b0Set": e.b0_set
        })
    }
    fn path(display: &Self::Display) -> i32 {
        display.path
    }
    fn stats(display: &Self::Display, lane: usize) -> [u64; 13] {
        display.stats(lane)
    }
    fn waits(display: &Self::Display) -> [u64; 2] {
        display.waits()
    }
    fn counters(device: &Self::Device, engines: bool) -> [f64; 6] {
        device.counters(engines)
    }
    fn copy_peak(device: &Self::Device) -> f64 {
        device.copy_peak()
    }
    fn cpu() -> f64 {
        native::cpu()
    }
    fn footprint() -> Option<[f64; 2]> {
        let mut mib = [0.; 2];
        (unsafe { resident_memory(mib.as_mut_ptr()) } == 1).then_some(mib)
    }
    fn watts() -> f64 {
        unsafe { battery_watts() }
    }
}
