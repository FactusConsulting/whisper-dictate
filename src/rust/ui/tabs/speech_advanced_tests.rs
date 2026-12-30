//! Headless-rendering proof that `core_tab` (the Speech tab) actually applies
//! the Simple/Advanced gating — see `render_test_support` for the technique.
//! Exercise the actual visibility gates, including route-specific fields.

use super::super::render_test_support::{
    contains_text, painted_texts_after_frames, rendered_texts_for_tab,
};
use super::super::test_support::{test_app, EnvVarGuard};
use super::*;

fn app_in_mode(mode: SettingsMode) -> WhisperDictateApp {
    app_in_mode_with_settings(mode, |_| {})
}

/// Like [`app_in_mode`], but lets the caller finish building the
/// `AppSettings` BEFORE it's handed to `test_app` — which clones it into
/// both `settings` AND `saved_settings`. Needed for
/// `desired_local_only`-gated coverage: that helper reads
/// `saved_settings.local_only`, so mutating `app.settings.local_only` on an
/// already-built app (the pattern every other test in this file uses) would
/// silently NOT exercise the "saved setting blocks cloud" case.
fn app_in_mode_with_settings(
    mode: SettingsMode,
    build: impl FnOnce(&mut AppSettings),
) -> WhisperDictateApp {
    let mut settings = AppSettings {
        ui_settings_mode: mode.id().to_owned(),
        ..AppSettings::default()
    };
    build(&mut settings);
    let mut app = test_app(settings);
    app.audio_devices_loaded = true;
    app.settings.update_check = false;
    app.tray.disable();
    app
}

#[test]
fn simple_mode_hides_advanced_only_speech_rows() {
    let mut app = app_in_mode(SettingsMode::Simple);
    app.gpu_total_mb = Some(8192);
    let texts = rendered_texts_for_tab(&mut app, Tab::Speech);

    for hidden in [
        "Device",
        "Server address (URL)",
        "Longest wait for a reply (ms)",
    ] {
        assert!(
            !contains_text(&texts, hidden),
            "'{hidden}' must be hidden in Simple mode, got: {texts:?}"
        );
    }
}

#[test]
fn simple_mode_shows_tasks_and_only_local_controls_for_whisper() {
    let _lock = crate::test_env_lock::lock_env();
    let _path = EnvVarGuard::remove(crate::ui::app::WHISPER_MODEL_PATH_ENV);
    let mut app = app_in_mode(SettingsMode::Simple);
    app.gpu_total_mb = Some(8192);
    let texts = rendered_texts_for_tab(&mut app, Tab::Speech);

    for hidden in [
        "Engine",
        "Provider",
        "Model",
        "API key",
        "Send dictionary keywords",
    ] {
        assert!(
            !contains_text(&texts, hidden),
            "{hidden} is irrelevant to local dictation"
        );
    }
    for visible in [
        "On this computer",
        "Whisper model",
        "Edda – Danish",
        "OpenAI – Accurate",
        "OpenAI – Live",
        "Groq",
        "Custom endpoint",
        "Language",
        "Microphone",
    ] {
        assert!(
            contains_text(&texts, visible),
            "'{visible}' must stay visible in Simple mode, got: {texts:?}"
        );
    }
}

#[test]
fn advanced_mode_shows_only_the_selected_engines_controls() {
    const LOCAL: &[&str] = &[
        "Local Whisper",
        "Whisper model",
        "Whisper model downloads",
        "Device",
    ];
    const CLOUD: &[&str] = &[
        "Provider",
        "Model",
        "Server address (URL)",
        "Longest wait for a reply (ms)",
        "API key",
    ];
    let _lock = crate::test_env_lock::lock_env();
    let _path = EnvVarGuard::remove(crate::ui::app::WHISPER_MODEL_PATH_ENV);
    for (backend, provider, visible, hidden) in [
        ("whisper", "openai", LOCAL, CLOUD),
        ("openai", "openai", CLOUD, LOCAL),
        ("openai", "groq", CLOUD, LOCAL),
        ("openai", "custom", CLOUD, LOCAL),
    ] {
        let mut app = app_in_mode(SettingsMode::Advanced);
        app.gpu_total_mb = Some(8192);
        app.settings.stt_backend = backend.to_owned();
        app.settings.stt_provider = provider.to_owned();
        let texts = rendered_texts_for_tab(&mut app, Tab::Speech);

        for label in visible.iter().chain(&["Engine"]) {
            assert!(
                texts.contains(*label),
                "'{label}' missing for {backend}/{provider}: {texts:?}"
            );
        }
        for label in hidden {
            assert!(
                !texts.contains(*label),
                "'{label}' must be hidden for {backend}/{provider}: {texts:?}"
            );
        }
    }
}

