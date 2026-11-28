//! Lifecycle tests for the push-to-talk microphone (#323), driven through a
//! fake opener so they need no audio hardware.

#[path = "capture_cap_overflow_tests.rs"]
mod cap_overflow_tests;

#[path = "capture_cap_race_tests.rs"]
mod cap_race_tests;

#[path = "capture_meter_tests.rs"]
mod meter_tests;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use super::super::capture_test_support::{
    lifecycle_with, statuses, stderr_lines, wait_until, FakeFailure, FakeOpener, RecordingFrames,
    ReporterRig,
};
use super::super::recording_capture::RecordingCapture;
use super::{CaptureLifecycle, ForwarderJob, ThreadSpawner};
use crate::audio::PipelineEvent;
use crate::runtime::supervisor::CaptureStop;
use crate::runtime::RuntimeEvent;

type Fixture = (
    FakeOpener,
    Arc<RecordingFrames>,
    CaptureLifecycle<FakeOpener, RecordingFrames>,
    ReporterRig,
);

fn setup(device: &str) -> Fixture {
    let opener = FakeOpener::default();
    let frames = Arc::new(RecordingFrames::default());
    let (lifecycle, rig) = lifecycle_with(&opener, Arc::clone(&frames), device);
    (opener, frames, lifecycle, rig)
}

#[test]
fn runtime_start_validates_the_device_without_opening_it() {
    let (opener, _frames, _lifecycle, rig) = setup("USB mic");
    assert_eq!(opener.probed(), ["USB mic"]);
    assert!(
        opener.opened().is_empty(),
        "runtime start must not open capture"
    );
    assert_eq!(opener.open_streams(), 0);
    assert!(rig.drain().is_empty());
    assert_eq!(rig.effective_device(), "USB mic");
}

#[test]
fn closing_a_lossy_recording_publishes_one_final_overflow_event() {
    let (opener, frames, lifecycle, rig) = setup("USB mic");
    frames.set_busy(true);
    assert!(lifecycle.open_for_recording());
    for _ in 0..450 {
        assert!(opener.feed(PipelineEvent::Frame(vec![0.5])));
    }
    lifecycle.close_for_recording();
    lifecycle.close_for_recording();
    let events = rig.drain();
    let reports: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            crate::runtime::RuntimeEvent::Worker(event) if event.event == "audio_overflow" => {
                Some(event)
            }
            _ => None,
        })
        .collect();
    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0].payload["pending_frames_dropped"], 450);
    assert_eq!(reports[0].state, None);
    assert_eq!(opener.open_streams(), 0);

    // Reusing the lifecycle must not carry the previous recording's losses
    // into a fresh, healthy stream, or retain any discarded pending frames.
    assert!(frames.frames().is_empty());
    frames.set_busy(false);
    assert!(lifecycle.open_for_recording());
    assert!(opener.feed(PipelineEvent::Frame(vec![0.25])));
    assert!(opener.feed(PipelineEvent::Frame(vec![0.75])));
    lifecycle.close_for_recording();
    assert_eq!(frames.frames(), vec![vec![0.25], vec![0.75]]);
    assert!(
        rig.drain().iter().all(|event| {
            matches!(event, RuntimeEvent::Worker(event) if event.event == "audio")
        }),
        "a healthy recording emits no capture diagnostics"
    );
    assert_eq!(opener.open_streams(), 0);
}

#[test]
fn recording_seam_distinguishes_runtime_teardown_from_normal_close() {
    let (_opener, _frames, lifecycle, _rig) = setup("");
    assert!(!lifecycle.stop_requested());
    assert!(lifecycle.open_for_recording());
    lifecycle.close_for_recording();
    assert!(!lifecycle.stop_requested());
    lifecycle.capture_stop()();
    assert!(lifecycle.stop_requested());
    assert!(!lifecycle.open_for_recording());
}

