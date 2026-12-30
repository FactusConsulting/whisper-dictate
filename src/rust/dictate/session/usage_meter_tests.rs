use super::tests_support::*;
use super::UsageMeter;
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

#[test]
fn other_engines_count_only_recordings_that_are_sent() {
    assert_eq!(reported(false), [1.0, 3.0]);
}
