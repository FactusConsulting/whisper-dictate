use super::*;
use crate::ui::test_support::{test_app, EnvVarGuard};

fn press() -> Press {
    Press {
        at: Instant::now(),
        #[cfg(windows)]
        foreground: 0,
    }
}

fn listening_app() -> (WhisperDictateApp, Sender<Result<Press>>, Receiver<()>) {
    let mut app = test_app(AppSettings {
        read_selection_hotkey: "ctrl+shift+f7".into(),
        local_only: false,
        ..Default::default()
    });
    let (tx, events) = bounded(2);
    let (shutdown, stopping) = bounded(1);
    app.read_selection.native.configured = app.saved_settings.read_selection_hotkey.clone();
    app.read_selection.native.listener = Some(Listener {
        events,
        _stop: shutdown,
    });
    (app, tx, stopping)
}

fn reading(app: &mut WhisperDictateApp) -> (Sender<Progress>, Arc<AtomicBool>) {
    let (tx, updates) = bounded(2);
    let stop = Arc::new(AtomicBool::new(false));
    app.read_selection.native.job = Some(Job {
        stop: Arc::clone(&stop),
        updates,
        deadline: Instant::now() + Duration::from_secs(3),
    });
    app.read_selection.status = Some("Reading selection. Press the shortcut again to stop.");
    (tx, stop)
}

#[test]
fn empty_binary_and_oversized_selections_cannot_reach_speech() {
    for value in ["", " \t\n", "word\0hidden"] {
        assert_eq!(selection_allowed(value), Err(NO_SELECTION));
    }
    let mut text = "ø".repeat(MAX_CHARS);
    assert_eq!(selection_allowed(&text), Ok(()));
    text.push('a');
    assert!(selection_allowed(&text).is_err());
}

#[test]
fn local_only_cancels_an_active_request_before_key_or_selection_access() {
    let (mut app, _tx, stopping) = listening_app();
    let (_progress, stop) = reading(&mut app);
    app.settings.local_only = true;
    app.poll_read_selection(&egui::Context::default());
    assert!(stop.load(Ordering::Acquire));
    assert_eq!(stopping.try_recv(), Err(TryRecvError::Disconnected));
    assert_eq!(app.read_selection.status(), Some(LOCAL_ONLY));
}

#[test]
fn second_press_cancels_even_if_the_worker_just_disconnected() {
    let (mut app, tx, _stopping) = listening_app();
    let (progress, stop) = reading(&mut app);
    drop(progress);
    let state = &mut app.read_selection.native;
    tx.send(Ok(press())).unwrap();
    assert!(matches!(state.next_press(), Err(STOPPED)));
    assert!(stop.load(Ordering::Acquire));
    tx.send(Ok(press())).unwrap();
    tx.send(Ok(press())).unwrap();
    assert!(matches!(state.next_press(), Err(STOPPED)));
    assert!(matches!(state.next_press(), Ok(None)));
}

#[test]
fn stop_wins_over_queued_completion_and_consumes_repeat() {
    let _lock = crate::test_env_lock::lock_env();
    let _env = EnvVarGuard::remove("VOICEPI_LOCAL_ONLY");
    let (mut app, tx, _stopping) = listening_app();
    let (progress, stop) = reading(&mut app);
    progress.send(Progress::Done(Ok(()))).unwrap();
    tx.send(Ok(press())).unwrap();
    tx.send(Ok(press())).unwrap();
    let ctx = egui::Context::default();
    app.poll_read_selection(&ctx);
    assert!(stop.load(Ordering::Acquire));
    assert_eq!(app.read_selection.status(), Some(STOPPED));
    app.poll_read_selection(&ctx);
    assert_eq!(app.read_selection.status(), Some(STOPPED));
    assert!(app.read_selection.native.job.is_none());
}

#[test]
fn capture_or_disabling_shortcut_releases_binding_and_clears_reading_status() {
    for capture in [false, true] {
        let (mut app, tx, stopping) = listening_app();
        let (_progress, stop) = reading(&mut app);
        tx.send(Ok(press())).unwrap();
        if capture {
            app.hotkey_capture.start();
        } else {
            app.saved_settings.read_selection_hotkey = "  ".into();
        }
        app.poll_read_selection(&egui::Context::default());
        assert!(stop.load(Ordering::Acquire));
        assert_eq!(stopping.try_recv(), Err(TryRecvError::Disconnected));
        assert_eq!(app.read_selection.status(), None);
    }
}

#[test]
fn rejected_rebind_drops_old_shortcut_and_pending_press() {
    let _lock = crate::test_env_lock::lock_env();
    let _env = EnvVarGuard::remove("VOICEPI_LOCAL_ONLY");
    let (mut app, tx, stopping) = listening_app();
    let (_progress, stop) = reading(&mut app);
    tx.send(Ok(press())).unwrap();
    app.saved_settings.read_selection_hotkey = "ctrl+v".into();
    app.poll_read_selection(&egui::Context::default());
    assert!(stop.load(Ordering::Acquire));
    assert_eq!(stopping.try_recv(), Err(TryRecvError::Disconnected));
    assert_eq!(app.read_selection.status(), Some(UNAVAILABLE));
}

