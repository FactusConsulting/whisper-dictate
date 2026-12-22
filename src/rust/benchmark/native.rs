//! Native Rust benchmark runner — the sole benchmark surface.
//!
//! Drives the same corpus through the same [`crate::dictate::TranscribeBackend`]
//! the live dictation path uses. Preserves the [`super::format_summary_line`]
//! contract — user scripts grep for `[benchmark] …`, so byte parity with the
//! historical line shape is non-negotiable.
//!
//! # Scope
//!
//! Two backends are covered natively:
//!
//! * `openai` — cloud STT via [`crate::dictate::CloudTranscribeBackend`].
//!   Always compiled (cloud_api + hound are unconditional deps).
//! * `whisper` — local Whisper via
//!   [`crate::dictate::backends::WhisperLocalTranscribeBackend`]. Gated on
//!   `whisper-rs-local`; on a stock dev build the runner returns
//!   [`NativeBenchError::Unsupported`] and [`super::handle_bench`] surfaces
//!   the rebuild hint.
//!
//! # Configuration source of truth
//!
//! Resolve one typed runtime snapshot per benchmark specification. Override
//! only the selected backend/model; saved credentials retain their endpoint scope.

use std::collections::BTreeMap;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::Result;
use serde_json::{json, Value};

use super::{
    format_summary_line, parse_backend_specs, summarize_results, wer, BackendSpec, BenchmarkEvent,
    MISSING_AUDIO_REASON,
};
use crate::corpus::{corpus_search_paths, load_corpus, resolve_corpus_manifest, CorpusItem};
#[cfg(test)]
use crate::dictate::TranscribeError;
use crate::dictate::{TranscribeBackend, TranscribeResult};
use crate::dictionary::SessionDictionary;
use crate::postprocess::{postprocess_text, settings_from_env_with, PostprocessSettings};
use crate::runtime::settings_snapshot::RuntimeSettingsSnapshot;
use crate::speech_backend::{build, Usage};

pub mod paths_use {
    // Re-export path helpers here so tests can reach them via the module
    // root; the runner uses the sibling `paths` module directly.
    pub use super::super::paths::{appdata_audio_dir, resolve_item_audio};
}

use super::paths::{appdata_audio_dir, resolve_item_audio};
use super::scoring::{cer, normalize_words, term_report};

/// Outcome of the native runner. `Unsupported` is the fallback signal: the
/// caller ([`super::handle_bench`]) surfaces a "rebuild with these features"
/// hint. `Other` is a real failure and bubbles up as the process exit code.
pub enum NativeBenchError {
    /// The build cannot run the SELECTED backend natively. Carries the
    /// reason for the stderr fallback line.
    Unsupported(String),
    /// A hard error the caller should propagate.
    Other(anyhow::Error),
}

impl From<anyhow::Error> for NativeBenchError {
    fn from(e: anyhow::Error) -> Self {
        NativeBenchError::Other(e)
    }
}

/// Entry point wired into [`super::handle_bench`].
///
/// Resolves the corpus manifest (`<app_root>/benchmark/corpus.json` →
/// `<appdata>/benchmark/corpus.json`), runs every item through each
/// configured backend spec, writes per-item JSONL to stdout, and prints the
/// final `[benchmark] …` summary line.
pub fn run() -> Result<(), NativeBenchError> {
    let mut stdout = io::stdout().lock();
    run_to_writer(&mut stdout)
}

/// Same as [`run`], but writes every JSONL line + the summary line to `out`
/// instead of the process stdout. Used by the System tab's "Run benchmark"
/// button to capture the runner's output on a background thread and hand it
/// to the existing `apply_benchmark_results` parser as a synthesised
/// `BackgroundTaskResult.stdout` — no subprocess.
pub fn run_to_writer(out: &mut dyn Write) -> Result<(), NativeBenchError> {
    let app_root = crate::runtime::resource_app_root();
    let appdata = crate::config::platform_config_dir();
    let manifest = resolve_corpus_manifest(Some(&app_root), None, Some(&appdata));
    let Some(manifest) = manifest else {
        let looked = corpus_search_paths(Some(&app_root), Some(&appdata))
            .into_iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(", ");
        writeln!(
            out,
            "[benchmark] no corpus manifest found (looked: {looked}) - \
             see docs/CONFIGURATION.md (Benchmark corpus)"
        )
        .map_err(|e| NativeBenchError::Other(anyhow::anyhow!("write no-manifest line: {e}")))?;
        let _ = out.flush();
        return Ok(());
    };
    let items =
        load_corpus(&manifest).map_err(|e| NativeBenchError::Other(anyhow::anyhow!("{e:#}")))?;
    run_with_writer(&items, &appdata, out)
}

