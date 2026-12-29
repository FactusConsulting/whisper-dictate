//! Turns the raw error of a failed transcription into a short explanation.

/// Provider text is quoted at most this far; the runtime log keeps all of it.
const MAX_DETAIL_CHARS: usize = 300;

#[derive(Debug, PartialEq, Eq)]
pub(in crate::ui) struct TranscriptionFailure {
    pub(in crate::ui) title: &'static str,
    /// What to do and what the provider said, one per line.
    pub(in crate::ui) detail: String,
}

impl TranscriptionFailure {
    pub(in crate::ui) fn from_error(error: &str) -> Self {
        let error = error.split_whitespace().collect::<Vec<_>>().join(" ");
        let (title, advice) = match http_status(&error) {
            Some(429) => (
                "Speech provider limit reached",
                retry_seconds(&error).map_or_else(
                    || "Wait before trying again, or choose another provider.".to_owned(),
                    retry_text,
                ),
            ),
            Some(401) => (
                "API key rejected",
                "Check the key in Speech settings.".to_owned(),
            ),
            _ => ("Transcription failed", String::new()),
        };
        let cause = provider_message(&error).unwrap_or_else(|| {
            if advice.is_empty() {
                without_prefixes(&error).to_owned()
            } else {
                String::new()
            }
        });
        let detail = [advice, shorten(&cause)]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        Self { title, detail }
    }
}

/// The status code from `HTTP 429 …` or `… refused the connection (401 …)`.
fn http_status(error: &str) -> Option<u16> {
    ["HTTP ", "refused the connection ("]
        .iter()
        .find_map(|marker| error.split_once(marker)?.1.get(..3)?.parse().ok())
}

fn retry_seconds(error: &str) -> Option<u64> {
    let (seconds, _) = error.split_once("(retry after ")?.1.split_once("s)")?;
    seconds.parse().ok()
}

fn retry_text(seconds: u64) -> String {
    match seconds {
        0..=1 => "Try again in 1 second.".to_owned(),
        2..=90 => format!("Try again in {seconds} seconds."),
        91..=5400 => format!("Try again in {} minutes.", seconds.div_ceil(60)),
        _ => format!("Try again in {} hours.", seconds.div_ceil(3600)),
    }
}

/// The message inside a JSON error body such as `{"error":{"message":"…"}}`.
fn provider_message(error: &str) -> Option<String> {
    let body = &error[error.find('{')?..];
    let body: serde_json::Value = serde_json::from_str(body).ok()?;
    let message = match &body["error"] {
        serde_json::Value::String(message) => message,
        nested => nested["message"].as_str()?,
    };
    (!message.trim().is_empty()).then(|| message.trim().to_owned())
}

fn without_prefixes(mut error: &str) -> &str {
    while let Some(rest) = [
        "transcribe backend error: ",
        "cloud transcription failed: ",
        "io: ",
    ]
    .iter()
    .find_map(|prefix| error.strip_prefix(prefix))
    {
        error = rest;
    }
    error
}

fn shorten(text: &str) -> String {
    match text.char_indices().nth(MAX_DETAIL_CHARS) {
        Some((end, _)) => format!("{}...", text[..end].trim_end()),
        None => text.to_owned(),
    }
}

#[cfg(test)]
#[path = "transcription_failure_tests.rs"]
mod tests;