#[test]
fn live_preview_is_shown_only_for_engines_that_have_a_preview() {
    for (backend, provider, model, shown) in [
        ("whisper", "openai", "", true),
        (
            "openai",
            "openai",
            crate::cloud_api::OPENAI_LIVE_MODEL,
            true,
        ),
        ("openai", "openai", OPENAI_STT_MODEL, false),
        ("openai", "groq", "whisper-large-v3-turbo", false),
    ] {
        let mut app = app_in_mode(SettingsMode::Advanced);
        app.settings.stt_backend = backend.to_owned();
        app.settings.stt_provider = provider.to_owned();
        app.settings.stt_model = model.to_owned();
        let texts = rendered_texts_for_tab(&mut app, Tab::Quality);

        assert_eq!(
            contains_text(&texts, "Live preview every (s)"),
            shown,
            "{backend}/{provider}/{model}"
        );
    }
}

#[test]
fn cpu_only_speech_omits_local_model_controls_but_keeps_hosted_options() {
    let mut app = app_in_mode(SettingsMode::Advanced);
    app.gpu_total_mb = None;
    let texts = rendered_texts_for_tab(&mut app, Tab::Speech);

    assert!(!contains_text(&texts, "Whisper model"));
    assert!(!contains_text(&texts, "Device"));
    assert!(contains_text(
        &texts,
        "Local Whisper needs a compatible GPU"
    ));
    assert!(contains_text(&texts, "Speech engine"));
    assert!(!contains_text(&texts, "Provider"));
}

#[test]
fn simple_mode_preserves_a_custom_route_and_directs_edits_to_advanced() {
    let mut app = app_in_mode(SettingsMode::Simple);
    app.settings.stt_backend = "openai".to_owned();
    app.settings.stt_provider = "custom".to_owned();

    app.settings.stt_base_url = "http://localhost:9000/v1".to_owned();
    app.settings.stt_model = "my-model".to_owned();
    let texts = rendered_texts_for_tab(&mut app, Tab::Speech);

    assert!(!contains_text(&texts, "Server address (URL)"));
    assert!(contains_text(&texts, "Switch to Advanced"));
    assert_eq!(app.settings.stt_base_url, "http://localhost:9000/v1");
    assert_eq!(app.settings.stt_model, "my-model");
}

#[test]
fn simple_openai_live_shows_streaming_notice_and_mixed_hints_not_local_controls() {
    let mut app = app_in_mode(SettingsMode::Simple);
    app.gpu_total_mb = Some(8192);
    app.settings.stt_backend = "openai".to_owned();
    app.settings.stt_provider = "openai".to_owned();
    app.settings.stt_model = crate::cloud_api::OPENAI_LIVE_MODEL.to_owned();
    app.settings.lang = "da,en".to_owned();
    let texts = rendered_texts_for_tab(&mut app, Tab::Speech);
    assert!(!contains_text(&texts, "Server address (URL)"));
    assert!(!contains_text(&texts, "Whisper model"));
    for expected in [
        "Danish + English",
        "Send dictionary keywords",
        "streams audio",
        "API key",
    ] {
        assert!(
            contains_text(&texts, expected),
            "missing {expected}: {texts:?}"
        );
    }
}

