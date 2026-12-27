use super::*;

#[test]
fn numeric_snapshot_normalizes_both_typed_settings_and_boundary_values() {
    let snapshot = RuntimeSettingsSnapshot::from_pairs([
        ("VOICEPI_RELEASE_TAIL_MS".to_owned(), "60000".to_owned()),
        ("VOICEPI_TARGET_DBFS".to_owned(), "NaN".to_owned()),
    ])
    .unwrap();
    assert_eq!(snapshot.settings().release_tail_ms, "200");
    assert_eq!(snapshot.value("VOICEPI_RELEASE_TAIL_MS"), Some("200"));
    assert_eq!(snapshot.settings().target_dbfs, "-20");
    assert_eq!(snapshot.value("VOICEPI_TARGET_DBFS"), Some("-20"));
}

#[test]
fn typed_snapshot_keeps_credentials_out_of_debug_output() {
    let snapshot = RuntimeSettingsSnapshot::from_pairs([
        ("VOICEPI_LANG".to_owned(), "da".to_owned()),
        (STT_API_KEY_ENV.to_owned(), "sentinel-secret".to_owned()),
    ])
    .unwrap();

    assert_eq!(snapshot.settings().lang, "da");
    assert_eq!(snapshot.value(STT_API_KEY_ENV), Some("sentinel-secret"));
    let debug = format!("{snapshot:?}");
    assert!(debug.contains(STT_API_KEY_ENV));
    assert!(!debug.contains("sentinel-secret"));
}

#[test]
fn explicit_values_outrank_ambient_without_mutating_the_process() {
    let snapshot = RuntimeSettingsSnapshot::from_pairs_with_ambient(
        [
            ("VOICEPI_LANG".to_owned(), "en".to_owned()),
            (POST_API_KEY_ENV.to_owned(), "saved-post".to_owned()),
        ],
        |name| match name {
            "VOICEPI_LANG" => Some("da".to_owned()),
            POST_API_KEY_ENV => Some("ambient-post".to_owned()),
            _ => None,
        },
    )
    .unwrap();

    assert_eq!(snapshot.settings().lang, "en");
    assert_eq!(snapshot.value(POST_API_KEY_ENV), Some("saved-post"));
    assert!(!snapshot.credential_is_ambient(POST_API_KEY_ENV, "saved-post"));
}

#[test]
fn explicit_provider_preserves_custom_model_names_through_live_changes() {
    let mut snapshot = RuntimeSettingsSnapshot::from_pairs([
        ("VOICEPI_STT_BACKEND".to_owned(), "openai".to_owned()),
        ("VOICEPI_STT_MODEL".to_owned(), "whisper-1".to_owned()),
    ])
    .unwrap();
    assert_eq!(
        snapshot.value("VOICEPI_STT_MODEL"),
        Some(crate::cloud_api::OPENAI_MODEL)
    );
    snapshot.set_stt_provider("custom");
    snapshot.set("VOICEPI_LANG", "da").unwrap();
    assert_eq!(snapshot.stt_provider(), "custom");
    assert_eq!(snapshot.settings().stt_model, "whisper-1");
    assert_eq!(snapshot.value("VOICEPI_STT_MODEL"), Some("whisper-1"));
}

#[test]
fn config_snapshot_canonicalizes_the_effective_route_and_suppresses_cleared_values() {
    let raw = serde_json::json!({
        "stt_backend": " OPENAI ",
        "stt_base_url": "https://api.openai.com/v1",
        "stt_model": "whisper-1",
        "lang": null,
        "post_processor": "none"
    });
    let runtime = RuntimeSettingsSnapshot::from_config(
        &raw,
        [(STT_API_KEY_ENV.to_owned(), "explicit".to_owned())],
    )
    .unwrap();
    assert_eq!(runtime.value("VOICEPI_LANG"), Some(""));
    assert_eq!(runtime.value("VOICEPI_STT_BACKEND"), Some("openai"));
    assert_eq!(
        runtime.value("VOICEPI_STT_MODEL"),
        Some(crate::cloud_api::OPENAI_MODEL)
    );
    assert_eq!(runtime.settings().stt_model, crate::cloud_api::OPENAI_MODEL);
    assert_eq!(runtime.value(STT_API_KEY_ENV), Some("explicit"));
}

