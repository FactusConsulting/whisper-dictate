//! In-process dictation via live OpenAI sessions or a single WAV request to
//! an OpenAI-compatible endpoint. Local Hviske uses a fixed loopback service.

use std::io::Cursor;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use super::hallucination::{is_hallucination, speech_rate_exceeded, TranscriptionGuards};
use super::profile_overrides::ProfileOverrideSlots;
use crate::cloud_api::hviske_local::{self, LocalModel};
use crate::cloud_api::{
    cloud_transcribe_for_provider, uses_openai_hints, validate_transcription_model,
    CloudTranscriptionRequest, CloudTranscriptionResult, DEFAULT_OPENAI_BASE_URL,
    OPENAI_LIVE_MODEL, OPENAI_MODEL,
};
use crate::dictate::{TranscribeBackend, TranscribeError, TranscribeResult};
use crate::live::LiveSession;

/// `settings_schema.json` env keys for the cloud STT backend.
pub const STT_BACKEND_ENV: &str = "VOICEPI_STT_BACKEND";
pub const STT_BASE_URL_ENV: &str = "VOICEPI_STT_BASE_URL";
pub const STT_MODEL_ENV: &str = "VOICEPI_STT_MODEL";
pub const STT_TIMEOUT_MS_ENV: &str = "VOICEPI_STT_TIMEOUT_MS";
/// Spoken-language + initial-prompt hints, shared with the local backend
/// (the CLI reads the same vars).
pub const LANG_ENV: &str = "VOICEPI_LANG";
pub const INITIAL_PROMPT_ENV: &str = "VOICEPI_INITIAL_PROMPT";

/// `stt_backend` value that selects this cloud backend.
pub const STT_BACKEND_CLOUD: &str = "openai";

const DEFAULT_STT_TIMEOUT_MS: u64 = 30_000;
const STT_TIMEOUT_MIN_MS: u64 = 100;

/// Resolved cloud-STT settings. Mirrors the fields
/// [`crate::cloud_api::cloud_transcribe`] consumes.
#[derive(Debug, Clone)]
pub struct CloudTranscribeConfig {
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub timeout_ms: u64,
    pub language: Option<String>,
    pub prompt: Option<String>,
}

impl CloudTranscribeConfig {
    /// Build from the process environment (the `VOICEPI_STT_*` vars the UI
    /// exports into the worker command). Convenience wrapper around
    /// [`Self::from_env_with`].
    pub fn from_env() -> Self {
        Self::from_env_with(|name| std::env::var(name).ok())
    }

    /// Testable core: resolves every field through `lookup` so the parse is
    /// unit-tested without touching process env. The API key follows the
    /// same precedence as `ui/api_keys.rs::load_stt_api_key_from_env`:
    /// the STT-specific key first, then ONLY the generic var for the
    /// provider implied by `base_url` (groq vs openai).
    pub fn from_env_with(lookup: impl Fn(&str) -> Option<String>) -> Self {
        Self::from_env_with_provider(lookup, "")
    }

    pub fn from_env_with_provider(lookup: impl Fn(&str) -> Option<String>, provider: &str) -> Self {
        let get = |name: &str| {
            lookup(name)
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty())
        };
        let timeout_ms = get(STT_TIMEOUT_MS_ENV)
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|v| v.is_finite())
            .map(|v| (v.trunc().max(0.0) as u64).max(STT_TIMEOUT_MIN_MS))
            .unwrap_or(DEFAULT_STT_TIMEOUT_MS);
        let model = lookup(STT_MODEL_ENV);
        if let Some(local_model) = model.as_deref().and_then(LocalModel::from_alias) {
            return Self {
                base_url: hviske_local::BASE_URL.to_owned(),
                api_key: String::new(),
                model: local_model.alias().to_owned(),
                timeout_ms,
                language: Some(hviske_local::LANGUAGE.to_owned()),
                prompt: None,
            };
        }
        let base_url = get(STT_BASE_URL_ENV).unwrap_or_else(|| DEFAULT_OPENAI_BASE_URL.to_owned());
        let api_key = crate::cloud_api::resolve_api_key_with("", &base_url, &lookup);
        let model = match model {
            Some(model) => model.trim().to_owned(),
            None if uses_openai_hints(provider, &base_url, OPENAI_MODEL) => OPENAI_MODEL.to_owned(),
            None => String::new(),
        };
        Self {
            base_url,
            api_key,
            model,
            timeout_ms,
            language: get(LANG_ENV),
            prompt: get(INITIAL_PROMPT_ENV),
        }
    }
}