#[test]
fn completed_stop_does_not_run_a_transcription_claim_callback() {
    let (_opener, _frames, lifecycle, _rig) = setup("");
    let mut called = false;
    assert!(lifecycle.begin_transcription(&mut || {
        called = true;
        true
    }));
    assert!(called);
    (lifecycle.capture_stop())();
    called = false;
    assert!(!lifecycle.begin_transcription(&mut || {
        called = true;
        true
    }));
    assert!(!called);
}

#[test]
fn opens_exactly_once_per_recording_and_closes_when_it_ends() {
    let (opener, _frames, lifecycle, _rig) = setup("USB mic");

    assert!(lifecycle.open_for_recording());
    assert_eq!(opener.open_streams(), 1);
    assert!(
        lifecycle.open_for_recording(),
        "already open counts as open"
    );
    assert_eq!(opener.opened(), ["USB mic"], "a duplicate open is ignored");
    lifecycle.close_for_recording();
    assert_eq!(opener.open_streams(), 0, "idle after the recording");

    assert!(lifecycle.open_for_recording());
    lifecycle.close_for_recording();
    assert_eq!(opener.opened(), ["USB mic", "USB mic"]);
    assert_eq!(opener.open_streams(), 0);
    lifecycle.close_for_recording();
    assert_eq!(opener.open_streams(), 0, "closing twice is harmless");
}

#[test]
fn first_frames_and_frames_up_to_close_reach_the_session() {
    let (opener, frames, lifecycle, _rig) = setup("");
    opener.deliver_on_open(vec![1.0]);
    opener.deliver_on_open(vec![2.0]);

    assert!(lifecycle.open_for_recording());
    assert!(opener.feed(PipelineEvent::Frame(vec![3.0])));
    lifecycle.close_for_recording();

    assert_eq!(
        frames.frames(),
        vec![vec![1.0], vec![2.0], vec![3.0]],
        "close must hand over every delivered frame before transcription"
    );
}

#[test]
fn frames_arriving_while_the_session_is_busy_are_not_dropped() {
    let (opener, frames, lifecycle, _rig) = setup("");
    frames.set_busy(true);
    assert!(lifecycle.open_for_recording());
    assert!(opener.feed(PipelineEvent::Frame(vec![1.0])));
    assert!(opener.feed(PipelineEvent::Frame(vec![2.0])));
    wait_until("forwarder delivery attempts", || frames.attempts() >= 2);
    frames.set_busy(false);
    lifecycle.close_for_recording();
    assert_eq!(frames.frames(), vec![vec![1.0], vec![2.0]]);
}

#[test]
fn runtime_stop_closes_the_stream_and_refuses_later_opens() {
    let (opener, _frames, lifecycle, _rig) = setup("USB mic");
    assert!(lifecycle.open_for_recording());
    assert_eq!(opener.open_streams(), 1);

    (lifecycle.capture_stop())();
    assert_eq!(opener.open_streams(), 0, "stop closes immediately");

    assert!(!lifecycle.open_for_recording());
    assert_eq!(opener.opened().len(), 1, "no open after runtime stop");
    assert_eq!(opener.open_streams(), 0);
    lifecycle.close_for_recording();
}

#[test]
fn dropping_the_lifecycle_closes_an_open_stream() {
    let (opener, _frames, lifecycle, _rig) = setup("USB mic");
    assert!(lifecycle.open_for_recording());
    assert_eq!(opener.open_streams(), 1);
    drop(lifecycle);
    assert_eq!(opener.open_streams(), 0);
}

#[test]
fn runtime_stop_during_a_slow_open_closes_the_new_stream() {
    let (opener, _frames, lifecycle, _rig) = setup("");
    let stop = lifecycle.capture_stop();
    opener.on_open(move || stop());

    assert!(!lifecycle.open_for_recording());
    assert_eq!(opener.opened(), [""]);
    assert_eq!(
        opener.open_streams(),
        0,
        "a stop that wins the race closes it"
    );
    assert!(!lifecycle.open_for_recording());
    assert_eq!(opener.opened().len(), 1);
}

