//! OpenAI-compatible transcription, API checks and chat completion.

mod chat;
mod check;
pub(crate) mod http;
pub(crate) mod hviske_local;
mod prompts;
mod transcribe;

pub(crate) use transcribe::{cloud_transcribe_for_provider, CloudTranscriptionRequest};

pub use chat::{
    handle_external_api, openai_chat_completion, ChatCompletionResult, DEFAULT_OPENAI_BASE_URL,
    GROQ_BASE_URL,
};
pub use check::{
    check_cloud_api, check_cloud_api_while, check_post_api, CloudApiCheck, CloudApiCheckResult,
    PostApiCheck, PostApiCheckResult,
};
pub use transcribe::{
    cloud_transcribe, handle_cloud_transcribe, resolve_api_key, CloudTranscriptionResult,
    GROQ_TRANSCRIPTION_PROMPT_LIMIT,
};
pub(crate) use transcribe::{provider_host as provider_host_public, resolve_api_key_with};

pub const OPENAI_MODEL: &str = "gpt-transcribe";
pub const OPENAI_LIVE_MODEL: &str = "gpt-live-transcribe";

/// Only the official HTTPS base URL may authorize a connection to OpenAI Realtime.
pub fn is_openai_endpoint(base_url: &str) -> bool {
    let base_url = base_url.trim().trim_end_matches('/');
    base_url.ends_with("/v1") && base_url.eq_ignore_ascii_case(DEFAULT_OPENAI_BASE_URL)
}

pub(crate) fn uses_openai_hints(provider: &str, base_url: &str, model: &str) -> bool {
    matches!(model, OPENAI_MODEL | OPENAI_LIVE_MODEL)
        && (provider.is_empty() || provider.eq_ignore_ascii_case("openai"))
        && is_openai_endpoint(base_url)
}

pub(crate) fn validate_transcription_model(
    provider: &str,
    base_url: &str,
    model: &str,
) -> anyhow::Result<()> {
    let openai = provider.trim().eq_ignore_ascii_case("openai");
    let official = is_openai_endpoint(base_url);
    match model.trim() {
        OPENAI_LIVE_MODEL if !openai || !official => anyhow::bail!(
            "{OPENAI_LIVE_MODEL} requires the OpenAI provider and {DEFAULT_OPENAI_BASE_URL}"
        ),
        OPENAI_MODEL | OPENAI_LIVE_MODEL => Ok(()),
        _ if official && (openai || provider.is_empty()) => anyhow::bail!(
            "unsupported OpenAI transcription model; select {OPENAI_MODEL} or {OPENAI_LIVE_MODEL}"
        ),
        _ => Ok(()),
    }
}

pub(crate) const HVISKE_V53: &str = "syvai/hviske-v5.3";
pub(crate) const HVISKE_V6: &str = "syvai/hviske-v6";

pub(crate) fn is_hviske_model(model: &str) -> bool {
    let model = model.trim();
    model.eq_ignore_ascii_case(HVISKE_V53)
        || model.eq_ignore_ascii_case(HVISKE_V6)
        || hviske_local::LocalModel::from_alias(model).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn realtime_never_redirects_custom_or_lookalike_endpoints_to_openai() {
        for url in [
            "http://api.openai.com/v1",
            "https://api.openai.com.example.org/v1",
            "https://api.openai.com@proxy.example.org/v1",
            "https://api.openai.com/v1/proxy/v1",
        ] {
            assert!(validate_transcription_model("openai", url, OPENAI_LIVE_MODEL).is_err());
            assert!(!uses_openai_hints("openai", url, OPENAI_MODEL));
        }
        assert!(
            validate_transcription_model("custom", DEFAULT_OPENAI_BASE_URL, OPENAI_LIVE_MODEL)
                .is_err()
        );
        assert!(validate_transcription_model(
            "openai",
            "https://API.OPENAI.COM/v1/",
            OPENAI_LIVE_MODEL
        )
        .is_ok());
    }
}