/// True when the operator selected the cloud STT backend
/// (`VOICEPI_STT_BACKEND=openai`). Case-insensitive; unset / any other
/// value resolves to false (local Whisper).
pub fn cloud_backend_requested_from_env() -> bool {
    std::env::var(STT_BACKEND_ENV)
        .map(|v| v.trim().eq_ignore_ascii_case(STT_BACKEND_CLOUD))
        .unwrap_or(false)
}

/// Reject remote transcription under local-only policy. Local Hviske uses
/// a fixed loopback service and requires successful CUDA readiness checks.
pub fn cloud_backend_local_only_checked(
    local_only: bool,
    config: CloudTranscribeConfig,
) -> Result<CloudTranscribeBackend, String> {
    cloud_backend_local_only_checked_with_provider(local_only, config, "")
}

/// Build a cloud backend while preserving the caller's selected provider.
///
/// A model name alone never authorizes a connection to OpenAI Realtime.
pub fn cloud_backend_local_only_checked_with_provider(
    local_only: bool,
    config: CloudTranscribeConfig,
    provider: &str,
) -> Result<CloudTranscribeBackend, String> {
    if let Some(model) = LocalModel::from_alias(&config.model) {
        hviske_local::require_custom_provider(provider).map_err(|e| format!("{e:#}"))?;
        hviske_local::ensure_ready(model).map_err(|e| format!("{e:#}"))?;
        let mut backend = CloudTranscribeBackend::new_with_provider(config, provider);
        backend.route = ApiRoute::LocalHviske { ready: true };
        return Ok(backend);
    }
    crate::privacy::assert_local_backend(
        local_only,
        STT_BACKEND_CLOUD,
        "STT",
        Some(&config.base_url),
    )
    .map_err(|e| format!("{e:#}"))?;
    validate_transcription_model(provider, &config.base_url, &config.model)
        .map_err(|e| e.to_string())?;
    Ok(CloudTranscribeBackend::new_with_provider(config, provider))
}

/// Encode mono `f32` PCM at `sample_rate` Hz to a 16-bit PCM WAV byte
/// buffer -- the shape the OpenAI-compatible `/audio/transcriptions`
/// endpoint accepts. Samples are clamped to [-1.0, 1.0] before scaling to
/// avoid `i16` wrap on out-of-range input.
pub fn encode_wav_mono_16bit(pcm: &[f32], sample_rate: u32) -> Result<Vec<u8>, String> {
    encode_wav_with_gain(pcm, sample_rate, 1.0)
}

fn encode_wav_with_gain(pcm: &[f32], sample_rate: u32, gain: f32) -> Result<Vec<u8>, String> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut cursor = Cursor::new(Vec::with_capacity(44 + pcm.len() * 2));
    {
        let mut writer =
            hound::WavWriter::new(&mut cursor, spec).map_err(|e| format!("wav writer: {e}"))?;
        for &sample in pcm {
            let scaled = ((sample * gain).clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16;
            writer
                .write_sample(scaled)
                .map_err(|e| format!("wav sample: {e}"))?;
        }
        writer
            .finalize()
            .map_err(|e| format!("wav finalize: {e}"))?;
    }
    Ok(cursor.into_inner())
}

