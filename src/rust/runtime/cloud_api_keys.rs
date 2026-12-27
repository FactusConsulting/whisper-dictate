//! Cloud API-key resolution for the native runtime and UI command settings.
//!
//! Resolves saved credentials into the session's `RuntimeSettingsSnapshot`
//! and stamps the endpoint marker that lets the postprocess pipeline refuse
//! cross-provider sends.

use super::settings_snapshot::{
    RuntimeSettingsSnapshot, POST_API_KEY_ENDPOINT_ENV, POST_API_KEY_ENV, STT_API_KEY_ENV,
};
use super::worker_command::WorkerCommand;

/// Which key the caller has pushed as `VOICEPI_POST_API_KEY`.
///
/// The UI's `App::worker_command` mirrors the STT key into
/// `VOICEPI_POST_API_KEY` when the user has NO post-specific key but wants a
/// cloud post-processor. The shim must not classify any `has_post` presence
/// as "post-key provenance" and stamp the POST endpoint -- a Groq-STT +
/// OpenAI-post setup would get an OpenAI marker for a key that is actually a
/// Groq STT key, approving a cross-provider send. The provenance travels IN
/// so the marker binds to the endpoint the underlying key was actually
/// resolved for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PostKeyProvenance {
    /// No `VOICEPI_POST_API_KEY` on the command.
    None,
    /// The caller pushed a key that came from the user's post-key input
    /// (or was resolved for the post endpoint by the launcher). Marker
    /// binds to the post endpoint.
    PostSpecific,
    /// The caller pushed the STT key AS the post key (UI mirror
    /// behaviour, or STT-as-post-fallback). Marker binds to the STT
    /// endpoint so a live post-endpoint change is refused.
    SttMirror,
}

/// Stamp endpoint provenance on a [`WorkerCommand`] whose API-key settings
/// were assembled directly by the UI.
///
/// The primary Windows tray launcher builds the command separately from
/// terminal credential resolution, so without this helper the marker is
/// stamped only for the terminal `wd run` path and the UI leaks. This
/// helper stamps `VOICEPI_POST_API_KEY_ENDPOINT` on `command` when it should
/// apply, mirroring the saved-credential resolution rules:
///
/// * Marker only stamped when either `VOICEPI_STT_API_KEY` or
///   `VOICEPI_POST_API_KEY` is present on `command.runtime` -- either because
///   the caller just pushed it or because a prior helper added it.
/// * `provenance = PostSpecific`: marker = normalised post endpoint.
/// * `provenance = SttMirror` OR `None` + cloud STT: marker = normalised
///   STT endpoint (STT key is what will serve post-processing); without
///   provenance the marker would stamp the POST endpoint for a mirrored
///   STT key, approving cross-provider sends.
/// * Never overwrites an existing marker already on `command.runtime` -- caller
///   ownership stays intact.
///
/// A no-op when neither key is on the command or when both processors are
/// local; keeps the local-Whisper install path zero-cost.
pub fn stamp_post_api_key_endpoint_marker(
    command: &mut WorkerCommand,
    post_key_provenance: PostKeyProvenance,
    post_processor: &str,
    post_base_url: &str,
    stt_backend: &str,
    stt_base_url: &str,
) {
    stamp_post_api_key_endpoint_marker_with(
        command,
        post_key_provenance,
        post_processor,
        post_base_url,
        stt_backend,
        stt_base_url,
        |name| std::env::var(name).ok(),
    );
}

