//! Parsing helpers for the worker's JSON status/audio/utterance events and the
//! derived live audio-meter state.

use crate::runtime::{RuntimeState, WorkerEvent};

const AUDIO_INPUT_METRIC_KEYS: [&str; 6] = [
    "audio_raw_dbfs",
    "audio_peak",
    "audio_noise_dbfs",
    "audio_snr_db",
    "audio_gain",
    "audio_input_status",
];

pub(in crate::ui) fn worker_status_log_line(event: &WorkerEvent) -> Option<String> {
    if event.event != "status" {
        return None;
    }
    let state = event.state.as_deref().unwrap_or("unknown");
    let mut line = format!("[worker] status={state}");
    for key in [
        "backend",
        "model",
        "device",
        "compute_type",
        "capture_backend",
        "capture_channels",
        "audio_device",
        "startup_ms",
        "first_audio",
        "recording_s",
        "reason",
    ]
    .into_iter()
    .chain(
        (state == "no_text")
            .then_some(AUDIO_INPUT_METRIC_KEYS)
            .into_iter()
            .flatten(),
    )
    .chain(["error", "text_preview"])
    {
        if AUDIO_INPUT_METRIC_KEYS.contains(&key) {
            // Keep only scalar numbers and single-token statuses. Do not let a
            // malformed value become a second field in the status log.
            let valid = match event.payload.get(key) {
                Some(value) if key == "audio_input_status" => {
                    value.as_str().is_some_and(|status| {
                        !status.is_empty() && !status.chars().any(char::is_whitespace)
                    })
                }
                Some(value) => value.is_number(),
                None => false,
            };
            if !valid {
                continue;
            }
        }
        if let Some(mut value) = worker_event_string(&event.payload, key) {
            if key == "error" {
                // Provider error bodies can span lines; a log entry cannot.
                value = value.split_whitespace().collect::<Vec<_>>().join(" ");
            }
            line.push(' ');
            line.push_str(key);
            line.push('=');
            line.push_str(&value);
        }
    }
    Some(line)
}

pub(in crate::ui) fn worker_utterance_log_line(event: &WorkerEvent) -> Option<String> {
    if event.event != "utterance" {
        return None;
    }
    serde_json::to_string(&event.payload)
        .ok()
        .map(|payload| format!("[utterance] {payload}"))
}

pub(in crate::ui) fn worker_event_string(payload: &serde_json::Value, key: &str) -> Option<String> {
    let value = payload.get(key)?;
    if let Some(raw) = value.as_str() {
        let raw = raw.trim();
        return (!raw.is_empty()).then(|| raw.to_owned());
    }
    if value.is_number() || value.is_boolean() {
        return Some(value.to_string());
    }
    None
}

pub(in crate::ui) fn worker_event_f32(payload: &serde_json::Value, key: &str) -> Option<f32> {
    let value = payload.get(key)?;
    if let Some(raw) = value.as_f64() {
        return Some(raw as f32);
    }
    value.as_str()?.trim().parse::<f32>().ok()
}

pub(in crate::ui) fn worker_event_bool(payload: &serde_json::Value, key: &str) -> Option<bool> {
    let value = payload.get(key)?;
    if let Some(raw) = value.as_bool() {
        return Some(raw);
    }
    value.as_str()?.trim().parse::<bool>().ok()
}

pub(in crate::ui) fn audio_capture_active_for_worker_state(state: &str) -> Option<bool> {
    match state {
        "recording" | "listening" => Some(true),
        "opening" | "ready" | "transcribing" | "loading_model" | "failed" | "no_text"
        | "capture_lost" => Some(false),
        _ => None,
    }
}

/// The live dictation-pipeline stage a worker status maps to (drives the
/// progress card), or `None` for non-pipeline states (idle/startup/error).
pub(in crate::ui) fn pipeline_stage_for_worker_state(state: &str) -> Option<&'static str> {
    match state {
        "recording" => Some("recording"),
        "transcribing" => Some("transcribing"),
        "post-processing" => Some("post-processing"),
        "injecting" => Some("injecting"),
        _ => None,
    }
}

/// Whether a worker status means the stack has loaded the model and is ready to
/// receive speech. `Some(true)` once `ready` (or any in-pipeline state) is seen;
/// `Some(false)` while the model is still loading or after a load failure;
/// `None` for states that should leave the current readiness untouched.
pub(in crate::ui) fn worker_ready_for_state(state: &str) -> Option<bool> {
    match state {
        "ready" | "opening" | "recording" | "transcribing" | "post-processing" | "injecting"
        | "no_text" | "preview" | "capture_lost" => Some(true),
        "loading_model" | "failed" => Some(false),
        _ => None,
    }
}

