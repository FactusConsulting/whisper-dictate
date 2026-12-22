//! Unit tests for [`super`] -- the cloud API-key wiring.
//!
//! Separate file per the repo convention (`*_tests.rs` alongside the module),
//! which the AGENTS.md test-discipline scanner also looks for.

use super::super::worker_command::default_worker_command;
use super::{
    attach_cloud_api_keys_with, post_credential_and_endpoint_with, post_credential_with,
    stamp_post_api_key_endpoint_marker, stamp_post_api_key_endpoint_marker_with, PostKeyProvenance,
    RuntimeSettingsSnapshot, POST_API_KEY_ENDPOINT_ENV, POST_API_KEY_ENV, STT_API_KEY_ENV,
};

const OPENAI: &str = "https://api.openai.com/v1";
const GROQ: &str = "https://api.groq.com/openai/v1";

fn cloud_snapshot() -> RuntimeSettingsSnapshot {
    RuntimeSettingsSnapshot::from_pairs([
        ("VOICEPI_STT_BACKEND".to_owned(), "openai".to_owned()),
        ("VOICEPI_POST_PROCESSOR".to_owned(), "groq".to_owned()),
    ])
    .unwrap()
}

#[test]
fn attaches_both_scoped_keys_and_binds_the_post_key_to_its_normalized_url() {
    let mut runtime = cloud_snapshot();
    attach_cloud_api_keys_with(
        &mut runtime,
        None,
        |url, provider| {
            assert_eq!((url, provider), (OPENAI, "openai"));
            Some("stored-stt".to_owned())
        },
        |url| {
            assert_eq!(url, GROQ);
            Some("stored-post".to_owned())
        },
    )
    .unwrap();
    assert_eq!(runtime.value(STT_API_KEY_ENV), Some("stored-stt"));
    assert_eq!(runtime.value(POST_API_KEY_ENV), Some("stored-post"));
    assert_eq!(runtime.value(POST_API_KEY_ENDPOINT_ENV), Some(GROQ));
}

#[test]
fn ambient_and_explicit_keys_win_independently_and_keep_their_marker() {
    let mut runtime = RuntimeSettingsSnapshot::from_pairs_with_ambient(
        [
            ("VOICEPI_STT_BACKEND".to_owned(), "openai".to_owned()),
            ("VOICEPI_POST_PROCESSOR".to_owned(), "groq".to_owned()),
            (POST_API_KEY_ENV.to_owned(), "caller".to_owned()),
        ],
        |name| (name == STT_API_KEY_ENV).then(|| "ambient".to_owned()),
    )
    .unwrap();
    attach_cloud_api_keys_with(
        &mut runtime,
        None,
        |_, _| panic!("ambient STT key already present"),
        |_| panic!("explicit post key already present"),
    )
    .unwrap();
    assert_eq!(runtime.value(STT_API_KEY_ENV), Some("ambient"));
    assert_eq!(runtime.value(POST_API_KEY_ENV), Some("caller"));
    assert_eq!(runtime.value(POST_API_KEY_ENDPOINT_ENV), None);

    runtime.set(POST_API_KEY_ENV, "  ").unwrap();
    runtime.set(POST_API_KEY_ENDPOINT_ENV, OPENAI).unwrap();
    attach_cloud_api_keys_with(
        &mut runtime,
        None,
        |_, _| panic!("ambient STT key already present"),
        |_| Some("stored-post".to_owned()),
    )
    .unwrap();
    assert_eq!(runtime.value(POST_API_KEY_ENV), Some("stored-post"));
    assert_eq!(runtime.value(POST_API_KEY_ENDPOINT_ENV), Some(OPENAI));
}