/// Testable core of [`stamp_post_api_key_endpoint_marker`]. Injecting the
/// env lookup lets the ownership-preservation test model an ambient
/// `VOICEPI_POST_API_KEY` without touching (and racing on) `std::env`.
pub(crate) fn stamp_post_api_key_endpoint_marker_with(
    command: &mut WorkerCommand,
    post_key_provenance: PostKeyProvenance,
    post_processor: &str,
    post_base_url: &str,
    stt_backend: &str,
    stt_base_url: &str,
    env_lookup: impl Fn(&str) -> Option<String>,
) {
    const MARKER: &str = "VOICEPI_POST_API_KEY_ENDPOINT";
    if command.runtime.value(MARKER).is_some() {
        return; // caller owns the marker
    }
    let has_stt = command
        .runtime
        .value("VOICEPI_STT_API_KEY")
        .is_some_and(|value| !value.trim().is_empty());
    let has_post_env = command
        .runtime
        .value("VOICEPI_POST_API_KEY")
        .is_some_and(|value| !value.trim().is_empty());
    // "explicit env keys own their resolution" only holds when the
    // ambient key is what the runtime will actually see. The snapshot
    // (`RuntimeSettingsSnapshot::from_pairs_with_ambient`) gives explicit
    // pairs precedence over the ambient environment and only falls back
    // to an ambient credential when no explicit pair names it -- so if
    // the UI has already pushed a `VOICEPI_POST_API_KEY` pair, the
    // runtime sees that value, NOT the ambient one. In that case the
    // marker MUST be stamped for the pushed key; skipping only for a
    // genuine ambient credential (the snapshot flags it as ambient, or
    // no pushed post key is present) is what preserves both properties.
    let ambient_post_key = env_lookup("VOICEPI_POST_API_KEY").is_some_and(|v| !v.trim().is_empty());
    let snapshot_post_key_is_ambient =
        command
            .runtime
            .value("VOICEPI_POST_API_KEY")
            .is_some_and(|value| {
                command
                    .runtime
                    .credential_is_ambient("VOICEPI_POST_API_KEY", value)
            });
    if snapshot_post_key_is_ambient || (ambient_post_key && !has_post_env) {
        // Ambient wins: user-owned resolution, no launcher marker.
        return;
    }
    if !(has_stt || has_post_env) {
        return;
    }
    // Both branches strip trailing `/` BEFORE normalising so the launcher
    // and worker derive the same effective endpoint (#8):
    // both worker loaders do `raw.rstrip("/")` before their local-default
    // substitution table, and a mismatched marker vs. worker URL causes the
    // revalidation check to reject a legitimate key.
    let is_post_specific = matches!(post_key_provenance, PostKeyProvenance::PostSpecific);
    let is_stt_mirror = matches!(post_key_provenance, PostKeyProvenance::SttMirror);
    // Pick the endpoint based on PROVENANCE first, presence second.
    //
    // If the
    // user has switched from cloud STT to local Whisper but retained a
    // stale cloud key in `stt_api_key_input`, the UI still mirrors that
    // key into `VOICEPI_POST_API_KEY` (SttMirror provenance) but does
    // NOT push `VOICEPI_STT_API_KEY` because the backend is now local.
    // `has_stt` is therefore false AND `stt_backend != "openai"`. The
    // previous `has_stt && stt_backend == "openai"` gate returned None,
    // leaving a mirrored Groq key unmarked and permitting a send to an
    // OpenAI post endpoint. Fix: an SttMirror provenance MUST bind to
    // the STT endpoint regardless of the current STT backend / whether
    // we pushed the STT env var, because the KEY itself came from the
    // STT input field and was resolved for that endpoint.
    let endpoint = if is_post_specific && matches!(post_processor, "openai" | "groq") {
        // `normalized_base_url` swaps the URL when the saved value is a
        // DIFFERENT processor's default -- the same substitution the
        // post-processing pipeline itself applies.
        Some(crate::postprocess::normalized_base_url(
            post_processor,
            post_base_url.trim_end_matches('/'),
        ))
    } else if is_stt_mirror {
        // The key came from the STT input field: bind to the STT
        // endpoint the caller supplied. Trailing slash stripped for
        // origin parity with the worker's normalising loader.
        Some(stt_base_url.trim_end_matches('/').to_owned())
    } else if has_stt && stt_backend == "openai" {
        // STT-only injection (no post-key provenance passed, e.g. the
        // launcher-side saved-credential path): STT base URL as-is.
        Some(stt_base_url.trim_end_matches('/').to_owned())
    } else {
        None
    };
    if let Some(ep) = endpoint {
        command
            .runtime
            .set(MARKER, ep)
            .expect("post credential endpoint is a scoped runtime value");
    }
}

/// Resolve credentials only after selecting the final provider and endpoint.
/// Never put a saved key into the process environment.
pub(super) fn attach_cloud_api_keys(
    runtime: &mut RuntimeSettingsSnapshot,
    configured_endpoint: Option<&str>,
) -> anyhow::Result<()> {
    attach_cloud_api_keys_with(
        runtime,
        configured_endpoint,
        crate::credentials::resolve_stt_api_key_for_provider,
        crate::credentials::resolve_post_api_key,
    )
}

