//! Runtime-log presentation: the log-view mode enum, the structured "card"
//! model, and the parsers that turn raw worker log lines into minimal/diagnostic
//! views and metric summaries.

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum LogViewMode {
    Minimal,
    Diagnostic,
    Debug,
}

impl LogViewMode {
    pub(in crate::ui) const ALL: [LogViewMode; 3] = [
        LogViewMode::Minimal,
        LogViewMode::Diagnostic,
        LogViewMode::Debug,
    ];

    pub(in crate::ui) fn label(self, raw_language: &str) -> &'static str {
        match self {
            LogViewMode::Minimal => ui_text(raw_language, UiTextKey::Minimal),
            LogViewMode::Diagnostic => ui_text(raw_language, UiTextKey::Diagnostic),
            LogViewMode::Debug => ui_text(raw_language, UiTextKey::Debug),
        }
    }

    pub(in crate::ui) fn from_raw(raw: &str) -> Self {
        match raw {
            "diagnostic" => Self::Diagnostic,
            "debug" => Self::Debug,
            _ => Self::Minimal,
        }
    }

    pub(in crate::ui) fn id(self) -> &'static str {
        match self {
            LogViewMode::Minimal => "minimal",
            LogViewMode::Diagnostic => "diagnostic",
            LogViewMode::Debug => "debug",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum RuntimeLogCardKind {
    FinalText,
    Status,
    Diagnostic,
    /// Per-utterance health summary graded "perfect" — pristine input + model
    /// confidence, shown bright green.
    HealthPerfect,
    /// Per-utterance health summary graded "good" — clean, shown teal/green.
    HealthGood,
    /// Per-utterance health summary graded "fair" — something was off, shown amber.
    HealthFair,
    /// Per-utterance health summary graded "poor" — unusable, shown red.
    HealthPoor,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::ui) struct RuntimeLogCard {
    pub(in crate::ui) kind: RuntimeLogCardKind,
    pub(in crate::ui) title: String,
    pub(in crate::ui) detail: String,
    pub(in crate::ui) badge: String,
    pub(in crate::ui) mic_quality: Option<MicQuality>,
}

/// Capture-only verdict, independent of transcription and post-processing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum MicQuality {
    TooQuiet,
    LowSnr,
    ClipRisk,
    Quiet,
    Hot,
    Usable,
    Good,
}

struct MicMeasurements {
    raw_dbfs: f64,
    peak: f64,
    noise_dbfs: f64,
    snr_db: f64,
    quality: MicQuality,
}

impl MicMeasurements {
    fn read(mut number: impl FnMut(&str) -> Option<f64>, status: &str) -> Option<Self> {
        let mut finite = |key| number(key).filter(|value| value.is_finite());
        let raw_dbfs = finite("audio_raw_dbfs")?;
        let peak = finite("audio_peak")?;
        let noise_dbfs = finite("audio_noise_dbfs")?;
        let snr_db = finite("audio_snr_db")?;
        let gain = finite("audio_gain")?;
        // Resampling can produce peaks above full scale.
        if raw_dbfs > 0.0 || peak < 0.0 || noise_dbfs > 0.0 || snr_db < 0.0 || gain <= 0.0 {
            return None;
        }
        let quality = match status {
            "too_quiet" => MicQuality::TooQuiet,
            "low_snr" => MicQuality::LowSnr,
            "clip_risk" => MicQuality::ClipRisk,
            "quiet" => MicQuality::Quiet,
            "hot" => MicQuality::Hot,
            // The gate accepts less contrast than we'd call a clean signal.
            "good" if snr_db < 15.0 => MicQuality::Usable,
            "good" => MicQuality::Good,
            _ => return None,
        };
        Some(Self {
            raw_dbfs,
            peak,
            noise_dbfs,
            snr_db,
            quality,
        })
    }

    fn from_payload(payload: &serde_json::Value) -> Option<Self> {
        Self::read(
            |key| payload.get(key)?.as_f64(),
            payload.get("audio_input_status")?.as_str()?,
        )
    }

    fn from_status_fields(fields: &str) -> Option<Self> {
        let field = |key: &str| {
            fields
                .split_whitespace()
                .filter_map(|token| token.split_once('='))
                .find_map(|(name, value)| (name == key).then_some(value))
        };
        Self::read(|key| field(key)?.parse().ok(), field("audio_input_status")?)
    }

