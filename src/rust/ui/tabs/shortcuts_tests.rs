use super::super::render_test_support::{contains_text, rendered_texts_for_tab};
use super::super::test_support::test_app;
use super::*;

fn app(mode: SettingsMode) -> WhisperDictateApp {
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
fn shortcuts_are_on_their_own_page_in_both_modes() {
    for mode in [SettingsMode::Simple, SettingsMode::Advanced] {
        let advanced = mode == SettingsMode::Advanced;
        let texts = rendered_texts_for_tab(&mut app(mode), Tab::Shortcuts);
        for (label, shown) in [
            ("Dictation shortcut", true),
            ("Capture shortcut", true),
            ("Test shortcut", true),
            ("Read-aloud shortcut", true),
            ("Press to start, press to stop", advanced),
            ("Paste last shortcut", advanced && cfg!(windows)),
        ] {
            assert_eq!(
                contains_text(&texts, label),
                shown,
                "{label} {mode:?}: {texts:?}"
            );
        }
        let speech = rendered_texts_for_tab(&mut app(mode), Tab::Speech);
        assert!(!contains_text(&speech, "Dictation shortcut"));
        assert!(!contains_text(&speech, "Read-aloud shortcut"));
    }
}

#[test]
fn read_aloud_states_its_cost_and_shows_voice_and_key_once_it_is_on() {
    for shortcut in ["", "ctrl+alt+r"] {
        let mut app = app(SettingsMode::Simple);
        app.settings.read_selection_hotkey = shortcut.to_owned();
        let texts = rendered_texts_for_tab(&mut app, Tab::Shortcuts);
        assert!(contains_text(
            &texts,
            "paid feature sends selected text to OpenAI"
        ));
        for label in ["AI voice", "Manage OpenAI key"] {
            assert_eq!(contains_text(&texts, label), !shortcut.is_empty());
        }
    }
}

#[test]
fn read_aloud_says_when_local_only_blocks_it() {
    let mut app = app(SettingsMode::Simple);
    app.settings.local_only = true;
    let texts = rendered_texts_for_tab(&mut app, Tab::Shortcuts);
    assert!(contains_text(&texts, "Local-only mode is active"));
}

#[test]
fn a_running_dictation_says_why_the_buttons_are_off() {
    let mut app = app(SettingsMode::Simple);
    app.runtime_state = RuntimeState::Running;
    let texts = rendered_texts_for_tab(&mut app, Tab::Shortcuts);
    assert!(contains_text(&texts, "Stop dictation to capture or test"));
}
