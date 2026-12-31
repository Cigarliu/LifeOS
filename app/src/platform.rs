pub(crate) mod resources;
// Application ports and the selected backend.
use lifeos::Res;
pub use lifeos_core::media::{negotiate, pipeline, Format, Media, Reconfigure};
pub mod replay;
mod session;
#[cfg(windows)]
pub use lifeos_win::playback::Stats as ReplayStats;
pub use session::{Capture, Signals, Telemetry};
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use crate::native::FrameSink;
#[cfg(windows)]
pub use windows::System;
pub trait Calendar {
    fn day(ms: i64, offset: i32) -> Res<i64>;
    fn label(ms: i64) -> String;
}
pub struct Local;
#[cfg(all(test, not(windows)))]
impl Calendar for Local {
    fn day(ms: i64, offset: i32) -> Res<i64> {
        Ok((ms / 86400000 + offset as i64) * 86400000)
    }
    fn label(ms: i64) -> String {
        ms.to_string()
    }
}