#[test]
fn runtime_stop_landing_after_the_install_closes_the_stream_and_reports_no_open() {
    let (opener, _frames, lifecycle, rig) = setup("USB mic");
    let stop = lifecycle.capture_stop();
    // The stream exists and the lifecycle installs it; the stop then lands
    // before the open is reported and the forwarder is spawned.
    opener.after_open(move || stop());

    assert!(
        !lifecycle.open_for_recording(),
        "a stop that lands during the handover must not report a live microphone"
    );
    assert_eq!(opener.open_streams(), 0, "the stream is closed again");
    assert!(
        rig.drain().is_empty(),
        "no status may be published once teardown began"
    );
    lifecycle.close_for_recording();
}

#[test]
fn a_stop_landing_between_the_install_and_the_claim_reports_no_open() {
    let opener = FakeOpener::default();
    let frames = Arc::new(RecordingFrames::default());
    let (lifecycle, rig) = lifecycle_with(&opener, Arc::clone(&frames), "USB mic");
    let stop_cell: Arc<OnceLock<CaptureStop>> = Arc::new(OnceLock::new());
    let stop_for_spawn = Arc::clone(&stop_cell);
    // The spawner runs with the stream already installed and the forwarder
    // about to start: the one window the claim under the slot lock guards,
    // and the one the earlier `is_stopped` check has already waved through.
    let spawner: ThreadSpawner = Arc::new(move |job: ForwarderJob| {
        if let Some(stop) = stop_for_spawn.get() {
            stop();
        }
        std::thread::Builder::new().spawn(job)
    });
    let lifecycle = lifecycle.with_thread_spawner(spawner);
    let _ = stop_cell.set(lifecycle.capture_stop());

    assert!(
        !lifecycle.open_for_recording(),
        "teardown must win the claim, so no recording is announced"
    );
    assert_eq!(opener.open_streams(), 0, "the stream is closed again");
    assert!(
        rig.drain().is_empty(),
        "no status may be published once teardown began"
    );
    lifecycle.close_for_recording();
    assert!(
        frames.frames().is_empty(),
        "a stream closed by teardown delivers no frames"
    );
}

#[test]
fn a_forwarder_that_ended_before_the_claim_is_not_announced_as_a_recording() {
    let opener = FakeOpener::default();
    let frames = Arc::new(RecordingFrames::default());
    let (lifecycle, rig) = lifecycle_with(&opener, Arc::clone(&frames), "USB mic");
    opener.deliver_on_open(vec![0.5]);
    // Queue a terminal device error on the stream as it opens and run the
    // forwarder inline, so by the time the open path claims the stream the
    // forwarder has ended and taken it. The claim and the success report
    // share a single lock hold, so a success can never overwrite that.
    let feeder = opener.clone();
    opener.after_open(move || {
        feeder.feed(PipelineEvent::DeviceError("unplugged".to_owned()));
    });
    let lifecycle = lifecycle.with_thread_spawner(Arc::new(|job: ForwarderJob| {
        job();
        std::thread::Builder::new().spawn(|| {})
    }));

    assert!(
        !lifecycle.open_for_recording(),
        "a forwarder that already ended must not be announced as a live recording"
    );
    assert_eq!(
        opener.open_streams(),
        0,
        "the stream went with the forwarder"
    );
    let events = rig.drain();
    assert_eq!(frames.frames(), [vec![0.5]]);
    assert!(
        events.iter().all(|event| {
            !matches!(event, RuntimeEvent::Worker(event) if event.event == "audio")
        }),
        "an unclaimed stream must not publish a meter reading"
    );
    assert!(
        statuses(&events)
            .iter()
            .all(|(state, _)| state != "audio-recovered" && state != "audio-fallback"),
        "no success status may be published for a capture that already ended"
    );
}