    fn diagnostic_detail(&self) -> String {
        format!(
            "raw={:.0}dBFS  peak={:.3}  noise={:.0}dBFS  snr={:.0}dB",
            self.raw_dbfs, self.peak, self.noise_dbfs, self.snr_db
        )
    }
}

impl RuntimeLogCard {
    /// The transcript a card carries, for its copy button: the final text of a
    /// minimal card, or the text of a structured dictation card. Status,
    /// diagnostic and health cards carry none.
    pub(in crate::ui) fn transcript(&self) -> Option<&str> {
        let is_transcript = self.kind == RuntimeLogCardKind::FinalText || self.badge == "Utterance";
        let text = self.title.trim();
        (is_transcript && !text.is_empty()).then_some(text)
    }
}

/// All render-time information derived from one raw runtime-log line. The
/// incremental cache keeps this projection so JSON and card classification are
/// performed once when the line arrives, never again during repaint.
#[derive(Debug, Clone)]
pub(in crate::ui) struct RuntimeLogLineProjection {
    pub(in crate::ui) raw: String,
    pub(in crate::ui) debug: String,
    pub(in crate::ui) diagnostic: bool,
    pub(in crate::ui) structured_utterance: bool,
    pub(in crate::ui) structured_text: Option<String>,
    pub(in crate::ui) inject_text: Option<String>,
    pub(in crate::ui) minimal_without_utterances: Option<RuntimeLogCard>,
    pub(in crate::ui) minimal_with_utterances: Option<RuntimeLogCard>,
    pub(in crate::ui) diagnostic_without_utterances: Option<RuntimeLogCard>,
    pub(in crate::ui) diagnostic_with_utterances: Option<RuntimeLogCard>,
    pub(in crate::ui) utterance_parse_failed: bool,
}

pub(in crate::ui) fn project_runtime_log_line(
    line: &str,
    previous_post_detail: Option<&str>,
) -> RuntimeLogLineProjection {
    let utterance_json = line.strip_prefix("[utterance] ");
    let payload = utterance_json.and_then(|raw| serde_json::from_str(raw).ok());
    let utterance_parse_failed = utterance_json.is_some() && payload.is_none();
    if utterance_parse_failed {
        // Do not include the malformed payload: it may contain dictated text.
        // Byte length is sufficient instrumentation for debugging framing bugs.
        #[cfg(debug_assertions)]
        eprintln!(
            "[ui-debug] runtime utterance JSON parse failed ({} bytes)",
            utterance_json.map(str::len).unwrap_or_default()
        );
    }

    let debug = prettify_debug_line_with_payload(line, payload.as_ref());
    let structured_text = payload.as_ref().and_then(utterance_full_text_from_payload);
    let inject_text = extract_inject_preview(line);
    RuntimeLogLineProjection {
        raw: line.to_owned(),
        debug,
        diagnostic: is_diagnostic_log_line(line),
        structured_utterance: utterance_json.is_some(),
        structured_text,
        inject_text,
        minimal_without_utterances: minimal_log_card_with_payload(line, payload.as_ref(), false),
        minimal_with_utterances: minimal_log_card_with_payload(line, payload.as_ref(), true),
        diagnostic_without_utterances: diagnostic_log_card_with_payload(
            line,
            payload.as_ref(),
            previous_post_detail,
            false,
        ),
        diagnostic_with_utterances: diagnostic_log_card_with_payload(
            line,
            payload.as_ref(),
            previous_post_detail,
            true,
        ),
        utterance_parse_failed,
    }
}

#[cfg(test)]
pub(in crate::ui) fn log_view_text(log: &str, mode: LogViewMode) -> String {
    match mode {
        LogViewMode::Minimal => final_output_text(log),
        LogViewMode::Debug => log
            .lines()
            .map(prettify_debug_line)
            .collect::<Vec<_>>()
            .join("\n"),
        LogViewMode::Diagnostic => log
            .lines()
            .filter(|line| is_diagnostic_log_line(line))
            .collect::<Vec<_>>()
            .join("\n"),
    }
}

/// Debug mode shows the raw log, but the single-line `[utterance] {…big JSON…}`
/// event is unreadable as one wrapped line, so pretty-print its JSON over
/// multiple indented lines. Every other line is passed through untouched.
#[cfg(test)]
fn prettify_debug_line(line: &str) -> String {
    let Some(rest) = line.strip_prefix("[utterance] ") else {
        return line.to_owned();
    };
    let payload = serde_json::from_str::<serde_json::Value>(rest).ok();
    prettify_debug_line_with_payload(line, payload.as_ref())
}

