use super::tests_support::*;
use super::{TranscribeBackend, TranscribeError, TranscribeResult, UsageMeter};
use std::sync::{Arc, Mutex};

/// Seconds reported for: a finished recording, a cancelled one, one that is
/// too short, and one the engine fails on.
fn reported(streams: bool) -> Vec<f64> {
    let seconds = Arc::new(Mutex::new(Vec::new()));
    for (backend, samples, cancel) in [
        (TestTranscribe::returning_text("hi"), 16_000, false),
        (TestTranscribe::returning_text("hi"), 32_000, true),
        (TestTranscribe::returning_text("hi"), 800, false),
        (TestTranscribe::returning_error("offline"), 48_000, false),
    ] {
        let (session, mut events, _guard) = session(backend, TestInject::new());
        let log = Arc::clone(&seconds);
        let record = Box::new(move |value| log.lock().unwrap().push(value));
        let mut session = session.with_usage_meter(UsageMeter::new(streams, record));
        let epoch = session.start(&mut events).unwrap();
        session.push_frame(&vec![0.1; samples]);
        if cancel {
            session.cancel(epoch, &mut events).unwrap();
        } else {
            session.stop_and_transcribe(&mut events).unwrap();
        }
    }
    let seconds = seconds.lock().unwrap().clone();
    seconds
}

#[test]
fn a_streaming_engine_is_charged_for_everything_that_was_said() {
    assert_eq!(reported(true), [1.0, 2.0, 0.05, 3.0]);
}

/// An engine that reports `duration_s` as sent, or rejects the recording.
struct Trimming {
    duration_s: f64,
    gate: Option<String>,
}

impl TranscribeBackend for Trimming {
    fn transcribe(&self, _pcm: &[f32], _rate: u32) -> Result<TranscribeResult, TranscribeError> {
        Ok(TranscribeResult {
            text: if self.gate.is_some() { "" } else { "hi" }.to_owned(),
            duration_s: self.duration_s,
            gate: self.gate.clone(),
            ..Default::default()
        })
    }
}

#[test]
fn other_engines_count_what_was_sent_without_silence() {
    let seconds = Arc::new(Mutex::new(Vec::new()));
    for (duration_s, gate) in [(0.8, None), (1.0, Some("input too quiet: -70 dBFS"))] {
        let backend = Trimming {
            duration_s,
            gate: gate.map(str::to_owned),
        };
        let (session, mut events, _guard) = session(backend, TestInject::new());
        let log = Arc::clone(&seconds);
        let record = Box::new(move |value| log.lock().unwrap().push(value));
        let mut session = session.with_usage_meter(UsageMeter::new(false, record));
        session.start(&mut events).unwrap();
        session.push_frame(&one_second_pcm());
        session.stop_and_transcribe(&mut events).unwrap();
    }
    assert_eq!(*seconds.lock().unwrap(), [0.8]);
}

#[test]
fn other_engines_do_not_count_cancelled_short_or_failed_recordings() {
    let counted = reported(false);
    assert_eq!(counted.len(), 1, "{counted:?}");
}