#[test]
fn open_error_keeps_the_device_closed_and_reports_it() {
    let (opener, _frames, lifecycle, rig) = setup("USB mic");
    opener.fail("USB mic", FakeFailure::Error);
    opener.fail("", FakeFailure::Error);

    assert!(!lifecycle.open_for_recording());
    assert_eq!(opener.open_streams(), 0);
    let reported = statuses(&rig.drain());
    assert_eq!(reported.len(), 1);
    assert_eq!(reported[0].0, "error");
    assert_eq!(reported[0].1["reason"], "device_unusable");
    let error = reported[0].1["error"].as_str().unwrap();
    assert!(error.contains("when the next recording starts"), "{error}");
    assert_eq!(rig.effective_device(), "");
    lifecycle.close_for_recording();

    opener.clear_failure("USB mic");
    assert!(lifecycle.open_for_recording(), "the next press retries");
    assert_eq!(opener.open_streams(), 1);
    let reported = statuses(&rig.drain());
    assert_eq!(reported.len(), 1);
    assert_eq!(reported[0].0, "audio-recovered");
    assert_eq!(reported[0].1["audio_device"], "USB mic");
    assert_eq!(rig.effective_device(), "USB mic");
    lifecycle.close_for_recording();
    assert_eq!(opener.opened(), ["USB mic", "", "USB mic"]);
}

#[test]
fn configured_failure_uses_default_for_that_recording_and_retries_next_press() {
    let (opener, _frames, lifecycle, rig) = setup("USB mic");
    opener.fail("USB mic", FakeFailure::Error);

    assert!(lifecycle.open_for_recording());
    assert_eq!(opener.open_streams(), 1);
    lifecycle.close_for_recording();
    let reported = statuses(&rig.drain());
    assert_eq!(reported.len(), 1);
    assert_eq!(reported[0].0, "audio-fallback");
    assert_eq!(reported[0].1["audio_device"], "System default");
    assert_eq!(rig.effective_device(), "System default");

    assert!(lifecycle.open_for_recording());
    lifecycle.close_for_recording();
    assert!(
        statuses(&rig.drain()).is_empty(),
        "fallback is announced once"
    );

    opener.clear_failure("USB mic");
    assert!(lifecycle.open_for_recording());
    lifecycle.close_for_recording();
    let reported = statuses(&rig.drain());
    assert_eq!(reported.len(), 1);
    assert_eq!(reported[0].0, "audio-recovered");
    assert_eq!(reported[0].1["audio_device"], "USB mic");
    assert_eq!(opener.opened(), ["USB mic", "", "USB mic", "", "USB mic"]);
    assert_eq!(opener.open_streams(), 0);
}

#[test]
fn device_error_while_recording_closes_the_device_and_never_reopens() {
    let (opener, _frames, lifecycle, rig) = setup("USB mic");
    assert!(lifecycle.open_for_recording());
    assert!(opener.feed(PipelineEvent::DeviceError("unplugged".to_owned())));

    let mut events = Vec::new();
    wait_until("device error status", || {
        events.extend(rig.drain());
        !statuses(&events).is_empty()
    });
    assert_eq!(
        opener.open_streams(),
        0,
        "the dead stream is closed before the release, so the OS indicator goes off"
    );
    let reported = statuses(&events);
    assert_eq!(reported[0].1["reason"], "device_unusable");
    assert!(reported[0].1["error"]
        .as_str()
        .unwrap()
        .contains("stopped during recording"));
    assert!(stderr_lines(&events)
        .iter()
        .any(|line| line.contains("device error: unplugged")));

    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(opener.opened().len(), 1, "no reopen during the recording");
    lifecycle.close_for_recording();
    assert_eq!(opener.open_streams(), 0);
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(opener.opened().len(), 1, "an idle runtime never reopens");
    assert!(rig.drain().is_empty());
}

