//! Host services for the single-threaded recording loop. Media handles are
//! never sent to the indexer. The only readback is explicitly requested RGB.
use super::Media;
use crate::archive::{Archive, Size};
use lifeos::Res;
use serde_json::Value;
use std::time::{Duration, Instant};

/// Advisory observations for one already approved acquisition. The switch
/// time uses the same wall clock as the archive. A missing observation never
/// establishes inactivity. Regions correspond to the newer sample.
#[derive(Default)]
pub struct Signals {
    pub regions: [Option<u64>; 2],
    pub foreground: Vec<(i64, usize, String)>,
    pub complete: bool,
}

/// A push source needs a bounded pump between samples. For a pull source the
/// host can sleep until the next sampling / output deadline.
pub trait Capture: Media {
    type Foreground;
    fn devices(options: &Self::Options) -> Res<(Self::Device, Option<Self::Device>)>;
    fn recheck(options: &Self::Options, permission: &mut Self::Access);
    fn sizes(display: &Self::Display) -> &[Size];
    fn pump_budget(display: &Self::Display) -> Option<Duration>;
    fn pump(display: &Self::Display, wait: Duration) -> Res<()>;
    fn guard() -> Res<u64>;
    fn track(_display: &Self::Display, _enabled: bool) {}
    fn signals(_display: &Self::Display, _from: i64, _until: i64) -> Signals {
        Signals::default()
    }
    fn cancelled() -> bool;
    fn foreground(lane: usize) -> Self::Foreground;
    fn save_app(db: &mut Archive, foreground: Self::Foreground) -> Res<i64>;
    fn rgb(surface: &Self::Surface, size: Size) -> Res<Vec<u8>>;
    fn limit_idle_drain(encoder: &mut Self::Encoder);
    fn wall_ms() -> i64;
    fn instant() -> Instant {
        Instant::now()
    }
}

/// Platform observations used by the resident and the opt-in lab. Accessing
/// metadata must never map a texture or initiate capture.
pub trait Telemetry: Media {
    fn device_name(device: &Self::Device) -> &str;
    fn describe(display: &Self::Display, encoder: &Self::Encoder, diag: &mut Value);
    fn encoder_name(encoder: &Self::Encoder) -> &str;
    fn encoder_details(encoder: &Self::Encoder) -> Value;
    fn path(display: &Self::Display) -> i32;
    fn stats(display: &Self::Display, lane: usize) -> [u64; 13];
    fn waits(display: &Self::Display) -> [u64; 2];
    /// Always return process and adapter memory. Engine sampling is a
    /// process-wide, opt-in diagnostic. Missing values must remain negative.
    fn counters(device: &Self::Device, engines: bool) -> [f64; 6];
    fn copy_peak(device: &Self::Device) -> f64;
    fn cpu() -> f64;
    fn footprint() -> Option<[f64; 2]>;
    fn watts() -> f64;
}