fn prettify_debug_line_with_payload(line: &str, payload: Option<&serde_json::Value>) -> String {
    match payload.and_then(|value| serde_json::to_string_pretty(value).ok()) {
        Some(pretty) => format!("[utterance]\n{pretty}"),
        None => line.to_owned(),
    }
}

#[cfg(test)]
pub(in crate::ui) fn runtime_log_cards(log: &str, mode: LogViewMode) -> Vec<RuntimeLogCard> {
    if matches!(mode, LogViewMode::Debug) {
        return Vec::new();
    }

    let has_structured_utterance = log.lines().any(|line| line.starts_with("[utterance] "));
    let mut cards = Vec::new();
    for line in log.lines() {
        if let Some(card) = runtime_log_card_for_line(line, mode, log, has_structured_utterance) {
            cards.push(card);
        }
    }
    cards
}

/// Classify a single log line into at most one card. Returns `None` when the
/// line produces no card in this mode (filtered, skipped, or unrecognised).
#[cfg(test)]
fn runtime_log_card_for_line(
    line: &str,
    mode: LogViewMode,
    log: &str,
    has_structured_utterance: bool,
) -> Option<RuntimeLogCard> {
    match mode {
        LogViewMode::Debug => None,
        LogViewMode::Minimal => minimal_log_card(line, has_structured_utterance),
        LogViewMode::Diagnostic => diagnostic_log_card(line, log, has_structured_utterance),
    }
}

/// Minimal mode shows only the final injected text, plus no-text feedback so
/// a silent miss is visible even in the compact view.
#[cfg(test)]
fn minimal_log_card(line: &str, has_structured_utterance: bool) -> Option<RuntimeLogCard> {
    let payload = parse_utterance_payload(line);
    minimal_log_card_with_payload(line, payload.as_ref(), has_structured_utterance)
}

fn minimal_log_card_with_payload(
    line: &str,
    payload: Option<&serde_json::Value>,
    has_structured_utterance: bool,
) -> Option<RuntimeLogCard> {
    if let Some(card) = audio_loss_card(line) {
        return Some(card);
    }
    if let Some(card) = health_card(line) {
        return Some(card);
    }
    if let Some(card) = no_text_card(line, false) {
        return Some(card);
    }
    if let Some(card) = capture_lost_card(line) {
        return Some(card);
    }
    // Prefer the FULL text from the structured `[utterance]` event: the
    // `[inject]` log line is truncated to ~57 chars at the source, so cards
    // (and Copy) built from it cut real sentences off no matter how wide the
    // window is.
    if let Some(payload) = payload {
        let text = worker_event_string(payload, "text")
            .or_else(|| worker_event_string(payload, "text_preview"))
            .filter(|value| !value.trim().is_empty())?;
        return Some(RuntimeLogCard {
            kind: RuntimeLogCardKind::FinalText,
            title: text,
            // Whether post-processing ran for THIS utterance, and in which
            // mode — visible under every Final card.
            detail: post_processing_summary(payload),
            badge: "Final".to_owned(),
            mic_quality: MicMeasurements::from_payload(payload).map(|mic| mic.quality),
        });
    }
    let text = extract_inject_preview(line)?;
    if has_structured_utterance {
        // The utterance card above already carries the full text — the
        // truncated inject preview would only duplicate it, cut off.
        return None;
    }
    Some(RuntimeLogCard {
        kind: RuntimeLogCardKind::FinalText,
        title: text,
        detail: String::new(),
        badge: "Final".to_owned(),
        mic_quality: None,
    })
}

/// Diagnostic mode: structured utterance summaries, final text, status and
/// per-stage diagnostic detail cards. When structured `[utterance]` lines are
/// present they supersede the redundant `[inject]`/`[post]`/detail lines.
#[cfg(test)]
fn diagnostic_log_card(
    line: &str,
    log: &str,
    has_structured_utterance: bool,
) -> Option<RuntimeLogCard> {
    let payload = parse_utterance_payload(line);
    let previous_post = latest_previous_post_detail(log, line);
    diagnostic_log_card_with_payload(
        line,
        payload.as_ref(),
        previous_post.as_deref(),
        has_structured_utterance,
    )
}