/// Testable core: given a pre-resolved corpus + appdata base, execute the
/// runner and write the JSONL + summary line to stdout. Retained as the thin
/// wrapper unit tests + module callers reach for; new callers should prefer
/// [`run_with_writer`] with an explicit sink.
pub fn run_with(items: &[CorpusItem], appdata: &Path) -> Result<(), NativeBenchError> {
    let mut stdout = io::stdout().lock();
    run_with_writer(items, appdata, &mut stdout)
}

fn runtime_for_spec(raw: &Value, spec: &BackendSpec) -> Result<RuntimeSettingsSnapshot> {
    let mut overrides = vec![("VOICEPI_STT_BACKEND".to_owned(), spec.backend.clone())];
    if let Some(model) = &spec.model {
        overrides.push(("VOICEPI_STT_MODEL".to_owned(), model.clone()));
    }
    RuntimeSettingsSnapshot::from_config(raw, overrides)
}

/// The writer-parameterised core of [`run_with`]. Split out so the UI thread
/// can capture the output into a `Vec<u8>` for its `BackgroundTaskResult`
/// stdout envelope without any process/pipe machinery.
pub fn run_with_writer(
    items: &[CorpusItem],
    appdata: &Path,
    out: &mut dyn Write,
) -> Result<(), NativeBenchError> {
    // Reject an empty corpus BEFORE constructing any backend — a manifest
    // with `"items": []` must not exit `0/0 passed`.
    if items.is_empty() {
        return Err(NativeBenchError::Other(anyhow::anyhow!(
            "at least one benchmark corpus item is required"
        )));
    }

    let raw = crate::config::load_raw_config()?;
    let ambient = std::env::var("VOICEPI_STT_BACKEND").ok();
    let spec_str = raw
        .get("stt_backend")
        .and_then(Value::as_str)
        .or(ambient.as_deref())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("whisper");
    let specs = parse_backend_specs(spec_str)?;

    // Feature + spec-shape gates BEFORE any I/O so the caller gets a fast,
    // clear reason. `Unsupported` is reserved for build-feature mismatches
    // (the dispatcher turns it into a `--features …` hint); everything else
    // uses `Other` so the message reaches the user verbatim.
    for spec in &specs {
        if spec.backend == "whisper" && !cfg!(feature = "whisper-rs-local") {
            return Err(NativeBenchError::Unsupported(
                "native requires --features whisper-rs-local".to_owned(),
            ));
        }
        // `whisper:<model>` specs would silently reuse
        // the env-cached GGML file for every entry (e.g. `whisper:tiny,
        // whisper:large-v3` benchmarks the same model twice) with each row
        // still LABELED with the requested model. Reject the spec up-front
        // so the user is not handed mislabeled comparison data.
        if spec.backend == "whisper" && spec.model.is_some() {
            return Err(NativeBenchError::Other(anyhow::anyhow!(
                "local whisper backend does not support per-spec model qualifier \
                 ('{}'); set VOICEPI_WHISPER_MODEL_PATH or the persisted model \
                 setting and drop the ':<model>' suffix. See docs/CONFIGURATION.md \
                 (Benchmark corpus).",
                spec.raw
            )));
        }
    }

    // Pre-resolve every audio path so both the "skip all when everything is
    // missing" gate and the per-item skip check see the same
    // per-user fallback dir. When NO recording is present, skip backend
    // construction entirely: on a fresh install the local whisper builder
    // would otherwise fail with "no model" before the runner can emit the
    // "record corpus audio to …" hint.
    let resolved_items: Vec<(&CorpusItem, PathBuf)> = items
        .iter()
        .map(|item| (item, resolve_item_audio(&item.audio, Some(appdata))))
        .collect();
    let any_audio_present = resolved_items.iter().any(|(_, p)| p.exists());

    let mut scoring_events = Vec::new();
    for mut spec in specs {
        let runtime = runtime_for_spec(&raw, &spec)?;
        let lookup = |name: &str| runtime.value(name).map(str::to_owned);
        let dictionary = crate::dictionary::load_session_dictionary_with(&lookup);
        let post_settings = settings_from_env_with(lookup);
        let built = any_audio_present
            .then(|| build(&runtime, Usage::Recording(&dictionary)))
            .transpose()?;
        let settings = runtime.settings();
        spec.model = Some(if spec.backend == "whisper" {
            runtime
                .value("VOICEPI_WHISPER_MODEL_PATH")
                .unwrap_or(&settings.model)
                .to_owned()
        } else {
            settings.stt_model.clone()
        });
        let mixed = settings.lang == "da,en";
        for (item, audio) in &resolved_items {
            let mut event = match &built {
                Some(built) => run_one_item(
                    item,
                    audio,
                    &built.backend,
                    &spec,
                    &dictionary,
                    &post_settings,
                    mixed,
                ),
                None => annotate_event(
                    skipped_event(item, audio, MISSING_AUDIO_REASON),
                    item,
                    &spec,
                ),
            };
            event["stt_keywords"] = json!(settings.stt_keywords);
            emit_jsonl(&event, out)?;
            scoring_events.push(scoring_event_from(&event));
        }
    }
    let summary = summarize_results(&scoring_events);
    let hint = appdata_audio_dir(appdata);
    writeln!(out, "{}", format_summary_line(&summary, Some(&hint)))
        .map_err(|e| NativeBenchError::Other(anyhow::anyhow!("write summary line: {e}")))?;
    // Flush after the summary so a piped reader (`tail`, `jq`, the UI's
    // background-task collector) sees the full run even when stdout is
    // block-buffered. Individual JSONL rows are flushed in `emit_jsonl`.
    let _ = out.flush();
    Ok(())
}