fn attach_cloud_api_keys_with(
    runtime: &mut RuntimeSettingsSnapshot,
    configured_endpoint: Option<&str>,
    resolve_stt: impl FnOnce(&str, &str) -> Option<String>,
    resolve_post: impl Fn(&str) -> Option<String>,
) -> anyhow::Result<()> {
    let settings = runtime.settings();
    settings.validate_stt()?;
    let endpoint = settings.stt_base_url.trim().trim_end_matches('/');
    // Custom servers share one credential-store slot. Only the exact saved
    // endpoint may use it; overrides must supply their own explicit key.
    let trusted = settings.stt_provider != "custom"
        || configured_endpoint.is_some_and(|url| url.trim().trim_end_matches('/') == endpoint);
    let stt_key = if settings.stt_backend == "openai"
        && trusted
        && runtime.value(STT_API_KEY_ENV).is_none()
        && crate::cloud_api::hviske_local::LocalModel::from_alias(&settings.stt_model).is_none()
    {
        resolve_stt(endpoint, runtime.stt_provider())
    } else {
        None
    };
    let owns_post_key = runtime.value(POST_API_KEY_ENV).is_some();
    let (post_key, post_endpoint) = if owns_post_key {
        (None, None)
    } else {
        post_credential_and_endpoint_with(
            &settings.post_processor,
            &settings.post_base_url,
            resolve_post,
        )
    };
    // Post-processing may use the STT key as a fallback after a live change.
    // Bind that key to the STT endpoint, not the current post endpoint.
    if !owns_post_key && runtime.value(POST_API_KEY_ENDPOINT_ENV).is_none() {
        if let Some(marker) =
            post_endpoint.or_else(|| stt_key.as_ref().map(|_| endpoint.to_owned()))
        {
            runtime.set(POST_API_KEY_ENDPOINT_ENV, marker)?;
        }
    }
    if let Some(key) = stt_key {
        runtime.set(STT_API_KEY_ENV, key)?;
    }
    if let Some(key) = post_key {
        runtime.set(POST_API_KEY_ENV, key)?;
    }
    Ok(())
}

#[cfg(test)]
fn post_credential_with<R>(post_processor: &str, endpoint: &str, resolve: R) -> Option<String>
where
    R: Fn(&str) -> Option<String>,
{
    post_credential_and_endpoint_with(post_processor, endpoint, resolve).0
}

/// Return the normalized endpoint alongside the key so the post-processing
/// guard compares against the same URL used for credential lookup.
fn post_credential_and_endpoint_with<R>(
    post_processor: &str,
    endpoint: &str,
    resolve: R,
) -> (Option<String>, Option<String>)
where
    R: Fn(&str) -> Option<String>,
{
    if !matches!(post_processor, "openai" | "groq") {
        return (None, None);
    }
    // Strip the trailing slash
    // BEFORE normalising. The settings loaders
    // (`postprocess/settings.rs`)
    // do `raw.rstrip("/")` before comparing against the local-default
    // substitution table, so a saved `http://localhost:11434/` matches the
    // Ollama default AT THE WORKER and gets substituted to the provider's
    // real endpoint. Without the same strip here, the launcher classifies
    // the raw URL as Custom -> stamps a Custom marker, then the worker
    // hits the substituted provider URL and the marker check rejects a
    // legitimate key as a Custom-to-Groq mismatch. Launcher and worker
    // MUST derive the same effective endpoint.
    let endpoint_stripped = endpoint.trim_end_matches('/');
    let effective = crate::postprocess::normalized_base_url(post_processor, endpoint_stripped);
    match resolve(&effective) {
        Some(key) => (Some(key), Some(effective)),
        // No key resolved -> do NOT stamp a marker. A stale marker without a
        // key would still block the worker from picking up an explicit
        // `VOICEPI_POST_API_KEY` for the SAME endpoint that a user exported
        // manually after the launcher decided the store was empty.
        None => (None, None),
    }
}

#[cfg(test)]
#[path = "cloud_api_keys_tests.rs"]
mod cloud_api_keys_tests;