fn diagnostic_log_card_with_payload(
    line: &str,
    payload: Option<&serde_json::Value>,
    previous_post_detail: Option<&str>,
    has_structured_utterance: bool,
) -> Option<RuntimeLogCard> {
    // Loss is orthogonal to the transcript, not redundant stage detail.
    // Keep it even when a structured utterance supersedes other diagnostics.
    if let Some(card) = audio_loss_card(line) {
        return Some(card);
    }
    if let Some(card) = health_card(line) {
        return Some(card);
    }
    if let Some(card) = payload.and_then(structured_utterance_card_from_payload) {
        return Some(card);
    }

    if let Some(text) = extract_inject_preview(line) {
        if has_structured_utterance {
            return None;
        }
        return Some(RuntimeLogCard {
            kind: RuntimeLogCardKind::FinalText,
            title: text,
            detail: previous_post_detail.unwrap_or("Final output").to_owned(),
            badge: "Final".to_owned(),
            mic_quality: None,
        });
    }

    if has_structured_utterance && (line.starts_with("[post]") || is_diagnostic_detail_line(line)) {
        return None;
    }

    // no_text and capture_lost lines get dedicated friendly cards in both modes;
    // they must not be swallowed by the transient-state filter below.
    if let Some(card) = no_text_card(line, true) {
        return Some(card);
    }
    if let Some(card) = capture_lost_card(line) {
        return Some(card);
    }

    // Transient per-utterance worker states (opening/recording/transcribing/
    // post-processing/injecting) are shown live by the pipeline-progress card and then
    // summarized in the utterance card, so a card each would only clutter the
    // history. The high-frequency live "preview" ticks are suppressed the same
    // way — they would flood the card view with one card per partial; the
    // growing text already shows live in the recording card, and the Debug
    // (raw) view still shows the underlying lines. The lifecycle states
    // (loading_model/ready/failed) still surface.
    if let Some(rest) = line.strip_prefix("[worker] status=") {
        let state = rest.split_whitespace().next().unwrap_or("");
        if matches!(
            state,
            "opening" | "recording" | "transcribing" | "post-processing" | "injecting" | "preview"
        ) {
            return None;
        }
    }

    if let Some(card) = status_card(line) {
        return Some(card);
    }

    if is_diagnostic_detail_line(line) {
        return Some(RuntimeLogCard {
            kind: RuntimeLogCardKind::Diagnostic,
            title: compact_diagnostic_title(line),
            detail: diagnostic_detail_label(line).to_owned(),
            badge: diagnostic_badge(line).to_owned(),
            mic_quality: None,
        });
    }

    None
}

/// `[post]` / `[worker] status=` / `[OK]` / `[ERROR]` status lines (shown in
/// both diagnostic and debug-adjacent views).
fn status_card(line: &str) -> Option<RuntimeLogCard> {
    if line.starts_with("[post]") {
        return Some(RuntimeLogCard {
            kind: RuntimeLogCardKind::Status,
            title: strip_log_prefix(line).to_owned(),
            detail: "Post-processing".to_owned(),
            badge: "Post".to_owned(),
            mic_quality: None,
        });
    }
    if line.starts_with("[worker] status=") {
        return Some(RuntimeLogCard {
            kind: RuntimeLogCardKind::Status,
            title: line.trim_start_matches("[worker] status=").to_owned(),
            detail: "Worker state".to_owned(),
            badge: "Worker".to_owned(),
            mic_quality: None,
        });
    }
    if line.starts_with("[OK]") || line.starts_with("[ERROR]") {
        return Some(RuntimeLogCard {
            kind: RuntimeLogCardKind::Status,
            title: line.to_owned(),
            detail: "Runtime message".to_owned(),
            badge: "Status".to_owned(),
            mic_quality: None,
        });
    }
    None
}

/// Project the existing one-shot stderr warning rather than also rendering
/// the JSON worker event: terminal and GUI users get the same counts, once.
fn audio_loss_card(line: &str) -> Option<RuntimeLogCard> {
    Some(RuntimeLogCard {
        kind: RuntimeLogCardKind::HealthFair,
        title: audio_loss_body(line)?.to_owned(),
        detail: "Recording audio loss".to_owned(),
        badge: "HealthFair".to_owned(),
        mic_quality: None,
    })
}

fn audio_loss_body(line: &str) -> Option<&str> {
    line.strip_prefix("[rust-session-audio] WARNING: ")
        .filter(|body| body.starts_with("captured audio was dropped ("))
}