fn apply_language_via_profile(backend: &dyn TranscribeBackend, language: Option<&str>) {
    let mut overrides = BTreeMap::new();
    if let Some(lang) = language.map(str::trim).filter(|s| !s.is_empty()) {
        overrides.insert("language".to_owned(), lang.to_owned());
    }
    backend.apply_profile_overrides(&overrides);
}

/// Run one corpus item through `backend`, decoding its WAV first. Missing
/// audio is recorded as a skip (`benchmark_skipped=true`, reason =
/// `MISSING_AUDIO_REASON`) so the summary's "no audio" count is populated.
fn run_one_item(
    item: &CorpusItem,
    audio: &Path,
    backend: &dyn TranscribeBackend,
    spec: &BackendSpec,
    dictionary: &SessionDictionary,
    post_settings: &PostprocessSettings,
    mixed: bool,
) -> Value {
    if !audio.exists() {
        return annotate_event(skipped_event(item, audio, MISSING_AUDIO_REASON), item, spec);
    }
    // Apply this item's language hint (empty → auto/None) BEFORE the
    // transcribe call so a mixed-language corpus decodes each row with the
    // right hint.
    // Do not leak the reference language to a bilingual evaluation.
    apply_language_via_profile(
        backend,
        if mixed {
            Some("da,en")
        } else {
            Some(&item.language)
        },
    );
    let started = Instant::now();
    let event_body = match crate::whisper::decode_wav_16k_mono(audio) {
        Ok(pcm) => match backend.transcribe(&pcm, 16_000) {
            Ok(result) => success_event(item, audio, &result, dictionary, post_settings),
            Err(e) => failure_event(item, audio, &format!("transcribe failed: {e}")),
        },
        Err(e) => failure_event(item, audio, &format!("decode {}: {e:#}", audio.display())),
    };
    let elapsed = started.elapsed().as_secs_f64();
    let mut event = annotate_event(event_body, item, spec);
    if let Value::Object(map) = &mut event {
        map.insert("benchmark_elapsed_s".to_owned(), json!(elapsed));
    }
    event
}