/// Both transports apply the same speech-rate guard and credit blacklist.
fn map_cloud_result_with_max_cps(
    result: CloudTranscriptionResult,
    latency_ms: u64,
    duration_s: f64,
    (stt_impl, stt_accel): (&str, &str),
    requested_language: Option<&str>,
    max_chars_per_second: f64,
) -> TranscribeResult {
    let mut text = result.text;
    text.truncate(text.trim_end().len());
    let prefix = text.len() - text.trim_start().len();
    if prefix != 0 {
        text.drain(..prefix);
    }
    if speech_rate_exceeded(&text, duration_s, max_chars_per_second) {
        text.clear();
    }
    let hallucinated = is_hallucination(&text);
    // If the server omits detection, preserve the effective request hint
    // so post-processing uses this utterance's profile, not a stale default.
    let language = result
        .language
        .map(|l| l.trim().to_owned())
        .filter(|l| !l.is_empty())
        .or_else(|| {
            requested_language
                .map(|l| l.trim().to_owned())
                .filter(|l| !l.is_empty())
        })
        .unwrap_or_default();
    TranscribeResult {
        text,
        language,
        latency_ms,
        duration_s,
        is_hallucination: hallucinated,
        gate: None,
        stt_impl: stt_impl.to_owned(),
        stt_accel: stt_accel.to_owned(),
        ..Default::default()
    }
}

/// Live requests must report the hints sent at press time, not a later
/// dictionary or profile snapshot taken when the recording ends.
struct LiveUtterance {
    session: LiveSession,
    language: Option<String>,
    terms: Vec<String>,
}

struct DecodedUtterance {
    result: CloudTranscriptionResult,
    language: Option<String>,
    terms: Vec<String>,
}

/// Resolve the API transport and prompt contract once, not for each audio frame.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ApiRoute {
    LocalHviske { ready: bool },
    HostedHviske,
    OpenAiLive,
    OpenAiBatch,
    Compatible,
}

impl ApiRoute {
    fn resolve(config: &CloudTranscribeConfig, provider: &str) -> Self {
        let model = config.model.trim();
        if model == OPENAI_LIVE_MODEL {
            Self::OpenAiLive
        } else if uses_openai_hints(provider, &config.base_url, model) {
            Self::OpenAiBatch
        } else if LocalModel::from_alias(model).is_some() {
            Self::LocalHviske { ready: false }
        } else if crate::cloud_api::is_hviske_model(model) {
            Self::HostedHviske
        } else {
            Self::Compatible
        }
    }
}

pub struct CloudTranscribeBackend {
    config: CloudTranscribeConfig,
    provider: String,
    route: ApiRoute,
    overrides: ProfileOverrideSlots,
    static_terms: Vec<String>,
    keywords: bool,
    runtime_active: Option<Arc<AtomicBool>>,
    live: Mutex<Option<LiveUtterance>>,
}

impl CloudTranscribeBackend {
    pub fn new(config: CloudTranscribeConfig) -> Self {
        Self::new_with_provider(config, "")
    }

    pub fn new_with_provider(config: CloudTranscribeConfig, provider: &str) -> Self {
        Self {
            route: ApiRoute::resolve(&config, provider.trim()),
            config,
            provider: provider.trim().to_owned(),
            static_terms: Vec::new(),
            keywords: true,
            runtime_active: None,
            live: Mutex::new(None),
            overrides: ProfileOverrideSlots::new(
                "cloud STT backend model is stamped at construction",
            ),
        }
    }

    /// Terms already selected within the session's dictionary budgets.
    /// The configured prompt must contain only the user's free context.
    pub fn with_static_prompt_terms(mut self, terms: Vec<String>) -> Self {
        self.static_terms = terms;
        self
    }

    pub fn with_keywords(mut self, enabled: bool) -> Self {
        self.keywords = enabled;
        self
    }

    pub fn with_runtime_activity(mut self, active: Arc<AtomicBool>) -> Self {
        self.runtime_active = Some(active);
        self
    }

