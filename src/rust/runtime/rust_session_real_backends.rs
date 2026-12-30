//! Construct the REAL
//! [`crate::dictate::backends::WhisperLocalTranscribeBackend`] +
//! [`super::rust_session_inject::ProductionInjectBackend`] session that
//! the coordinator-sink wiring drives when both the `whisper-rs-local`
//! and `rust-injection` features are compiled in.
//!
//! [`super::rust_session_sink::try_build_production_sink`] calls
//! [`make_real_session_with_activity_and_settings`] and installs the
//! returned session unconditionally; when construction fails (no
//! resolvable model, refused cloud endpoint, missing `audio-capture`
//! feature, device error) the `Err` propagates and the runtime refuses to
//! start. There is no stub fallback.
//!
//! # Gating
//!
//! The whole module is `#[cfg(native_session)]` (set by `build.rs` when
//! `whisper-rs-local`, `rust-injection`, `rust-hotkeys` and
//! `audio-capture` are all enabled): any other build compiles none of it,
//! and the sink builder returns an `Err` naming the rebuild command
//! (`--no-default-features --features shipping`).
//!
//! # Why this lives in its own module
//!
//! `rust_session_sink.rs` is already in the ~400-LOC range; adding the
//! real-backend constructor inline would push it past the 500-LOC
//! modularity guideline (AGENTS.md "Modularity"). Splitting also
//! isolates the heavy whisper.cpp / enigo deps behind a single cfg gate
//! so a default build does not even parse the real backend types.
//!
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use crate::dictate::backends::cloud_transcribe::{STT_BACKEND_CLOUD, STT_MODEL_ENV};
use crate::dictate::backends::WhisperLocalTranscribeBackend;
use crate::dictate::{
    DictateSession, PreviewBackend, PreviewEngine, PreviewEngineConfig,
    ProductionTranscribeBackend, SessionConfig,
};
use crate::runtime::{RepaintNotifier, RuntimeEvent};
use crate::speech_backend::{build, Usage};

use super::rust_session_preview::runtime_channel_preview_sink;

use super::rust_session_inject::ProductionInjectBackend;
use super::settings_snapshot::RuntimeSettingsSnapshot;

/// Env var that selects the spoken formatting-command set applied to
/// the final transcript before injection (`off` / `en` / `da`
/// `both`). Mirrors `settings_schema.json`'s `format_commands` key. The
/// value flows into
/// [`crate::dictate::SessionConfig::format_command_set`]; empty / unset
/// resolves to `None`, which
/// [`crate::formatting::apply_format_commands`] treats as `off`.
pub(crate) const FORMAT_COMMANDS_ENV: &str = "VOICEPI_FORMAT_COMMANDS";

/// Live minimum utterance duration setting.
pub(crate) const MIN_RECORD_ENV: &str = "VOICEPI_MIN_RECORD_SECONDS";
const DEFAULT_MIN_RECORD_S: f64 = 0.5;
pub(crate) const MAX_RECORD_ENV: &str = "VOICEPI_MAX_RECORD_S";
const DEFAULT_MAX_RECORD_S: f64 = 120.0;
pub(crate) const COMMAND_HOOK_ENV: &str = "VOICEPI_COMMAND_HOOK";
pub(crate) const COMMAND_HOOK_TIMEOUT_ENV: &str = "VOICEPI_COMMAND_HOOK_TIMEOUT_MS";

/// Env var that controls the live partial-transcription preview interval
/// (`preview_seconds`). Zero also hides OpenAI Live deltas, without stopping streaming.
pub(crate) const PREVIEW_SECONDS_ENV: &str = "VOICEPI_PREVIEW_SECONDS";

/// The real production session type the in-process runtime drives when
/// both features are on. The transcribe seam is a
/// [`ProductionTranscribeBackend`] so the runtime can pick local Whisper
/// or the cloud endpoint from `VOICEPI_STT_BACKEND` (see
/// [`make_real_session_with_activity_and_settings`]); the local variant is
/// the feature-gated [`WhisperLocalTranscribeBackend`].
pub(crate) type RealSession = DictateSession<
    ProductionTranscribeBackend<WhisperLocalTranscribeBackend>,
    ProductionInjectBackend,
>;