/// Parse the concise per-utterance `[health]` line (Basic diagnostics) into a
/// first-class card so the user sees it without switching to the Debug view.
///
/// The worker emits, e.g.:
///   `[health] mic -38dBFS SNR 56dB good | confidence high (-0.13) | post clean/groq | grade=good`
/// with terse `| WARN ...` flags appended only when something looks off, and a
/// trailing ` | grade=<perfect|good|fair|poor>` segment carrying the graded
/// 4-level verdict the worker computed (where all the signals live). We show the
/// whole body as the card title and surface the grade in the card kind so the
/// quality reads at a glance from colour + label.
fn health_card(line: &str) -> Option<RuntimeLogCard> {
    let body = line.strip_prefix("[health] ")?.trim();
    if body.is_empty() {
        return None;
    }
    let kind = health_card_kind(body);
    // Surface in the detail whether this is a degraded utterance, mirroring the
    // grade so the muted line under the title is not silent about a problem.
    let detail = match kind {
        RuntimeLogCardKind::HealthFair | RuntimeLogCardKind::HealthPoor => {
            "Microphone + model health (warnings)"
        }
        _ => "Microphone + model health",
    };
    Some(RuntimeLogCard {
        kind,
        title: body.to_owned(),
        detail: detail.to_owned(),
        // Internal marker string — translated to a localized label at render
        // time in runtime.rs (same pattern as the "Utterance" → "Dictation"
        // badge translation), so log-parsing tests stay language-agnostic.
        badge: health_card_badge(kind).to_owned(),
        mic_quality: None,
    })
}

/// Resolve the health card kind from the `[health]` line body.
///
/// Prefers the explicit ` | grade=<g>` token the worker now appends. When it is
/// absent (an older worker that predates the graded badge), fall back to the
/// legacy structural WARN detection so nothing breaks: a `| WARN ...` segment
/// maps to the amber "fair" grade, otherwise to the "good" grade.
fn health_card_kind(body: &str) -> RuntimeLogCardKind {
    // Keep the LAST `grade=` segment (the worker always appends it last;
    // tolerate a stray earlier one). `Iterator::last` states the intent directly.
    if let Some(grade) = body
        .split(" | ")
        .filter_map(|seg| seg.trim().strip_prefix("grade="))
        .last()
    {
        return match grade.trim() {
            "perfect" => RuntimeLogCardKind::HealthPerfect,
            "good" => RuntimeLogCardKind::HealthGood,
            "poor" => RuntimeLogCardKind::HealthPoor,
            // "fair" and any unknown/future token land on the safe amber grade.
            _ => RuntimeLogCardKind::HealthFair,
        };
    }
    // No grade token (older worker): detect warnings structurally rather than as
    // a substring so a provider/model name containing "WARN" does not trip it.
    if body.split(" | ").any(|seg| seg.trim().starts_with("WARN")) {
        RuntimeLogCardKind::HealthFair
    } else {
        RuntimeLogCardKind::HealthGood
    }
}

/// Internal (language-agnostic) badge marker for a health card kind, translated
/// to a localized label at render time in runtime.rs.
fn health_card_badge(kind: RuntimeLogCardKind) -> &'static str {
    match kind {
        RuntimeLogCardKind::HealthPerfect => "HealthPerfect",
        RuntimeLogCardKind::HealthGood => "HealthGood",
        RuntimeLogCardKind::HealthFair => "HealthFair",
        RuntimeLogCardKind::HealthPoor => "HealthPoor",
        // Not reachable for a health card; keep the match total.
        _ => "Health",
    }
}

