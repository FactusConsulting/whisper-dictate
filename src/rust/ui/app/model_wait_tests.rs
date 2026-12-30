use super::*;
use crate::runtime::RuntimeState;
use crate::ui::render_test_support::painted_texts_after_frames;
use crate::ui::test_support::{test_app, EnvVarGuard};
use std::time::{Duration, Instant};

/// `body` gets an app whose saved local model is a damaged file, so its check
/// runs in the background and then fails.
fn with_damaged_model(body: impl FnOnce(WhisperDictateApp)) {
    let _lock = crate::test_env_lock::lock_env();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().to_string_lossy().into_owned();
    let config = dir.path().join("config.json");
    std::fs::write(&config, r#"{"stt_backend":"whisper","model":"large-v3"}"#).unwrap();
    let _guards = [
        EnvVarGuard::set("LOCALAPPDATA", &path),
        EnvVarGuard::set("XDG_CACHE_HOME", &path),
        EnvVarGuard::set("VOICEPI_CONFIG", &config.to_string_lossy()),
        EnvVarGuard::remove(WHISPER_MODEL_PATH_ENV),
        EnvVarGuard::remove("VOICEPI_STT_BACKEND"),
        EnvVarGuard::remove("VOICEPI_MODEL"),
        EnvVarGuard::remove("VOICEPI_LOCAL_ONLY"),
    ];
    let entry = crate::whisper::model_manager::find("large-v3").unwrap();
    let file = crate::whisper::model_manager::model_path(entry).unwrap();
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    // Large enough that the check is still running when the start asks.
    let file = std::fs::File::create(file).unwrap();
    file.set_len(64 * 1024 * 1024).unwrap();
    let mut app = test_app(AppSettings {
        model: "large-v3".to_owned(),
        ui_autostart_runtime: true,
        ..Default::default()
    });
    app.gpu_total_mb = Some(8192);
    body(app);
}

fn poll_until_started(app: &mut WhisperDictateApp) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while app.waiting_start.is_some() {
        assert!(Instant::now() < deadline, "the model check never finished");
        std::thread::sleep(Duration::from_millis(5));
        app.poll_waiting_start();
    }
}

#[test]
fn start_waits_for_the_model_check_and_then_continues() {
    with_damaged_model(|mut app| {
        app.start_runtime();
        assert_eq!(app.waiting_start, Some(WaitingStart::Start));
        assert!(app.settings_status.contains("Checking the model"));
        assert_eq!(app.last_runtime_error, None);
        assert_eq!(app.display_runtime_state(), RuntimeState::Starting);

        poll_until_started(&mut app);
        // The start went on, and reports what is wrong with the file.
        assert!(app
            .runtime_log
            .contains("[ui] start blocked: large-v3 is not downloaded"));
        assert_eq!(app.runtime_state, RuntimeState::Stopped);
    });
}

#[test]
fn automatic_start_waits_instead_of_giving_up() {
    with_damaged_model(|mut app| {
        app.poll_autostart_runtime();
        app.poll_autostart_runtime();
        assert_eq!(app.waiting_start, Some(WaitingStart::Start));
        assert!(!app.runtime_log.contains("auto-start skipped"));
        poll_until_started(&mut app);
        assert!(app.runtime_log.contains("[ui] start blocked:"));
    });
}

/// Render `app` and click the text that ends with `label`.
fn click(app: &mut WhisperDictateApp, label: &str) {
    let screen = egui::vec2(1400.0, 900.0);
    let at = painted_texts_after_frames(app, screen, 2)
        .into_iter()
        .find(|painted| painted.text.ends_with(label))
        .unwrap_or_else(|| panic!("{label} is not shown"))
        .rect
        .center();
    let ctx = egui::Context::default();
    let mut frame = eframe::Frame::_new_kittest();
    let press = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::default(),
    };
    for events in [
        vec![],
        vec![egui::Event::PointerMoved(at)],
        vec![press(true)],
        vec![press(false)],
    ] {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen)),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| eframe::App::ui(app, ui, &mut frame));
        output.textures_delta.clear();
    }
}

#[test]
fn the_stop_button_cancels_a_waiting_start_in_both_layouts() {
    for compact in [false, true] {
        with_damaged_model(|mut app| {
            app.settings.update_check = false;
            app.saved_settings.ui_autostart_runtime = false;
            app.audio_devices_loaded = true;
            app.tray.disable();
            app.compact_mode = compact;
            // Set directly, so the wait cannot end before the click.
            app.whisper_model_downloads.hold_check_for_tests("large-v3");
            app.start_runtime();
            assert_eq!(app.waiting_start, Some(WaitingStart::Start));

            click(&mut app, "Stop");
            assert_eq!(app.waiting_start, None, "compact: {compact}");
            assert!(app.runtime_log.contains("waiting start cancelled"));
        });
    }
}