/// Bundle handed back from [`make_real_session_with_activity_and_settings`].
///
/// The microphone is NOT open while this bundle merely exists (#323):
/// `recording_capture` opens it for each recording and closes it before
/// transcription. The coordinator-sink closure keeps the bundle alive;
/// dropping it closes any open stream and joins the frame forwarder.
pub(crate) struct RealSessionDeps {
    pub(crate) session: Arc<Mutex<RealSession>>,
    /// Independent capture close handle used by the supervisor before it
    /// reports Stopped. The owning sink may remain blocked in transcription.
    pub(crate) capture_stop: super::supervisor::CaptureStop,
    /// Push-to-talk capture lifecycle handed to the action sink. Always
    /// `Some` on this path (without `audio-capture` the constructor returns
    /// `Err`); optional only because the sink is shared with the test stubs.
    pub(crate) recording_capture: Option<super::recording_capture::RecordingCaptureHandle>,
}

/// Build a [`SessionConfig`] that honors the live
/// `VOICEPI_MIN_RECORD_SECONDS` setting.
///
/// Also stamps the STT / device / inject_mode labels the metrics +
/// history sinks emit on every utterance (`stt_backend`, `model`,
/// `device`, `inject_mode`). These fields are
/// construction-time stamps rather than live-reloaded because they
/// require rebuilding the backend anyway (a `stt_backend` flip switches
/// local <-> cloud; a `model` swap unloads/reloads GGML weights) --
/// (the same set of keys forces a supervisor restart).
#[cfg(test)]
pub(crate) fn session_config_from_env() -> SessionConfig {
    session_config_with(|name| std::env::var(name).ok())
}

fn session_config_with(lookup: impl Fn(&str) -> Option<String>) -> SessionConfig {
    let cloud = lookup(crate::dictate::backends::cloud_transcribe::STT_BACKEND_ENV)
        .is_some_and(|value| value.trim().eq_ignore_ascii_case(STT_BACKEND_CLOUD));
    let (stt_backend, model) = if cloud {
        (
            STT_BACKEND_CLOUD.to_owned(),
            env_string_with(STT_MODEL_ENV, &lookup),
        )
    } else {
        (
            "whisper".to_owned(),
            env_string_with("VOICEPI_MODEL", &lookup),
        )
    };
    SessionConfig {
        min_record_seconds: parse_min_record_seconds(lookup(MIN_RECORD_ENV).as_deref()),
        max_record_seconds: Some(parse_max_record_seconds(lookup(MAX_RECORD_ENV).as_deref())),
        format_command_set: format_command_set_with(&lookup),
        stt_backend,
        model,
        device: env_string_with("VOICEPI_DEVICE", &lookup),
        // whisper.cpp quantisation is encoded in the model file.
        compute_type: String::new(),
        // Fixed for this module by construction: everything built here
        // runs inside `whisper-dictate.exe`. Stamped so an utterance
        // record is self-describing even when the diagnostic log shows a
        // any other runtime starting in the same session.
        engine: crate::dictate::provenance::ENGINE_RUST_IN_PROCESS.to_owned(),
        inject_mode: env_string_with("VOICEPI_INJECT_MODE", &lookup),
        command_hook: env_string_with(COMMAND_HOOK_ENV, &lookup),
        command_hook_timeout_ms: parse_command_hook_timeout(
            lookup(COMMAND_HOOK_TIMEOUT_ENV).as_deref(),
        ),
        ..SessionConfig::default()
    }
}

fn parse_min_record_seconds(raw: Option<&str>) -> f64 {
    let parsed = raw
        .and_then(|value| value.trim().parse::<f64>().ok())
        .unwrap_or(DEFAULT_MIN_RECORD_S);
    if parsed.is_finite() && parsed > 0.0 {
        parsed
    } else if parsed.is_finite() {
        0.0
    } else {
        DEFAULT_MIN_RECORD_S
    }
}

fn parse_max_record_seconds(raw: Option<&str>) -> f64 {
    match raw.and_then(|value| value.trim().parse::<f64>().ok()) {
        Some(value) if value.is_finite() && value >= 0.0 => value,
        _ => DEFAULT_MAX_RECORD_S,
    }
}