#[test]
fn stt_only_fallback_marker_tracks_the_effective_endpoint() {
    let mut runtime = cloud_snapshot();
    runtime
        .set("VOICEPI_STT_BASE_URL", format!("{GROQ}/"))
        .unwrap();
    runtime
        .set("VOICEPI_STT_MODEL", "whisper-large-v3-turbo")
        .unwrap();
    runtime.set("VOICEPI_POST_PROCESSOR", "none").unwrap();
    runtime.set(STT_API_KEY_ENV, " ").unwrap();
    runtime.set(POST_API_KEY_ENDPOINT_ENV, "").unwrap();
    attach_cloud_api_keys_with(
        &mut runtime,
        Some(OPENAI),
        |url, provider| {
            assert_eq!((url, provider), (GROQ, "groq"));
            Some("stored-stt".to_owned())
        },
        |_| panic!("local post-processor"),
    )
    .unwrap();
    assert_eq!(runtime.value(STT_API_KEY_ENV), Some("stored-stt"));
    assert_eq!(runtime.value(POST_API_KEY_ENV), None);
    assert_eq!(runtime.value(POST_API_KEY_ENDPOINT_ENV), Some(GROQ));
}

#[test]
fn local_transcription_and_untrusted_custom_overrides_never_query_the_store() {
    let mut runtime = RuntimeSettingsSnapshot::default();
    let no_key = |runtime: &mut RuntimeSettingsSnapshot| {
        attach_cloud_api_keys_with(
            runtime,
            Some("https://custom.example/v1"),
            |_, _| panic!("STT store must not be queried"),
            |_| panic!("post store must not be queried"),
        )
        .unwrap();
        assert_eq!(runtime.value(STT_API_KEY_ENV), None);
        assert_eq!(runtime.value(POST_API_KEY_ENDPOINT_ENV), None);
    };
    no_key(&mut runtime);
    runtime.set_stt_provider("custom");
    runtime.set("VOICEPI_STT_BACKEND", "openai").unwrap();
    runtime
        .set("VOICEPI_STT_BASE_URL", "https://custom.example/v1")
        .unwrap();
    runtime
        .set("VOICEPI_STT_MODEL", "local:syvai/hviske-v6")
        .unwrap();
    no_key(&mut runtime);
    runtime.set("VOICEPI_STT_MODEL", "my-model").unwrap();
    runtime
        .set("VOICEPI_STT_BASE_URL", "https://other.example/v1")
        .unwrap();
    no_key(&mut runtime);
}

#[test]
fn only_a_resolved_key_for_the_saved_custom_url_gets_an_endpoint_marker() {
    let mut runtime = cloud_snapshot();
    let endpoint = "https://speech.example/v1";
    runtime.set("VOICEPI_STT_BASE_URL", endpoint).unwrap();
    runtime.set("VOICEPI_STT_MODEL", "custom-model").unwrap();
    attach_cloud_api_keys_with(&mut runtime, Some(endpoint), |_, _| None, |_| None).unwrap();
    assert_eq!(runtime.value(STT_API_KEY_ENV), None);
    assert_eq!(runtime.value(POST_API_KEY_ENDPOINT_ENV), None);

    attach_cloud_api_keys_with(
        &mut runtime,
        Some(endpoint),
        |url, provider| {
            assert_eq!((url, provider), (endpoint, "custom"));
            Some("saved-custom".to_owned())
        },
        |_| None,
    )
    .unwrap();
    assert_eq!(runtime.value(STT_API_KEY_ENV), Some("saved-custom"));
    assert_eq!(runtime.value(POST_API_KEY_ENDPOINT_ENV), Some(endpoint));
}

#[test]
fn invalid_provider_fails_before_either_store_is_opened() {
    let mut runtime = cloud_snapshot();
    runtime.set_stt_provider("unknown");
    let err = attach_cloud_api_keys_with(
        &mut runtime,
        None,
        |_, _| panic!("invalid route"),
        |_| panic!("invalid route"),
    )
    .unwrap_err();
    assert!(err.to_string().contains("stt_provider"));
}

