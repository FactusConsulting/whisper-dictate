use super::super::super::render_test_support::{contains_text, rendered_texts_for_tab};
use super::super::super::test_support::test_app;
use super::*;

fn completed(stdout: String, error: Option<&str>) -> BackgroundTaskResult {
    BackgroundTaskResult {
        label: CALIBRATE_MICROPHONE_LABEL,
        command: "calibrate".to_owned(),
        stdout,
        stderr: String::new(),
        success: error.is_none(),
        code: None,
        error: error.map(str::to_owned),
    }
}

/// A real report for speech of `level` over a floor of `noise`.
fn report(noise: f32, level: f32) -> String {
    let mut samples = vec![noise; 480 * 8];
    samples[480 * 4..].fill(level);
    serde_json::to_string(&crate::calibration::analyze(&samples).unwrap()).unwrap()
}

fn strict_app() -> WhisperDictateApp {
    let mut app = test_app(AppSettings {
        min_input_dbfs: "-30".to_owned(),
        min_snr_db: "20".to_owned(),
        ..AppSettings::default()
    });
    app.audio_devices_loaded = true;
    app.settings.update_check = false;
    app.tray.disable();
    app
}

#[test]
fn a_loud_sample_never_makes_the_levels_stricter_than_the_defaults() {
    let mut app = strict_app();
    app.apply_mic_calibration(&completed(report(0.001, 0.2), None));

    let defaults = AppSettings::default();
    assert_eq!(app.settings.min_input_dbfs, defaults.min_input_dbfs);
    assert_eq!(app.settings.min_snr_db, defaults.min_snr_db);
    assert!(app.mic_calibration.as_ref().unwrap().ok);
    assert!(app.has_unsaved_settings(), "nothing is saved by itself");
}

#[test]
fn a_quiet_microphone_gets_a_lower_level() {
    let mut app = strict_app();
    app.apply_mic_calibration(&completed(report(0.0002, 0.006), None));

    let level: f64 = app.settings.min_input_dbfs.parse().unwrap();
    assert!((-65.0..-55.0).contains(&level), "{level}");
    let result = app.mic_calibration.unwrap();
    assert!(result.ok);
    assert!(result.message.contains("quiet"), "{}", result.message);
}

#[test]
fn unusable_audio_and_errors_change_nothing() {
    for result in [
        completed(report(0.0005, 0.0005), None),
        completed(String::new(), Some("no such microphone")),
        completed("not json".to_owned(), None),
    ] {
        let mut app = strict_app();
        app.apply_mic_calibration(&result);
        assert_eq!(app.settings.min_input_dbfs, "-30");
        assert_eq!(app.settings.min_snr_db, "20");
        assert!(!app.mic_calibration.unwrap().ok);
    }
}

#[test]
fn the_quality_page_shows_the_button_and_the_result() {
    let mut app = strict_app();
    let texts = rendered_texts_for_tab(&mut app, Tab::Quality);
    assert!(contains_text(&texts, "Calibrate microphone"));

    app.apply_mic_calibration(&completed(String::new(), Some("no such microphone")));
    let texts = rendered_texts_for_tab(&mut app, Tab::Quality);
    assert!(contains_text(&texts, "no such microphone"));
}
