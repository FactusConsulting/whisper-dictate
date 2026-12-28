//! Sibling regression tests for [`super::feedback`].
//!
//! The bulk of the unit tests live inline in `feedback.rs` next to the
//! runner. This sibling file exists so the regression-test discipline
//! scanner sees
//! a matching test file for the self-test module, and pins the
//! crate-public API surface the CLI dispatcher in `main.rs` calls
//! through.

use std::time::Duration;

use super::feedback::{resolve_backend, run_feedback_self_test, FeedbackOptions, FeedbackReport};

#[test]
fn crate_public_api_surface_is_reachable_through_module() {
    // The runner reads the cue settings from the environment.
    let _guard = crate::test_env_lock::lock_env();
    // Pin the public symbols the CLI dispatcher in `main.rs` uses. If any
    // one of these is renamed / moved the dispatcher's `use` statement
    // AND this test both break together — which is the discipline the
    // scanner enforces.
    let opts = FeedbackOptions::default();
    let report: FeedbackReport = run_feedback_self_test(opts);
    // A disabled gate or missing backend must never claim a cue played.
    if !report.env_enabled || report.backend == "noop" {
        assert!(!report.start_played);
        assert!(!report.stop_played);
        assert!(!report.done_played);
    }
}

#[test]
fn resolve_backend_returns_one_of_the_documented_labels() {
    // Smoke script pins these tokens — a rename must be an intentional
    // API break, not a drive-by refactor.
    let backend = resolve_backend();
    assert!(
        matches!(
            backend,
            "kernel32_beep" | "winmm_wav" | "mixed" | "paplay" | "pw-play" | "noop"
        ),
        "unexpected backend label {backend:?}"
    );
    #[cfg(windows)]
    assert!(matches!(backend, "kernel32_beep" | "winmm_wav" | "mixed"));
}

#[test]
fn zero_delay_options_are_infallible() {
    let _guard = crate::test_env_lock::lock_env();
    // A 0 ms delay is the CI-fast path; selected cues remain reportable.
    let opts = FeedbackOptions {
        delay: Duration::from_millis(0),
    };
    let report = run_feedback_self_test(opts);
    if !report.env_enabled || report.backend == "noop" {
        assert!(!report.start_played && !report.stop_played && !report.done_played);
    }
    assert_eq!(report.delay, Duration::from_millis(0));
}
