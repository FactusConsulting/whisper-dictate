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
        self.meter(true, samples as f64 / f64::from(SR));
    }

    /// Call with what the engine made of a finished recording. The length is
    /// without the silence that was cut off, and a recording that the speech
    /// gate rejected was never sent.
    pub(super) fn meter_submitted(&self, result: &TranscribeResult) {
        if result.gate.is_none() {
            self.meter(false, result.duration_s);
        }
    }

    fn meter(&self, streams: bool, seconds: f64) {
        if let Some(meter) = self.usage_meter.as_ref() {
            if meter.streams == streams && seconds > 0.0 {
                (meter.record)(seconds);
            }
        }
    }
}

#[cfg(test)]
#[path = "usage_meter_tests.rs"]
mod tests;
