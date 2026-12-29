use super::*;

const PREFIX: &str =
    "transcribe backend error: cloud transcription failed: cloud transcription failed: ";

fn describe(error: &str) -> (&'static str, String) {
    let failure = TranscriptionFailure::from_error(&format!("{PREFIX}{error}"));
    (failure.title, failure.detail)
}

#[test]
fn rate_limit_says_when_to_retry_and_quotes_the_provider() {
    let error = crate::cloud_api::http::rate_limit_message(
        Some("864"),
        r#"{"error":{"message":"Limit 100, Used 100.","type":"requests"}}"#,
    );
    assert_eq!(
        describe(&error),
        (
            "Speech provider limit reached",
            "Try again in 15 minutes.\nLimit 100, Used 100.".to_owned()
        )
    );
    assert_eq!(
        describe("HTTP 429 Too Many Requests: rate limited by provider"),
        (
            "Speech provider limit reached",
            "Wait before trying again, or choose another provider.".to_owned()
        )
    );
}

#[test]
fn rejected_key_points_at_the_settings() {
    let multiline = "HTTP 401: {\n  \"error\": {\n    \"message\": \"Incorrect API key.\"\n  }\n}";
    assert_eq!(
        describe(multiline),
        (
            "API key rejected",
            "Check the key in Speech settings.\nIncorrect API key.".to_owned()
        )
    );
    let live = "OpenAI Realtime refused the connection (401 Unauthorized)";
    assert_eq!(describe(live).0, "API key rejected");
}

#[test]
fn other_failures_keep_the_cause_without_the_internal_prefixes() {
    for cause in ["HTTP 500", "HTTP 400: {not json", "timeout: global"] {
        assert_eq!(describe(cause), ("Transcription failed", cause.to_owned()));
    }
    assert_eq!(
        describe("io: No such host is known. (os error 11001)").1,
        "No such host is known. (os error 11001)"
    );
    assert_eq!(
        describe(r#"HTTP 400: {"error":"Unknown model"}"#).1,
        "Unknown model"
    );
}

#[test]
fn long_or_non_ascii_provider_text_is_shortened_safely() {
    let (_, detail) = describe(&"æ".repeat(MAX_DETAIL_CHARS + 1));
    assert_eq!(detail, format!("{}...", "æ".repeat(MAX_DETAIL_CHARS)));
    assert_eq!(describe("HTTP æøå").0, "Transcription failed");
}

#[test]
fn waits_are_rounded_up() {
    for (seconds, text) in [
        (0, "1 second"),
        (12, "12 seconds"),
        (91, "2 minutes"),
        (5401, "2 hours"),
    ] {
        assert_eq!(retry_text(seconds), format!("Try again in {text}."));
    }
}
