use super::*;

#[test]
fn audio_loss_notice_is_orthogonal_to_recording_and_capture_health() {
    let mut app = test_app(AppSettings::default());
    app.pipeline_stage = Some("recording");
    app.pipeline_preview = Some("spoken preview".to_owned());
    app.handle_worker_event(&WorkerEvent {
        event: "audio_overflow".to_owned(),
        state: None,
        payload: json!({"capture_chunks_dropped": 2, "pipeline_events_dropped": 3, "pending_frames_dropped": 5}),
    });
    assert_eq!(app.pipeline_stage, Some("recording"));
    assert_eq!(app.pipeline_preview.as_deref(), Some("spoken preview"));
    assert_eq!(app.runtime_state, crate::runtime::RuntimeState::Stopped);
}

#[test]
fn audio_recovery_keeps_an_unrelated_injection_error_and_live_preview() {
    let mut app = test_app(AppSettings::default());
    app.device_error = Some("old microphone failure".to_owned());
    app.last_runtime_error = Some("new injection failure".to_owned());
    app.last_injection_failed = true;
    app.pipeline_stage = Some("recording");
    app.pipeline_preview = Some("live words".to_owned());
    app.last_worker_status_state = "recording".to_owned();
    app.update_worker_status(&WorkerEvent {
        event: "status".to_owned(),
        state: Some("audio-recovered".to_owned()),
        payload: json!({"audio_device": "USB mic"}),
    });
    assert!(app.device_error.is_none());
    assert_eq!(
        app.last_runtime_error.as_deref(),
        Some("new injection failure")
    );
    assert!(app.last_injection_failed);
    assert_eq!(app.pipeline_stage, Some("recording"));
    assert_eq!(app.pipeline_preview.as_deref(), Some("live words"));
    assert_eq!(app.last_worker_status_state, "recording");
    assert!(app.audio_capture_active);
}

#[test]
fn audio_recovery_clears_only_the_matching_device_error() {
    let mut app = test_app(AppSettings::default());
    app.device_error = Some("microphone failure".to_owned());
    app.last_runtime_error = app.device_error.clone();
    app.last_injection_failed = true;
    app.update_worker_status(&WorkerEvent {
        event: "status".to_owned(),
        state: Some("audio-recovered".to_owned()),
        payload: json!({"audio_device": "USB mic"}),
    });
    assert!(app.device_error.is_none());
    assert!(app.last_runtime_error.is_none());
    assert!(!app.last_injection_failed);
}

#[test]
fn device_error_notification_keeps_the_utterance_phase_and_error_revision() {
    let mut app = test_app(AppSettings::default());
    app.pipeline_stage = Some("recording");
    app.audio_capture_active = true;
    app.audio_capture_opening = true;
    app.runtime_error_revision = 7;
    app.update_worker_status(&WorkerEvent {
        event: "status".to_owned(),
        state: Some("error".to_owned()),
        payload: json!({"reason": "device_unusable", "error": "cannot open"}),
    });
    assert_eq!(app.device_error.as_deref(), Some("cannot open"));
    assert_eq!(app.pipeline_stage, Some("recording"));
    assert_eq!(app.runtime_error_revision, 7);
    assert!(!app.audio_capture_active);
    assert!(!app.audio_capture_opening);
}

#[test]
fn runtime_started_event_records_the_actual_installed_hotkey() {
    let mut app = test_app(AppSettings::default());
    app.audio_devices_loaded = true;
    app.settings.update_check = false;
    app.tray.disable();
    app.supervisor.send_event_for_tests(RuntimeEvent::Started {
        command: "native-rust".to_owned(),
        hotkey_driver: "win_registerhotkey".to_owned(),
        hotkey_chord: "pause".to_owned(),
    });

    let ctx = egui::Context::default();
    let mut frame = eframe::Frame::_new_kittest();
    eframe::App::logic(&mut app, &ctx, &mut frame);

    assert_eq!(
        app.installed_hotkey,
        Some(InstalledHotkeyStatus {
            chord: "pause".to_owned(),
            driver: "win_registerhotkey".to_owned(),
        })
    );
}

