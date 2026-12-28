//! Persistence / dirty-tracking / hidden-pending-edit tests for
//! `set_settings_mode` and the config-load default. Split out of
//! `settings_mode_tests.rs` (that file had grown to 563 lines)
//! see its doc comment for the full module breakdown.

use super::test_support::{test_app, EnvVarGuard};
use super::*;

#[test]
fn missing_config_key_loads_as_advanced() {
    let _lock = crate::test_env_lock::lock_env();
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config.json");
    std::fs::write(&config, "{}").unwrap();
    let _config_guard = EnvVarGuard::set("VOICEPI_CONFIG", &config.to_string_lossy());

    let loaded = config::load_settings().unwrap();
    assert_eq!(loaded.ui_settings_mode, "advanced");
}

#[test]
fn toggling_settings_mode_persists_immediately_without_marking_settings_dirty() {
    let _lock = crate::test_env_lock::lock_env();
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config.json");
    let _config_guard = EnvVarGuard::set("VOICEPI_CONFIG", &config.to_string_lossy());

    let mut app = test_app(AppSettings::default());
    assert!(!app.has_unsaved_settings());

    app.set_settings_mode(SettingsMode::Simple);

    assert_eq!(app.settings.ui_settings_mode, "simple");
    assert_eq!(app.saved_settings.ui_settings_mode, "simple");
    assert!(
        !app.has_unsaved_settings(),
        "toggling settings mode must not mark settings dirty"
    );

    // The preference is written through to disk so it survives a restart.
    let on_disk = config::AppSettings::from_value(
        serde_json::from_str(&std::fs::read_to_string(&config).unwrap()).unwrap(),
    )
    .unwrap();
    assert_eq!(on_disk.ui_settings_mode, "simple");
}

#[test]
fn toggling_settings_mode_leaves_unrelated_pending_edits_uncommitted() {
    let _lock = crate::test_env_lock::lock_env();
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config.json");
    let _config_guard = EnvVarGuard::set("VOICEPI_CONFIG", &config.to_string_lossy());

    let mut app = test_app(AppSettings::default());
    // A genuine unsaved edit the user has not chosen to save yet.
    app.settings.max_chars_per_second = "9".to_owned();
    assert!(app.has_unsaved_settings());

    app.set_settings_mode(SettingsMode::Simple);

    assert!(app.has_unsaved_settings());
    let on_disk = config::AppSettings::from_value(
        serde_json::from_str(&std::fs::read_to_string(&config).unwrap()).unwrap(),
    )
    .unwrap();
    assert_eq!(on_disk.ui_settings_mode, "simple");
    assert_eq!(
        on_disk.max_chars_per_second,
        AppSettings::default().max_chars_per_second
    );
}

#[test]
fn hidden_pending_edit_keys_is_empty_in_advanced_mode() {
    let mut app = test_app(AppSettings::default());
    app.settings.device = "cpu".to_owned();

    assert!(app.hidden_pending_edit_keys().is_empty());
}

#[test]
fn hidden_pending_edit_keys_is_empty_with_no_pending_edits() {
    let app = test_app(AppSettings {
        ui_settings_mode: "simple".to_owned(),
        ..AppSettings::default()
    });

    assert!(app.hidden_pending_edit_keys().is_empty());
}

#[test]
fn hidden_pending_edit_keys_finds_an_edit_to_an_advanced_field() {
    let mut app = test_app(AppSettings {
        ui_settings_mode: "simple".to_owned(),
        ..AppSettings::default()
    });
    // `device` is advanced (hidden in Simple) and now differs from the saved
    // snapshot: a genuine pending edit the user can no longer see.
    app.settings.device = "cpu".to_owned();

    let hidden = app.hidden_pending_edit_keys();

    assert_eq!(hidden, vec!["device".to_owned()]);
}