#[test]
fn running_sided_ptt_still_owns_the_chord_until_restart() {
    let _lock = crate::test_env_lock::lock_env();
    let _env = EnvVarGuard::remove("VOICEPI_LOCAL_ONLY");
    let (mut app, tx, _stopping) = listening_app();
    app.runtime_state = crate::runtime::RuntimeState::Running;
    app.applied_settings.key = "SHIFT_R+Ctrl_L+F7".into();
    tx.send(Ok(press())).unwrap();
    app.poll_read_selection(&egui::Context::default());
    assert_eq!(
        app.read_selection.status(),
        Some("Restart dictation before using this read-aloud shortcut.")
    );
    assert!(app.read_selection.native.job.is_none());
}

#[test]
fn listener_failure_stops_playback_and_preserves_the_reason() {
    let _lock = crate::test_env_lock::lock_env();
    let _env = EnvVarGuard::remove("VOICEPI_LOCAL_ONLY");
    for failure in [Some("Shortcut lost"), None] {
        let (mut app, tx, stopping) = listening_app();
        let (_progress, stop) = reading(&mut app);
        if let Some(message) = failure {
            tx.send(Err(message)).unwrap();
        }
        drop(tx);
        app.poll_read_selection(&egui::Context::default());
        assert!(stop.load(Ordering::Acquire));
        assert_eq!(stopping.try_recv(), Err(TryRecvError::Disconnected));
        assert_eq!(
            app.read_selection.status(),
            Some(failure.unwrap_or(UNAVAILABLE))
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn listener_reports_invalid_chord_instead_of_silently_exiting() {
    let listener = Listener::start("ctrl++f7", &egui::Context::default()).unwrap();
    assert!(matches!(
        listener.events.recv_timeout(Duration::from_secs(5)),
        Ok(Err(UNAVAILABLE))
    ));
}

#[test]
fn cancelled_press_is_rejected_before_accessibility_lookup() {
    let (tx, _updates) = bounded(2);
    assert_eq!(
        read(press(), "", Arc::new(AtomicBool::new(true)), &tx),
        Err(STOPPED)
    );
}

#[test]
fn delayed_press_expires_in_worker_and_reports_failure_to_ui() {
    let _lock = crate::test_env_lock::lock_env();
    let _env = EnvVarGuard::remove("VOICEPI_LOCAL_ONLY");
    let (mut app, tx, _stopping) = listening_app();
    let mut delayed = press();
    delayed.at -= Duration::from_secs(1);
    tx.send(Ok(delayed)).unwrap();
    let ctx = egui::Context::default();
    app.poll_read_selection(&ctx);
    let job = app.read_selection.native.job.as_ref().unwrap();
    // Wait for the worker without consuming the controller's completion message.
    let deadline = Instant::now() + Duration::from_secs(5);
    while job.updates.is_empty() {
        let mut pending = crossbeam_channel::Select::new();
        pending.recv(&job.updates);
        pending.ready_deadline(deadline).unwrap();
        assert!(
            Instant::now() < deadline,
            "worker exited without completion"
        );
    }
    app.poll_read_selection(&ctx);
    assert_eq!(app.read_selection.status(), Some(STALE));
    assert!(app.read_selection.native.job.is_none());
}

#[test]
fn speaking_extends_selection_deadline_and_completion_clears_status() {
    let _lock = crate::test_env_lock::lock_env();
    let _env = EnvVarGuard::remove("VOICEPI_LOCAL_ONLY");
    let (mut app, _tx, _stopping) = listening_app();
    let (progress, stop) = reading(&mut app);
    app.read_selection.native.job.as_mut().unwrap().deadline = Instant::now();
    progress.send(Progress::Speaking).unwrap();
    let ctx = egui::Context::default();
    app.poll_read_selection(&ctx);
    assert!(!stop.load(Ordering::Acquire));
    progress.send(Progress::Done(Ok(()))).unwrap();
    drop(progress);
    app.poll_read_selection(&ctx);
    assert_eq!(app.read_selection.status(), None);
    assert!(app.read_selection.native.job.is_none());
}

#[test]
fn selection_timeout_and_lost_worker_have_distinct_errors_and_cancel_the_job() {
    let _lock = crate::test_env_lock::lock_env();
    let _env = EnvVarGuard::remove("VOICEPI_LOCAL_ONLY");
    let (mut app, _tx, _stopping) = listening_app();
    let ctx = egui::Context::default();
    let (_progress, timed_out) = reading(&mut app);
    app.read_selection.native.job.as_mut().unwrap().deadline = Instant::now();
    app.poll_read_selection(&ctx);
    assert_eq!(
        app.read_selection.status(),
        Some("Reading the selection timed out.")
    );
    assert!(timed_out.load(Ordering::Acquire));

    let (progress, disconnected) = reading(&mut app);
    drop(progress);
    app.poll_read_selection(&ctx);
    assert_eq!(app.read_selection.status(), Some(WORKER_ERROR));
    assert!(disconnected.load(Ordering::Acquire));
}