#[test]
fn reaching_max_record_closes_the_microphone_until_the_recording_ends() {
    let (opener, frames, lifecycle, rig) = setup("");
    frames.set_capacity(2);
    assert!(lifecycle.open_for_recording());
    for value in [1.0, 2.0, 3.0] {
        let _ = opener.feed(PipelineEvent::Frame(vec![value]));
    }

    let mut events = Vec::new();
    wait_until("cap closes the microphone", || {
        events.extend(rig.drain());
        opener.open_streams() == 0
            && stderr_lines(&events)
                .iter()
                .any(|line| line.contains("max_record_s"))
    });
    assert_eq!(frames.frames(), vec![vec![1.0], vec![2.0]]);
    assert!(
        statuses(&events).is_empty(),
        "reaching the cap is not a device error"
    );
    let meter: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            RuntimeEvent::Worker(event) if event.event == "audio" => Some(event),
            _ => None,
        })
        .collect();
    assert_eq!(meter.first().unwrap().payload["active"], true);
    let cleared = meter.last().unwrap();
    assert_eq!(cleared.state.as_deref(), Some("recording_limit"));
    assert_eq!(cleared.payload["active"], false);
    assert_eq!(cleared.payload["level"], 0.0);

    lifecycle.close_for_recording();
    assert!(
        lifecycle.open_for_recording(),
        "the next recording opens normally"
    );
    lifecycle.close_for_recording();
    assert_eq!(opener.opened().len(), 2);
}

#[test]
fn timed_out_selectors_get_one_retry_and_are_then_skipped() {
    let (opener, _frames, lifecycle, rig) = setup("USB mic");
    opener.fail("USB mic", FakeFailure::Timeout);
    for _ in 0..3 {
        assert!(lifecycle.open_for_recording());
        lifecycle.close_for_recording();
    }
    assert_eq!(opener.opened(), ["USB mic", "", "USB mic", "", ""]);

    opener.fail("", FakeFailure::Timeout);
    assert!(!lifecycle.open_for_recording());
    let retry = statuses(&rig.drain()).pop().unwrap();
    assert!(retry.1["error"]
        .as_str()
        .unwrap()
        .contains("when the next recording starts"));
    assert!(!lifecycle.open_for_recording());
    assert!(!lifecycle.open_for_recording());
    assert_eq!(opener.opened(), ["USB mic", "", "USB mic", "", "", "", ""]);
    let paused = statuses(&rig.drain()).pop().unwrap();
    assert_eq!(paused.1["reason"], "device_unusable");
    assert!(paused.1["error"]
        .as_str()
        .unwrap()
        .contains("Restart the dictation runtime"));
}

#[test]
fn startup_with_missing_configured_input_opens_nothing_and_notes_the_default() {
    let opener = FakeOpener::default();
    opener.missing_at_startup("USB mic");
    let (lifecycle, rig) = lifecycle_with(&opener, Arc::new(RecordingFrames::default()), "USB mic");
    assert_eq!(opener.probed(), ["USB mic", ""]);
    assert!(opener.opened().is_empty());
    let events = rig.drain();
    assert!(statuses(&events).is_empty());
    assert!(stderr_lines(&events)[0].contains("not found at startup"));
    assert_eq!(rig.effective_device(), "System default");

    assert!(lifecycle.open_for_recording());
    lifecycle.close_for_recording();
    assert_eq!(
        statuses(&rig.drain())[0].0,
        "audio-recovered",
        "the configured mic came back before the first press"
    );
}

