//! The typed [`AppSettings`] model and its defaults.
//!
//! The struct mirrors every key the app reads from / writes to config.json.
//! Loading (`from_value`), saving (`apply_to_object`), and validation live in
//! sibling modules as additional `impl AppSettings` blocks to keep each unit
//! small and focused.

use serde::{Deserialize, Serialize};

use crate::config::io::platform_config_dir;

/// Groq cleanup models exposed by the desktop UI and accepted when migrating
/// persisted settings. Values and labels live in one catalogue so config load,
/// runtime fallback, and the picker cannot drift apart.
pub const GROQ_POST_MODEL_OPTIONS: &[(&str, &str)] = &[
    (
        "openai/gpt-oss-20b",
        "openai/gpt-oss-20b - recommended fast cleanup",
    ),
    (
        "openai/gpt-oss-120b",
        "openai/gpt-oss-120b - highest quality, heavier",
    ),
];
pub const DEFAULT_GROQ_POST_MODEL: &str = GROQ_POST_MODEL_OPTIONS[0].0;

/// Groq cleanup models no longer offered by the desktop picker because Groq
/// no longer serves them for this use case. Only these known retired IDs
/// are migrated; custom and newly released Groq chat model IDs stay valid.
pub(crate) const RETIRED_GROQ_POST_MODELS: &[&str] = &[
    "llama-3.3-70b-versatile",
    "qwen/qwen3-32b",
    "llama-3.1-8b-instant",
    "meta-llama/llama-4-scout-17b-16e-instruct",
    "groq/compound-mini",
    "groq/compound",
];

pub(crate) fn canonical_groq_post_model(model: &str) -> Option<&'static str> {
    let model = model.trim();
    GROQ_POST_MODEL_OPTIONS
        .iter()
        .find_map(|(supported, _)| (*supported == model).then_some(*supported))
}

pub(crate) fn groq_post_model_is_retired(model: &str) -> bool {
    let model = model.trim();
    RETIRED_GROQ_POST_MODELS.contains(&model)
}

