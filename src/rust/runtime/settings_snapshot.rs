//! Immutable native-runtime configuration and scoped credentials.
//!
//! Environment variables remain supported at process boundaries, but the
//! in-process runtime consumes this owned snapshot after resolution. Secret
//! values are deliberately kept outside [`crate::config::AppSettings`] and
//! omitted from `Debug` output.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context, Result};
use serde_json::{Map, Value};

use crate::config::AppSettings;

pub(crate) const STT_API_KEY_ENV: &str = "VOICEPI_STT_API_KEY";
pub(crate) const POST_API_KEY_ENV: &str = "VOICEPI_POST_API_KEY";
pub(crate) const GROQ_API_KEY_ENV: &str = "GROQ_API_KEY";
pub(crate) const OPENAI_API_KEY_ENV: &str = "OPENAI_API_KEY";
pub(crate) const POST_API_KEY_ENDPOINT_ENV: &str = "VOICEPI_POST_API_KEY_ENDPOINT";

pub(crate) const CREDENTIAL_ENV_NAMES: [&str; 5] = [
    STT_API_KEY_ENV,
    POST_API_KEY_ENV,
    GROQ_API_KEY_ENV,
    OPENAI_API_KEY_ENV,
    POST_API_KEY_ENDPOINT_ENV,
];

const COMPAT_BOUNDARY_ENV_NAMES: [&str; 4] = [
    "VOICEPI_WHISPER_MODEL_PATH",
    crate::whisper::IDLE_UNLOAD_ENV,
    crate::whisper::GPU_ENV,
    crate::whisper::NO_TIMESTAMPS_ENV,
];

#[derive(Clone, Default, PartialEq, Eq)]
struct ScopedCredentials {
    stt: Option<String>,
    post: Option<String>,
    groq: Option<String>,
    openai: Option<String>,
    post_endpoint: Option<String>,
}

impl ScopedCredentials {
    fn get(&self, name: &str) -> Option<&str> {
        match name {
            STT_API_KEY_ENV => self.stt.as_deref(),
            POST_API_KEY_ENV => self.post.as_deref(),
            GROQ_API_KEY_ENV => self.groq.as_deref(),
            OPENAI_API_KEY_ENV => self.openai.as_deref(),
            POST_API_KEY_ENDPOINT_ENV => self.post_endpoint.as_deref(),
            _ => None,
        }
    }

    fn set(&mut self, name: &str, value: String) {
        let slot = match name {
            STT_API_KEY_ENV => &mut self.stt,
            POST_API_KEY_ENV => &mut self.post,
            GROQ_API_KEY_ENV => &mut self.groq,
            OPENAI_API_KEY_ENV => &mut self.openai,
            POST_API_KEY_ENDPOINT_ENV => &mut self.post_endpoint,
            _ => unreachable!("only names from CREDENTIAL_ENV_NAMES are passed"),
        };
        *slot = (!value.trim().is_empty()).then_some(value);
    }

    fn present_names(&self) -> impl Iterator<Item = &'static str> + '_ {
        CREDENTIAL_ENV_NAMES
            .into_iter()
            .filter(|name| self.get(name).is_some())
    }
}

/// Typed settings plus provider-scoped credentials for one native session.
#[derive(Clone, PartialEq)]
pub(crate) struct RuntimeSettingsSnapshot {
    settings: AppSettings,
    /// Keep a saved provider through live changes; otherwise infer it from the URL.
    stt_provider_explicit: bool,
    values: BTreeMap<String, String>,
    credentials: ScopedCredentials,
    ambient_credentials: BTreeSet<String>,
}

impl std::fmt::Debug for RuntimeSettingsSnapshot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RuntimeSettingsSnapshot")
            .field("settings", &self.settings)
            .field("value_names", &self.values.keys().collect::<Vec<_>>())
            .field(
                "credential_names",
                &self.credentials.present_names().collect::<Vec<_>>(),
            )
            .finish()
    }
}

impl Default for RuntimeSettingsSnapshot {
    fn default() -> Self {
        Self::from_pairs(Vec::<(String, String)>::new()).expect("default runtime settings snapshot")
    }
}

impl RuntimeSettingsSnapshot {
    /// Resolve a selected document and invocation overrides without installing
    /// either the settings or credentials in the process environment.
    pub(crate) fn from_config(
        raw: &Value,
        overrides: impl IntoIterator<Item = (String, String)>,
    ) -> Result<Self> {
        let provider = crate::config::checked_stt_provider(raw)?;
        let mut values = crate::config::effective_runtime_env_from_raw(raw, None);
        values.extend(overrides);
        // Only a saved legacy backend has a migration. Reject an unknown
        // invocation selector instead of silently running a different engine.
        if values
            .get("VOICEPI_STT_BACKEND")
            .is_some_and(|backend| backend.trim().eq_ignore_ascii_case("parakeet"))
            && !raw
                .get("stt_backend")
                .and_then(Value::as_str)
                .is_some_and(|backend| backend.trim().eq_ignore_ascii_case("parakeet"))
        {
            anyhow::bail!("VOICEPI_STT_BACKEND must be whisper or openai");
        }
        let mut runtime = Self::from_values(values, provider, |name| std::env::var(name).ok())?;
        super::cloud_api_keys::attach_cloud_api_keys(
            &mut runtime,
            raw.get("stt_base_url").and_then(Value::as_str),
        )?;
        Ok(runtime)
    }