    /// Bind speech-gate and rate-limit settings to this in-process session.
    pub(crate) fn with_transcription_guards(self, guards: TranscriptionGuards) -> Self {
        self.overrides.set_guards(guards);
        self
    }

    fn effective_transcription_guards(&self) -> TranscriptionGuards {
        self.overrides.guards()
    }

    /// Refresh the vocabulary per utterance. Keep the configured prompt separate.
    pub fn with_reloading_prompt(
        mut self,
        precedence: crate::dictionary::ReloadPrecedence,
    ) -> Self {
        self.overrides
            .set_prompt_reload(crate::dictionary::ReloadingDictionary::new(precedence));
        self
    }

    /// Attach a dictionary prompt provider owned by the in-process runtime.
    #[cfg(any(test, native_session))]
    pub(crate) fn with_reloading_prompt_settings(
        mut self,
        settings: crate::dictionary::RuntimeDictionarySettings,
    ) -> Self {
        self.overrides
            .set_prompt_reload(crate::dictionary::ReloadingDictionary::from_settings(
                settings,
            ));
        self
    }

    fn effective_prompt(&self) -> (Option<String>, Vec<String>) {
        let base = self.config.prompt.as_deref();
        match self.route {
            ApiRoute::LocalHviske { .. } | ApiRoute::HostedHviske => (None, Vec::new()),
            ApiRoute::OpenAiLive | ApiRoute::OpenAiBatch => {
                self.overrides
                    .prompt_parts(base, &self.static_terms, self.keywords)
            }
            ApiRoute::Compatible => self.overrides.prompt(base, &self.static_terms),
        }
    }

    fn request_language(&self) -> Option<String> {
        self.overrides
            .language_or(self.config.language.clone())
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("auto"))
    }

    pub(crate) fn is_live(&self) -> bool {
        self.route == ApiRoute::OpenAiLive
    }

    fn finish_live(&self) -> anyhow::Result<DecodedUtterance> {
        let utterance = self
            .live
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()
            .ok_or_else(|| {
                anyhow::anyhow!(
                "{OPENAI_LIVE_MODEL} requires an active recording; use {OPENAI_MODEL} for files"
            )
            })?;
        let text = utterance.session.finish()?;
        Ok(DecodedUtterance {
            result: CloudTranscriptionResult {
                text,
                language: None,
            },
            language: utterance.language,
            terms: utterance.terms,
        })
    }

    fn upload(
        &self,
        audio: &crate::audio_dsp::GatedAudio<'_>,
        sample_rate: u32,
    ) -> anyhow::Result<DecodedUtterance> {
        let wav = encode_wav_with_gain(audio.trimmed, sample_rate, audio.metrics.gain as f32)
            .map_err(|error| anyhow::anyhow!("wav encode failed: {error}"))?;
        let (prompt, terms) = self.effective_prompt();
        let language = self.request_language();
        let request = CloudTranscriptionRequest::new(
            &self.config.base_url,
            &self.config.api_key,
            &self.config.model,
            &wav,
            language.as_deref(),
            prompt.as_deref(),
            self.config.timeout_ms,
        )
        .with_keywords(&terms);
        Ok(DecodedUtterance {
            result: cloud_transcribe_for_provider(&self.provider, request)?,
            language,
            terms,
        })
    }

    /// Read-only view of the resolved config (tests / diagnostics).
    pub fn config(&self) -> &CloudTranscribeConfig {
        &self.config
    }

    #[cfg(native_session)]
    pub(crate) fn startup_accel(&self) -> &'static str {
        if matches!(self.route, ApiRoute::LocalHviske { ready: true }) {
            hviske_local::DEVICE
        } else {
            crate::whisper::Accel::Unknown.as_str()
        }
    }

    pub fn stt_impl(&self) -> &'static str {
        if matches!(self.route, ApiRoute::LocalHviske { ready: true }) {
            crate::dictate::provenance::STT_IMPL_HVISKE_LOCAL
        } else {
            crate::dictate::provenance::cloud_stt_impl_for_base_url(&self.config.base_url)
        }
    }
}