/// Parse `[worker] status=no_text reason=<token> …` into a friendly card.
/// Returns `None` for any other line.
fn no_text_card(line: &str, diagnostic: bool) -> Option<RuntimeLogCard> {
    let rest = line.strip_prefix("[worker] status=no_text")?;
    if !rest.is_empty() && !rest.starts_with(' ') {
        return None;
    }
    // Error text is opaque; never interpret tokens in it as measurements.
    let (fields, error) = rest
        .split_once(" error=")
        .map_or((rest, None), |(fields, error)| (fields, Some(error)));
    let mic = MicMeasurements::from_status_fields(fields);
    // extract_metric_token returns the full "key=value" token; strip the prefix.
    let reason_token = extract_metric_token(fields, "reason=").unwrap_or("reason=empty");
    let reason = reason_token.strip_prefix("reason=").unwrap_or("empty");
    let (title, badge, mut detail) = match reason {
        "insufficient_gpu_memory" => (
            "Not enough free GPU memory",
            "GPU memory",
            error
                .unwrap_or("Free GPU memory, choose a smaller model, or use a hosted provider.")
                .to_owned(),
        ),
        "transcription_failed" => {
            let failure = TranscriptionFailure::from_error(error.unwrap_or_default());
            (failure.title, "Error", failure.detail)
        }
        _ => {
            let title = match reason {
                "no_audio" => "No audio captured",
                "too_short" => "Too short — hold the key while speaking",
                "too_quiet" => "Too quiet — check the microphone level",
                "no_speech" => "No speech detected",
                _ => "No text produced",
            };
            (title, "No text", format!("reason={reason}"))
        }
    };
    if !matches!(reason, "insufficient_gpu_memory" | "transcription_failed") {
        if let Some(rs_token) = extract_metric_token(fields, "recording_s=") {
            detail.push_str("  ");
            detail.push_str(rs_token);
        }
    }
    if let (true, Some(mic)) = (diagnostic, &mic) {
        detail.push('\n');
        detail.push_str(&mic.diagnostic_detail());
    }
    Some(RuntimeLogCard {
        kind: RuntimeLogCardKind::Status,
        title: title.to_owned(),
        detail,
        badge: badge.to_owned(),
        mic_quality: mic.map(|mic| mic.quality),
    })
}

/// Parse `[worker] status=capture_lost …` into a friendly card.
/// Returns `None` for any other line.
fn capture_lost_card(line: &str) -> Option<RuntimeLogCard> {
    line.strip_prefix("[worker] status=capture_lost")?;
    Some(RuntimeLogCard {
        kind: RuntimeLogCardKind::Status,
        title: "Audio capture stopped unexpectedly — check the microphone".to_owned(),
        detail: "capture_lost".to_owned(),
        badge: "Capture lost".to_owned(),
        mic_quality: None,
    })
}

#[cfg(test)]
fn final_output_text(log: &str) -> String {
    // Prefer the FULL text from `[utterance]` events — the `[inject]` preview
    // line is truncated to ~57 chars at the source, so Copy built from it
    // hands the user a cut-off sentence.
    let utterances = log
        .lines()
        .filter_map(extract_utterance_full_text)
        .collect::<Vec<_>>();
    if !utterances.is_empty() {
        return utterances.join("\n");
    }
    log.lines()
        .filter_map(extract_inject_preview)
        .collect::<Vec<_>>()
        .join("\n")
}

fn is_diagnostic_status_line(line: &str) -> bool {
    line.starts_with("[worker] status=")
        || line.starts_with("[post]")
        || line.starts_with("[inject]")
        || line.starts_with("[health]")
        || line.starts_with("[OK]")
        || line.starts_with("[ERROR]")
        || audio_loss_body(line).is_some()
}

fn is_diagnostic_log_line(line: &str) -> bool {
    is_diagnostic_status_line(line) || is_diagnostic_detail_line(line)
}

fn is_diagnostic_detail_line(line: &str) -> bool {
    line.starts_with("[gate]")
        || line.starts_with("[cap]")
        || line.starts_with("[stt]")
        || line.starts_with("[stt-debug]")
        || line.starts_with("[utterance] ")
}

