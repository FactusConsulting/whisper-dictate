//! Resolve the same provider, credentials, dictionary and inference settings for all entry points.
use crate::dictate::backends::cloud_transcribe::cloud_backend_local_only_checked_with_provider;
#[cfg(feature = "whisper-rs-local")]
use crate::dictate::backends::whisper_local::WhisperBackendConfig;
use crate::dictate::{CloudTranscribeBackend, CloudTranscribeConfig};
#[cfg(feature = "whisper-rs-local")]
use crate::dictate::{ProductionTranscribeBackend, WhisperLocalTranscribeBackend};
use crate::dictionary::SessionDictionary;
use crate::runtime::settings_snapshot::RuntimeSettingsSnapshot;
use anyhow::{anyhow, bail, Result};

#[cfg(feature = "whisper-rs-local")]
type Backend = ProductionTranscribeBackend<WhisperLocalTranscribeBackend>;
#[cfg(not(feature = "whisper-rs-local"))]
type Backend = CloudTranscribeBackend;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ConfiguredBackend {
    Whisper,
    Cloud,
}

impl ConfiguredBackend {
    pub(crate) fn from_value(value: &str) -> Result<Self> {
        match value.trim() {
            name if name.eq_ignore_ascii_case("whisper") => Ok(Self::Whisper),
            name if name.eq_ignore_ascii_case("openai") => Ok(Self::Cloud),
            other => bail!("unsupported stt_backend {other:?}; expected whisper or openai"),
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Whisper => "whisper",
            Self::Cloud => "openai",
        }
    }
}

pub(crate) struct BuiltBackend {
    pub configured: ConfiguredBackend,
    pub backend: Backend,
    pub model: String,
}

pub(crate) enum Usage<'a> {
    Recording(&'a SessionDictionary),
    #[cfg(native_session)]
    PushToTalk {
        dictionary: &'a crate::dictionary::RuntimeDictionarySettings,
        active: &'a std::sync::Arc<std::sync::atomic::AtomicBool>,
    },
}

pub(crate) fn build(runtime: &RuntimeSettingsSnapshot, usage: Usage<'_>) -> Result<BuiltBackend> {
    let settings = runtime.settings();
    let configured = ConfiguredBackend::from_value(&settings.stt_backend)?;
    let cloud = configured == ConfiguredBackend::Cloud;
    let make_cloud = || {
        let provider = runtime.stt_provider();
        let config = CloudTranscribeConfig::from_env_with_provider(
            |key| runtime.value(key).map(str::to_owned),
            provider,
        );
        let backend = match usage {
            Usage::Recording(dictionary) => build_cloud_backend(
                config,
                dictionary,
                settings.local_only,
                provider,
                settings.stt_keywords,
            )?,
            #[cfg(native_session)]
            Usage::PushToTalk { dictionary, active } => {
                cloud_backend(config, settings.local_only, provider)?
                    .with_keywords(settings.stt_keywords)
                    .with_runtime_activity(std::sync::Arc::clone(active))
                    .with_reloading_prompt_settings(dictionary.clone())
            }
        };
        Ok::<_, anyhow::Error>(backend.with_transcription_guards(guards(runtime)))
    };
    #[cfg(feature = "whisper-rs-local")]
    {
        let mut identity = None;
        let backend = ProductionTranscribeBackend::select(cloud, make_cloud, || {
            let (local, model) = build_local(runtime, &usage)?;
            identity = Some(model);
            Ok(local)
        })?;
        Ok(BuiltBackend {
            configured,
            backend,
            model: identity.unwrap_or_else(|| settings.stt_model.clone()),
        })
    }
    #[cfg(not(feature = "whisper-rs-local"))]
    {
        if !cloud {
            bail!("local transcription requires a shipping build with whisper-rs-local");
        }
        Ok(BuiltBackend {
            configured,
            backend: make_cloud()?,
            model: settings.stt_model.clone(),
        })
    }
}

fn guards(
    runtime: &RuntimeSettingsSnapshot,
) -> crate::dictate::backends::hallucination::TranscriptionGuards {
    crate::dictate::backends::hallucination::TranscriptionGuards::from_lookup(|key| {
        runtime.value(key).map(str::to_owned)
    })
}

