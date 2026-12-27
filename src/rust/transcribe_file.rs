//! Public file transcription command.
//!
//! The decoder intentionally accepts only 16 kHz mono WAV. Keeping decoding
//! inside the existing `hound` path avoids adding an ffmpeg runtime dependency
//! to the desktop app; errors include the exact conversion command for other
//! formats. Backend construction reuses the same local whisper.cpp and
//! OpenAI-compatible cloud implementations as live Rust dictation.

use std::io::Write;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, Context, Result};
use serde::Serialize;

use crate::dictate::provenance::ENGINE_RUST_IN_PROCESS;
use crate::dictate::{TranscribeBackend, TranscribeResult};
use crate::dictionary::{ReplacementChange, SessionDictionary};
use crate::postprocess::{postprocess_text, PostprocessSettings, RedactionSummary};
use crate::runtime::settings_snapshot::RuntimeSettingsSnapshot;
use crate::speech_backend::{build, ConfiguredBackend, Usage};

const WAV_CONVERSION_HINT: &str =
    "convert it first with: ffmpeg -i INPUT -ac 1 -ar 16000 OUTPUT.wav";

#[derive(Debug, Serialize)]
pub struct TranscribeFileReport {
    pub ts: f64,
    pub event: &'static str,
    pub engine: &'static str,
    pub stt_backend: &'static str,
    pub stt_impl: String,
    pub stt_accel: String,
    pub text: String,
    pub text_preview: String,
    pub text_chars: usize,
    pub raw_text: String,
    pub dictionary_text: String,
    pub dictionary_terms: Vec<String>,
    pub dictionary_replacements: Vec<ReplacementChange>,
    pub source_file: String,
    pub recording_s: f64,
    pub audio_duration_s: f64,
    pub post_boost_dbfs: Option<f64>,
    pub audio_raw_dbfs: Option<f64>,
    pub audio_peak: Option<f64>,
    pub audio_gain: Option<f64>,
    pub audio_noise_dbfs: Option<f64>,
    pub audio_snr_db: Option<f64>,
    pub audio_input_status: Option<String>,
    pub compute_s: f64,
    pub real_time_factor: f64,
    pub language: String,
    pub language_probability: Option<f64>,
    pub gate: Option<String>,
    pub model: String,
    pub device: String,
    pub compute_type: String,
    pub segments: Vec<serde_json::Value>,
    pub post_processor: String,
    pub post_mode: String,
    pub post_model: String,
    pub post_changed: bool,
    pub post_fallback: bool,
    pub post_error: Option<String>,
    pub post_latency_ms: u64,
    pub post_redacted: bool,
    pub post_redactions: Vec<RedactionSummary>,
}

/// Resolve settings after validating the path. Do not publish credentials to the process.
pub fn handle(path: &Path, json: bool) -> Result<()> {
    let runtime = initialize_after_input_validation(path, load_runtime)?;
    let lookup = |name: &str| runtime.value(name).map(str::to_owned);
    let dictionary = crate::dictionary::load_session_dictionary_with(&lookup);
    let built_backend = build(&runtime, Usage::Recording(&dictionary))?;
    let mut post_settings = crate::postprocess::settings_from_env_with(lookup);
    let mut report = transcribe_path(
        path,
        built_backend.configured,
        &built_backend.backend,
        &built_backend.model,
        &dictionary,
        &mut post_settings,
    )?;
    report.device.clone_from(&runtime.settings().device);
    write_report(&mut std::io::stdout().lock(), &report, json)
}

pub(crate) fn initialize_after_input_validation<T>(
    path: &Path,
    initialize: impl FnOnce() -> Result<T>,
) -> Result<T> {
    validate_input_path(path)?;
    initialize()
}

pub(crate) fn load_runtime() -> Result<RuntimeSettingsSnapshot> {
    let raw = crate::config::load_raw_config()
        .context("load active configuration for transcribe-file")?;
    RuntimeSettingsSnapshot::from_config(&raw, [])
}

pub(crate) fn validate_input_path(path: &Path) -> Result<()> {
    if !path.exists() {
        return Err(anyhow!("input file does not exist: {}", path.display()));
    }
    if !path.is_file() {
        return Err(anyhow!("input path is not a file: {}", path.display()));
    }
    let is_wav = path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("wav"));
    if !is_wav {
        return Err(anyhow!(
            "unsupported audio format for {}: only 16 kHz mono WAV is supported; {WAV_CONVERSION_HINT}",
            path.display()
        ));
    }
    Ok(())
}

pub(crate) fn transcribe_path(
    path: &Path,
    configured: ConfiguredBackend,
    backend: &dyn TranscribeBackend,
    resolved_model: &str,
    dictionary: &SessionDictionary,
    post_settings: &mut PostprocessSettings,
) -> Result<TranscribeFileReport> {
    validate_input_path(path)?;
    let pcm = crate::whisper::decode_wav_16k_mono(path).map_err(|error| {
        anyhow!(
            "cannot decode {}: {error:#}; supported input is 16 kHz mono WAV; \
             {WAV_CONVERSION_HINT}",
            path.display()
        )
    })?;
    let result = backend
        .transcribe(&pcm, crate::whisper::WHISPER_SAMPLE_RATE_HZ)
        .map_err(|error| anyhow!("{error}"))?;
    build_report(
        path,
        configured,
        result,
        resolved_model,
        dictionary,
        post_settings,
    )
}