fn parse_command_hook_timeout(raw: Option<&str>) -> u64 {
    raw.and_then(|value| value.trim().parse::<f64>().ok())
        .filter(|value| value.is_finite())
        .map(|value| value.max(1.0) as u64)
        .unwrap_or(2_000)
}

/// Adds the length of each recording to the monthly totals.
fn usage_meter<L: crate::dictate::TranscribeBackend>(
    backend: &ProductionTranscribeBackend<L>,
    provider: &str,
) -> crate::dictate::UsageMeter {
    let (cloud, live) = match backend {
        ProductionTranscribeBackend::Local(_) => (false, false),
        ProductionTranscribeBackend::Cloud(api) => (true, api.is_live()),
    };
    let engine = crate::usage::engine_id(cloud, live, provider);
    let path = crate::usage::default_path();
    crate::dictate::UsageMeter::new(
        live,
        Box::new(move |seconds| crate::usage::record(&path, engine, seconds)),
    )
}

/// The `(stt_impl, stt_accel)` pair the startup banner should report for
/// the transcribe backend that was actually constructed.
///
/// Both halves come from the built backend, never from env:
///
/// * **Local** -- `whisper.cpp` plus the Vulkan plan. The model loads
///   lazily, and each inference state must confirm Vulkan initialization
///   before decoding.
/// * **Cloud** -- hosted endpoints report their provider and an unknown
///   accelerator. On-this-PC Hviske reports its model implementation and CUDA
///   only after the fixed loopback service passes startup health.
fn startup_provenance_for(
    transcribe: &ProductionTranscribeBackend<WhisperLocalTranscribeBackend>,
) -> (&'static str, &'static str) {
    match transcribe {
        ProductionTranscribeBackend::Local(_) => (
            crate::dictate::provenance::STT_IMPL_WHISPER_CPP,
            crate::whisper::accel::global().resolved().as_str(),
        ),
        ProductionTranscribeBackend::Cloud(cloud) => (cloud.stt_impl(), cloud.startup_accel()),
    }
}

/// Render the startup provenance line for a session built from `config`
/// against the `stt_impl` / `stt_accel` pair
/// [`startup_provenance_for`] resolved from the constructed backend.
///
/// Answers "what am I actually running" at a glance, once, at startup:
///
/// ```text
/// [runtime] transcribe backend resolved: engine=rust-in-process impl=whisper.cpp accel=vulkan model=large-v3-turbo
/// ```
///
/// Pure formatter -- nothing is re-derived from env here, so the line
/// cannot drift from the backend that was really built.
pub(crate) fn startup_provenance_line(
    config: &SessionConfig,
    stt_impl: &str,
    stt_accel: &str,
) -> String {
    crate::dictate::provenance::startup_line(&config.engine, stt_impl, stt_accel, &config.model)
}

/// Trim + collapse-empty helper: an unset / whitespace-only env var
/// returns the empty string, which the wire emitter's
/// [`crate::dictate::session::wire::insert_non_empty`] then drops from
/// the utterance payload so a partial config never emits blank
/// `"model": ""` rows.
fn env_string_with(key: &str, lookup: &impl Fn(&str) -> Option<String>) -> String {
    lookup(key).map(|v| v.trim().to_owned()).unwrap_or_default()
}

/// Read the spoken formatting-command set from [`FORMAT_COMMANDS_ENV`].
/// Empty / unset / whitespace-only normalises to `None` so the session
/// short-circuits to a passthrough; any other value is handed through
/// verbatim to [`crate::formatting::apply_format_commands`], whose own
/// `normalize_command_set` maps unknown/falsy tokens to `off`. Pure
/// helper so the parse is unit-testable without process env.
#[cfg(test)]
pub(crate) fn format_command_set_from_env() -> Option<String> {
    format_command_set_with(&|name| std::env::var(name).ok())
}

fn format_command_set_with(lookup: &impl Fn(&str) -> Option<String>) -> Option<String> {
    lookup(FORMAT_COMMANDS_ENV)
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
}