fn structured_utterance_card_from_payload(payload: &serde_json::Value) -> Option<RuntimeLogCard> {
    // Full text from the already-parsed payload (don't re-parse the JSON):
    // prefer the untruncated `text` over the shortened `text_preview`.
    let title = worker_event_string(payload, "text")
        .or_else(|| worker_event_string(payload, "text_preview"))
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "Utterance".to_owned());
    let mut details = Vec::new();

    let recording = format_metric_seconds(payload, "recording_s", "recording");
    let raw = format_metric_dbfs(payload, "audio_raw_dbfs", "raw");
    let peak = format_metric_float(payload, "audio_peak", "peak", 3);
    let noise = format_metric_dbfs(payload, "audio_noise_dbfs", "noise");
    let snr = format_metric_db(payload, "audio_snr_db", "snr");
    let gain = format_metric_gain(payload, "audio_gain", "gain");
    let post_boost = format_metric_dbfs(payload, "post_boost_dbfs", "post-boost");
    push_joined(
        &mut details,
        [recording, raw, peak, noise, snr, gain, post_boost],
    );

    let compute = format_metric_seconds(payload, "compute_s", "compute");
    let rtf = format_metric_float(payload, "real_time_factor", "rtf", 2);
    push_joined(&mut details, [compute, rtf]);

    push_joined(
        &mut details,
        [
            worker_event_string(payload, "stt_backend").map(|value| format!("backend={value}")),
            worker_event_string(payload, "model").map(|value| format!("model={value}")),
            worker_event_string(payload, "device").map(|value| format!("device={value}")),
        ],
    );

    let dictionary_terms = json_array_len(payload, "dictionary_terms");
    let dictionary_replacements = json_array_len(payload, "dictionary_replacements");
    details.push(format!(
        "dictionary terms={} replacements={}",
        dictionary_terms.unwrap_or(0),
        dictionary_replacements.unwrap_or(0)
    ));

    push_joined(
        &mut details,
        [
            worker_event_string(payload, "post_mode").map(|value| format!("post={value}")),
            worker_event_string(payload, "post_processor").map(|value| format!("provider={value}")),
            worker_event_string(payload, "post_model").map(|value| format!("post_model={value}")),
            format_metric_ms(payload, "post_latency_ms", "post"),
            worker_event_bool(payload, "post_changed").map(|value| format!("changed={value}")),
            worker_event_bool(payload, "post_fallback").map(|value| format!("fallback={value}")),
        ],
    );

    push_joined(
        &mut details,
        [
            worker_event_string(payload, "inject_strategy")
                .or_else(|| worker_event_string(payload, "inject_mode"))
                .map(|value| format!("inject={value}")),
            worker_event_string(payload, "target_title")
                .map(|value| format!("target={}", compact_runtime_text(&value, 48))),
        ],
    );

    Some(RuntimeLogCard {
        kind: RuntimeLogCardKind::Diagnostic,
        // Full text, not a 140-char cut — the label wraps, and a dictated
        // sentence must be readable to the end (and copyable in full).
        title,
        // One group per line (audio / compute / backend / dictionary / post
        // inject) so the card reads as a scannable summary instead of one
        // crammed run-on; the renderer prints each line separately.
        detail: details.join("\n"),
        badge: "Utterance".to_owned(),
        mic_quality: MicMeasurements::from_payload(payload).map(|mic| mic.quality),
    })
}

#[cfg(test)]
fn parse_utterance_payload(line: &str) -> Option<serde_json::Value> {
    serde_json::from_str(line.strip_prefix("[utterance] ")?).ok()
}

/// One-line post-processing status for an utterance payload: "Post-processing
/// off" when the processor is none / mode raw, otherwise the active mode and
/// provider, e.g. "Post-processing: clean (groq)".
fn post_processing_summary(payload: &serde_json::Value) -> String {
    let processor =
        worker_event_string(payload, "post_processor").unwrap_or_else(|| "none".to_owned());
    // A missing mode means the worker default ("raw" = pass-through), so a
    // payload with a provider but no mode still reads as off — never "?".
    let Some(mode) = worker_event_string(payload, "post_mode") else {
        return "Post-processing off".to_owned();
    };
    if processor == "none" || mode == "raw" {
        return "Post-processing off".to_owned();
    }
    format!("Post-processing: {mode} ({processor})")
}

/// The FULL dictated text of an `[utterance]` event — prefers the untruncated
/// `text` field over the shortened `text_preview` so cards and Copy never hand
/// out cut sentences.
#[cfg(test)]
fn extract_utterance_full_text(line: &str) -> Option<String> {
    let payload = parse_utterance_payload(line)?;
    utterance_full_text_from_payload(&payload)
}

fn utterance_full_text_from_payload(payload: &serde_json::Value) -> Option<String> {
    worker_event_string(payload, "text")
        .or_else(|| worker_event_string(payload, "text_preview"))
        .filter(|value| !value.trim().is_empty())
}

fn push_joined<const N: usize>(details: &mut Vec<String>, values: [Option<String>; N]) {
    let line = values.into_iter().flatten().collect::<Vec<_>>().join("  ");
    if !line.is_empty() {
        details.push(line);
    }
}

fn format_metric_seconds(payload: &serde_json::Value, key: &str, label: &str) -> Option<String> {
    worker_event_f32(payload, key).map(|value| format!("{label}={value:.1}s"))
}

fn format_metric_ms(payload: &serde_json::Value, key: &str, label: &str) -> Option<String> {
    worker_event_f32(payload, key).map(|value| format!("{label}={value:.0}ms"))
}

