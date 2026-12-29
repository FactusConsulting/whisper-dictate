//! Persistence-side app state: saving/reloading the config plus the cloud and
//! post-processing provider normalization and API-key storage flows.

use super::*;
use anyhow::Result;

fn openai_hints(settings: &AppSettings) -> bool {
    settings.stt_backend == "openai"
        && crate::cloud_api::uses_openai_hints(
            &settings.stt_provider,
            &settings.stt_base_url,
            settings.stt_model.trim(),
        )
}

/// Load the settings at launch. Without a config file this is a new user, who
/// starts in Simple mode. The choice is stored at once: other switches save
/// themselves, and a file without a mode means Advanced.
pub(super) fn startup_settings() -> Result<(AppSettings, Option<String>)> {
    let path = config::config_path();
    let is_new_user = !path.exists();
    if is_new_user {
        let mode = SettingsMode::Simple.id();
        if let Err(error) = config::set_raw_string_key("ui_settings_mode", mode, &path) {
            eprintln!("[ui] could not store the settings mode: {error}");
        }
    }
    let (mut settings, warning) = editable_settings()?;
    if is_new_user {
        settings.ui_settings_mode = SettingsMode::Simple.id().to_owned();
    }
    Ok((settings, warning))
}

/// Recover only the speech selection in the editor. The runtime still rejects
/// the on-disk provider until the user saves a supported choice.
pub(super) fn editable_settings() -> Result<(AppSettings, Option<String>)> {
    let mut raw = config::load_raw_config()?;
    let warning = if let Err(error) = config::checked_stt_provider(&raw) {
        if let Some(fields) = raw.as_object_mut() {
            for key in ["stt_backend", "stt_provider", "stt_base_url", "stt_model"] {
                fields.remove(key);
            }
            if fields.get("lang").and_then(|v| v.as_str()) == Some("da,en") {
                fields.remove("lang");
            }
        }
        Some(format!(
            "{error}. Choose a speech engine and save before starting dictation."
        ))
    } else {
        None
    };
    Ok((AppSettings::from_value(raw)?, warning))
}