#[test]
fn post_credential_lookup_receives_the_normalised_endpoint() {
    // Observes the CHANGED path: capture the endpoint `post_credential_for`
    // actually hands the store. A test that only exercised
    // `normalized_base_url` would stay green if the production call were
    // reverted -- that helper is already covered in `postprocess::settings`
    // -- and the saved-key failure would come straight back.
    use std::cell::RefCell;
    let seen = RefCell::new(Vec::<String>::new());
    let spy = |endpoint: &str| -> Option<String> {
        seen.borrow_mut().push(endpoint.to_owned());
        Some("key".to_owned())
    };

    // A cloud post-processor with the URL left at the schema's local Ollama
    // default is the DEFAULT path: the UI does not rewrite the URL when the
    // processor changes.
    assert_eq!(
        post_credential_with("groq", "http://localhost:11434", spy),
        Some("key".to_owned())
    );
    assert_eq!(
        seen.borrow().last().map(String::as_str),
        Some("https://api.groq.com/openai/v1"),
        "the store must be queried for the endpoint the WORKER resolves"
    );

    assert!(post_credential_with("openai", "", spy).is_some());
    assert_eq!(
        seen.borrow().last().map(String::as_str),
        Some("https://api.openai.com/v1")
    );

    // A genuinely custom endpoint is passed through untouched -- a saved
    // provider key must never be offered to a self-hosted host.
    assert!(post_credential_with("groq", "https://llm.internal.example/v1", spy).is_some());
    assert_eq!(
        seen.borrow().last().map(String::as_str),
        Some("https://llm.internal.example/v1")
    );

    // Local processors never reach the store at all.
    let before = seen.borrow().len();
    assert!(post_credential_with("ollama", "http://localhost:11434", spy).is_none());
    assert!(post_credential_with("none", "https://api.groq.com/openai/v1", spy).is_none());
    assert_eq!(
        seen.borrow().len(),
        before,
        "local processors must not query the store"
    );
}

#[test]
fn post_credential_reports_the_normalised_endpoint_alongside_the_key() {
    // The launcher must stamp the endpoint it resolved the key
    // for so the worker can refuse to send that key to a different endpoint
    // after a live setting change. Groq processor + default Ollama URL is the
    // default configuration path.
    let (key, endpoint) =
        post_credential_and_endpoint_with("groq", "http://localhost:11434", |_| {
            Some("groq-key".to_owned())
        });
    assert_eq!(key.as_deref(), Some("groq-key"));
    assert_eq!(
        endpoint.as_deref(),
        Some("https://api.groq.com/openai/v1"),
        "endpoint must be the NORMALISED URL the resolver was handed"
    );
}

#[test]
fn post_credential_reports_no_endpoint_when_no_key_resolved() {
    // A missing key must NOT stamp a marker: a stale marker without a
    // matching key would block a user who later exports
    // `VOICEPI_POST_API_KEY` for the SAME endpoint from the shell.
    let (key, endpoint) = post_credential_and_endpoint_with("groq", "", |_| None);
    assert!(key.is_none());
    assert!(endpoint.is_none(), "no key => no marker: {endpoint:?}");
}

#[test]
fn post_credential_reports_no_endpoint_for_local_processors() {
    // ollama / none must not stamp a marker either -- they never hit the
    // credential store, so there is no endpoint to record.
    let (key, endpoint) =
        post_credential_and_endpoint_with("ollama", "http://localhost:11434", |_| {
            Some("should-not-be-used".to_owned())
        });
    assert!(key.is_none());
    assert!(endpoint.is_none());
}

#[test]
fn stamp_marker_shim_covers_ui_worker_command_post_processor_cloud() {
    // The UI Start button
    // builds the worker command directly and used to push the post key
    // without stamping the endpoint marker. The shim must preserve the
    // same endpoint-ownership guard as the launcher.
    // The shim replicates the launcher's stamping rule so both entry
    // points behave the same.
    let mut command = default_worker_command();
    command
        .set_runtime_value("VOICEPI_POST_API_KEY", "groq-key")
        .unwrap();
    stamp_post_api_key_endpoint_marker(
        &mut command,
        PostKeyProvenance::PostSpecific,
        "groq",
        "https://api.groq.com/openai/v1",
        "whisper",
        "",
    );
    let marker = command.runtime_value("VOICEPI_POST_API_KEY_ENDPOINT");
    assert_eq!(marker, Some("https://api.groq.com/openai/v1"));
}

#[test]
fn stamp_marker_shim_uses_stt_endpoint_for_stt_as_post_fallback() {
    // When the UI pushes only the STT key (cloud STT + local post-processor
    // at
    // spawn), the shim must still stamp the marker with the STT endpoint
    // so a later live change to a cloud post-processor is guarded.
    let mut command = default_worker_command();
    command
        .set_runtime_value("VOICEPI_STT_API_KEY", "groq-stt")
        .unwrap();
    stamp_post_api_key_endpoint_marker(
        &mut command,
        PostKeyProvenance::None, // STT-only injection, no post key pushed
        "none",                  // post is local at spawn
        "http://localhost:11434",
        "openai", // stt is cloud
        "https://api.groq.com/openai/v1",
    );
    let marker = command.runtime_value("VOICEPI_POST_API_KEY_ENDPOINT");
    assert_eq!(marker, Some("https://api.groq.com/openai/v1"));
}