/// `reset_current_tab_settings` on an advanced-only tab (Dictionary,
/// entirely hidden in Simple mode — so this can only happen from Advanced)
/// records an explicit nullable-clear intent for a field that was ALREADY
/// an empty string in both `settings` and `saved_settings`. The value
/// itself does not change, so the JSON diff `hidden_pending_edit_keys`
/// otherwise relies on sees nothing — but the explicit-clear intent still
/// means the next Save persists a `null` for that key (suppressing any
/// ambient environment-variable fallback), so it must be surfaced as a
/// hidden pending edit once the user switches to Simple mode.
#[test]
fn hidden_pending_edit_keys_finds_an_explicit_clear_with_no_value_diff() {
    let mut app = test_app(AppSettings::default());
    assert_eq!(app.settings.initial_prompt, "");
    assert_eq!(app.saved_settings.initial_prompt, "");
    app.selected_tab = Tab::Dictionary;

    // Only reachable from Advanced mode, since Dictionary is hidden entirely
    // in Simple mode.
    app.reset_current_tab_settings();
    assert_eq!(
        app.settings.initial_prompt, app.saved_settings.initial_prompt,
        "the reset must not itself create a value diff for an already-empty field"
    );

    app.settings.ui_settings_mode = "simple".to_owned();

    let hidden = app.hidden_pending_edit_keys();

    assert!(
        hidden.contains(&"initial_prompt".to_owned()),
        "expected initial_prompt in hidden pending edits, got: {hidden:?}"
    );
}

#[test]
fn hidden_pending_edit_keys_ignores_an_edit_to_an_essential_field() {
    let mut app = test_app(AppSettings {
        ui_settings_mode: "simple".to_owned(),
        ..AppSettings::default()
    });
    // `lang` is essential (visible in Simple), so it is a normal pending edit
    // the user can already see and save — not a "hidden" one.
    app.settings.lang = "da".to_owned();

    assert!(app.hidden_pending_edit_keys().is_empty());
}

/// A pending Post API key edit lives outside the `AppSettings` snapshot
/// (`post_api_key_input` vs `saved_post_api_key_input`, staged for the OS
/// credential store), so it is merged into `hidden_pending_edit_keys` by
/// hand — but under the SAME visibility filter as every other key. The Post
/// tab (and its API-key block) is shown in Simple mode now, so a pending key
/// edit there is ON SCREEN and must not be reported as hidden: warning about
/// an edit the user can see would be noise, and would fire on every Simple
/// switch made while a key is staged.
#[test]
fn hidden_pending_edit_keys_ignores_a_visible_pending_post_api_key_edit() {
    let mut app = test_app(AppSettings {
        ui_settings_mode: "simple".to_owned(),
        ..AppSettings::default()
    });
    app.post_api_key_input = "sk-new-key".to_owned();
    assert!(setting_visible(SettingsMode::Simple, "post_api_key"));

    let hidden = app.hidden_pending_edit_keys();

    assert!(
        hidden.is_empty(),
        "a Simple-visible pending key edit must not be flagged as hidden, got: {hidden:?}"
    );
}

#[test]
fn hidden_pending_edit_keys_ignores_a_saved_post_api_key() {
    let app = test_app(AppSettings {
        ui_settings_mode: "simple".to_owned(),
        ..AppSettings::default()
    });

    assert!(app.hidden_pending_edit_keys().is_empty());
}

#[test]
fn switching_to_simple_with_a_pending_post_api_key_edit_sets_no_status_hint() {
    let _lock = crate::test_env_lock::lock_env();
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config.json");
    let _config_guard = EnvVarGuard::set("VOICEPI_CONFIG", &config.to_string_lossy());

    let mut app = test_app(AppSettings::default());
    app.post_api_key_input = "sk-new-key".to_owned();

    app.set_settings_mode(SettingsMode::Simple);

    // Simple mode shows the Post tab and its API-key block, so the staged
    // key is still on screen — nothing to warn about.
    assert!(
        !app.settings_status.contains("post_api_key"),
        "a visible pending key edit must not raise a hidden-edit hint, got: {:?}",
        app.settings_status
    );
}

#[test]
fn switching_to_simple_with_a_hidden_pending_edit_sets_a_status_hint() {
    let _lock = crate::test_env_lock::lock_env();
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config.json");
    let _config_guard = EnvVarGuard::set("VOICEPI_CONFIG", &config.to_string_lossy());

    let mut app = test_app(AppSettings::default());
    app.settings.device = "cpu".to_owned();

    app.set_settings_mode(SettingsMode::Simple);

    assert!(
        app.settings_status.contains("device"),
        "expected a hint naming the hidden field, got: {:?}",
        app.settings_status
    );
}