fn skipped_event(item: &CorpusItem, audio: &Path, reason: &str) -> Value {
    json!({
        "event": "benchmark_result",
        "text": "",
        "raw_text": "",
        "source_file": audio.display().to_string(),
        "benchmark_success": false,
        "benchmark_skipped": true,
        "benchmark_error": reason,
        "corpus_id": item.id,
    })
}

fn success_event(
    item: &CorpusItem,
    audio: &Path,
    result: &TranscribeResult,
    dictionary: &SessionDictionary,
    post_settings: &PostprocessSettings,
) -> Value {
    // Apply the dictionary replacement table so the benchmarked text matches
    // what the live session would inject. An empty / disabled dictionary is
    // a passthrough.
    let (dictionary_text, replacements) = dictionary
        .dictionary
        .apply_replacements(&result.text)
        .unwrap_or_else(|_| (result.text.clone(), Vec::new()));
    // Then the post-processor (parity with `vp_audio_file.transcribe_file_event`
    // and the live session's `SessionPostProcess`). `postprocess_text` is a
    // no-op when the processor is `none` / the mode is `raw` / the text is
    // empty, and it falls back to the input on any provider error, so an
    // unconfigured install pays zero cost and a broken post-processor cannot
    // drop the transcript.
    let post = postprocess_text(&dictionary_text, post_settings);
    let final_text = post.text.clone();
    let success = !final_text.is_empty();
    // `raw_text` fallback: cloud backend intentionally leaves the field
    // empty and expects the session/event layer to fall back to the
    // (pre-dictionary) transcript.
    let raw_text = if result.raw_text.is_empty() {
        result.text.clone()
    } else {
        result.raw_text.clone()
    };
    let dictionary_replacements: Vec<Value> = replacements
        .iter()
        .map(|change| {
            json!({
                "from": change.from,
                "to": change.to,
                "count": change.count,
            })
        })
        .collect();
    json!({
        "event": "benchmark_result",
        "text": final_text,
        "raw_text": raw_text,
        "is_hallucination": result.is_hallucination,
        "dictionary_text": dictionary_text,
        "dictionary_replacements": dictionary_replacements,
        "post_processor": post.provider,
        "post_mode": post.mode,
        "post_changed": post.changed,
        "post_fallback": post.fallback,
        "post_error": post.error,
        "post_latency_ms": post.latency_ms,
        "source_file": audio.display().to_string(),
        "recording_s": result.duration_s,
        "audio_duration_s": result.duration_s,
        "compute_s": result.latency_ms as f64 / 1000.0,
        "language": result.language,
        "benchmark_success": success,
        "benchmark_returncode": 0,
        "corpus_id": item.id,
    })
}

fn failure_event(item: &CorpusItem, audio: &Path, error: &str) -> Value {
    json!({
        "event": "benchmark_result",
        "text": "",
        "raw_text": "",
        "source_file": audio.display().to_string(),
        "benchmark_success": false,
        "benchmark_returncode": 1,
        "benchmark_error": error,
        "corpus_id": item.id,
    })
}

/// Attach corpus metadata + WER/CER/term-report to a per-item event so the
/// JSONL row and the scoring aggregate agree — the shape
/// `annotate_event` produces. Kept side-effect free so unit tests can pin
/// the schema without running the backend.
fn annotate_event(mut event: Value, item: &CorpusItem, spec: &BackendSpec) -> Value {
    let Value::Object(map) = &mut event else {
        return event;
    };
    let text = map
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let terms = term_report(item.terms.iter().map(String::as_str), &text);
    map.insert("benchmark_backend_spec".to_owned(), json!(spec.raw));
    map.insert("benchmark_backend".to_owned(), json!(spec.backend));
    map.insert("benchmark_model".to_owned(), json!(spec.model));
    map.insert("corpus_id".to_owned(), json!(item.id));
    map.insert("corpus_category".to_owned(), json!(item.category));
    map.insert("corpus_language".to_owned(), json!(item.language));
    map.insert("reference_text".to_owned(), json!(item.text));
    map.insert("reference_terms".to_owned(), json!(item.terms));
    map.insert("wer".to_owned(), json!(wer(&item.text, &text)));
    map.insert("cer".to_owned(), json!(cer(&item.text, &text)));
    map.insert(
        "exact_match".to_owned(),
        json!(normalize_words(&item.text) == normalize_words(&text)),
    );
    map.insert("term_hits".to_owned(), json!(terms.hits));
    map.insert("term_misses".to_owned(), json!(terms.misses));
    event
}

