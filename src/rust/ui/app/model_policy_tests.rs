use super::*;

#[test]
fn runtime_uses_persisted_language_instead_of_pending_edit() {
    let _lock = crate::test_env_lock::lock_env();
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config.json");
    let config_env = config.to_string_lossy().to_string();
    let _config_guard = EnvVarGuard::set("VOICEPI_CONFIG", &config_env);
    let persisted = AppSettings {
        stt_backend: "openai".to_owned(),
        stt_provider: "openai".to_owned(),
        stt_base_url: crate::ui::OPENAI_STT_BASE_URL.to_owned(),
        stt_model: crate::ui::OPENAI_STT_MODEL.to_owned(),
        lang: "en".to_owned(),
        ..Default::default()
    };
    crate::config::save_settings(&persisted).unwrap();

    let mut app = test_app(AppSettings {
        lang: "da".to_owned(),
        ..persisted.clone()
    });
    app.saved_settings = persisted;

    assert_eq!(
        app.runtime_worker_command()
            .unwrap()
            .runtime_value("VOICEPI_LANG"),
        Some("en")
    );
}