#[test]
fn switching_to_simple_without_hidden_pending_edits_leaves_status_untouched() {
    let _lock = crate::test_env_lock::lock_env();
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config.json");
    let _config_guard = EnvVarGuard::set("VOICEPI_CONFIG", &config.to_string_lossy());

    let mut app = test_app(AppSettings::default());
    app.settings_status = "previous status".to_owned();

    app.set_settings_mode(SettingsMode::Simple);

    assert_eq!(app.settings_status, "previous status");
}

/// `set_settings_mode` must persist ONLY `ui_settings_mode` (via
/// `config::set_raw_string_key`, a true raw single-key write), never resave
/// the whole cached `saved_settings` snapshot — otherwise a concurrent
/// external edit (another `wd config set`, or a hand-edited config.json) to
/// any other key would be silently reverted.
#[test]
fn set_settings_mode_preserves_an_external_edit_to_another_key() {
    let _lock = crate::test_env_lock::lock_env();
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config.json");
    let _config_guard = EnvVarGuard::set("VOICEPI_CONFIG", &config.to_string_lossy());

    let mut app = test_app(AppSettings::default());
    app.save_settings();

    // An "external" edit landing on disk after this session's own
    // `saved_settings` snapshot was captured — e.g. a `wd config set lang da`
    // run from another terminal while the GUI is open.
    config::set_value("lang", "da", &config).unwrap();

    app.set_settings_mode(SettingsMode::Simple);

    let on_disk = config::AppSettings::from_value(
        serde_json::from_str(&std::fs::read_to_string(&config).unwrap()).unwrap(),
    )
    .unwrap();
    assert_eq!(
        on_disk.lang, "da",
        "an external edit to an unrelated key must survive a settings-mode toggle"
    );
    assert_eq!(on_disk.ui_settings_mode, "simple");
}

/// `set_settings_mode` used to call `config::set_value`, which
/// builds a full `AppSettings` snapshot and serializes every known
/// setting's typed value -- materializing a schema default for every key
/// missing from a sparse config.json, not just `ui_settings_mode`. Config
/// takes precedence over environment at load time, so a user relying on
/// `VOICEPI_LOCAL_ONLY=1` (with no `local_only` key on disk at all) would
/// have had that override permanently clobbered by a written
/// `"local_only":false` the moment they merely clicked the Simple/Advanced
/// toggle -- a casual, frequent, non-configuration UI action, not an
/// explicit single-key request. The on-disk file must end up with EXACTLY
/// its original keys plus `ui_settings_mode`, nothing else.
#[test]
fn set_settings_mode_does_not_materialize_defaults_into_a_sparse_config() {
    let _lock = crate::test_env_lock::lock_env();
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config.json");
    std::fs::write(&config, r#"{"lang":"da"}"#).unwrap();
    let _config_guard = EnvVarGuard::set("VOICEPI_CONFIG", &config.to_string_lossy());
    let _local_only_guard = EnvVarGuard::set("VOICEPI_LOCAL_ONLY", "1");

    let mut app = test_app(AppSettings::default());

    app.set_settings_mode(SettingsMode::Simple);

    let raw: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&config).unwrap()).unwrap();
    let object = raw.as_object().unwrap();
    let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
    keys.sort();
    assert_eq!(
        keys,
        vec!["lang", "ui_settings_mode"],
        "toggling the mode must write ONLY ui_settings_mode, materializing \
         nothing else into a sparse config -- got keys: {keys:?}",
    );
    assert_eq!(object["lang"], serde_json::json!("da"));
    assert_eq!(object["ui_settings_mode"], serde_json::json!("simple"));
}

/// Same guarantee starting from a config.json that does not exist at all --
/// the toggle must create the file with ONLY `ui_settings_mode`, not a full
/// materialized default snapshot.
#[test]
fn set_settings_mode_does_not_materialize_defaults_into_a_missing_config() {
    let _lock = crate::test_env_lock::lock_env();
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config.json");
    let _config_guard = EnvVarGuard::set("VOICEPI_CONFIG", &config.to_string_lossy());
    let _local_only_guard = EnvVarGuard::set("VOICEPI_LOCAL_ONLY", "1");
    assert!(!config.exists());

    let mut app = test_app(AppSettings::default());

    app.set_settings_mode(SettingsMode::Simple);

    let raw: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&config).unwrap()).unwrap();
    let object = raw.as_object().unwrap();
    let keys: Vec<&str> = object.keys().map(String::as_str).collect();
    assert_eq!(
        keys,
        vec!["ui_settings_mode"],
        "toggling from a missing config must create a file with ONLY \
         ui_settings_mode -- got keys: {keys:?}",
    );
}