impl WhisperDictateApp {
    pub(in crate::ui) fn save_settings(&mut self) {
        if let Err(error) = read_selection::validate(&self.settings) {
            self.settings_status = format!("Read selection shortcut is invalid: {error}");
            return;
        }
        #[cfg(windows)]
        if let Err(error) = validate_copy_last_hotkey(
            &self.settings.copy_last_hotkey,
            &self.settings.key,
            &self.settings.paste_last_hotkey,
        ) {
            self.settings_status = format!("Copy last shortcut is invalid: {error}");
            return;
        }
        #[cfg(windows)]
        if let Err(error) = validate_paste_last_hotkey(
            &self.settings.paste_last_hotkey,
            &self.settings.key,
            &self.settings.copy_last_hotkey,
        ) {
            self.settings_status = format!("Paste last shortcut is invalid: {error}");
            return;
        }
        #[cfg(windows)]
        if let Err(error) = validate_mode_shortcuts(
            &self.settings.cycle_mode_hotkey,
            &self.settings.raw_mode_hotkey,
            &self.settings.clean_mode_hotkey,
            &self.settings.key,
            &self.settings.copy_last_hotkey,
            &self.settings.paste_last_hotkey,
        ) {
            self.settings_status = format!("Mode shortcut is invalid: {error}");
            return;
        }
        #[cfg(all(
            target_os = "windows",
            feature = "rust-hotkeys",
            feature = "rust-injection"
        ))]
        // a mode press persists post_mode on
        // the worker thread and the structured event lands on a later
        // frame; a Save that runs in between would write this frame's stale
        // snapshot and undo the press despite the config write lock. The
        // mode shortcut owns the file value, so merge the latest persisted
        // value before the snapshot write — unless the user has an unsaved
        // post_mode edit of their own, which wins.
        if self.settings.post_mode == self.saved_settings.post_mode {
            if let Some(mode) = crate::config::effective_runtime_env()
                .get(crate::postprocess::POST_MODE_ENV)
                .cloned()
            {
                self.settings.post_mode = mode.clone();
                self.saved_settings.post_mode = mode;
            }
        }
        let preserve_stt_model_clear = self.stt_model_is_explicitly_cleared();
        self.normalize_cloud_provider_settings();
        self.normalize_postprocessor_settings();
        if let Err(err) = serde_json::from_str::<serde_json::Value>(&self.settings.profiles_json) {
            if preserve_stt_model_clear {
                self.settings.stt_model.clear();
            }
            self.settings_status = format!("Profiles JSON is invalid: {err}");
            return;
        }
        let mut explicit_nulls = self
            .explicit_nullable_clears
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>();
        if preserve_stt_model_clear && !explicit_nulls.contains(&"stt_model") {
            // Hosted providers need a concrete model while the typed settings
            // snapshot is validated. Keep that normalized value for
            // validation, but serialize the user's persisted null intent.
            explicit_nulls.push("stt_model");
        }
        match config::save_settings_with_explicit_nulls(&self.settings, &explicit_nulls) {
            Ok(path) => {
                let restart_keys = config::restart_required_keys_with_explicit_nulls(
                    &self.saved_settings,
                    &self.settings,
                    &explicit_nulls,
                );
                let enabling_local_only =
                    !self.saved_settings.local_only && self.settings.local_only;
                let prior_stt_key = self.saved_stt_api_key_input.clone();
                let prior_post_key = self.saved_post_api_key_input.clone();
                // Re-poll the update check immediately when its settings changed
                // (e.g. enabling "Include release candidates"), instead of
                // waiting out the current poll interval.
                if update_check_settings_changed(&self.saved_settings, &self.settings) {
                    self.last_update_check = None;
                }
                let key_message = self.save_stt_api_key_if_changed();
                let post_key_message = self.save_post_api_key_if_changed();
                let credentials_changed = prior_stt_key != self.saved_stt_api_key_input
                    || prior_post_key != self.saved_post_api_key_input;
                if preserve_stt_model_clear {
                    self.settings.stt_model.clear();
                }
                self.saved_settings = self.settings.clone();
                self.gpu_start.refresh_selection();
                self.explicit_nullable_clears.clear();
                self.settings_status = format!("Saved settings: {}", path.display());
                self.append_runtime_log(format!("[ui] settings saved: {}", path.display()));
                if enabling_local_only {
                    let cancelled = self.whisper_model_downloads.cancel_all();
                    if cancelled > 0 {
                        let message = format!(
                            "Cancelling {cancelled} model download(s) for local-only mode."
                        );
                        self.settings_status.push_str(" | ");
                        self.settings_status.push_str(&message);
                        self.append_runtime_log(format!("[ui] {message}"));
                    }
                    if self.cancel_update_download_for_local_only() {
                        self.append_runtime_log(
                            "[ui] update: download cancelled for local-only mode",
                        );
                    }
                }
                if let Some(message) = key_message {
                    self.settings_status.push_str(" | ");
                    self.settings_status.push_str(&message);
                    self.append_runtime_log(format!("[ui] cloud API key save: {message}"));
                }
                if let Some(message) = post_key_message {
                    self.settings_status.push_str(" | ");
                    self.settings_status.push_str(&message);
                    self.append_runtime_log(format!("[ui] post API key save: {message}"));
                }
                if self.supervisor.is_running_or_restarting()
                    && (!restart_keys.is_empty() || credentials_changed)
                {
                    let mut reasons = restart_keys;
                    if credentials_changed {
                        reasons.push("api_credentials");
                    }
                    self.append_runtime_log(format!(
                        "[ui] restart required after settings change: {}",
                        reasons.join(", ")
                    ));
                    self.restart_runtime();
                }
            }
            Err(err) => {
                if preserve_stt_model_clear {
                    self.settings.stt_model.clear();
                }
                self.settings_status = format!("Save failed: {err}");
            }
        }
    }

    /// Apply and persist the runtime log-view preference. The toolbar toggle
    /// applies instantly *and* writes just this view setting, so switching the
    /// log view doesn't leave the whole settings form looking "unsaved" — and it
    /// never commits the user's other pending edits (those stay in `settings`
    /// until an explicit Save). `saved_settings` is the on-disk snapshot, so
    /// persisting a copy of it with the new view keeps the dirty check clean.
    pub(in crate::ui) fn set_log_view(&mut self, mode: LogViewMode) {
        self.runtime_log_view = mode;
        self.settings.ui_log_view = mode.id().to_owned();
        self.runtime_log_scroll_to_bottom = true;
        self.saved_settings.ui_log_view = mode.id().to_owned();
        if let Err(err) = config::save_settings(&self.saved_settings) {
            self.append_runtime_log(format!("[ui] could not persist log view: {err}"));
        }
    }

    pub(in crate::ui) fn has_unsaved_settings(&self) -> bool {
        self.settings != self.saved_settings
            || !self.explicit_nullable_clears.is_empty()
            || self.stt_api_key_input != self.saved_stt_api_key_input
            || self.post_api_key_input != self.saved_post_api_key_input
    }

    pub(in crate::ui) fn reload_settings(&mut self) {
        match editable_settings() {
            Ok((settings, warning)) => {
                self.explicit_nullable_clears.clear();
                if warning.is_some() {
                    self.explicit_nullable_clears.insert("stt_model".into());
                }
                self.saved_settings = settings.clone();
                self.gpu_start.refresh_selection();
                self.runtime_log_view = LogViewMode::from_raw(&settings.ui_log_view);
                self.settings = settings;
                // The reloaded config may have switched settings mode (e.g. a
                // hand-edited config.json, or `wd config set ui_settings_mode
                // simple`); reclassify the current tab under it so a hidden
                // tab is never left selected.
                self.select_tab(self.selected_tab);
                self.reload_stt_api_key();
                self.reload_post_api_key();
                self.settings_status = warning.unwrap_or_else(|| "Reloaded config".to_owned());
                self.append_runtime_log(format!("[ui] settings loaded: {}", self.config_path));
            }
            Err(err) => {
                self.settings_status = format!("Reload failed: {err}");
            }
        }
    }

    pub(in crate::ui) fn record_nullable_selection(&mut self, key: &str, value: &str) {
        if value.trim().is_empty() {
            self.explicit_nullable_clears.insert(key.to_owned());
        } else {
            self.explicit_nullable_clears.remove(key);
        }
    }

    pub(in crate::ui) fn record_nullable_text_edit(
        &mut self,
        key: &str,
        before: &str,
        after: &str,
    ) {
        if before != after {
            self.record_nullable_selection(key, after);
        }
    }

    pub(in crate::ui) fn current_cloud_provider(&self) -> CloudProvider {
        CloudProvider::from_raw(&self.settings.stt_provider)
            .unwrap_or_else(|| CloudProvider::from_settings(&self.settings))
    }

    pub(in crate::ui) fn supports_openai_hints(&self) -> bool {
        openai_hints(&self.settings)
    }

    pub(in crate::ui) fn openai_live_selected(&self) -> bool {
        self.supports_openai_hints()
            && self.settings.stt_model.trim() == crate::cloud_api::OPENAI_LIVE_MODEL
    }

    pub(in crate::ui) fn reset_unsupported_language(&mut self) {
        if self.settings.lang == "da,en" && !self.supports_openai_hints() {
            self.settings.lang.clear();
            self.record_nullable_selection("lang", "");
        }
    }

    pub(in crate::ui) fn cpu_speech_device_selected(&self) -> bool {
        self.settings.device.trim().eq_ignore_ascii_case("cpu")
    }

    pub(in crate::ui) fn set_cloud_provider(&mut self, provider: CloudProvider) {
        let changed = self.current_cloud_provider() != provider;
        self.settings.stt_backend = "openai".to_owned();
        self.apply_cloud_provider_defaults(provider);
        let model = self.settings.stt_model.clone();
        self.record_nullable_selection("stt_model", &model);
        self.reset_unsupported_language();
        if changed {
            self.reload_stt_api_key();
        }
    }

    fn normalize_cloud_provider_settings(&mut self) {
        if self.settings.stt_backend == "openai" {
            self.apply_cloud_provider_defaults(self.current_cloud_provider());
        }
    }

    fn stt_model_is_explicitly_cleared(&self) -> bool {
        if !self.settings.stt_model.trim().is_empty() {
            return false;
        }
        if self.explicit_nullable_clears.contains("stt_model") {
            return true;
        }
        config::load_raw_config()
            .ok()
            .and_then(|value| value.as_object().cloned())
            .and_then(|object| object.get("stt_model").cloned())
            .is_some_and(|value| {
                value.is_null() || value.as_str().is_some_and(|model| model.trim().is_empty())
            })
    }

    fn apply_cloud_provider_defaults(&mut self, provider: CloudProvider) {
        self.settings.stt_provider = provider.id().to_owned();
        if provider == CloudProvider::Custom {
            // A self-hosted endpoint is user-managed: never overwrite the base URL
            // or model. Only seed a localhost starting point when switching in
            // from a hosted provider (or from nothing).
            let url = self.settings.stt_base_url.trim();
            if url.is_empty() || url == OPENAI_STT_BASE_URL || url == GROQ_STT_BASE_URL {
                self.settings.stt_base_url = CUSTOM_STT_BASE_URL.to_owned();
            }
            return;
        }
        self.settings.stt_base_url = provider.base_url().to_owned();
        if !provider
            .model_options()
            .contains(&self.settings.stt_model.as_str())
        {
            self.settings.stt_model = provider.default_model().to_owned();
        }
    }

    /// Force `post_base_url`/`post_model` onto the SELECTED provider's own
    /// values. Called from `save_settings` (so a hand-edited or stale form
    /// never persists a mismatched pair) AND, since the Opus review P1 fix
    /// above, from `tabs::post::apply_post_provider_change` the instant the
    /// processor picker changes — not just at Save time.
    ///
    /// groq/openai overwrite `post_base_url` UNCONDITIONALLY: a hosted
    /// provider has exactly one valid endpoint, so there is nothing
    /// user-managed to protect, and NOT overwriting is exactly the bug this
    /// fixes (a newly pasted key for the new provider going to the old
    /// provider's stale URL). `ollama` is the one case with a genuinely
    /// user-managed endpoint (a self-hosted server address) and keeps its
    /// existing guard: it is reset to the localhost default only when the
    /// current value is empty or still one of the hosted defaults, i.e. it
    /// was never actually customized — the same "don't stomp a real custom
    /// value, only replace an untouched default" rule
    /// `apply_cloud_provider_defaults` applies to the STT side's Custom
    /// provider.
    pub(in crate::ui) fn normalize_postprocessor_settings(&mut self) {
        match self.settings.post_processor.as_str() {
            "groq" => {
                self.settings.post_base_url = GROQ_STT_BASE_URL.to_owned();
                if !labeled_options_contain(GROQ_POST_MODELS, &self.settings.post_model) {
                    self.settings.post_model = GROQ_POST_MODEL.to_owned();
                }
            }
            "openai" => {
                self.settings.post_base_url = OPENAI_STT_BASE_URL.to_owned();
                if !OPENAI_POST_MODELS.contains(&self.settings.post_model.as_str()) {
                    self.settings.post_model = OPENAI_POST_MODEL.to_owned();
                }
            }
            "ollama"
                if self.settings.post_base_url.trim().is_empty()
                    || self.settings.post_base_url == GROQ_STT_BASE_URL
                    || self.settings.post_base_url == OPENAI_STT_BASE_URL =>
            {
                self.settings.post_base_url = "http://localhost:11434".to_owned();
            }
            _ => {}
        }
    }

    pub(in crate::ui) fn reload_stt_api_key(&mut self) {
        let provider = self.current_cloud_provider();
        match load_stt_api_key_state(provider) {
            Ok((key, saved_key, status)) => {
                self.stt_api_key_input = key;
                self.saved_stt_api_key_input = saved_key;
                self.stt_api_key_status = status;
            }
            Err(err) => {
                self.stt_api_key_input.clear();
                self.saved_stt_api_key_input.clear();
                self.stt_api_key_status = format!("Could not load API key: {err}");
            }
        }
    }

    pub(in crate::ui) fn reload_post_api_key(&mut self) {
        match load_post_api_key_state(PostProvider::from_settings(&self.settings)) {
            Ok((key, status, from_stt_fallback)) => {
                self.saved_post_api_key_input = key.clone();
                self.post_api_key_input = key;
                self.post_api_key_from_stt_fallback = from_stt_fallback;
                self.post_api_key_status = status;
            }
            Err(err) => {
                self.post_api_key_input.clear();
                self.saved_post_api_key_input.clear();
                self.post_api_key_from_stt_fallback = false;
                self.post_api_key_status = format!("Could not load post-processing API key: {err}");
            }
        }
    }

    fn save_stt_api_key_if_changed(&mut self) -> Option<String> {
        if self.settings.stt_backend != "openai" {
            return None;
        }
        if self.stt_api_key_input == self.saved_stt_api_key_input {
            return None;
        }
        let provider = self.current_cloud_provider();
        let message = match save_stt_api_key(provider, self.stt_api_key_input.trim()) {
            Ok(report) => {
                self.saved_stt_api_key_input = self.stt_api_key_input.clone();
                if self.stt_api_key_input.trim().is_empty() {
                    format!("Cleared saved {} API key.", provider.label())
                } else {
                    format!(
                        "Saved {} API key in {}.",
                        provider.label(),
                        report.status_label()
                    )
                }
            }
            Err(err) => {
                format!("Could not save {} API key: {err}", provider.label())
            }
        };
        self.stt_api_key_status = message.clone();
        Some(message)
    }

    pub(in crate::ui) fn save_stt_api_key_now(&mut self) {
        if self.settings.stt_backend != "openai" {
            self.stt_api_key_status =
                "API keys are only used when STT backend is Cloud STT.".to_owned();
            return;
        }
        let provider = self.current_cloud_provider();
        self.apply_cloud_provider_defaults(provider);
        let prior_saved_key = self.saved_stt_api_key_input.clone();
        let mut key_log_details = None;
        let key_message = match save_stt_api_key(provider, self.stt_api_key_input.trim()) {
            Ok(report) => {
                key_log_details = Some(report.log_details());
                self.saved_stt_api_key_input = self.stt_api_key_input.clone();
                if self.stt_api_key_input.trim().is_empty() {
                    format!(
                        "Cleared saved {} API key. {}",
                        provider.label(),
                        report.status_label()
                    )
                } else {
                    format!(
                        "Saved {} API key in {}.",
                        provider.label(),
                        report.status_label()
                    )
                }
            }
            Err(err) => {
                format!("Could not save {} API key: {err}", provider.label())
            }
        };
        match self.persist_cloud_provider_selection() {
            Ok(Some(path)) => {
                self.stt_api_key_status = format!(
                    "{key_message} | Saved provider settings: {}",
                    path.display()
                );
                self.append_runtime_log(format!(
                    "[ui] cloud API key save: {key_message}; {}; provider_settings={}",
                    key_log_details
                        .as_deref()
                        .unwrap_or("no secret save details"),
                    path.display()
                ));
            }
            Ok(None) => {
                self.stt_api_key_status = key_message;
                self.append_runtime_log(format!(
                    "[ui] cloud API key save: {}; {}",
                    self.stt_api_key_status,
                    key_log_details
                        .as_deref()
                        .unwrap_or("no secret save details")
                ));
            }
            Err(err) => {
                self.stt_api_key_status =
                    format!("{key_message} | Provider settings save failed: {err}");
                self.append_runtime_log(format!(
                    "[ERROR] cloud API key save: {}; provider settings save failed: {err}",
                    key_message
                ));
            }
        }
        self.restart_after_credential_change(
            "cloud STT",
            prior_saved_key != self.saved_stt_api_key_input,
        );
    }

    pub(in crate::ui) fn persist_cloud_provider_selection(
        &mut self,
    ) -> Result<Option<std::path::PathBuf>> {
        let provider = self.current_cloud_provider();
        let mut saved = self.saved_settings.clone();
        saved.stt_backend = "openai".to_owned();
        saved.stt_provider = provider.id().to_owned();
        saved.stt_base_url = if provider == CloudProvider::Custom {
            self.settings.stt_base_url.clone()
        } else {
            provider.base_url().to_owned()
        };
        saved.stt_model = self.settings.stt_model.clone();
        // Keep unrelated language edits pending, but never carry a mixed
        // language hint over to a provider that cannot accept it.
        if saved.lang == "da,en" && !openai_hints(&saved) {
            saved.lang.clear();
        }

        if saved == self.saved_settings {
            return Ok(None);
        }

        let path = config::save_settings(&saved)?;
        self.saved_settings.stt_backend = saved.stt_backend;
        self.saved_settings.stt_provider = saved.stt_provider;
        self.saved_settings.stt_base_url = saved.stt_base_url;
        self.saved_settings.stt_model = saved.stt_model;
        self.saved_settings.lang = saved.lang;
        Ok(Some(path))
    }

    fn save_post_api_key_if_changed(&mut self) -> Option<String> {
        if self.post_api_key_input == self.saved_post_api_key_input {
            return None;
        }
        if PostProvider::from_settings(&self.settings).is_none()
            && self.post_api_key_input.is_empty()
        {
            return None;
        }
        let message = self.save_post_api_key_message();
        self.post_api_key_status = message.clone();
        Some(message)
    }

    pub(in crate::ui) fn save_post_api_key_now(&mut self) {
        let prior_saved_key = self.saved_post_api_key_input.clone();
        let prior_stt_fallback = self.post_api_key_from_stt_fallback;
        self.post_api_key_status = self.save_post_api_key_message();
        self.restart_after_credential_change(
            "cloud post-processing",
            prior_saved_key != self.saved_post_api_key_input
                || prior_stt_fallback != self.post_api_key_from_stt_fallback,
        );
    }

    pub(in crate::ui) fn restart_after_credential_change(&mut self, kind: &str, changed: bool) {
        if !changed {
            return;
        }
        if crate::diag::debug_enabled() {
            self.append_runtime_log(format!(
                "[ui/debug] {kind} credential snapshot changed; runtime_running={}",
                self.supervisor.is_running()
            ));
        }
        if self.supervisor.is_running() {
            self.append_runtime_log(format!(
                "[ui] restart required after {kind} credential change"
            ));
            self.restart_runtime_after_credential_change();
        }
    }

    fn save_post_api_key_message(&mut self) -> String {
        let Some(provider) = PostProvider::from_settings(&self.settings) else {
            return "Post API keys are only used when Post processor is Groq or OpenAI.".to_owned();
        };
        match save_post_api_key(provider, self.post_api_key_input.trim()) {
            Ok(report) => {
                let log_details = report.log_details();
                self.saved_post_api_key_input = self.post_api_key_input.clone();
                self.post_api_key_from_stt_fallback = false;
                let message = if self.post_api_key_input.trim().is_empty() {
                    format!("Cleared saved {} API key.", provider.label())
                } else {
                    format!(
                        "Saved {} API key in {}.",
                        provider.label(),
                        report.status_label()
                    )
                };
                self.append_runtime_log(format!(
                    "[ui] post API key save: {}; {}",
                    message, log_details
                ));
                message
            }
            Err(err) => format!("Could not save {} API key: {err}", provider.label()),
        }
    }
}