#[test]
fn stamp_marker_shim_no_op_when_neither_key_is_present() {
    // Local-Whisper install path: no keys, no marker. The shim must not
    // add a spurious marker or the worker will refuse to run cloud calls
    // it never intended to make.
    let mut command = default_worker_command();
    let before = command.runtime_value_count();
    stamp_post_api_key_endpoint_marker(
        &mut command,
        PostKeyProvenance::None,
        "none",
        "http://localhost:11434",
        "whisper",
        "",
    );
    assert_eq!(command.runtime_value_count(), before);
}

#[test]
fn stamp_marker_shim_leaves_existing_marker_alone() {
    // If a caller has already stamped a marker (nested spawn, test
    // harness), the shim must not clobber it. The launcher's own marker
    // rule follows the same "caller ownership wins" pattern.
    let mut command = default_worker_command();
    command
        .set_runtime_value("VOICEPI_POST_API_KEY", "groq-key")
        .unwrap();
    command
        .set_runtime_value("VOICEPI_POST_API_KEY_ENDPOINT", "https://custom.example/v1")
        .unwrap();
    stamp_post_api_key_endpoint_marker(
        &mut command,
        PostKeyProvenance::PostSpecific,
        "groq",
        "https://api.groq.com/openai/v1",
        "whisper",
        "",
    );
    assert_eq!(
        command.runtime_value("VOICEPI_POST_API_KEY_ENDPOINT"),
        Some("https://custom.example/v1"),
        "caller-owned marker must not be duplicated / overwritten"
    );
}

#[test]
fn post_credential_strips_trailing_slash_before_normalising() {
    // A saved `http://localhost:11434/` (trailing slash)
    // with processor `groq` classified as Custom here because
    // `normalized_base_url` didn't match the Ollama default WITH slash --
    // but the worker settings loader strips the slash first and DOES
    // substitute, ending up on the Groq default. The marker (Custom URL)
    // then mismatched the worker's Groq base_url and the check rejected
    // a legitimate key. Fix: strip trailing slash before normalising.
    let (_key, endpoint) = post_credential_and_endpoint_with(
        "groq",
        "http://localhost:11434/", // trailing slash
        |_| Some("groq-key".to_owned()),
    );
    assert_eq!(
        endpoint.as_deref(),
        Some("https://api.groq.com/openai/v1"),
        "launcher must derive the SAME normalised endpoint as the worker \
         so the marker matches; a trailing-slash URL used to leak through \
         as Custom and reject the legitimate key at the worker."
    );
}

#[test]
fn stamp_marker_shim_binds_mirrored_stt_key_to_stt_endpoint_not_post_endpoint() {
    // A mirrored STT key must retain the STT endpoint marker, even when
    // cloud post-processing uses a different provider.
    let mut command = default_worker_command();
    // The UI has mirrored the Groq STT key into VOICEPI_POST_API_KEY
    // because post_api_key_input was empty.
    command
        .set_runtime_value("VOICEPI_STT_API_KEY", "groq-stt-key")
        .unwrap();
    command
        .set_runtime_value("VOICEPI_POST_API_KEY", "groq-stt-key")
        .unwrap();
    stamp_post_api_key_endpoint_marker(
        &mut command,
        PostKeyProvenance::SttMirror,     // provenance the UI now passes
        "openai",                         // cloud post processor selected
        "https://api.openai.com/v1",      // OpenAI post endpoint (WRONG for the Groq STT key)
        "openai",                         // cloud STT backend
        "https://api.groq.com/openai/v1", // Groq STT endpoint (RIGHT for this key)
    );
    let marker = command.runtime_value("VOICEPI_POST_API_KEY_ENDPOINT");
    assert_eq!(
        marker,
        Some("https://api.groq.com/openai/v1"),
        "SttMirror provenance MUST bind to the STT endpoint. A wrong marker \
         (OpenAI endpoint) would let the revalidation check approve sending \
         the Groq STT key to OpenAI -- exactly the cross-provider leak the \
         runtime snapshot = {:?}",
        command
    );
}