pub(crate) fn normalize_groq_post_model(processor: &str, model: &mut String) -> bool {
    if !processor.trim().eq_ignore_ascii_case("groq") {
        return false;
    }
    let trimmed = model.trim();
    let normalized = canonical_groq_post_model(trimmed).unwrap_or_else(|| {
        if groq_post_model_is_retired(trimmed) {
            DEFAULT_GROQ_POST_MODEL
        } else {
            trimmed
        }
    });
    if model == normalized {
        return false;
    }
    *model = normalized.to_owned();
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppSettings {
    pub key: String,
    pub copy_last_hotkey: String,
    pub paste_last_hotkey: String,
    pub cycle_mode_hotkey: String,
    pub raw_mode_hotkey: String,
    pub clean_mode_hotkey: String,
    pub read_selection_hotkey: String,
    pub tts_voice: String,
    pub model: String,
    pub stt_backend: String,
    pub stt_provider: String,
    pub stt_model: String,
    pub stt_base_url: String,
    pub stt_keywords: bool,
    pub stt_timeout_ms: String,
    pub device: String,
    pub audio_device: String,
    pub lang: String,
    pub xkb_layout: String,
    pub initial_prompt: String,
    pub inject_mode: String,
    pub format_commands: String,
    pub max_chars_per_second: String,
    pub min_record_seconds: String,
    pub release_tail_ms: String,
    pub preview_seconds: String,
    pub max_record_s: String,
    pub target_dbfs: String,
    pub min_input_dbfs: String,
    pub min_snr_db: String,
    pub audio_ducking: bool,
    pub audio_ducking_level: String,
    pub dictionary: String,
    pub dictionary_enabled: bool,
    pub dictionary_max_terms: String,
    pub dictionary_prompt_chars: String,
    pub inject_json: bool,
    pub metrics_jsonl: String,
    pub command_hook: String,
    pub command_hook_timeout_ms: String,
    pub history_enabled: bool,
    pub history_jsonl: String,
    pub history_max_entries: String,
    pub local_only: bool,
    pub post_processor: String,
    pub post_mode: String,
    pub post_model: String,
    pub post_base_url: String,
    pub post_timeout_ms: String,
    pub post_max_input_chars: String,
    pub post_max_output_chars: String,
    pub post_redact: bool,
    pub post_redact_terms: String,
    pub feedback_sounds: bool,
    pub feedback_start: bool,
    pub feedback_stop: bool,
    pub feedback_done: bool,
    pub log_level: String,
    pub toggle_mode: bool,
    pub update_check: bool,
    pub update_check_interval_minutes: String,
    pub update_include_prereleases: bool,
    pub ui_language: String,
    pub ui_log_view: String,
    pub ui_theme: String,
    pub ui_text_scale: String,
    /// Simple/Advanced settings-visibility mode ("simple" | "advanced"). UI-only
    /// (not part of `settings_schema.json`, same pattern as `ui_log_view`).
    /// Defaults to "advanced" so an existing config with no key sees no change.
    pub ui_settings_mode: String,
    /// Start the dictation runtime automatically once the desktop app's first
    /// frame is up, using the saved settings, instead of waiting for Start.
    /// UI-only (not part of `settings_schema.json`, same pattern as
    /// `ui_log_view` / `ui_settings_mode`) and OFF by default, so an existing
    /// install behaves exactly as before until the user opts in. Never
    /// consulted by the headless `dictate` CLI, which runs the runtime
    /// directly anyway.
    pub ui_autostart_runtime: bool,
    pub profiles_json: String,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            key: "pause".to_owned(),
            copy_last_hotkey: String::new(),
            paste_last_hotkey: String::new(),
            cycle_mode_hotkey: String::new(),
            raw_mode_hotkey: String::new(),
            clean_mode_hotkey: String::new(),
            read_selection_hotkey: String::new(),
            tts_voice: "marin".to_owned(),
            model: "large-v3-turbo".to_owned(),
            stt_backend: "whisper".to_owned(),
            stt_provider: "openai".to_owned(),
            stt_model: String::new(),
            stt_base_url: "https://api.openai.com/v1".to_owned(),
            stt_keywords: true,
            stt_timeout_ms: "30000".to_owned(),
            device: "auto".to_owned(),
            audio_device: String::new(),
            lang: String::new(),
            xkb_layout: String::new(),
            initial_prompt: String::new(),
            inject_mode: "auto".to_owned(),
            format_commands: "off".to_owned(),
            max_chars_per_second: "30".to_owned(),
            min_record_seconds: "0.5".to_owned(),
            release_tail_ms: "200".to_owned(),
            preview_seconds: "3".to_owned(),
            max_record_s: "120".to_owned(),
            target_dbfs: "-20".to_owned(),
            min_input_dbfs: "-55".to_owned(),
            min_snr_db: "6".to_owned(),
            audio_ducking: false,
            audio_ducking_level: "0.25".to_owned(),
            dictionary: default_dictionary_path().display().to_string(),
            dictionary_enabled: true,
            dictionary_max_terms: "80".to_owned(),
            dictionary_prompt_chars: "1200".to_owned(),
            inject_json: false,
            metrics_jsonl: String::new(),
            command_hook: String::new(),
            command_hook_timeout_ms: "2000".to_owned(),
            history_enabled: true,
            history_jsonl: String::new(),
            history_max_entries: "0".to_owned(),
            local_only: false,
            post_processor: "none".to_owned(),
            post_mode: "raw".to_owned(),
            post_model: "qwen2.5:3b".to_owned(),
            post_base_url: "http://localhost:11434".to_owned(),
            post_timeout_ms: "4000".to_owned(),
            post_max_input_chars: "4000".to_owned(),
            post_max_output_chars: "4000".to_owned(),
            post_redact: false,
            post_redact_terms: String::new(),
            feedback_sounds: false,
            feedback_start: true,
            feedback_stop: true,
            feedback_done: false,
            log_level: "info".to_owned(),
            toggle_mode: false,
            update_check: true,
            update_check_interval_minutes: "15".to_owned(),
            update_include_prereleases: false,
            ui_language: "en".to_owned(),
            ui_log_view: "minimal".to_owned(),
            ui_theme: "dark".to_owned(),
            ui_text_scale: "1.15".to_owned(),
            ui_settings_mode: "advanced".to_owned(),
            ui_autostart_runtime: false,
            profiles_json: default_profiles_json(),
        }
    }
}