    pub(crate) fn from_pairs(pairs: impl IntoIterator<Item = (String, String)>) -> Result<Self> {
        Self::from_pairs_with_ambient(pairs, |_| None)
    }

    /// Resolve documented compatibility variables exactly once at the process
    /// boundary. Callers can inject the lookup for hermetic precedence tests.
    pub(crate) fn from_pairs_with_ambient(
        pairs: impl IntoIterator<Item = (String, String)>,
        ambient: impl Fn(&str) -> Option<String>,
    ) -> Result<Self> {
        Self::from_values(pairs.into_iter().collect(), None, ambient)
    }

    fn from_values(
        mut values: BTreeMap<String, String>,
        provider: Option<&str>,
        ambient: impl Fn(&str) -> Option<String>,
    ) -> Result<Self> {
        let mut credentials = ScopedCredentials::default();
        let mut ambient_credentials = BTreeSet::new();
        for name in CREDENTIAL_ENV_NAMES {
            if let Some(value) = values.remove(name) {
                credentials.set(name, value);
            }
            if credentials.get(name).is_none() {
                if let Some(value) = ambient(name).filter(|value| !value.trim().is_empty()) {
                    credentials.set(name, value);
                    ambient_credentials.insert(name.to_owned());
                }
            }
        }
        for name in COMPAT_BOUNDARY_ENV_NAMES {
            if !values.contains_key(name) {
                if let Some(value) = ambient(name).filter(|value| !value.trim().is_empty()) {
                    values.insert(name.to_owned(), value);
                }
            }
        }
        for setting in crate::config::runtime_settings() {
            if let Some(value) = values.get_mut(&setting.env) {
                *value = crate::config::numeric::runtime_value(&setting.key, std::mem::take(value));
            }
        }
        let settings = typed_settings(&values, provider)?;
        if let Some(backend) = values.get_mut("VOICEPI_STT_BACKEND") {
            if *backend != settings.stt_backend {
                backend.clone_from(&settings.stt_backend);
            }
        }
        Ok(Self {
            settings,
            stt_provider_explicit: provider.is_some(),
            values,
            credentials,
            ambient_credentials,
        })
    }

    pub(crate) fn settings(&self) -> &AppSettings {
        &self.settings
    }

    pub(crate) fn stt_provider(&self) -> &str {
        &self.settings.stt_provider
    }

    pub(crate) fn set_stt_provider(&mut self, provider: impl Into<String>) {
        self.settings.stt_provider = provider.into();
        self.stt_provider_explicit = true;
        // The UI can attach the provider after resolving schema-backed values.
        // Re-evaluate the original model ID, not a migrated OpenAI default.
        self.settings.stt_model = self
            .values
            .get("VOICEPI_STT_MODEL")
            .cloned()
            .unwrap_or_default();
        self.settings.normalize_openai_stt_model();
    }

    pub(crate) fn value(&self, name: &str) -> Option<&str> {
        if name == "VOICEPI_STT_MODEL" && !self.settings.stt_model.is_empty() {
            return Some(&self.settings.stt_model);
        }
        self.credentials
            .get(name)
            .or_else(|| self.values.get(name).map(String::as_str))
    }

    pub(crate) fn set(&mut self, name: impl Into<String>, value: impl Into<String>) -> Result<()> {
        let name = name.into();
        let value = value.into();
        if CREDENTIAL_ENV_NAMES.contains(&name.as_str()) {
            self.credentials.set(&name, value);
            self.ambient_credentials.remove(&name);
            return Ok(());
        }
        self.values.insert(name, value);
        let provider = self.stt_provider_explicit.then_some(self.stt_provider());
        self.settings = typed_settings(&self.values, provider)?;
        Ok(())
    }

    pub(crate) fn credential_is_ambient(&self, name: &str, value: &str) -> bool {
        self.ambient_credentials.contains(name) && self.value(name) == Some(value)
    }

    pub(crate) fn value_count(&self) -> usize {
        self.values.len() + self.credentials.present_names().count()
    }

    pub(crate) fn value_names(&self) -> Vec<String> {
        let mut names = self.values.keys().cloned().collect::<Vec<_>>();
        names.extend(self.credentials.present_names().map(str::to_owned));
        names.sort_unstable();
        names
    }
}

fn typed_settings(
    values: &BTreeMap<String, String>,
    provider: Option<&str>,
) -> Result<AppSettings> {
    let mut object = Map::new();
    if let Some(provider) = provider {
        object.insert(
            "stt_provider".to_owned(),
            Value::String(provider.to_owned()),
        );
    }
    for setting in crate::config::runtime_settings() {
        if let Some(value) = values.get(&setting.env) {
            object.insert(setting.key.clone(), Value::String(value.clone()));
        }
    }
    AppSettings::from_value(Value::Object(object)).context("parse native runtime settings snapshot")
}

/// Prevent credentials owned by the native session from reaching helper
/// processes. Environment-provided keys are scrubbed too: a child command is
/// not a provider request and has no reason to receive them.
pub(crate) fn scrub_credentials_from_child(command: &mut std::process::Command) {
    for name in CREDENTIAL_ENV_NAMES {
        command.env_remove(name);
    }
}

#[cfg(test)]
#[path = "settings_snapshot_tests.rs"]
mod tests;