#[test]
fn recoverable_runtime_error_preserves_the_installed_hotkey_status() {
    let mut app = test_app(AppSettings::default());
    app.audio_devices_loaded = true;
    app.settings.update_check = false;
    app.tray.disable();
    app.supervisor.send_event_for_tests(RuntimeEvent::Started {
        command: "native-rust".to_owned(),
        hotkey_driver: "win_registerhotkey".to_owned(),
        hotkey_chord: "pause".to_owned(),
    });

    let ctx = egui::Context::default();
    let mut frame = eframe::Frame::_new_kittest();
    eframe::App::logic(&mut app, &ctx, &mut frame);
    app.supervisor
        .send_event_for_tests(RuntimeEvent::Error("transcription failed".to_owned()));
    eframe::App::logic(&mut app, &ctx, &mut frame);

    assert_eq!(
        app.installed_hotkey,
        Some(InstalledHotkeyStatus {
            chord: "pause".to_owned(),
            driver: "win_registerhotkey".to_owned(),
        })
    );
    assert_eq!(
        app.last_runtime_error.as_deref(),
        Some("transcription failed")
    );
}

#[test]
fn utterance_event_populates_status_surface_preview_and_target() {
    let mut app = test_app(AppSettings::default());
    app.handle_worker_event(&WorkerEvent {
        event: "utterance".to_owned(),
        state: None,
        payload: json!({
            "text": "\nhello from the floating surface\n",
            "profile": "terminal",
            "target_title": "PowerShell",
            "target_process": "pwsh.exe",
            "target_id": "42",
            "inject_mode": "paste"
        }),
    });

    assert_eq!(
        app.last_transcript.as_deref(),
        Some("\nhello from the floating surface\n")
    );
    assert_eq!(app.active_profile.as_deref(), Some("terminal"));
    assert_eq!(app.last_target_title, "PowerShell");
    assert_eq!(app.last_target_process, "pwsh.exe");
    assert_eq!(app.last_target_id, "42");
    assert_eq!(app.last_inject_mode.as_deref(), Some("paste"));
}

#[test]
fn profile_status_updates_target_before_recording() {
    let mut app = test_app(AppSettings::default());
    app.update_worker_status(&WorkerEvent {
        event: "status".to_owned(),
        state: Some("profile".to_owned()),
        payload: json!({
            "active_profile": "terminal",
            "target_title": "PowerShell",
            "target_process": "pwsh.exe",
            "target_id": "42"
        }),
    });

    assert_eq!(app.active_profile.as_deref(), Some("terminal"));
    assert_eq!(app.active_target_title, "PowerShell");
    assert_eq!(app.active_target_process, "pwsh.exe");
    assert_eq!(app.active_target_id, "42");
    assert!(app.last_target_title.is_empty());
}

#[test]
fn worker_error_is_visible_until_ready() {
    let mut app = test_app(AppSettings::default());
    app.update_worker_status(&WorkerEvent {
        event: "status".to_owned(),
        state: Some("error".to_owned()),
        payload: json!({"error": "microphone unavailable"}),
    });
    assert_eq!(
        app.last_runtime_error.as_deref(),
        Some("microphone unavailable")
    );

    app.update_worker_status(&WorkerEvent {
        event: "status".to_owned(),
        state: Some("ready".to_owned()),
        payload: json!({}),
    });
    assert!(app.last_runtime_error.is_none());
}

#[test]
fn gpu_memory_no_text_error_remains_visible_through_ready() {
    let mut app = test_app(AppSettings::default());
    let error = crate::model_capacity::GpuMemoryShortfall {
        required_mib: 4352,
        free_mib: 1024,
    }
    .to_string();
    app.update_worker_status(&WorkerEvent {
        event: "status".to_owned(),
        state: Some("no_text".to_owned()),
        payload: json!({"reason": "insufficient_gpu_memory", "error": &error}),
    });
    app.update_worker_status(&WorkerEvent {
        event: "status".to_owned(),
        state: Some("ready".to_owned()),
        payload: json!({}),
    });

    assert_eq!(app.last_runtime_error.as_deref(), Some(error.as_str()));
}

