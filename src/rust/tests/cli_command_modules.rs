//! Moving the public command types must not bypass their cloud CI trigger.
#[test]
fn groq_integration_tracks_the_extracted_command_families() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let workflow =
        std::fs::read_to_string(root.join(".github/workflows/groq-integration-rust.yml")).unwrap();
    assert!(workflow
        .lines()
        .any(|line| line.trim() == "- 'src/rust/cli/**'"));
}

/// The live test shares a small daily request quota.
#[test]
fn groq_integration_runs_daily_but_not_for_dependency_updates_or_pushes() {
    let workflow =
        include_str!("../../../.github/workflows/groq-integration-rust.yml").replace("\r\n", "\n");
    assert!(workflow.contains("\n  schedule:\n    - cron: '"));
    assert!(workflow.contains("\n  pull_request:\n    paths:\n"));
    assert!(!workflow.contains("\n  push:"));
    for dependency_file in ["src/rust/Cargo.toml'", "src/rust/Cargo.lock'"] {
        assert!(!workflow.contains(&format!("- '{dependency_file}")));
    }
    for tested in ["src/rust/cloud_api/**", "src/rust/dictate/backends/**"] {
        assert!(workflow.contains(&format!("- '{tested}'")));
    }
}