#[test]
fn stamp_marker_shim_preserves_ambient_post_key_ownership() {
    // A post key already owned by the parent environment must not receive
    // a child-process endpoint marker.
    // Use the testable `_with` variant so we don't have to touch (and
    // race on) the real process env from a parallel-testing perspective.
    let ambient_env =
        |name: &str| (name == "VOICEPI_POST_API_KEY").then(|| "user-owned-key".to_owned());
    let mut command = default_worker_command();
    // Simulate the launcher having injected the STT key (as it does).
    command
        .set_runtime_value("VOICEPI_STT_API_KEY", "groq-stt")
        .unwrap();
    stamp_post_api_key_endpoint_marker_with(
        &mut command,
        PostKeyProvenance::None,
        "none",
        "http://localhost:11434",
        "openai",
        "https://api.groq.com/openai/v1",
        ambient_env,
    );
    let marker_present = command
        .runtime_value("VOICEPI_POST_API_KEY_ENDPOINT")
        .is_some();
    assert!(
        !marker_present,
        "an ambient VOICEPI_POST_API_KEY means the user owns their post-key \
         resolution; the launcher must not stamp a marker that would later \
         reject their key on a legitimate live change. runtime snapshot = {:?}",
        command
    );
}

#[test]
fn stamp_marker_shim_stamps_command_env_key_even_when_ambient_key_present() {
    // A credential-store key pushed into `command.env` overrides the
    // ambient value and must receive its own endpoint marker.
    let ambient_env =
        |name: &str| (name == "VOICEPI_POST_API_KEY").then(|| "ambient-user-key".to_owned());
    let mut command = default_worker_command();
    // UI pushed the credential-store key into command.env -- this is
    // what `Command::envs` will forward to the child, NOT the ambient
    // "ambient-user-key" value.
    command
        .set_runtime_value("VOICEPI_POST_API_KEY", "store-groq-key")
        .unwrap();
    stamp_post_api_key_endpoint_marker_with(
        &mut command,
        PostKeyProvenance::PostSpecific,
        "groq",
        "https://api.groq.com/openai/v1",
        "whisper",
        "",
        ambient_env,
    );
    let marker = command.runtime_value("VOICEPI_POST_API_KEY_ENDPOINT");
    assert_eq!(
        marker,
        Some("https://api.groq.com/openai/v1"),
        "command.env key wins over ambient -- launcher MUST stamp the marker \
         for it. Ambient-ownership short-circuit only applies when the child \
         will actually see the ambient value. runtime snapshot = {:?}",
        command
    );
}

#[test]
fn stamp_marker_shim_strips_trailing_slash_for_ui_launcher() {
    // Same fix as post_credential_strips_trailing_slash_before_normalising,
    // but via the UI shim (`stamp_post_api_key_endpoint_marker`) so the
    // Windows tray path is guarded too.
    let mut command = default_worker_command();
    command
        .set_runtime_value("VOICEPI_POST_API_KEY", "groq-key")
        .unwrap();
    stamp_post_api_key_endpoint_marker(
        &mut command,
        PostKeyProvenance::PostSpecific,
        "groq",
        "http://localhost:11434/", // trailing slash
        "whisper",
        "",
    );
    let marker = command.runtime_value("VOICEPI_POST_API_KEY_ENDPOINT");
    assert_eq!(marker, Some("https://api.groq.com/openai/v1"));
}

#[test]
fn stamp_marker_shim_strips_trailing_slash_from_stt_endpoint() {
    // STT-fallback path parity with the post-key trailing-slash strip.
    let mut command = default_worker_command();
    command
        .set_runtime_value("VOICEPI_STT_API_KEY", "groq-stt")
        .unwrap();
    stamp_post_api_key_endpoint_marker(
        &mut command,
        PostKeyProvenance::None,
        "none",
        "http://localhost:11434",
        "openai",
        "https://api.groq.com/openai/v1/", // trailing slash
    );
    let marker = command.runtime_value("VOICEPI_POST_API_KEY_ENDPOINT");
    assert_eq!(marker, Some("https://api.groq.com/openai/v1"));
}