/// Emit one JSONL line to `out`. Flushes after each row so a piped reader
/// (`tail`, `jq`, the UI's background-task collector) sees incremental
/// progress on a long run instead of a batch dump when the buffer fills.
/// Write errors propagate so
/// a broken pipe fails the run rather than producing a silently-truncated
/// JSONL.
fn emit_jsonl(event: &Value, out: &mut dyn Write) -> Result<(), NativeBenchError> {
    let line = serde_json::to_string(event)
        .map_err(|e| NativeBenchError::Other(anyhow::anyhow!("serialise benchmark event: {e}")))?;
    writeln!(out, "{line}")
        .map_err(|e| NativeBenchError::Other(anyhow::anyhow!("write benchmark event: {e}")))?;
    let _ = out.flush();
    Ok(())
}

/// Pull the scoring-relevant fields off a rich per-item event into the
/// summary-shape [`BenchmarkEvent`] the reporting layer aggregates over.
/// Missing fields fall back to safe defaults (success=false, no WER/CER)
/// so a malformed event contributes to totals but not to averages.
fn scoring_event_from(event: &Value) -> BenchmarkEvent {
    let map = match event {
        Value::Object(m) => m,
        _ => return BenchmarkEvent::default(),
    };
    BenchmarkEvent {
        benchmark_success: map
            .get("benchmark_success")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        benchmark_skipped: map
            .get("benchmark_skipped")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        benchmark_error: map
            .get("benchmark_error")
            .and_then(Value::as_str)
            .map(str::to_owned),
        wer: map.get("wer").and_then(Value::as_f64),
        cer: map.get("cer").and_then(Value::as_f64),
    }
}

/// Test-only stub backend that returns a caller-supplied fixed string. Used
/// by the runner unit tests to exercise the full JSONL + summary path
/// without a live cloud call or a whisper.cpp model load.
#[cfg(test)]
pub(crate) struct FixedTextBackend {
    pub text: String,
    pub raw_text: String,
    /// Captures the last language passed via the profile override, so the
    /// per-item-language regression test can assert the runner threaded the
    /// corpus-item hint through instead of reusing the global config hint.
    pub last_language: std::sync::Mutex<Option<String>>,
}

#[cfg(test)]
impl FixedTextBackend {
    pub fn new(text: impl Into<String>) -> Self {
        let text = text.into();
        Self {
            raw_text: text.clone(),
            text,
            last_language: std::sync::Mutex::new(None),
        }
    }

    /// Empty `raw_text` variant that mirrors what `CloudTranscribeBackend`
    /// returns on a successful transcription (the session/event layer is
    /// expected to fall back to the transcript). Used by the raw-text
    /// fallback regression test.
    pub fn new_cloud_shape(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            raw_text: String::new(),
            last_language: std::sync::Mutex::new(None),
        }
    }
}

#[cfg(test)]
impl TranscribeBackend for FixedTextBackend {
    fn transcribe(
        &self,
        pcm: &[f32],
        sample_rate: u32,
    ) -> Result<TranscribeResult, TranscribeError> {
        let duration_s = pcm.len() as f64 / f64::from(sample_rate.max(1));
        Ok(TranscribeResult {
            text: self.text.clone(),
            raw_text: self.raw_text.clone(),
            duration_s,
            latency_ms: 1,
            ..Default::default()
        })
    }
    fn apply_profile_overrides(&self, settings: &BTreeMap<String, String>) {
        *self.last_language.lock().unwrap() = settings.get("language").cloned();
    }
}

// Path resolution helpers used above; kept here rather than re-exported at
// the module root so callers outside the runner do not depend on them.
#[allow(dead_code, unused_imports)]
use paths_use::*;

#[cfg(test)]
#[path = "native_tests.rs"]
mod tests;