/// A foreign/unrecognized key -- not owned by this app
/// at all -- already sitting in config.json must survive the toggle
/// byte-for-value, same as every other key.
#[test]
fn set_settings_mode_preserves_unknown_foreign_keys() {
    let _lock = crate::test_env_lock::lock_env();
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config.json");
    std::fs::write(&config, r#"{"totally_unknown_future_key":"custom-value"}"#).unwrap();
    let _config_guard = EnvVarGuard::set("VOICEPI_CONFIG", &config.to_string_lossy());

    let mut app = test_app(AppSettings::default());

    app.set_settings_mode(SettingsMode::Simple);

    let raw: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&config).unwrap()).unwrap();
    let object = raw.as_object().unwrap();
    assert_eq!(
        object.get("totally_unknown_future_key"),
        Some(&serde_json::json!("custom-value")),
        "a foreign key must survive a settings-mode toggle untouched"
    );
    let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
    keys.sort();
    assert_eq!(keys, vec!["totally_unknown_future_key", "ui_settings_mode"]);
}

/// on a failed write, `saved_settings` must NOT advance — otherwise
/// `has_unsaved_settings` would report clean even though the mode was never
/// actually persisted to disk.
#[test]
fn set_settings_mode_leaves_the_saved_snapshot_stale_when_the_write_fails() {
    let _lock = crate::test_env_lock::lock_env();
    let dir = tempfile::tempdir().unwrap();
    // A directory where the config file is expected forces the read/write to
    // fail with an IO error instead of succeeding.
    let config_as_dir = dir.path().join("config.json");
    std::fs::create_dir(&config_as_dir).unwrap();
    let _config_guard = EnvVarGuard::set("VOICEPI_CONFIG", &config_as_dir.to_string_lossy());

    let mut app = test_app(AppSettings::default());
    assert!(!app.has_unsaved_settings());

    app.set_settings_mode(SettingsMode::Simple);

    // The choice still applies instantly in the UI...
    assert_eq!(app.settings.ui_settings_mode, "simple");
    // ...but the on-disk snapshot was never advanced, so the app correctly
    // keeps reporting an unsaved change rather than looking clean.
    assert_eq!(app.saved_settings.ui_settings_mode, "advanced");
    assert!(app.has_unsaved_settings());
    assert!(
        app.settings_status.contains("Could not save"),
        "expected a save-failure hint, got: {:?}",
        app.settings_status
    );
}

#[test]
fn only_a_new_user_starts_in_simple_mode_and_stays_there() {
    let _lock = crate::test_env_lock::lock_env();
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("new").join("config.json");
    let _config_guard = EnvVarGuard::set("VOICEPI_CONFIG", &config.to_string_lossy());
    let mode = || {
        super::settings_state::startup_settings()
            .unwrap()
            .0
            .ui_settings_mode
    };

    assert_eq!(mode(), "simple");
    // A switch that saves itself must not turn the next launch into Advanced.
    config::set_value("ui_autostart_runtime", "1", &config).unwrap();
    assert_eq!(mode(), "simple");

    // An existing config without a stored mode keeps showing everything.
    std::fs::write(&config, r#"{"lang":"da"}"#).unwrap();
    assert_eq!(mode(), "advanced");
    let kept = std::fs::read_to_string(&config).unwrap();
    assert_eq!(kept, r#"{"lang":"da"}"#);
}

#[test]
fn a_new_user_starts_in_simple_mode_even_if_the_config_cannot_be_written() {
    let _lock = crate::test_env_lock::lock_env();
    let file = tempfile::NamedTempFile::new().unwrap();
    // The parent is a file, so the config directory cannot be created.
    let config = file.path().join("config.json");
    let _config_guard = EnvVarGuard::set("VOICEPI_CONFIG", &config.to_string_lossy());

    let (settings, _) = super::settings_state::startup_settings().unwrap();

    assert_eq!(settings.ui_settings_mode, "simple");
}
