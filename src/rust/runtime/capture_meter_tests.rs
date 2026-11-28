//! Meter regressions driven by a synthetic capture stream, without audio hardware.

use std::cell::Cell;
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use super::super::{forward_with_meter, Slot};
use super::{setup, wait_until, FakeFailure, RecordingCapture};
use crate::audio::{PipelineEvent, FRAME_SIZE};
use crate::runtime::RuntimeEvent;

#[test]
fn recording_meters_unnormalized_frames_after_fallback() {
    let (opener, frames, lifecycle, rig) = setup("USB mic");
    opener.fail("USB mic", FakeFailure::Error);
    assert!(lifecycle.open_for_recording());
    let pcm: Vec<_> = (0..FRAME_SIZE)
        .map(|i| if i % 2 == 0 { -0.02 } else { 0.0 })
        .collect();
    assert!(opener.feed(PipelineEvent::Frame(pcm.clone())));

    let mut events = Vec::new();
    wait_until("first captured frame reaches the meter", || {
        events.extend(rig.drain());
        events
            .iter()
            .any(|event| matches!(event, RuntimeEvent::Worker(event) if event.event == "audio"))
    });
    let events: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            RuntimeEvent::Worker(event) => Some(event),
            _ => None,
        })
        .collect();
    let [fallback, reading] = events.as_slice() else {
        panic!("expected fallback status then meter reading, got {events:?}");
    };
    assert_eq!(fallback.event, "status");
    assert_eq!(fallback.state.as_deref(), Some("audio-fallback"));
    assert_eq!(reading.event, "audio");
    assert_eq!(reading.state.as_deref(), Some("recording"));
    assert_eq!(reading.payload["event"], "audio");
    assert_eq!(reading.payload["active"], true);
    assert_eq!(reading.payload["audio_device"], "System default");
    assert!((reading.payload["peak"].as_f64().unwrap() - 0.02).abs() < 1.0e-6);
    assert!((reading.payload["raw_dbfs"].as_f64().unwrap() + 36.99).abs() < 0.01);
    assert!((reading.payload["level"].as_f64().unwrap() - 0.3835).abs() < 0.001);

    lifecycle.close_for_recording();
    assert_eq!(frames.frames(), [pcm]);
}

#[test]
fn meter_deadline_throttles_readings_without_dropping_pcm() {
    let (_, frames, lifecycle, rig) = setup("");
    let slot = Mutex::new(Slot {
        stream: Some(()),
        claimed: true,
        stopped: false,
    });
    let start = Instant::now();
    let now = Cell::new(start);
    let pcm = [vec![0.5], vec![0.75], vec![-0.25], vec![1.0], vec![0.0]];
    let mut arrivals = [0, 79, 80, 159, 160].into_iter().zip(&pcm);
    forward_with_meter(
        || {
            let (ms, frame) = arrivals.next()?;
            now.set(start + Duration::from_millis(ms));
            Some(PipelineEvent::Frame(frame.clone()))
        },
        frames.as_ref(),
        &slot,
        &lifecycle.reporter,
        || now.get(),
        &mut || panic!("unexpected recording limit"),
    );
    assert_eq!(frames.frames(), pcm);
    let events = rig.drain();
    let [RuntimeEvent::Worker(first), RuntimeEvent::Worker(second), RuntimeEvent::Worker(silence)] =
        events.as_slice()
    else {
        panic!("expected only the readings at 0, 80 and 160 ms: {events:?}");
    };
    assert_eq!(first.payload["peak"], 0.5);
    assert_eq!(second.payload["peak"], 0.25);
    assert_eq!(silence.event, "audio");
    assert_eq!(silence.payload["active"], true, "silence is not a close");
    assert_eq!(silence.payload["level"], 0.0);
    assert_eq!(silence.payload["raw_dbfs"], -120.0);
    assert_eq!(silence.payload["peak"], 0.0);
}

#[test]
fn fresh_successful_opens_label_the_recording_and_its_first_meter_reading() {
    for (configured, expected) in [("USB mic", "USB mic"), ("", "System default")] {
        let (opener, _, lifecycle, rig) = setup(configured);
        rig.effective_device.write().unwrap().clear();
        let lifecycle = lifecycle.with_slow_open_warning(Duration::MAX);
        assert!(lifecycle.open_for_recording());
        assert_eq!(rig.effective_device(), expected);
        assert!(opener.feed(PipelineEvent::Frame(vec![0.5])));
        let event = rig.rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let RuntimeEvent::Worker(reading) = event else {
            panic!("expected a meter reading, got {event:?}");
        };
        assert_eq!(reading.event, "audio");
        assert_eq!(reading.payload["audio_device"], expected);
        lifecycle.close_for_recording();
    }
}

#[test]
fn closing_or_stopping_suppresses_meter_events_from_drained_frames() {
    for runtime_stop in [false, true] {
        let (opener, frames, lifecycle, rig) = setup("USB mic");
        let (run_tx, run_rx) = mpsc::channel();
        let run_rx = Arc::new(Mutex::new(run_rx));
        let lifecycle = lifecycle.with_thread_spawner(Arc::new(move |job| {
            let run_rx = Arc::clone(&run_rx);
            thread::Builder::new().spawn(move || {
                run_rx
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(5))
                    .unwrap();
                job();
            })
        }));
        assert!(lifecycle.open_for_recording());
        let pcm = vec![0.5; FRAME_SIZE];
        assert!(opener.feed(PipelineEvent::Frame(pcm.clone())));

        thread::scope(|scope| {
            let closing = scope.spawn(|| {
                if runtime_stop {
                    (lifecycle.capture_stop())();
                } else {
                    lifecycle.close_for_recording();
                }
            });
            wait_until("stream closes before the forwarder drains", || {
                opener.open_streams() == 0
            });
            run_tx.send(()).unwrap();
            closing.join().unwrap();
        });
        lifecycle.close_for_recording();
        assert_eq!(frames.frames(), [pcm], "closing still forwards queued PCM");
        assert!(rig.drain().iter().all(|event| {
            !matches!(event, RuntimeEvent::Worker(event) if event.event == "audio")
        }));
    }
}