fn build_report(
    path: &Path,
    configured: ConfiguredBackend,
    result: TranscribeResult,
    resolved_model: &str,
    dictionary: &SessionDictionary,
    post_settings: &mut PostprocessSettings,
) -> Result<TranscribeFileReport> {
    let raw_text = if result.raw_text.is_empty() {
        result.text.clone()
    } else {
        result.raw_text.clone()
    };
    let (dictionary_text, dictionary_replacements) = dictionary_replacements_or_original(
        &result.text,
        dictionary.dictionary.apply_replacements(&result.text),
    );
    if !result.language.trim().is_empty() {
        post_settings.lang.clone_from(&result.language);
    }
    let dictionary_changed = dictionary_text != result.text;
    let hallucinated = if dictionary_changed {
        crate::dictate::backends::is_hallucination(dictionary_text.trim())
    } else {
        result.is_hallucination
    };
    // Match the live session: dictionary replacements run first, then the
    // corrected text is classified. A flagged whole-text hallucination never
    // reaches an LLM post-processor and never becomes user-visible output.
    let post_input = if hallucinated {
        ""
    } else {
        dictionary_text.as_str()
    };
    let post = postprocess_text(post_input, post_settings);
    let text_preview = compact_text(&post.text, 240);
    let text_chars = post.text.chars().count();
    let compute_s = result.latency_ms as f64 / 1_000.0;
    let real_time_factor = if result.duration_s > 0.0 {
        compute_s / result.duration_s
    } else {
        0.0
    };
    let dictionary_terms = if configured == ConfiguredBackend::Cloud {
        result.dictionary_terms.unwrap_or_default().into_vec()
    } else {
        dictionary
            .dictionary
            .prompt_terms(dictionary.max_terms, dictionary.max_chars)
    };
    let language = report_language(&result.language, Some(&post_settings.lang));
    Ok(TranscribeFileReport {
        ts: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs_f64(),
        event: "file_transcription",
        engine: ENGINE_RUST_IN_PROCESS,
        stt_backend: configured.as_str(),
        stt_impl: result.stt_impl,
        stt_accel: result.stt_accel,
        text: post.text,
        text_preview,
        text_chars,
        raw_text,
        dictionary_text,
        dictionary_terms,
        dictionary_replacements,
        source_file: path.display().to_string(),
        recording_s: result.duration_s,
        audio_duration_s: result.duration_s,
        post_boost_dbfs: None,
        audio_raw_dbfs: None,
        audio_peak: None,
        audio_gain: None,
        audio_noise_dbfs: None,
        audio_snr_db: None,
        audio_input_status: None,
        compute_s,
        real_time_factor,
        language,
        language_probability: (result.language_probability > 0.0)
            .then_some(result.language_probability),
        gate: result.gate,
        model: resolved_model.to_owned(),
        device: String::new(),
        // whisper.cpp quantisation is encoded in the model file.
        compute_type: String::new(),
        segments: Vec::new(),
        post_processor: post.provider,
        post_mode: post.mode,
        post_model: post.model,
        post_changed: post.changed,
        post_fallback: post.fallback,
        post_error: (!post.error.is_empty()).then_some(post.error),
        post_latency_ms: post.latency_ms,
        post_redacted: post.redacted,
        post_redactions: post.redactions,
    })
}

pub(crate) fn dictionary_replacements_or_original(
    text: &str,
    replacements: Result<(String, Vec<ReplacementChange>)>,
) -> (String, Vec<ReplacementChange>) {
    replacements.unwrap_or_else(|_| {
        eprintln!(
            "[transcribe-file] dictionary replacements failed; using the original transcript"
        );
        (text.to_owned(), Vec::new())
    })
}

pub(crate) fn report_language(detected: &str, configured: Option<&str>) -> String {
    [Some(detected), configured]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|value| !value.is_empty())
        .unwrap_or("auto")
        .to_owned()
}

pub(crate) fn compact_text(text: &str, limit: usize) -> String {
    let compact = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if compact.chars().count() <= limit {
        return compact;
    }
    let keep = limit.saturating_sub(3);
    format!("{}...", compact.chars().take(keep).collect::<String>())
}

pub(crate) fn write_report(
    writer: &mut dyn Write,
    report: &TranscribeFileReport,
    json: bool,
) -> Result<()> {
    if json {
        serde_json::to_writer(&mut *writer, report).context("serialize transcription report")?;
        writeln!(writer).context("write transcription report")?;
    } else {
        writeln!(writer, "{}", report.text).context("write transcript")?;
    }
    Ok(())
}