#[test]
fn startup_without_any_input_starts_and_reports_it_on_press() {
    let opener = FakeOpener::default();
    opener.missing_at_startup("USB mic");
    opener.missing_at_startup("");
    opener.fail("USB mic", FakeFailure::Error);
    opener.fail("", FakeFailure::Error);
    let (lifecycle, rig) = lifecycle_with(&opener, Arc::new(RecordingFrames::default()), "USB mic");

    assert!(opener.opened().is_empty());
    let events = rig.drain();
    let reported = statuses(&events);
    assert_eq!(reported.len(), 1);
    assert_eq!(reported[0].1["reason"], "device_unusable");
    assert!(reported[0].1["error"]
        .as_str()
        .unwrap()
        .contains("No microphone was found"));
    assert!(stderr_lines(&events)[0].contains("no input device found at startup"));
    assert_eq!(rig.effective_device(), "");

    assert!(!lifecycle.open_for_recording());
    assert_eq!(opener.open_streams(), 0);
    assert_eq!(statuses(&rig.drain())[0].1["reason"], "device_unusable");

    opener.clear_failure("");
    assert!(
        lifecycle.open_for_recording(),
        "a device plugged in later works"
    );
    assert_eq!(statuses(&rig.drain())[0].0, "audio-fallback");
    lifecycle.close_for_recording();
}

#[test]
fn slow_open_is_surfaced_on_the_runtime_channel() {
    let (_opener, _frames, lifecycle, rig) = setup("");
    let lifecycle = lifecycle.with_slow_open_warning(Duration::ZERO);
    assert!(lifecycle.open_for_recording());
    lifecycle.close_for_recording();
    assert!(stderr_lines(&rig.drain())
        .iter()
        .any(|line| line.contains("to open") && line.contains("was not captured")));
}

#[test]
fn fast_open_is_silent_on_the_runtime_channel() {
    let (_opener, _frames, lifecycle, rig) = setup("USB mic");
    assert!(lifecycle.open_for_recording());
    lifecycle.close_for_recording();
    assert!(rig.drain().is_empty());
}

#[test]
fn stop_during_a_failing_configured_open_skips_the_fallback_and_stays_silent() {
    let (opener, _frames, lifecycle, rig) = setup("USB mic");
    opener.fail("USB mic", FakeFailure::Error);
    let stop = lifecycle.capture_stop();
    opener.on_open(move || stop());

    assert!(!lifecycle.open_for_recording());
    assert_eq!(
        opener.opened(),
        ["USB mic"],
        "the system default must not be opened after runtime stop"
    );
    assert_eq!(opener.open_streams(), 0);
    assert!(
        rig.drain().is_empty(),
        "no device_unusable status may be published after runtime stop"
    );
}

#[test]
fn forwarder_spawn_failure_marks_capture_unavailable_until_the_next_open() {
    let (opener, _frames, lifecycle, rig) = setup("USB mic");
    let fail_first = Arc::new(AtomicBool::new(true));
    let fail_first_spawner = Arc::clone(&fail_first);
    let spawner: ThreadSpawner = Arc::new(move |job: ForwarderJob| {
        if fail_first_spawner.swap(false, Ordering::SeqCst) {
            Err(std::io::Error::other("no threads left"))
        } else {
            std::thread::Builder::new().spawn(job)
        }
    });
    let lifecycle = lifecycle.with_thread_spawner(spawner);

    assert!(!lifecycle.open_for_recording());
    assert_eq!(opener.open_streams(), 0, "the stream is closed again");
    let reported = statuses(&rig.drain());
    let last = reported.last().expect("spawn failure is reported");
    assert_eq!(last.1["reason"], "device_unusable");
    assert!(last.1["error"]
        .as_str()
        .unwrap()
        .contains("forwarding thread"));

    assert!(lifecycle.open_for_recording());
    let reported = statuses(&rig.drain());
    assert_eq!(
        reported.len(),
        1,
        "the next open announces recovery and clears the banner"
    );
    assert_eq!(reported[0].0, "audio-recovered");
    assert_eq!(reported[0].1["audio_device"], "USB mic");
    lifecycle.close_for_recording();
    assert!(!fail_first.load(Ordering::SeqCst));
}