/// A single, inert example profile so new users see the shape of a profile in
/// the Profiles tab. It matches a placeholder process/title, so it changes
/// nothing until edited — the names and keys just document the structure. See
/// the "Target profiles" section in docs/CONFIGURATION.md.
///
/// Built via `to_string_pretty` so it already matches the canonical form
/// `load()` reproduces (sorted keys, pretty-printed), keeping it stable across
/// a save/load round-trip.
pub(crate) fn default_profiles_json() -> String {
    serde_json::to_string_pretty(&serde_json::json!([
        {
            "name": "Example: per-app overrides (edit the match + settings, or delete me)",
            "match": { "process": ["ExampleApp.exe"], "title": ["Example Window"] },
            "settings": { "lang": "en", "inject_mode": "paste", "post_mode": "prompt" }
        }
    ]))
    .unwrap_or_else(|_| "[]".to_owned())
}

impl AppSettings {
    /// The string view of a restart-relevant key, used to diff two snapshots.
    /// Returns `None` for keys that never trigger a restart.
    pub(crate) fn setting_value(&self, key: &str) -> Option<&str> {
        match key {
            "key" => Some(&self.key),
            "copy_last_hotkey" => Some(&self.copy_last_hotkey),
            "paste_last_hotkey" => Some(&self.paste_last_hotkey),
            "cycle_mode_hotkey" => Some(&self.cycle_mode_hotkey),
            "raw_mode_hotkey" => Some(&self.raw_mode_hotkey),
            "clean_mode_hotkey" => Some(&self.clean_mode_hotkey),
            "read_selection_hotkey" => Some(&self.read_selection_hotkey),
            "tts_voice" => Some(&self.tts_voice),
            "model" => Some(&self.model),
            "stt_backend" => Some(&self.stt_backend),
            "stt_provider" => Some(&self.stt_provider),
            "stt_model" => Some(&self.stt_model),
            "stt_base_url" => Some(&self.stt_base_url),
            "stt_keywords" => Some(if self.stt_keywords { "1" } else { "0" }),
            "stt_timeout_ms" => Some(&self.stt_timeout_ms),
            "device" => Some(&self.device),
            "xkb_layout" => Some(&self.xkb_layout),
            "preview_seconds" => Some(&self.preview_seconds),
            "audio_ducking" => Some(if self.audio_ducking { "1" } else { "0" }),
            "audio_ducking_level" => Some(&self.audio_ducking_level),
            "json_output" => Some(if self.inject_json { "1" } else { "0" }),
            "metrics_jsonl" => Some(&self.metrics_jsonl),
            "history_enabled" => Some(if self.history_enabled { "1" } else { "0" }),
            "history_jsonl" => Some(&self.history_jsonl),
            "history_max_entries" => Some(&self.history_max_entries),
            "local_only" => Some(if self.local_only { "1" } else { "0" }),
            "toggle_mode" => Some(if self.toggle_mode { "1" } else { "0" }),
            "audio_device" => Some(&self.audio_device),
            "post_processor" => Some(&self.post_processor),
            "post_base_url" => Some(&self.post_base_url),
            _ => None,
        }
    }
}

pub(crate) fn default_dictionary_path() -> std::path::PathBuf {
    platform_config_dir().join("dictionary.json")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_settings_use_expected_baseline_values() {
        let defaults = AppSettings::default();
        assert_eq!(defaults.key, "pause");
        assert_eq!(defaults.model, "large-v3-turbo");
        assert_eq!(defaults.stt_backend, "whisper");
        assert_eq!(defaults.stt_provider, "openai");
        assert_eq!(defaults.ui_theme, "dark");
        assert_eq!(defaults.ui_text_scale, "1.15");
        assert!(!defaults.feedback_sounds);
        assert!(defaults.feedback_start);
        assert!(defaults.feedback_stop);
        assert!(!defaults.feedback_done);
        assert!(defaults.dictionary.ends_with("dictionary.json"));
    }
}