pub(crate) fn cloud_backend(
    config: CloudTranscribeConfig,
    local_only: bool,
    provider: &str,
) -> Result<CloudTranscribeBackend> {
    if config.model.is_empty() {
        bail!("cloud transcription requires a configured stt_model");
    }
    if crate::cloud_api::hviske_local::LocalModel::from_alias(&config.model).is_none()
        && config.api_key.trim().is_empty()
        && !crate::privacy::is_loopback_url(&config.base_url)
    {
        bail!("cloud transcription requires a saved API key or VOICEPI_STT_API_KEY/GROQ_API_KEY/OPENAI_API_KEY");
    }
    cloud_backend_local_only_checked_with_provider(local_only, config, provider)
        .map_err(|error| anyhow!("cloud backend rejected: {error}"))
}

pub(crate) fn build_cloud_backend(
    config: CloudTranscribeConfig,
    dictionary: &SessionDictionary,
    local_only: bool,
    provider: &str,
    keywords: bool,
) -> Result<CloudTranscribeBackend> {
    if config.model == crate::cloud_api::OPENAI_LIVE_MODEL {
        bail!("Live transcription requires push-to-talk. Select gpt-transcribe for files and benchmarks.");
    }
    let backend = cloud_backend(config, local_only, provider)?;
    let terms = dictionary
        .dictionary
        .prompt_terms(dictionary.max_terms, dictionary.max_chars);
    Ok(backend
        .with_static_prompt_terms(terms)
        .with_keywords(keywords))
}

#[cfg(feature = "whisper-rs-local")]
pub(crate) fn whisper_backend_config_with(
    lookup: impl Fn(&str) -> Option<String>,
) -> WhisperBackendConfig {
    let get = |name| {
        lookup(name)
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
    };
    WhisperBackendConfig {
        language: get("VOICEPI_LANG"),
        initial_prompt: get("VOICEPI_INITIAL_PROMPT"),
    }
}

#[cfg(feature = "whisper-rs-local")]
pub(crate) fn build_local(
    runtime: &RuntimeSettingsSnapshot,
    usage: &Usage<'_>,
) -> Result<(WhisperLocalTranscribeBackend, String)> {
    use crate::whisper::{self, IdleUnloadingModel};
    let settings = runtime.settings();
    let selection = whisper::dispatch::resolve_model(
        runtime.value(whisper::MODEL_PATH_ENV),
        Some(&settings.model),
    )?;
    let idle = runtime
        .value(whisper::IDLE_UNLOAD_ENV)
        .map(whisper::idle::parse_idle_timeout_str)
        .transpose()?
        .flatten();
    let policy =
        whisper::gpu::parse_gpu_policy(runtime.value(whisper::GPU_ENV), Some(&settings.device))?;
    let no_timestamps = crate::privacy::truthy(runtime.value(whisper::NO_TIMESTAMPS_ENV));
    let mut config = whisper_backend_config_with(|key| runtime.value(key).map(str::to_owned));
    let identity = match usage {
        Usage::Recording(dictionary) => {
            dictionary.fold_into_prompt(&mut config.initial_prompt);
            selection.path.display().to_string()
        }
        #[cfg(native_session)]
        Usage::PushToTalk { .. } => {
            whisper::LocalWhisper::check_gpu_capacity(&selection, policy)?;
            whisper::accel::begin_session(policy);
            settings.model.clone()
        }
    };
    let model =
        IdleUnloadingModel::for_local_whisper_with_policy(selection, idle, policy, no_timestamps);
    let backend = WhisperLocalTranscribeBackend::new(model, config);
    #[cfg(native_session)]
    let backend = match usage {
        Usage::Recording(_) => backend,
        Usage::PushToTalk { dictionary, .. } => {
            backend.with_reloading_prompt_settings((*dictionary).clone())
        }
    };
    Ok((backend.with_transcription_guards(guards(runtime)), identity))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recorded_audio_uses_migrated_model_and_rejects_live_before_upload() {
        let mut runtime = RuntimeSettingsSnapshot::from_pairs([
            ("VOICEPI_STT_BACKEND".into(), "openai".into()),
            ("VOICEPI_STT_MODEL".into(), "whisper-1".into()),
            ("VOICEPI_STT_API_KEY".into(), "fixture".into()),
        ])
        .unwrap();
        let dictionary = crate::dictionary::load_session_dictionary_with(&|_| None);
        let batch = build(&runtime, Usage::Recording(&dictionary)).unwrap();
        assert_eq!(batch.model, "gpt-transcribe");
        assert_eq!(batch.configured, ConfiguredBackend::Cloud);

        runtime
            .set("VOICEPI_STT_MODEL", "gpt-live-transcribe")
            .unwrap();
        let error = build(&runtime, Usage::Recording(&dictionary))
            .err()
            .unwrap();
        assert!(error.to_string().contains("push-to-talk"));
    }
}