/// Resolve the live-preview interval from [`PREVIEW_SECONDS_ENV`]. `0` or
/// negative disables the preview; unset defaults to `3` seconds, matching
/// `settings_schema.json`'s `preview_seconds` default. Whitespace-only
/// unparseable values are treated as "unset" (default `3`).
fn preview_seconds_with(lookup: &impl Fn(&str) -> Option<String>) -> f64 {
    lookup(PREVIEW_SECONDS_ENV)
        .and_then(|raw| raw.trim().parse::<f64>().ok())
        .unwrap_or(3.0)
}

/// Build the real-backend session, wrapped in `Arc<Mutex<...>>` so the
/// coordinator-sink closure can hold a clone while exposing a separate
/// clone for tests / supervisor introspection. The returned struct
/// additionally carries the push-to-talk capture lifecycle so the
/// supervisor only has to keep the bundle alive for the in-process
/// session to capture audio.
///
/// Resolution rules:
///
/// - STT backend: `runtime.settings().stt_backend`. `openai` selects the
///   cloud [`CloudTranscribeBackend`] (openai/Groq by base URL) built from
///   [`CloudTranscribeConfig::from_env_with_provider`]; the model-path /
///   idle-timeout resolution below is SKIPPED on that path (cloud STT
///   needs no local model). Any other value keeps local Whisper.
/// - Model selection (local only): [`resolve_model`] -- same
///   env-var / user-cache lookup the dispatcher and long-running server
///   use, so the contract is identical whether the user is on the
///   subprocess-per-utterance path, the long-running line server, or
///   the in-process Rust session.
/// - Idle timeout (local only): the `VOICEPI_WHISPER_IDLE_UNLOAD_S` knob.
/// - Whisper hints (local only): [`whisper_backend_config_with`].
/// - Inject mode: [`ProductionInjectBackend::from_settings_with_activity`].
/// - Min-record floor: [`session_config_with`].
///
/// `tx` + `repaint_notifier` are threaded down to the capture lifecycle so
/// device errors surface on the runtime event channel and wake the
/// egui UI on minimised-window installs.
///
/// Returns `Err(String)` (rather than a typed error) so the caller can
/// surface the message on the runtime event channel and refuse to start
/// without having to learn the union of underlying error types.
pub(crate) fn make_real_session_with_activity_and_settings(
    tx: Sender<RuntimeEvent>,
    repaint_notifier: Option<RepaintNotifier>,
    runtime_active: Arc<std::sync::atomic::AtomicBool>,
    runtime: &RuntimeSettingsSnapshot,
    config_path: Option<&std::path::Path>,
) -> Result<RealSessionDeps, String> {
    let settings = runtime.settings();
    let lookup = |name: &str| runtime.value(name).map(str::to_owned);
    crate::diag::configure_level(&settings.log_level);
    let dictionary_settings =
        crate::dictionary::RuntimeDictionarySettings::from_app_settings(settings);
    let built = build(
        runtime,
        Usage::PushToTalk {
            dictionary: &dictionary_settings,
            active: &runtime_active,
        },
    )
    .map_err(|error| format!("{error:#}"))?;
    let transcribe = built.backend;
    let live_preview = matches!(&transcribe, ProductionTranscribeBackend::Cloud(api) if api.is_live())
        && preview_seconds_with(&lookup) > 0.0;

    let usage_meter = usage_meter(&transcribe, runtime.stt_provider());

    // Inject backend reads VOICEPI_INJECT_MODE itself; the Print
    // variant short-circuits all OS calls. The Enigo variant
    // delegates to `EnigoInjectBackend::inject` which now owns
    // the modifier-release pre-step (inject.rs:110).
    let inject = ProductionInjectBackend::from_settings_with_activity(
        &settings.inject_mode,
        (!settings.xkb_layout.trim().is_empty()).then_some(settings.xkb_layout.as_str()),
        Arc::clone(&runtime_active),
    )
    .map_err(|err| format!("inject backend: {err}"))?;

    // Only Whisper re-decodes a sliding window. Live OpenAI emits deltas directly.
    let preview_engine = match &transcribe {
        ProductionTranscribeBackend::Local(local) => {
            PreviewEngineConfig::from_seconds(preview_seconds_with(&lookup), crate::dictate::SR)
                .map(|config| {
                    let backend: Arc<dyn PreviewBackend> = Arc::new(local.share_for_preview());
                    PreviewEngine::spawn(
                        backend,
                        config,
                        runtime_channel_preview_sink(tx.clone(), repaint_notifier.clone()),
                    )
                })
        }
        ProductionTranscribeBackend::Cloud(_) => None,
    };

    let mut session_config = session_config_with(lookup);
    session_config.model = built.model;
    let (stt_impl, stt_accel) = startup_provenance_for(&transcribe);
    crate::diag::log!(
        "{}",
        startup_provenance_line(&session_config, stt_impl, stt_accel)
    );

    let mut dictate = DictateSession::new(transcribe, inject, session_config)
        .with_worker_events_enabled()
        .with_owned_command_hook_activity(runtime_active)
        .with_reloading_dictionary_settings(dictionary_settings)
        // Audible PTT press/release cues. The sink itself reads
        // `VOICEPI_FEEDBACK_SOUNDS` live on every call, so the
        // operator's `VOICEPI_FEEDBACK_SOUNDS=1` opt-in works via the
        // env / config.json overlay + live reload.
        .with_cue_sink(Box::new(crate::dictate::SessionCueSink::new(
            settings.feedback_sounds,
            settings.feedback_start,
            settings.feedback_stop,
            settings.feedback_done,
        )))
        // JSONL history sink — every successful utterance lands in
        // the local history file. `history_sink_from_settings`
        // returns `None` when `history_enabled=false`, so this pays
        // zero per-utterance cost on that path.
        .with_optional_history_sink(crate::dictate::history_sink_from_app_settings(settings))
        // JSONL metrics sink.
        .with_optional_metrics_sink(crate::dictate::metrics_sink_from_app_settings(settings))
        .with_usage_meter(usage_meter)
        // Live partial-transcription preview.
        .with_optional_preview_engine(preview_engine)
        // Audio ducking. `SystemAudioDucker::from_env`
        // reads `VOICEPI_AUDIO_DUCKING` + `VOICEPI_AUDIO_DUCKING_LEVEL`
        // and early-returns without touching WASAPI when the gate is off.
        .with_ducker(Box::new(crate::dictate::SystemAudioDucker::new(
            settings.audio_ducking,
            settings.audio_ducking_level.parse().unwrap_or(0.25),
        )))
        // Per-utterance target-window profile matcher .
        // Previously never attached in production, so users' `apply_profile`
        // config was dead code -- Settings changes never fired on the Rust
        // engine. `ReloadingProfileMatcher` re-reads `config.json` on every
        // press;
        // `SystemForegroundWindow` is the per-OS focused-window probe.
        .with_profile_matcher(
            Box::new(
                crate::dictate::profile::ReloadingProfileMatcher::with_config_path(
                    config_path.map(std::path::Path::to_path_buf),
                ),
            ),
            Box::new(crate::platform::foreground_window::SystemForegroundWindow),
        );
    if live_preview {
        dictate = dictate.with_live_preview_sink(runtime_channel_preview_sink(
            tx.clone(),
            repaint_notifier.clone(),
        ));
    }
    // always attach the post-processing pass so a profile
    // that flips `post_processor=ollama` reaches an actual backend.
    // `PostProcessBackend::is_active` gates the pass on
    // `processor != "none" && mode != "raw"` -- a stock
    // (unset) config still emits no `post-processing` status and pays
    // zero per-utterance cost.
    dictate = dictate.with_post_process(Box::new(
        crate::postprocess::SessionPostProcess::from_settings(
            crate::postprocess::settings_from_env_with(lookup),
        ),
    ));
    let session: Arc<Mutex<RealSession>> = Arc::new(Mutex::new(dictate));

    // Build the capture lifecycle LAST so a model-path / idle-timeout
    // parse failure never reaches the device layer. Construction only
    // checks the input by enumeration (a missing microphone is reported,
    // not fatal); the microphone itself opens on each push-to-talk press
    // and closes before transcription (#323).
    let audio = super::rust_session_audio::SessionAudio::for_session(
        Arc::clone(&session),
        tx,
        repaint_notifier,
        &settings.audio_device,
    );

    Ok(RealSessionDeps {
        session,
        capture_stop: audio.capture_stop,
        recording_capture: Some(audio.recording_capture),
    })
}

#[cfg(test)]
#[path = "rust_session_real_backends_tests.rs"]
mod tests;