impl TranscribeBackend for CloudTranscribeBackend {
    fn start_live(
        &self,
        preview: Arc<dyn Fn(String) + Send + Sync>,
    ) -> Result<(), TranscribeError> {
        if !self.is_live() {
            return Ok(());
        }
        validate_transcription_model(&self.provider, &self.config.base_url, &self.config.model)
            .map_err(|error| TranscribeError::Backend(error.to_string()))?;
        let mut live = self.live.lock().unwrap_or_else(|p| p.into_inner());
        if live.is_some() {
            return Err(TranscribeError::Backend(
                "live recording already active".to_owned(),
            ));
        }
        let language = self.request_language();
        let (prompt, terms) = self.effective_prompt();
        let mut session = LiveSession::start(
            self.config.api_key.clone(),
            self.config.timeout_ms,
            language.clone(),
            prompt,
            terms.clone(),
            preview,
        )
        .map_err(|error| {
            TranscribeError::Backend(format!("live transcription failed: {error:#}"))
        })?;
        if let Some(active) = &self.runtime_active {
            session = session.with_runtime_activity(Arc::clone(active));
        }
        *live = Some(LiveUtterance {
            session,
            language,
            terms,
        });
        Ok(())
    }

    fn push_live(&self, pcm: &[f32]) {
        if !self.is_live() {
            return;
        }
        if let Some(live) = self.live.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
            live.session.push(pcm);
        }
    }

    fn cancel_live(&self) {
        if self.is_live() {
            let _cancelled = self.live.lock().unwrap_or_else(|p| p.into_inner()).take();
        }
    }

    fn transcribe(
        &self,
        pcm: &[f32],
        sample_rate: u32,
    ) -> Result<TranscribeResult, TranscribeError> {
        // Gate before upload or live commit. Both paths use the trimmed
        // duration for the speech-rate guard and retain pre-boost metrics.
        let guards = self.effective_transcription_guards();
        let audio = crate::audio_dsp::gate_and_trim(pcm, &guards.thresholds);
        let duration_s = audio.duration_s(sample_rate);
        if let Some(reason) = audio.reject {
            self.cancel_live();
            return Ok(TranscribeResult {
                gate: Some(reason),
                duration_s,
                audio_metrics: Some(audio.metrics),
                ..Default::default()
            });
        }
        let local_hviske = matches!(self.route, ApiRoute::LocalHviske { .. });
        let started = Instant::now();
        let DecodedUtterance {
            result,
            language,
            terms,
        } = if self.is_live() {
            self.finish_live()
        } else {
            self.upload(&audio, sample_rate)
        }
        .map_err(|error| {
            let message = if local_hviske {
                format!("{error:#}")
            } else {
                format!("cloud transcription failed: {error:#}")
            };
            TranscribeError::Backend(message).with_audio(audio.metrics.clone())
        })?;
        let latency_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        let mut result = map_cloud_result_with_max_cps(
            result,
            latency_ms,
            duration_s,
            if local_hviske {
                // The transport verified the model and CUDA device in this response.
                (
                    crate::dictate::provenance::STT_IMPL_HVISKE_LOCAL,
                    hviske_local::DEVICE,
                )
            } else {
                (self.stt_impl(), crate::whisper::Accel::Unknown.as_str())
            },
            language.as_deref(),
            guards.max_chars_per_second,
        );
        result.audio_metrics = Some(audio.metrics);
        result.dictionary_terms = (!terms.is_empty()).then(|| terms.into_boxed_slice());
        Ok(result)
    }

    fn apply_profile_overrides(&self, settings: &std::collections::BTreeMap<String, String>) {
        self.overrides.apply(settings);
    }
}

#[cfg(test)]
#[path = "cloud_transcribe_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "cloud_transcribe_http_tests.rs"]
mod http_tests;