fn format_metric_dbfs(payload: &serde_json::Value, key: &str, label: &str) -> Option<String> {
    worker_event_f32(payload, key).map(|value| format!("{label}={value:.0}dBFS"))
}

fn format_metric_db(payload: &serde_json::Value, key: &str, label: &str) -> Option<String> {
    worker_event_f32(payload, key).map(|value| format!("{label}={value:.0}dB"))
}

fn format_metric_gain(payload: &serde_json::Value, key: &str, label: &str) -> Option<String> {
    worker_event_f32(payload, key).map(|value| format!("{label}={value:.1}x"))
}

fn format_metric_float(
    payload: &serde_json::Value,
    key: &str,
    label: &str,
    decimals: usize,
) -> Option<String> {
    worker_event_f32(payload, key).map(|value| format!("{label}={value:.decimals$}"))
}

fn json_array_len(payload: &serde_json::Value, key: &str) -> Option<usize> {
    payload.get(key)?.as_array().map(Vec::len)
}

fn compact_runtime_text(value: &str, max_chars: usize) -> String {
    let value = value.trim();
    let mut chars = value.chars();
    let mut out = String::new();
    for _ in 0..max_chars {
        let Some(ch) = chars.next() else {
            return value.to_owned();
        };
        out.push(ch);
    }
    if chars.next().is_some() {
        out.push_str("...");
    }
    out
}

fn extract_inject_preview(line: &str) -> Option<String> {
    if !line.starts_with("[inject]") {
        return None;
    }
    let start = line.find('"')?;
    let rest = &line[start + 1..];
    let end = rest.find('"')?;
    let text = rest[..end].trim();
    (!text.is_empty()).then(|| text.to_owned())
}

#[cfg(test)]
fn latest_previous_post_detail(log: &str, current_line: &str) -> Option<String> {
    let mut previous = None;
    for line in log.lines() {
        if line == current_line {
            break;
        }
        if line.starts_with("[post]") {
            previous = Some(strip_log_prefix(line).to_owned());
        }
    }
    previous
}

pub(in crate::ui) fn strip_log_prefix(line: &str) -> &str {
    line.split_once(']').map_or(line, |(_, rest)| rest.trim())
}

fn diagnostic_badge(line: &str) -> &str {
    if line.starts_with("[gate]") {
        "Gate"
    } else if line.starts_with("[cap]") {
        "Capture"
    } else if line.starts_with("[stt-debug]") {
        "STT debug"
    } else if line.starts_with("[stt]") {
        "STT"
    } else {
        "Diag"
    }
}

fn diagnostic_detail_label(line: &str) -> &str {
    if line.starts_with("[gate]") {
        "Voice gate"
    } else if line.starts_with("[cap]") {
        "Audio input"
    } else if line.starts_with("[stt-debug]") {
        "Backend detail"
    } else if line.starts_with("[stt]") {
        "Transcription"
    } else {
        "Diagnostic"
    }
}

pub(in crate::ui) fn compact_diagnostic_title(line: &str) -> String {
    if line.starts_with("[stt]") {
        let dur = extract_metric_token(line, "dur=").unwrap_or("duration=?");
        let compute = extract_metric_token(line, "compute=").unwrap_or("compute=?");
        let rtf = extract_metric_token(line, "rtf=").unwrap_or("rtf=?");
        return format!("{dur}  {compute}  {rtf}");
    }
    if line.starts_with("[cap]") || line.starts_with("[gate]") {
        let raw = extract_metric_token(line, "raw=").unwrap_or("raw=?");
        let snr = extract_metric_token(line, "snr=").unwrap_or("snr=?");
        let peak = extract_metric_token(line, "peak=");
        let input = extract_metric_token(line, "input=");
        return match (peak, input) {
            (Some(peak), Some(input)) => format!("{raw}  {peak}  {input}  {snr}"),
            (Some(peak), None) => format!("{raw}  {peak}  {snr}"),
            (None, Some(input)) => format!("{raw}  {input}  {snr}"),
            (None, None) => format!("{raw}  {snr}"),
        };
    }
    strip_log_prefix(line).to_owned()
}

fn extract_metric_token<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let start = line.find(key)?;
    let token = line[start..]
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .trim_end_matches(',');
    (!token.is_empty()).then_some(token)
}

#[cfg(test)]
pub(in crate::ui) fn latest_prefixed_line<'a>(log: &'a str, prefix: &str) -> Option<&'a str> {
    log.lines().rev().find(|line| line.starts_with(prefix))
}