pub(in crate::ui) fn audio_meter_level(
    live_level: f32,
    state: RuntimeState,
    capture_active: bool,
) -> f32 {
    if state == RuntimeState::Stopped || !capture_active {
        return 0.0;
    }
    live_level.clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn worker_event_string_trims_and_coerces_scalars() {
        let payload = json!({
            "audio_device": "  Yeti  ",
            "blank": "   ",
            "channels": 2,
            "active": true,
            "level": 0.5,
            "nested": {"a": 1},
        });
        // String values are trimmed; blank-after-trim is dropped.
        assert_eq!(
            worker_event_string(&payload, "audio_device").as_deref(),
            Some("Yeti")
        );
        assert_eq!(worker_event_string(&payload, "blank"), None);
        // Numbers and bools render through their JSON form.
        assert_eq!(
            worker_event_string(&payload, "channels").as_deref(),
            Some("2")
        );
        assert_eq!(
            worker_event_string(&payload, "active").as_deref(),
            Some("true")
        );
        // Non-scalar/missing keys yield None.
        assert_eq!(worker_event_string(&payload, "nested"), None);
        assert_eq!(worker_event_string(&payload, "missing"), None);
    }

    #[test]
    fn worker_event_f32_accepts_numbers_and_numeric_strings() {
        let payload = json!({"a": -33.2, "b": "  0.42 ", "c": "nope", "d": true});
        assert_eq!(worker_event_f32(&payload, "a"), Some(-33.2));
        assert_eq!(worker_event_f32(&payload, "b"), Some(0.42));
        assert_eq!(worker_event_f32(&payload, "c"), None);
        assert_eq!(worker_event_f32(&payload, "d"), None);
        assert_eq!(worker_event_f32(&payload, "missing"), None);
    }

    #[test]
    fn worker_ready_tracks_model_load_and_pipeline_states() {
        // Loading / failure mean "not ready to receive speech".
        assert_eq!(worker_ready_for_state("loading_model"), Some(false));
        assert_eq!(worker_ready_for_state("failed"), Some(false));
        // The model-loaded signal and every in-pipeline state mean "ready".
        assert_eq!(worker_ready_for_state("ready"), Some(true));
        assert_eq!(worker_ready_for_state("opening"), Some(true));
        assert_eq!(worker_ready_for_state("recording"), Some(true));
        assert_eq!(worker_ready_for_state("transcribing"), Some(true));
        assert_eq!(worker_ready_for_state("post-processing"), Some(true));
        assert_eq!(worker_ready_for_state("injecting"), Some(true));
        // The live-preview tick also means the model is loaded + ready.
        assert_eq!(worker_ready_for_state("preview"), Some(true));
        // Unknown states leave readiness untouched.
        assert_eq!(worker_ready_for_state("listening"), None);
        assert_eq!(worker_ready_for_state("whatever"), None);
    }

    #[test]
    fn capture_lost_state_maps_to_inactive_capture_and_ready_worker() {
        // capture_lost: the worker is still alive (model loaded) but capture stopped.
        assert_eq!(
            audio_capture_active_for_worker_state("capture_lost"),
            Some(false)
        );
        assert_eq!(worker_ready_for_state("capture_lost"), Some(true));
        // capture_lost is not a pipeline stage (no live-progress card).
        assert_eq!(pipeline_stage_for_worker_state("capture_lost"), None);
    }

    #[test]
    fn preview_state_keeps_pipeline_stage_and_capture_untouched() {
        // "preview" is a mid-recording, display-only signal: it must NOT map to
        // a pipeline stage (that would clear the live "recording" spinner) and
        // must leave audio-capture-active untouched (capture is still on).
        assert_eq!(pipeline_stage_for_worker_state("preview"), None);
        assert_eq!(audio_capture_active_for_worker_state("preview"), None);
        // For contrast, "recording" stays a real pipeline stage + active capture.
        assert_eq!(
            pipeline_stage_for_worker_state("recording"),
            Some("recording")
        );
        assert_eq!(
            audio_capture_active_for_worker_state("recording"),
            Some(true)
        );
        assert_eq!(
            pipeline_stage_for_worker_state("injecting"),
            Some("injecting")
        );
    }

    #[test]
    fn worker_event_bool_accepts_bools_and_bool_strings() {
        let payload = json!({"a": true, "b": "false", "c": "TRUE", "d": "1", "e": " true "});
        assert_eq!(worker_event_bool(&payload, "a"), Some(true));
        assert_eq!(worker_event_bool(&payload, "b"), Some(false));
        // Surrounding whitespace is trimmed, matching the string/f32 parsers.
        assert_eq!(worker_event_bool(&payload, "e"), Some(true));
        // Only Rust's bool parser is accepted (case-sensitive, no "1"/"0").
        assert_eq!(worker_event_bool(&payload, "c"), None);
        assert_eq!(worker_event_bool(&payload, "d"), None);
        assert_eq!(worker_event_bool(&payload, "missing"), None);
    }
}
