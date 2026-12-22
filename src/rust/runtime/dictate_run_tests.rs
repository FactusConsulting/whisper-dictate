//! Tests for the native terminal dictation driver.

use super::*;

#[test]
fn terminal_validation_applies_language_overrides_before_route_checks() {
    let raw = serde_json::json!({"stt_backend":"whisper", "lang":"da"});
    let err = crate::runtime::settings_snapshot::RuntimeSettingsSnapshot::from_config(
        &raw,
        [("VOICEPI_LANG".to_owned(), "da,en".to_owned())],
    )
    .unwrap_err();
    assert!(err.to_string().contains("lang"));
}

#[test]
fn terminal_capture_exit_is_a_terminal_runtime_event() {
    assert!(terminal_event_ends_runtime(
        &crate::runtime::RuntimeEvent::Exited { code: Some(1) }
    ));
    assert!(!terminal_event_ends_runtime(
        &crate::runtime::RuntimeEvent::Stderr("capture warning".to_owned())
    ));
}

#[test]
fn terminal_driver_closes_injection_gate_before_joining_hotkey_threads() {
    let source = include_str!("dictate_run.rs");
    let gate = source
        .find("runtime_active.store(false")
        .expect("terminal shutdown must close the injection gate");
    let shutdown = source
        .find("handle.shutdown()")
        .expect("terminal shutdown must join hotkey threads");
    assert!(
        gate < shutdown,
        "Ctrl-C/capture failure must suppress late injection before coordinator join"
    );
}
#[test]
fn effective_json_events_honors_cli_config_and_environment() {
    assert!(effective_json_events(true, None));
    assert!(effective_json_events(false, Some("1")));
    assert!(effective_json_events(false, Some(" true ")));
    assert!(!effective_json_events(false, Some("false")));
    assert!(!effective_json_events(false, None));
}

#[test]
fn features_available_matches_cfg() {
    // Pin the gate so a refactor of `cfg!` at the call site is caught.
    assert_eq!(
        features_available(),
        cfg!(all(feature = "rust-hotkeys", feature = "rust-injection"))
    );
}

#[test]
fn production_features_available_matches_cfg() {
    assert_eq!(production_features_available(), cfg!(native_session));
}

#[cfg(not(all(feature = "rust-hotkeys", feature = "rust-injection")))]
#[test]
fn stock_build_returns_actionable_rebuild_message() {
    // The stock build MUST NOT install anything — it should fail fast
    // with a message that names the missing features and the rebuild
    // command. This is the contract callers
    // rely on to distinguish "feature not built" from a runtime
    // failure they should surface.
    let err = handle_dictate_run(DictateRunArgs {
        config: None,
        json_events: false,
        foreground: false,
        env_overrides: Vec::new(),
    })
    .expect_err("stock build must refuse dictate-run");
    let msg = err.to_string();
    assert!(
        msg.contains("rust-hotkeys") && msg.contains("rust-injection"),
        "error must name both required features: {msg}"
    );
    assert!(
        msg.contains("cargo build --features"),
        "error must include the rebuild command: {msg}"
    );
}