/// The "config-set" path: `local_only` came from a saved setting (present
/// in both `settings` and `saved_settings`, as it would be after loading a
/// config.json with `"local_only":true`, or after a prior Save). The note
/// must render AND point at the real remedy (Advanced -> System ->
/// Integration).
#[test]
fn local_only_note_renders_in_simple_when_the_saved_setting_blocks_cloud() {
    let mut app = app_in_mode_with_settings(SettingsMode::Simple, |settings| {
        settings.stt_backend = "openai".to_owned();
        settings.local_only = true;
    });

    let texts = rendered_texts_for_tab(&mut app, Tab::Speech);

    assert!(
        contains_text(&texts, "Local-only mode blocks cloud speech recognition"),
        "expected the local-only note, got: {texts:?}"
    );
    assert!(
        contains_text(&texts, "System"),
        "a setting-sourced block should point at System -> Integration, got: {texts:?}"
    );
}

/// The "ambient environment" path. No `local_only` key
/// on disk at all (`settings.local_only` and `saved_settings.local_only`
/// both stay `false`), but `VOICEPI_LOCAL_ONLY=1` is set in the real
/// process environment -- `desired_local_only()` (and the runtime) already
/// treat cloud STT as blocked here, so the note must still render, worded
/// for the environment rather than the (in this case unreachable AND
/// useless) Settings toggle.
#[test]
fn local_only_note_renders_in_simple_when_an_ambient_env_override_blocks_cloud() {
    let _lock = crate::test_env_lock::lock_env();
    let _guard = EnvVarGuard::set("VOICEPI_LOCAL_ONLY", "1");

    let mut app = app_in_mode(SettingsMode::Simple);
    app.settings.stt_backend = "openai".to_owned();
    assert!(!app.settings.local_only);
    assert!(!app.saved_settings.local_only);

    let texts = rendered_texts_for_tab(&mut app, Tab::Speech);

    assert!(
        contains_text(&texts, "Local-only mode blocks cloud speech recognition"),
        "expected the local-only note, got: {texts:?}"
    );
    assert!(
        contains_text(&texts, "VOICEPI_LOCAL_ONLY"),
        "an env-sourced block must name VOICEPI_LOCAL_ONLY rather than point \
         at the hidden (and here useless) Settings toggle, got: {texts:?}"
    );
}

/// CI-caught flake (`cargo test --tests`, where every test shares one
/// process, unlike `nextest`'s per-test process): the note's visibility
/// depends on `desired_local_only()`, which reads the REAL
/// `VOICEPI_LOCAL_ONLY` process env var — so without its own lock, this
/// test could observe the ambient-override test above mid-mutation on
/// another thread and see the note when it doesn't expect one. Hold the
/// same crate-wide `ENV_TEST_LOCK` every env-touching test in this repo
/// uses (see `test_env_lock`'s module docs) and explicitly force the var
/// unset, rather than merely hoping the host environment doesn't have it
/// set.
#[test]
fn local_only_note_absent_when_cloud_is_not_blocked() {
    let _lock = crate::test_env_lock::lock_env();
    let _env_guard = EnvVarGuard::remove("VOICEPI_LOCAL_ONLY");

    let mut app = app_in_mode(SettingsMode::Simple);
    app.settings.stt_backend = "openai".to_owned();
    app.settings.local_only = false;

    let texts = rendered_texts_for_tab(&mut app, Tab::Speech);

    assert!(!contains_text(
        &texts,
        "Local-only mode blocks cloud speech recognition"
    ));
}

#[test]
fn the_page_goes_from_microphone_to_engine_to_its_settings_to_language() {
    let _lock = crate::test_env_lock::lock_env();
    let _path = EnvVarGuard::remove(crate::ui::app::WHISPER_MODEL_PATH_ENV);
    for (backend, setting) in [("openai", "API key"), ("whisper", "Whisper model")] {
        for mode in [SettingsMode::Simple, SettingsMode::Advanced] {
            let mut app = app_in_mode(mode);
            app.gpu_total_mb = Some(8192);
            app.settings.stt_backend = backend.to_owned();
            app.selected_tab = Tab::Speech;
            let painted = painted_texts_after_frames(&mut app, egui::vec2(1400.0, 5_000.0), 2);
            let top = |label: &str| {
                painted
                    .iter()
                    .find(|painted| painted.text == label)
                    .unwrap_or_else(|| panic!("{label} is missing"))
                    .rect
                    .top()
            };
            let order = ["Microphone", "Speech engine", setting, "Spoken language"].map(top);
            assert!(order.is_sorted(), "{backend} {mode:?}: {order:?}");
        }
    }
}