#[test]
fn only_a_saved_retired_backend_is_migrated() {
    let mut raw = serde_json::json!({
        "stt_backend": "parakeet",
        "lang": null,
        "post_processor": "none"
    });
    let saved = RuntimeSettingsSnapshot::from_config(&raw, []).unwrap();
    assert_eq!(saved.value("VOICEPI_STT_BACKEND"), Some("whisper"));
    raw["stt_backend"] = "whisper".into();
    let err = RuntimeSettingsSnapshot::from_config(
        &raw,
        [("VOICEPI_STT_BACKEND".to_owned(), "parakeet".to_owned())],
    )
    .unwrap_err();
    assert!(err.to_string().contains("VOICEPI_STT_BACKEND"));
}

#[test]
fn rejects_an_unknown_saved_provider_even_with_an_official_endpoint() {
    let raw = serde_json::json!({
        "stt_backend": "openai",
        "stt_provider": "retired",
        "stt_base_url": "https://api.openai.com/v1"
    });
    let err = RuntimeSettingsSnapshot::from_config(&raw, []).unwrap_err();
    assert!(err.to_string().contains("stt_provider"));
}

#[test]
fn child_process_cannot_inherit_scoped_or_ambient_credentials() {
    let mut command = if cfg!(windows) {
        let mut command = std::process::Command::new("cmd");
        command.args([
            "/d",
            "/c",
            "if defined VOICEPI_STT_API_KEY (exit /b 7) else (exit /b 0)",
        ]);
        command
    } else {
        let mut command = std::process::Command::new("sh");
        command.args(["-c", "test -z \"$VOICEPI_STT_API_KEY\""]);
        command
    };
    command.env(STT_API_KEY_ENV, "sentinel-child-secret");
    scrub_credentials_from_child(&mut command);

    assert!(command.status().unwrap().success());
}

#[test]
fn compatibility_values_are_captured_once_with_explicit_precedence() {
    let snapshot = RuntimeSettingsSnapshot::from_pairs_with_ambient(
        [(
            "VOICEPI_WHISPER_MODEL_PATH".to_owned(),
            "explicit.bin".to_owned(),
        )],
        |name| match name {
            "VOICEPI_WHISPER_MODEL_PATH" => Some("ambient.bin".to_owned()),
            crate::whisper::IDLE_UNLOAD_ENV => Some("45".to_owned()),
            crate::whisper::GPU_ENV => Some("vulkan".to_owned()),
            _ => None,
        },
    )
    .unwrap();

    assert_eq!(
        snapshot.value("VOICEPI_WHISPER_MODEL_PATH"),
        Some("explicit.bin")
    );
    assert_eq!(snapshot.value(crate::whisper::IDLE_UNLOAD_ENV), Some("45"));
    assert_eq!(snapshot.value(crate::whisper::GPU_ENV), Some("vulkan"));
}

#[test]
fn set_rebuilds_typed_settings_and_clears_ambient_credential_provenance() {
    let mut snapshot = RuntimeSettingsSnapshot::from_pairs_with_ambient([], |name| {
        (name == STT_API_KEY_ENV).then(|| "ambient-secret".to_owned())
    })
    .unwrap();
    assert!(snapshot.credential_is_ambient(STT_API_KEY_ENV, "ambient-secret"));

    snapshot.set("VOICEPI_LANG", "en").unwrap();
    snapshot.set(STT_API_KEY_ENV, "owned-secret").unwrap();
    assert_eq!(snapshot.settings().lang, "en");
    assert_eq!(snapshot.value(STT_API_KEY_ENV), Some("owned-secret"));
    assert!(!snapshot.credential_is_ambient(STT_API_KEY_ENV, "owned-secret"));

    snapshot.set(STT_API_KEY_ENV, "   ").unwrap();
    assert_eq!(snapshot.value(STT_API_KEY_ENV), None);
}

#[test]
fn value_names_and_count_include_credentials_without_values() {
    let snapshot = RuntimeSettingsSnapshot::from_pairs([
        ("VOICEPI_LANG".to_owned(), "da".to_owned()),
        ("UNRECOGNIZED_COMPAT_VALUE".to_owned(), "kept".to_owned()),
        (GROQ_API_KEY_ENV.to_owned(), "groq-secret".to_owned()),
    ])
    .unwrap();

    assert_eq!(snapshot.value_count(), 3);
    assert_eq!(
        snapshot.value_names(),
        vec![
            GROQ_API_KEY_ENV.to_owned(),
            "UNRECOGNIZED_COMPAT_VALUE".to_owned(),
            "VOICEPI_LANG".to_owned(),
        ]
    );
    let debug = format!("{snapshot:?}");
    assert!(debug.contains(GROQ_API_KEY_ENV));
    assert!(!debug.contains("groq-secret"));
}
