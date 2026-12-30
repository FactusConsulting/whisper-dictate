//! Headless-rendering proof that `output_tab` actually applies the
//! Simple/Advanced gating (not just that `setting_visible` is
//! self-consistent) — see `render_test_support` for the technique.

use super::super::render_test_support::{contains_text, rendered_texts_for_tab};
use super::super::test_support::test_app;
use super::*;

fn app_in_mode(mode: SettingsMode) -> WhisperDictateApp {
    let mut app = test_app(AppSettings {
        ui_settings_mode: mode.id().to_owned(),
        ..AppSettings::default()
    });
    app.audio_devices_loaded = true;
    app.settings.update_check = false;
    app.tray.disable();
    app
}

#[test]
fn simple_mode_renders_only_inject_mode() {
    let mut app = app_in_mode(SettingsMode::Simple);
    let texts = rendered_texts_for_tab(&mut app, Tab::Output);

    assert!(contains_text(&texts, "Insert text by"));
    for hidden in [
        "Spoken punctuation",
        "Run a command",
        "Save history",
        "History file",
        "Dictations to keep",
        "Preview history",
        "Open history",
    ] {
        assert!(
            !contains_text(&texts, hidden),
            "'{hidden}' must be hidden in Simple mode, got: {texts:?}"
        );
    }
}

#[test]
fn advanced_mode_renders_every_output_row() {
    let mut app = app_in_mode(SettingsMode::Advanced);
    let texts = rendered_texts_for_tab(&mut app, Tab::Output);

    for visible in [
        "Insert text by",
        "Spoken punctuation",
        "Run a command",
        "Save history",
        "History file",
        "Dictations to keep",
        "Preview history",
        "Open history",
    ] {
        assert!(
            contains_text(&texts, visible),
            "'{visible}' must be visible in Advanced mode, got: {texts:?}"
        );
    }
}

#[test]
fn dependent_output_rows_appear_only_while_they_apply() {
    let mut app = app_in_mode(SettingsMode::Advanced);
    app.settings.history_enabled = false;
    let texts = rendered_texts_for_tab(&mut app, Tab::Output);
    for hidden in [
        "Longest time for the command",
        "History file",
        "Dictations to keep",
    ] {
        assert!(!contains_text(&texts, hidden), "'{hidden}' does not apply");
    }
    // Saved history stays reachable after it is switched off.
    assert!(contains_text(&texts, "Open history"));

    app.settings.command_hook = "notify".to_owned();
    let texts = rendered_texts_for_tab(&mut app, Tab::Output);
    assert!(contains_text(&texts, "Longest time for the command"));
}

#[test]
fn dictionary_and_ducking_details_need_their_switch() {
    for on in [false, true] {
        let mut app = app_in_mode(SettingsMode::Advanced);
        app.settings.dictionary_enabled = on;
        app.settings.audio_ducking = on;
        let texts = rendered_texts_for_tab(&mut app, Tab::Dictionary);
        assert!(contains_text(&texts, "Use the dictionary"));
        for label in [
            "Dictionary file",
            "Most words to send",
            "Most characters to send",
        ] {
            assert_eq!(contains_text(&texts, label), on, "{label}");
        }
        let texts = rendered_texts_for_tab(&mut app, Tab::Quality);
        assert_eq!(
            contains_text(&texts, "Lower other apps while recording"),
            cfg!(windows)
        );
        assert_eq!(
            contains_text(&texts, "Volume of other apps"),
            on && cfg!(windows)
        );
    }
}

#[test]
fn recognition_hints_are_on_the_dictionary_page_even_without_a_dictionary() {
    let mut app = app_in_mode(SettingsMode::Advanced);
    app.settings.dictionary_enabled = false;
    let texts = rendered_texts_for_tab(&mut app, Tab::Dictionary);
    assert!(contains_text(&texts, "Words and context"));
    let texts = rendered_texts_for_tab(&mut app, Tab::Quality);
    assert!(!contains_text(&texts, "Words and context"));
}
