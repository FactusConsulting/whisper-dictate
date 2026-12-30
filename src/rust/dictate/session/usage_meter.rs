//! Reports the length of every recording the speech engine receives.

use super::*;

/// `record` gets the seconds of audio.
pub(crate) struct UsageMeter {
    /// Audio is sent while the user speaks, so a cancelled or skipped
    /// recording counts too.
    streams: bool,
    record: Box<dyn Fn(f64) + Send>,
}

impl UsageMeter {
    #[cfg_attr(not(native_session), allow(dead_code))]
    pub(crate) fn new(streams: bool, record: Box<dyn Fn(f64) + Send>) -> Self {
        Self { streams, record }
    }
}

impl<T: TranscribeBackend, I: InjectBackend> DictateSession<T, I> {
    #[cfg_attr(not(native_session), allow(dead_code))]
    pub(crate) fn with_usage_meter(mut self, meter: UsageMeter) -> Self {
        self.usage_meter = Some(meter);
        self
    }

    /// Call when a recording ends, however it ends.
    pub(super) fn meter_streamed(&self, samples: usize) {
        self.meter(true, samples);
    }

    /// Call when a finished recording is handed to the engine.
    pub(super) fn meter_submitted(&self, samples: usize) {
        self.meter(false, samples);
    }

    fn meter(&self, streams: bool, samples: usize) {
        if let Some(meter) = self.usage_meter.as_ref() {
            if meter.streams == streams && samples > 0 {
                (meter.record)(samples as f64 / f64::from(SR));
            }
        }
    }
}

#[cfg(test)]
#[path = "usage_meter_tests.rs"]
mod tests;