#[test]
fn failed_transcription_shows_a_readable_status_through_ready() {
    let mut app = test_app(AppSettings::default());
    for (state, payload) in [
        (
            "no_text",
            json!({"reason": "transcription_failed", "error": "cloud transcription failed: HTTP 401"}),
        ),
        ("ready", json!({})),
    ] {
        app.update_worker_status(&WorkerEvent {
            event: "status".to_owned(),
            state: Some(state.to_owned()),
            payload,
        });
    }

    assert_eq!(
        app.last_runtime_error.as_deref(),
        Some("API key rejected.\nCheck the key in Speech settings.")
    );
}

#[test]
fn injection_error_survives_the_following_ready_event() {
    let mut app = test_app(AppSettings::default());
    app.handle_worker_event(&WorkerEvent {
        event: "utterance".to_owned(),
        state: None,
        payload: json!({
            "text": "hello",
            "inject_error": "target rejected input"
        }),
    });
    app.update_worker_status(&WorkerEvent {
        event: "status".to_owned(),
        state: Some("ready".to_owned()),
        payload: json!({}),
    });

    assert_eq!(
        app.last_runtime_error.as_deref(),
        Some("target rejected input")
    );
    assert!(app.last_injection_failed);
}

#[test]
fn empty_profile_status_clears_the_previous_profile() {
    let mut app = test_app(AppSettings::default());
    app.update_worker_status(&WorkerEvent {
        event: "status".to_owned(),
        state: Some("profile".to_owned()),
        payload: json!({"active_profile": "terminal"}),
    });
    assert_eq!(app.active_profile.as_deref(), Some("terminal"));

    app.update_worker_status(&WorkerEvent {
        event: "status".to_owned(),
        state: Some("profile".to_owned()),
        payload: json!({"active_profile": ""}),
    });

    assert!(app.active_profile.is_none());
}

#[test]
fn post_mode_changed_reconciles_both_snapshots_and_keeps_pending_edits() {
    // the runtime's mode shortcut
    // persists a new post_mode behind the UI's back. Reconciling only
    // the post_mode field keeps unrelated pending edits intact while
    // preventing an unrelated later Save from reverting the change.
    let mut app = test_app(AppSettings::default());
    app.settings.post_mode = "raw".to_owned();
    app.saved_settings.post_mode = "raw".to_owned();
    app.settings.history_enabled = false;
    app.handle_worker_event(&WorkerEvent {
        event: "post_mode_changed".to_owned(),
        state: None,
        payload: json!({"mode": "clean"}),
    });
    assert_eq!(app.settings.post_mode, "clean");
    assert_eq!(app.saved_settings.post_mode, "clean");
    assert!(!app.settings.history_enabled, "pending edits survive");
    // A blank payload must not blank the field.
    app.handle_worker_event(&WorkerEvent {
        event: "post_mode_changed".to_owned(),
        state: None,
        payload: json!({"mode": "   "}),
    });
    assert_eq!(app.settings.post_mode, "clean");
}

#[test]
fn post_mode_changed_preserves_a_dirty_post_mode_edit() {
    // a delayed worker event must not erase
    // an unsaved post_mode edit the user is typing. The live value keeps
    // the dirty edit; only the saved baseline advances to the persisted
    // runtime value.
    let mut app = test_app(AppSettings::default());
    app.settings.post_mode = "terminal".to_owned();
    app.saved_settings.post_mode = "raw".to_owned();
    app.handle_worker_event(&WorkerEvent {
        event: "post_mode_changed".to_owned(),
        state: None,
        payload: json!({"mode": "clean"}),
    });
    assert_eq!(app.settings.post_mode, "terminal");
    assert_eq!(app.saved_settings.post_mode, "clean");
}

/// The runtime writes the totals; the window reads them when a dictation ends.
#[test]
fn the_minutes_are_refreshed_after_finished_and_cancelled_recordings() {
    let _lock = crate::test_env_lock::lock_env();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().to_string_lossy().into_owned();
    let _guards = ["APPDATA", "XDG_STATE_HOME"].map(|name| EnvVarGuard::set(name, &path));
    let mut app = test_app(AppSettings::default());
    for (state, total) in [("ready", 30.0), ("cancelled", 60.0)] {
        crate::usage::record(&crate::usage::default_path(), "openai-live", 30.0);
        app.update_worker_status(&WorkerEvent {
            event: "status".to_owned(),
            state: Some(state.to_owned()),
            payload: serde_json::json!({}),
        });
        assert_eq!(app.usage["openai-live"], total, "{state}");
    }
}
