//! Repository-policy checks.
//!
//! These are intentionally small, source-oriented guards.  Runtime behaviour
//! belongs in the Rust unit/integration suites; this file only protects the
//! repository contracts.

mod common;

use common::{repo_root, with_git_retries};
use regex::Regex;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn read_repo(path: &str) -> String {
    let full = repo_root().join(path);
    fs::read_to_string(&full).unwrap_or_else(|error| panic!("read {}: {error}", full.display()))
}

fn locked_package_versions(lockfile: &str, package: &str) -> Vec<String> {
    lockfile
        .split("[[package]]")
        .filter_map(|block| {
            let mut name = None;
            let mut version = None;
            for line in block.lines().map(str::trim) {
                if let Some(value) = line
                    .strip_prefix("name = \"")
                    .and_then(|value| value.strip_suffix('"'))
                {
                    name = Some(value);
                } else if let Some(value) = line
                    .strip_prefix("version = \"")
                    .and_then(|value| value.strip_suffix('"'))
                {
                    version = Some(value);
                }
            }
            (name == Some(package)).then(|| version.expect("locked package version").to_owned())
        })
        .collect()
}

fn paths_filter_block<'a>(workflow: &'a str, filter: &str) -> &'a str {
    let marker = format!("\n            {filter}:\n");
    let start = workflow
        .find(&marker)
        .unwrap_or_else(|| panic!("paths-filter entry {filter:?} missing"));
    let body = &workflow[start + marker.len()..];
    let next_filter = Regex::new(r"(?m)^ {12}[A-Za-z0-9_-]+:\s*$")
        .expect("paths-filter key regex")
        .find(body)
        .map_or(body.len(), |matched| matched.start());
    &body[..next_filter]
}

fn repository_files(options: &[&str]) -> Vec<String> {
    // Retry transient failures: the devcontainer bind mount intermittently
    // errors git reads under the full suite's concurrent process churn, and
    // the bare-assert panic hid git's own diagnosis.
    let output = with_git_retries(3, || {
        Command::new("git")
            .arg("ls-files")
            .args(options)
            .current_dir(repo_root())
            .output()
            .and_then(|output| {
                if output.status.success() {
                    Ok(output)
                } else {
                    Err(std::io::Error::other(format!(
                        "git ls-files exited with {:?}; stderr: {}",
                        output.status.code(),
                        String::from_utf8_lossy(&output.stderr)
                    )))
                }
            })
    })
    .unwrap_or_else(|err| panic!("git ls-files failed after retries: {err}"));
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::to_owned)
        .collect()
}

fn has_matching_test_file(path: &str, tracked: &[String]) -> bool {
    let Some(stem) = path.strip_suffix(".rs") else {
        return false;
    };
    let basename = path.rsplit('/').next().unwrap_or(path);
    let basename_stem = basename.strip_suffix(".rs").unwrap_or(basename);
    let explicit_match = match path {
        "src/rust/ui/widgets_combo.rs" | "src/rust/ui/app.rs" => tracked
            .iter()
            .any(|candidate| candidate == "src/rust/ui/model_picker_tests.rs"),
        "src/rust/ui/tabs/runtime.rs" => tracked.iter().any(|candidate| {
            matches!(
                candidate.as_str(),
                "src/rust/ui/tabs/status_surface_tests.rs"
                    | "src/rust/ui/tab_helpers_tests.rs"
                    | "src/rust/ui/backend_option_tests.rs"
            )
        }),
        // Text tables only; the lookup tests cover all of them.
        _ if path.starts_with("src/rust/ui/translate/") => tracked
            .iter()
            .any(|candidate| candidate == "src/rust/ui/translate_tests.rs"),
        _ => false,
    };
    let has_inline_tests = fs::read_to_string(repo_root().join(path))
        .map(|source| source.contains("#[cfg(test)]"))
        .unwrap_or(false);
    tracked.iter().any(|candidate| {
        candidate == &format!("{stem}_tests.rs")
            || candidate == &format!("src/rust/tests_{basename_stem}.rs")
            || candidate == &format!("src/rust/tests/{basename}")
            || (candidate.ends_with(&format!("/tests/{basename}")) && candidate != path)
    }) || explicit_match
        || has_inline_tests
}

fn production_diff_is_required(event: Option<&str>) -> bool {
    event == Some("pull_request")
}

fn files_under(path: &str) -> Vec<PathBuf> {
    fn visit(root: &Path, out: &mut Vec<PathBuf>) {
        for entry in
            fs::read_dir(root).unwrap_or_else(|error| panic!("read {}: {error}", root.display()))
        {
            let path = entry
                .unwrap_or_else(|error| panic!("read directory entry: {error}"))
                .path();
            if path.is_dir() {
                visit(&path, out);
            } else if path.is_file() {
                out.push(path);
            }
        }
    }
    let root = repo_root().join(path);
    let mut out = Vec::new();
    visit(&root, &mut out);
    out.sort();
    out
}

#[test]
fn docs_use_canonical_platform_capitalization() {
    let mut violations = Vec::new();
    let macos = Regex::new(r"\b(?:MacOS|Mac OS|OSX|OS X)\b").unwrap();
    let linux = Regex::new(r"(^|[^A-Za-z0-9_./-])linux([^A-Za-z0-9_./-]|$)").unwrap();
    let markdown_ignored = Regex::new(r"`[^`]*`|https?://\S+|\[[^\]]+\]\([^)]+\)").unwrap();
    let mut paths = vec!["README.md", "AGENTS.md", "CONTRIBUTING.md"];
    let docs = files_under("docs");
    paths.extend(
        docs.iter()
            .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("md"))
            .filter_map(|path| path.strip_prefix(repo_root()).ok()?.to_str()),
    );
    for relative in paths {
        let source = read_repo(relative);
        let mut fenced = false;
        for (line_number, raw) in source.lines().enumerate() {
            if raw.trim_start().starts_with("```") {
                fenced = !fenced;
                continue;
            }
            if fenced {
                continue;
            }
            let line = markdown_ignored.replace_all(raw, "");
            if macos.is_match(&line) {
                violations.push(format!("{relative}:{}: use macOS", line_number + 1));
            }
            if linux.is_match(&line) {
                violations.push(format!("{relative}:{}: use Linux", line_number + 1));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "bad platform capitalization:\n{}",
        violations.join("\n")
    );
}

#[test]
fn product_docs_describe_the_current_runtime_only() {
    let readme = read_repo("README.md");
    for required in [
        "[latest release](https://github.com/FactusConsulting/whisper-dictate/releases/latest)",
        "[Contributing](CONTRIBUTING.md)",
    ] {
        assert!(
            readme.contains(required),
            "README is missing current first-run guidance: {required}"
        );
    }
    assert!(
        repo_root().join("docs/dev/BUILDING.md").is_file(),
        "source-build guidance belongs under docs/dev"
    );

    for removed in [
        "docs/dev/design/item5-phase-b-inprocess.md",
        "docs/dev/design/item5-wire-dictate-session.md",
    ] {
        assert!(
            !repo_root().join(removed).exists(),
            "temporary design document still exists: {removed}"
        );
    }

    let stale_markers = [
        "VOICEPI_DICTATE_ENGINE=python",
        "VOICEPI_TRANSCRIBE_BACKEND",
        "Python worker",
        "Phase-B",
        "PR #",
        "Codex #",
        "sweep for #",
    ];
    let mut violations = Vec::new();
    let mut paths = vec![repo_root().join("README.md")];
    paths.extend(files_under("docs"));
    for path in paths {
        if path.extension().and_then(|ext| ext.to_str()) != Some("md")
            || path.ends_with("AGENTS.md")
        {
            continue;
        }
        let source = fs::read_to_string(&path).unwrap();
        for marker in stale_markers {
            if source.contains(marker) {
                violations.push(format!("{}: {marker}", path.display()));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "stale runtime documentation:\n{}",
        violations.join("\n")
    );
}

/// Production Rust must not launch a Python process or read a Python
/// runtime marker.
///
/// `product_docs_describe_the_current_runtime_only` above scans Markdown
/// only, and the supervisor tests reject legacy engine-selector values
/// rather than source, so without this scan a `Command::new("python")` or a
/// stray `PYTHONPATH` export would reach `main` unnoticed. Sourced from
/// `git ls-files` so the ignored build directories are never walked.
#[test]
fn native_production_code_has_no_python_process_launch_or_runtime_markers() {
    // Scan the actual working tree: include new modules and omit deleted index entries.
    let source = repository_files(&[
        "--cached",
        "--others",
        "--exclude-standard",
        "--",
        "src/rust",
    ])
    .into_iter()
    .filter(|path| {
        path.starts_with("src/rust/")
            && path.ends_with(".rs")
            && !path.contains("/tests/")
            && !path.ends_with("_tests.rs")
            && repo_root()
                .join(path)
                .try_exists()
                .expect("check Rust source path")
    })
    .map(|path| read_repo(&path))
    .collect::<Vec<_>>()
    .join("\n");

    let python_launch = Regex::new(
        r#"(?s)Command::new\(\s*(?:(?:/\*.*?\*/)|(?://[^\r\n]*(?:\r?\n|$))|\s)*"python(?:3(?:\.\d+)?)?(?:\.exe)?"#,
    )
    .expect("valid Python launch guard regex");
    assert!(
        !python_launch.is_match(&source),
        "native production Rust still launches Python"
    );

    for marker in [
        "whisper_dictate.runtime",
        "VOICEPI_PYTHON",
        "VOICEPI_RUST_INJECTOR",
        "PYTHONPATH",
    ] {
        assert!(
            !source.contains(marker),
            "native production Rust still contains retired marker {marker:?}"
        );
    }
}

/// `CONTRIBUTING.md` quotes the pinned toolchain as an exact version, so a
/// toolchain bump that forgets it leaves the root setup guide contradicting
/// `rust-toolchain.toml`. This test keeps the next bump honest instead of
/// relying on a reviewer noticing.
#[test]
fn contributing_quotes_the_pinned_toolchain_version() {
    let toolchain = read_repo("rust-toolchain.toml");
    let pinned = Regex::new(r#"(?m)^\s*channel\s*=\s*"([^"]+)""#)
        .expect("valid toolchain channel regex")
        .captures(&toolchain)
        .expect("rust-toolchain.toml declares a channel")[1]
        .to_owned();

    let contributing = read_repo("CONTRIBUTING.md");
    let quoted = Regex::new(r"\(currently ([0-9]+\.[0-9]+\.[0-9]+)\)")
        .expect("valid documented version regex")
        .captures(&contributing)
        .expect("CONTRIBUTING.md quotes the pinned toolchain as (currently X.Y.Z)")[1]
        .to_owned();

    assert_eq!(
        quoted, pinned,
        "CONTRIBUTING.md documents Rust {quoted} but rust-toolchain.toml pins {pinned}"
    );
}

/// `docker/ci-ubuntu2604/Dockerfile` preinstalls the toolchain version as
/// `ARG RUST_VERSION`, so a `rust-toolchain.toml` bump that misses it leaves
/// the image with a stale default while every cold-cache CI run downloads
/// the real pin on top of it, and the image README's "matches" claim rots
/// silently. Bump both in the same change.
#[test]
fn ci_image_pins_the_rust_toolchain_the_repo_pins() {
    let toolchain = read_repo("rust-toolchain.toml");
    let pinned = Regex::new(r#"(?m)^\s*channel\s*=\s*"([^"]+)""#)
        .expect("valid toolchain channel regex")
        .captures(&toolchain)
        .expect("rust-toolchain.toml declares a channel")[1]
        .to_owned();

    let dockerfile = read_repo("docker/ci-ubuntu2604/Dockerfile");
    let arg = Regex::new(r#"(?m)^ARG\s+RUST_VERSION=(\S+)\s*$"#)
        .expect("valid Dockerfile ARG regex")
        .captures(&dockerfile)
        .expect("ci image declares ARG RUST_VERSION")[1]
        .to_owned();

    assert_eq!(
        arg, pinned,
        "ci image preinstalls Rust {arg} but rust-toolchain.toml pins {pinned}"
    );
}
#[test]
fn egui_is_confined_to_ui_and_main() {
    let patterns = Regex::new(r"use egui\b|use eframe\b|egui::|eframe::").unwrap();
    let line_comments = Regex::new(r"//[^\n]*").unwrap();
    let mut violations = Vec::new();
    for path in files_under("src/rust") {
        if path.extension().and_then(|ext| ext.to_str()) != Some("rs") {
            continue;
        }
        let relative = path
            .strip_prefix(repo_root())
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if relative == "src/rust/main.rs"
            || relative == "src/rust/ui.rs"
            || relative.starts_with("src/rust/ui/")
        {
            continue;
        }
        if relative.starts_with("src/rust/tests/") || relative.ends_with("_tests.rs") {
            continue;
        }
        let source = fs::read_to_string(&path).unwrap();
        let stripped = line_comments.replace_all(&source, "");
        if patterns.is_match(&stripped) {
            violations.push(relative);
        }
    }
    assert!(
        violations.is_empty(),
        "egui/eframe leaked outside the UI facade: {violations:?}"
    );
}

#[test]
fn generated_settings_docs_match_the_schema_exactly() {
    let docs = read_repo("docs/CONFIGURATION.md");
    let begin = docs
        .find("<!-- BEGIN GENERATED SETTINGS REFERENCE -->")
        .expect("settings begin marker");
    let end = docs
        .find("<!-- END GENERATED SETTINGS REFERENCE -->")
        .expect("settings end marker");
    assert!(begin < end, "settings markers are out of order");
    let schema: Value = serde_json::from_str(&read_repo("shared/config/settings_schema.json"))
        .expect("valid settings schema");
    let settings = schema["settings"].as_array().expect("settings array");
    let titles = [
        ("core", "Core (the first-time-setup basics)"),
        ("stt-local", "Local speech-to-text (Whisper)"),
        ("stt-cloud", "Cloud speech-to-text (OpenAI-compatible APIs)"),
        ("audio", "Audio capture & voice activity"),
        ("postprocess", "Dictionary & post-processing"),
        ("injection", "Injection, hotkeys & feedback"),
        ("diagnostics", "Diagnostics, history & automation"),
        ("updates", "Update checks"),
    ];
    let known_categories: Vec<&str> = titles.iter().map(|(category, _)| *category).collect();
    for setting in settings {
        let category = setting["category"].as_str().unwrap_or_default();
        assert!(
            known_categories.contains(&category),
            "setting has unknown category {category:?}: {setting}"
        );
    }
    let cell = |value: &str| {
        value
            .replace('|', "\\|")
            .replace(['\r', '\n'], " ")
            .trim()
            .to_owned()
    };
    let mut lines = vec![
        "_Generated from \x60shared/config/settings_schema.json\x60 by \x60scripts/dev/gen-settings-docs.ps1\x60 -- do not edit this block by hand; regenerate with \x60pwsh -NoProfile -ExecutionPolicy Bypass -File scripts/dev/gen-settings-docs.ps1\x60._".to_owned(),
        String::new(),
        "Use the **Key** column for `config.json` and the **Env var** column for environment variables. **Live** settings apply at the next recording boundary. Restart the runtime after you change a **Restart** setting. For a **Nullable** key, JSON `null` clears the value and overrides the environment. If the key is absent, the app checks the environment and then uses the default.".to_owned(),
        String::new(),
    ];
    for (category, title) in titles {
        let rows: Vec<&Value> = settings
            .iter()
            .filter(|s| s["category"] == category)
            .collect();
        if rows.is_empty() {
            continue;
        }
        let basic = rows
            .iter()
            .filter(|s| s["advanced"].as_bool() != Some(true))
            .count();
        let suffix = if basic > 0 {
            format!(" -- {basic} basic")
        } else {
            String::new()
        };
        lines.push(format!("### {title}{suffix}"));
        lines.push(String::new());
        lines.push(
            "| Key | Env var | Default | Config JSON | Live/Restart | Description |".to_owned(),
        );
        lines.push("|---|---|---|---|---|---|".to_owned());
        for setting in rows {
            let key = cell(setting["key"].as_str().unwrap_or_default());
            let env = cell(setting["env"].as_str().unwrap_or_default());
            let default = match setting["default"].as_str() {
                Some(value) if !value.is_empty() => format!("\x60{}\x60", cell(value)),
                _ => "_(unset)_".to_owned(),
            };
            let json = if setting["nullable"].as_bool() == Some(true) {
                "Nullable"
            } else {
                "Value"
            };
            let live = if setting["live"].as_bool() == Some(true) {
                "Live"
            } else {
                "Restart"
            };
            let description = cell(setting["description"].as_str().unwrap_or_default());
            assert!(
                !description.is_empty(),
                "setting has no description: {setting}"
            );
            lines.push(format!(
                "| \x60{key}\x60 | \x60{env}\x60 | {default} | {json} | {live} | {description} |"
            ));
        }
        lines.push(String::new());
    }
    let expected = lines.join("\n").trim_end().to_owned();
    let actual = docs[begin + "<!-- BEGIN GENERATED SETTINGS REFERENCE -->".len()..end]
        .replace("\r\n", "\n")
        .trim_matches(['\r', '\n'])
        .to_owned();
    assert_eq!(actual, expected, "generated settings block is stale");
}

#[test]
fn packaging_console_surfaces_are_ascii_safe() {
    let roots = ["packaging"];
    let output =
        Regex::new(r"\b(?:echo|printf|Write-Host|Write-Error|Write-Warning|Write-Output)\b")
            .unwrap();
    let mut violations = Vec::new();
    for root in roots {
        for path in files_under(root) {
            let source = fs::read_to_string(&path).unwrap_or_default();
            for (line_number, line) in source.lines().enumerate() {
                if output.is_match(line) && !line.is_ascii() {
                    violations.push(format!("{}:{}: {line}", path.display(), line_number + 1));
                }
            }
        }
    }
    assert!(
        violations.is_empty(),
        "non-ASCII console output:\n{}",
        violations.join("\n")
    );
}

#[test]
fn ci_docker_mirror_uses_org_variable_and_falls_back() {
    for path in [
        ".github/workflows/test.yml",
        ".github/workflows/build-ci-images.yml",
    ] {
        let workflow = read_repo(path);
        assert!(
            workflow.contains("NEXUS_DOCKER_MIRROR: ${{ vars.NEXUS_DOCKER_MIRROR }}"),
            "{path} must use the organization variable"
        );
        assert!(
            !workflow.contains("nexusdockerproxy.factus.dk"),
            "{path} must not hardcode the proxy"
        );
        assert!(
            workflow.contains("docker pull"),
            "{path} must exercise mirror/direct pulls"
        );
    }
}

#[test]
fn cargo_audit_workflow_validates_the_full_locked_graph_and_policy() {
    let workflow = read_repo(".github/workflows/cargo-audit.yml");
    let test_workflow = read_repo(".github/workflows/test.yml");
    assert!(
        workflow.contains("cargo metadata --manifest-path src/rust/Cargo.toml --locked")
            && !workflow.contains("--locked --no-deps"),
        "cargo-audit must resolve dependencies so a stale lockfile is rejected"
    );
    assert!(workflow.contains("workflow_call:"));
    assert!(!workflow.contains("  pull_request:"));
    assert!(!workflow.contains("  push:"));
    assert!(workflow.contains("schedule:"));
    assert!(
        workflow.contains("group: ${{ github.workflow }}-cargo-audit-${{ github.ref }}-"),
        "the reusable audit must not collide with its caller's concurrency group"
    );
    assert!(
        !test_workflow.contains("tool: cargo-audit")
            && !test_workflow.contains("cargo audit --file src/rust/Cargo.lock"),
        "the dedicated cargo-audit workflow must be the sole routine audit owner"
    );
    assert_eq!(
        test_workflow
            .matches("uses: ./.github/workflows/cargo-audit.yml")
            .count(),
        1,
        "test.yml must call the dedicated audit workflow exactly once"
    );
    let audit_filter = paths_filter_block(&test_workflow, "audit");
    for path in [
        "- 'src/rust/Cargo.toml'",
        "- 'src/rust/Cargo.lock'",
        "- '.cargo/audit.toml'",
        "- '.github/workflows/cargo-audit.yml'",
        "- '.github/workflows/test.yml'",
    ] {
        assert!(audit_filter.contains(path), "audit filter missing {path}");
    }
    assert!(test_workflow.contains(
        "audit: ${{ github.event_name == 'workflow_call' && 'true' || steps.version.outputs.version_only == 'true' && 'false' || steps.filter.outputs.audit || 'false' }}"
    ));
    assert!(test_workflow.contains("if: github.event_name != 'workflow_call'"));
}

/// A release-version-only change (`scripts/ci/version-only-change.sh`) turns
/// the rust and audit outputs off, and each heavy job gates on those outputs
/// alone, so the bump's pull request and main push both skip them while every
/// required context still reports. Repository-policy coverage (`unit`) still
/// runs, because a bump touches the Nix package and Cargo manifests. Tag
/// releases and manual runs never take the version-only path.
#[test]
fn version_only_changes_skip_heavy_jobs_on_pull_requests_and_main_pushes() {
    let workflow = read_repo(".github/workflows/test.yml").replace("\r\n", "\n");
    let changes = workflow
        .split("\n  changes:\n")
        .nth(1)
        .and_then(|section| section.split("\n  dependency-audit:\n").next())
        .expect("changes job");
    for wiring in [
        "fetch-depth: 2",
        "if: github.event_name == 'pull_request' || (github.event_name == 'push' && github.ref == 'refs/heads/main')",
        "base=$(git rev-parse --verify --quiet 'HEAD^1') || base=''",
        "PUSH_BEFORE: ${{ github.event.before }}",
        "git cat-file blob \"$base:scripts/ci/version-only-change.sh\" > \"$detector\"",
        "verdict=$(bash \"$detector\" \"$base\" HEAD)",
        "echo \"version_only=$version_only\" >> \"$GITHUB_OUTPUT\"",
    ] {
        assert!(changes.contains(wiring), "changes job lacks {wiring:?}");
    }
    assert!(changes.contains(
        "rust: ${{ steps.version.outputs.version_only == 'true' && 'false' || github.event_name == 'pull_request' && steps.filter.outputs.rust || 'true' }}"
    ));
    assert!(
        changes.contains(
            "repo_tests: ${{ github.event_name == 'pull_request' && steps.filter.outputs.repo_tests || 'true' }}"
        ),
        "repository-policy coverage must not depend on the version-only verdict"
    );
    assert!(workflow.contains(
        "RUN_UNIT: ${{ needs.changes.result == 'success' && (needs.changes.outputs.repo_tests == 'true' || github.event_name != 'pull_request') }}"
    ));
    for gate in [
        "RUN_LEGACY_INSTALLER: ${{ needs.changes.result == 'success' && needs.changes.outputs.rust == 'true' }}",
        "RUN_RUST: ${{ needs.changes.result == 'success' && needs.changes.outputs.rust == 'true' }}",
        "${{ needs.changes.result == 'success'\n            && needs.changes.outputs.rust == 'true'\n",
        "RUN_INTEG: ${{ needs.changes.result == 'success' && needs.changes.outputs.rust == 'true' }}",
    ] {
        assert!(workflow.contains(gate), "missing output-only gate {gate:?}");
    }
    assert!(
        !workflow.contains("outputs.rust == 'true' || github.event_name"),
        "an event-name bypass would run heavy jobs on a version-only push"
    );
}

#[test]
fn ci_validation_jobs_have_single_owners_and_fail_closed() {
    let workflow = read_repo(".github/workflows/test.yml").replace("\r\n", "\n");
    assert!(
        !workflow.contains("steps.filter.outputs.code"),
        "change detection must not publish an unused generic code output"
    );
    let unit = workflow
        .split("\n  unit:\n")
        .nth(1)
        .and_then(|section| section.split("\n  lint-workflows:\n").next())
        .expect("unit job");
    let dependency_audit = workflow
        .split("\n  dependency-audit:\n")
        .nth(1)
        .and_then(|section| section.split("\n  unit:\n").next())
        .expect("dependency-audit job");
    let smoke = workflow
        .split("\n  smoke:\n")
        .nth(1)
        .and_then(|section| section.split("\n  rust-features:\n").next())
        .expect("smoke job");
    let rust_features = workflow
        .split("\n  rust-features:\n")
        .nth(1)
        .and_then(|section| section.split("\n  rust:\n").next())
        .expect("rust-features job");
    let rust_aggregator = workflow
        .split("\n  rust:\n")
        .nth(1)
        .and_then(|section| section.split("\n  rust-release:\n").next())
        .expect("rust aggregator job");
    let integration = workflow
        .split("\n  integration-ubuntu-2604:\n")
        .nth(1)
        .expect("Ubuntu 26.04 integration job");

    assert!(unit.contains("needs.changes.result != 'success'"));
    assert!(unit.contains("needs: [changes, dependency-audit]"));
    assert!(unit.contains("needs.dependency-audit.result != 'success'"));
    assert!(unit.contains("--test repository_policy"));
    let install_docs = unit
        .split("\n      - ")
        .find(|step| step.contains("--test linux_install_docs"))
        .expect("run the Linux install guide test on docs-only changes");
    assert!(install_docs.contains("env.RUN_UNIT == 'true' && needs.changes.outputs.rust != 'true'"));
    assert!(unit.contains("-p whisper-dictate-app --doc"));
    assert!(!unit.contains("cargo nextest"));
    assert!(!unit.contains("cargo audit"));
    // General policy runs in unit; Windows shipping also selects the fixture.
    assert_eq!(workflow.matches("--test repository_policy").count(), 2);
    assert_eq!(workflow.matches("-p whisper-dictate-app --doc").count(), 1);

    assert!(dependency_audit.contains("uses: ./.github/workflows/cargo-audit.yml"));
    assert!(dependency_audit.contains("if: ${{ needs.changes.outputs.audit == 'true' }}"));

    let required_context_matrix = "matrix:\n        os: [ubuntu-latest, windows-2025]";
    assert!(rust_features.contains(required_context_matrix));
    assert!(rust_aggregator.contains(required_context_matrix));
    assert!(smoke.contains(required_context_matrix));
    assert!(smoke.contains("needs: [changes, rust-features]"));
    assert!(smoke.contains("needs.changes.result != 'success'"));
    assert!(smoke.contains(
        "if: needs.changes.outputs.rust == 'true' && needs.rust-features.result != 'success'"
    ));
    assert!(!smoke.contains("needs.rust-features.result != 'skipped'"));
    assert!(!smoke.contains("cargo "));
    let native_smoke = rust_features
        .split("      - name: Native CLI smoke\n")
        .nth(1)
        .and_then(|step| step.split("\n      - name: ").next())
        .expect("shipping CLI smoke step");
    assert!(native_smoke.contains("matrix.profile.id == 'shipping'"));
    assert!(native_smoke.contains("target/debug/wd.exe"));
    assert!(native_smoke.contains("target/llvm-cov-target/debug/wd"));
    for command in ["--help", "--version", "config path"] {
        assert!(
            native_smoke.contains(command),
            "missing CLI smoke {command}"
        );
    }
    assert!(!native_smoke.contains("cargo "));

    assert!(rust_aggregator.contains("needs.changes.result != 'success'"));
    assert!(rust_aggregator.contains("needs.rust-features.result != 'success'"));
    assert!(rust_aggregator.contains("needs.rust-release.result != 'success'"));

    assert!(integration.contains("needs.changes.outputs.rust == 'true'"));
    assert!(!integration.contains("needs.changes.outputs.repo_tests == 'true'"));
    assert_eq!(integration.matches("cargo build ").count(), 1);
    assert!(!integration.contains("cargo test "));
    assert!(!integration.contains("cargo run "));
    let build = integration
        .split("      - name: Build the shipping CLI inside the container\n")
        .nth(1)
        .and_then(|step| step.split("\n      - name: ").next())
        .expect("Ubuntu compatibility build step");
    for arg in [
        "--locked",
        "--release",
        "--no-default-features --features shipping",
        "--bin wd",
    ] {
        assert!(
            build.contains(arg),
            "Ubuntu compatibility build lacks {arg}"
        );
    }
    for smoke in [
        "models list",
        "self-test ptt-wedge --iterations 5 --json",
        "self-test injection-idempotency --iterations 10 --json",
        "scripts/integration/audio-capture-smoke.sh",
        "models download tiny.en",
        "self-test whisper-load --model tiny.en --json",
    ] {
        assert!(
            integration.contains(smoke),
            "Ubuntu compatibility lacks {smoke}"
        );
    }
}

#[test]
fn ci_path_filters_route_representative_changes_to_their_owners() {
    let workflow = read_repo(".github/workflows/test.yml");
    let rust = paths_filter_block(&workflow, "rust");
    let repo_tests = paths_filter_block(&workflow, "repo_tests");

    for pattern in [
        "- 'src/rust/**'",
        "- 'rust-toolchain.toml'",
        "- 'packaging/**'",
        "- '.github/workflows/**'",
    ] {
        assert!(rust.contains(pattern), "Rust filter missing {pattern}");
        assert!(
            repo_tests.contains(pattern),
            "repository-policy filter missing {pattern}"
        );
    }
    for pattern in ["- '*.md'", "- 'docs/**'", "- 'AGENTS.md'"] {
        assert!(
            repo_tests.contains(pattern),
            "documentation/policy path missing from repository-policy filter: {pattern}"
        );
        assert!(
            !rust.contains(pattern),
            "documentation/policy-only path must not start the Rust matrix: {pattern}"
        );
    }
}

#[test]
fn devcontainer_workflow_changes_trigger_its_own_validation() {
    let workflow = read_repo(".github/workflows/devcontainer.yml");
    let push = workflow
        .split("  push:\n")
        .nth(1)
        .and_then(|section| section.split("  pull_request:\n").next())
        .expect("devcontainer push trigger");
    let pull_request = workflow
        .split("  pull_request:\n")
        .nth(1)
        .and_then(|section| section.split("\nconcurrency:\n").next())
        .expect("devcontainer pull-request trigger");
    for trigger in [push, pull_request] {
        assert!(
            trigger.contains("- \".github/workflows/devcontainer.yml\""),
            "devcontainer workflow changes must exercise its validation job"
        );
    }
}

#[test]
fn rust_workflows_use_locked_nextest_and_report_dependency_freshness() {
    let test_workflow = read_repo(".github/workflows/test.yml");
    let outdated_workflow = read_repo(".github/workflows/cargo-outdated.yml");
    let nextest_config = read_repo("src/rust/.config/nextest.toml");

    assert!(test_workflow.contains("tool: cargo-nextest"));
    let feature_matrix = test_workflow
        .split("  rust-features:\n")
        .nth(1)
        .and_then(|section| section.split("\n  rust:\n").next())
        .expect("rust-features job must be present");
    for runner in ["cargo nextest run ", "cargo llvm-cov nextest "] {
        let command = feature_matrix
            .lines()
            .find(|line| line.contains(runner) && line.contains("binary(=repository_policy)"))
            .unwrap_or_else(|| panic!("missing shipping suite using {runner}"));
        for arg in [
            "--locked",
            "--profile ci",
            "--no-default-features --features shipping",
        ] {
            assert!(
                command.contains(arg),
                "shipping suite lacks {arg}: {command}"
            );
        }
    }
    assert!(test_workflow.contains(
        "cargo test --manifest-path src/rust/Cargo.toml --locked -p whisper-dictate-app --doc"
    ));
    assert!(
        nextest_config.contains("[profile.ci]") && nextest_config.contains("fail-fast = false")
    );
    assert!(outdated_workflow.contains("schedule:"));
    assert!(outdated_workflow.contains("workflow_dispatch:"));
    assert!(outdated_workflow
        .contains("cargo outdated --manifest-path src/rust/Cargo.toml --root-deps-only"));
    assert!(!outdated_workflow.contains("pull_request:"));
}

#[test]
fn release_skips_redundant_ci_only_after_a_successful_matching_run() {
    let release = read_repo(".github/workflows/release.yml");
    assert!(
        release.contains("actions/workflows/test.yml/runs?head_sha=${commit_sha}"),
        "release preflight must query test.yml runs for the resolved tagged commit"
    );
    assert!(
        release.contains("select(.conclusion == \"success\" and .event == \"push\")"),
        "only a successful push CI run for the tagged commit may bypass the release test workflow"
    );
    assert!(
        release.contains("RELEASE_TAG: ${{ github.event.inputs.tag || github.ref_name }}")
            && release.contains("tag=\"$RELEASE_TAG\""),
        "the release tag must enter the preflight shell as data, not interpolated script"
    );
    assert_eq!(
        release
            .matches("RELEASE_TAG: ${{ github.event.inputs.tag || github.ref_name }}")
            .count(),
        5,
        "each release step that consumes the selected tag must receive it through an environment variable"
    );
    assert!(
        !release.contains("TAG=\"${{ github.event.inputs.tag }}\""),
        "a workflow-dispatch tag must never be interpolated into Bash source"
    );
    assert!(
        release.contains("if: needs.preflight.outputs.already_green != 'true'"),
        "the reusable test workflow must run when preflight finds no successful CI"
    );
    assert!(
        release.contains("needs: [preflight, tests, linux-bundles, install-smoke]"),
        "the release job must also wait for the staged Linux bundles and the Windows installer smoke"
    );
    assert!(
        release.contains("needs.tests.result == 'success'")
            && release.contains("needs.preflight.outputs.already_green == 'true'"),
        "the release job must accept either a new successful gate or prior successful CI"
    );
    let install_smoke = release
        .split("\n  install-smoke:\n")
        .nth(1)
        .and_then(|tail| tail.split("\n  publish-windows-channels:\n").next())
        .expect("release workflow must define the install-smoke job");
    assert!(
        install_smoke.contains(
            "if: >-\n      !cancelled() &&\n      needs.windows-installer.result == 'success'"
        ),
        "install-smoke must bypass transitive test skips without ignoring release cancellation, and only after a successful installer"
    );
    let publish_channels = release
        .split("\n  publish-windows-channels:\n")
        .nth(1)
        .expect("release workflow must define the Windows channel publisher");
    assert!(
        release.contains(
            "  publish-windows-channels:\n    needs: [preflight, tests, release, install-smoke]\n    # If preflight skipped the reusable tests job"
        ) && publish_channels.contains(
            "if: >-\n      !cancelled() &&\n      (needs.tests.result == 'success' ||\n      needs.preflight.outputs.already_green == 'true') &&\n      needs.release.result == 'success' &&\n      needs.install-smoke.result == 'success'"
        ),
        "Windows channel publication must bypass transitive test skips without ignoring cancellation and only after the test gate and both release gates"
    );
}

/// Splits release.yml into `(job name, job body)` pairs. A job starts at a
/// two-space-indented `name:` line under `jobs:` and ends at the next
/// two-space-indented line (the next job or its leading comment).
fn release_jobs(release: &str) -> Vec<(String, String)> {
    let jobs = release
        .split_once("\njobs:\n")
        .expect("release workflow must define jobs")
        .1;
    let mut parsed: Vec<(String, String)> = Vec::new();
    let mut current: Option<(String, String)> = None;
    for line in jobs.lines() {
        let top_level = line.starts_with("  ") && !line.starts_with("   ");
        if top_level {
            parsed.extend(current.take());
            let header = line.trim();
            if !header.starts_with('#') {
                if let Some(name) = header.strip_suffix(':') {
                    current = Some((name.to_owned(), String::new()));
                }
            }
        } else if let Some((_, body)) = current.as_mut() {
            body.push_str(line);
            body.push('\n');
        }
    }
    parsed.extend(current);
    parsed
}

#[test]
fn release_builds_platform_artifacts_in_parallel_but_publishes_only_after_tests() {
    let release = read_repo(".github/workflows/release.yml");
    let jobs = release_jobs(&release);
    let job = |name: &str| {
        jobs.iter()
            .find(|(job, _)| job == name)
            .map(|(_, body)| body.as_str())
            .unwrap_or_else(|| panic!("release workflow must define the {name} job"))
    };

    let installer = job("windows-installer");
    assert!(
        installer.starts_with("    needs: preflight\n"),
        "the Windows installer build must depend on the preflight version gate only"
    );
    assert!(
        !installer.contains("tests"),
        "the Windows installer build must not wait for the release test workflow"
    );
    assert!(
        installer.contains("    permissions:\n      contents: read\n")
            && !installer.contains("secrets:"),
        "the installer build runs before tests pass, so it must stay unable to publish"
    );
    let smoke = job("install-smoke");
    assert!(
        smoke.starts_with("    needs: windows-installer\n") && !smoke.contains("needs.tests"),
        "install-smoke must follow the installer build, not the release test workflow"
    );
    assert!(
        smoke.contains("    permissions:\n      contents: read\n") && !smoke.contains("secrets."),
        "install-smoke runs before tests pass, so it must stay unable to publish"
    );

    let linux = job("linux-bundles");
    assert!(
        linux.starts_with("    needs: preflight\n") && !linux.contains("tests"),
        "the Linux bundle build must depend on the preflight version gate only"
    );
    assert!(
        linux.contains("    permissions:\n      contents: read\n")
            && !linux.contains("secrets")
            && !linux.contains("GH_TOKEN"),
        "the Linux bundle build runs before tests pass, so it must stay unable to publish"
    );
    let linux_artifact = "name: linux-release-${{ github.event.inputs.tag || github.ref_name }}";
    assert!(
        linux.contains("cargo build --manifest-path src/rust/Cargo.toml --target-dir target --release -p whisper-dictate-app --bins --no-default-features --features shipping")
            && linux.contains("bash -n scripts/linux/install-rust-ui.sh")
            && linux.contains("uses: actions/upload-artifact@v7")
            && linux.contains(linux_artifact),
        "the Linux bundle job must sanity-check the scripts, build the shipping binary, and stage it as a tag-named artifact"
    );
    let publisher = job("release");
    assert!(
        !publisher.contains("cargo build") && !publisher.contains("rust-toolchain"),
        "the release job must publish the staged Linux bundle instead of rebuilding it"
    );
    assert!(
        publisher.contains("uses: actions/download-artifact@v8")
            && publisher.contains(linux_artifact)
            && publisher.contains("\"linux-assets/whisper-dictate-linux-${VERSION}.zip\"")
            && publisher.contains("\"linux-assets/wd-linux-rust-ui-${VERSION}\""),
        "the release job must validate and publish the staged Linux artifacts"
    );
    assert!(
        publisher.contains("      needs.linux-bundles.result == 'success' &&\n"),
        "the release job must require a successful Linux bundle build"
    );

    let test_gate = "      (needs.tests.result == 'success' ||\n      needs.preflight.outputs.already_green == 'true')";
    let publish_markers = [
        "contents: write",
        "packages: write",
        "secrets:",
        "secrets.",
        "gh release",
        "git push",
        "nuget push",
    ];
    let mut publishers = Vec::new();
    for (name, body) in &jobs {
        if !publish_markers.iter().any(|marker| body.contains(marker)) {
            continue;
        }
        publishers.push(name.as_str());
        let needs = body
            .lines()
            .find_map(|line| line.strip_prefix("    needs: "))
            .unwrap_or_else(|| panic!("publishing job {name} must declare needs"));
        let required_gates: &[&str] = if name == "release" {
            &["preflight", "tests", "linux-bundles", "install-smoke"]
        } else {
            &["preflight", "tests", "install-smoke"]
        };
        for gate in required_gates {
            assert!(
                needs
                    .trim_matches(['[', ']'])
                    .split(',')
                    .any(|need| need.trim() == *gate),
                "publishing job {name} must need {gate}; got `{needs}`"
            );
        }
        let condition = body
            .split_once("    if: >-\n")
            .map(|(_, tail)| {
                tail.lines()
                    .take_while(|line| line.starts_with("      "))
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_else(|| panic!("publishing job {name} must declare a folded if gate"));
        assert!(
            condition.starts_with("      !cancelled() &&") && condition.contains(test_gate),
            "publishing job {name} must require tests success or an already-green push run; got `{condition}`"
        );
    }
    assert_eq!(
        publishers,
        ["release", "publish-windows-channels"],
        "every job that can publish must be covered by the test gate check"
    );
}

#[test]
fn release_preflight_waits_for_an_unfinished_push_ci_run() {
    let release = read_repo(".github/workflows/release.yml");
    let preflight = release
        .split("\n  preflight:\n")
        .nth(1)
        .and_then(|tail| tail.split("\n  tests:\n").next())
        .expect("release workflow must define the preflight job");
    let existing_ci = preflight
        .split("id: existing_ci\n")
        .nth(1)
        .expect("preflight must define the existing_ci step");
    assert!(
        !existing_ci.contains("status=completed"),
        "preflight must see queued/in-progress push runs, not only completed ones"
    );
    assert!(
        existing_ci.contains("select(.status != \"completed\" and .event == \"push\")"),
        "preflight must count unfinished push test.yml runs for the tagged commit"
    );
    assert!(
        existing_ci.contains("while :; do") && existing_ci.contains("sleep \"$CI_POLL_SECONDS\""),
        "preflight must poll an unfinished push run instead of starting a parallel test matrix"
    );
    assert!(
        existing_ci.contains("if [ \"$pending_runs\" -eq 0 ]; then"),
        "preflight must stop waiting as soon as no push run is unfinished"
    );
    let minutes = |haystack: &str, key: &str| -> u32 {
        haystack
            .split(key)
            .nth(1)
            .and_then(|tail| tail.lines().next())
            .map(|value| value.trim().trim_matches('\''))
            .and_then(|value| value.parse().ok())
            .unwrap_or_else(|| panic!("preflight must set a numeric {key}"))
    };
    let wait_minutes = minutes(existing_ci, "CI_WAIT_MINUTES:");
    let job_timeout = minutes(preflight, "\n    timeout-minutes:");
    assert!(
        (60..job_timeout).contains(&wait_minutes),
        "the push-CI wait ({wait_minutes} min) must cover a full test.yml run and end before the preflight job timeout ({job_timeout} min) so a timed-out wait falls back to the release's own tests"
    );
}

#[test]
fn shipping_feature_profiles_are_the_canonical_package_surface() {
    let output = Command::new("cargo")
        .args([
            "metadata",
            "--no-deps",
            "--format-version",
            "1",
            "--manifest-path",
            "src/rust/Cargo.toml",
        ])
        .current_dir(repo_root())
        .output()
        .expect("cargo metadata is available");
    assert!(
        output.status.success(),
        "cargo metadata failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let metadata: Value = serde_json::from_slice(&output.stdout).expect("cargo metadata JSON");
    let package = metadata["packages"]
        .as_array()
        .and_then(|packages| {
            packages
                .iter()
                .find(|package| package["name"] == "whisper-dictate-app")
        })
        .expect("whisper-dictate-app package");
    let features = package["features"].as_object().expect("Cargo features");
    let feature_values = |name: &str| {
        let mut values = features[name]
            .as_array()
            .unwrap_or_else(|| panic!("feature {name} must be present"))
            .iter()
            .map(|value| value.as_str().expect("feature value").to_owned())
            .collect::<Vec<_>>();
        values.sort();
        values
    };
    let mut shipping = [
        "ui-egui-glow",
        "rust-injection",
        "rust-hotkeys",
        "audio-capture",
        "whisper-rs-local",
    ]
    .map(str::to_owned)
    .to_vec();
    shipping.sort();

    assert_eq!(feature_values("shipping"), shipping);
    assert_eq!(
        feature_values("shipping-vulkan"),
        vec!["shipping".to_owned(), "whisper-rs-vulkan".to_owned()]
    );
}

#[test]
fn eframe_and_material_icons_resolve_one_egui_version() {
    let lockfile = read_repo("src/rust/Cargo.lock");
    let egui_versions = locked_package_versions(&lockfile, "egui");

    assert_eq!(
        egui_versions.len(),
        1,
        "eframe and egui_material_icons must share one egui type universe; \
         update both direct dependencies together, found versions {egui_versions:?}"
    );
}

/// The UI's copy buttons (runtime log, transcript, update command) call
/// `Context::copy_text`; without eframe's `clipboard` feature the text never
/// reaches the OS clipboard even though the UI reports it as copied.
#[test]
fn eframe_keeps_os_clipboard_support() {
    let manifest = read_repo("src/rust/Cargo.toml");
    let start = manifest
        .find("\neframe = {")
        .expect("eframe dependency in [dependencies]");
    let block = &manifest[start..];
    let block = &block[..block.find('}').expect("end of eframe dependency")];
    assert!(
        block.contains("\"clipboard\""),
        "eframe must enable its `clipboard` feature: {block}"
    );
}

#[test]
fn windows_installer_rebuilds_tags_that_predate_shipping_profiles() {
    let workflow = format!(
        "{}\n{}",
        read_repo(".github/workflows/windows-installer-build.yml"),
        read_repo("scripts/windows/build-release-binaries.ps1")
    );
    for required in [
        ":scripts/windows/$($entry.Value)",
        "resolve-release-features.ps1",
        "RELEASE_BINARY_BUILDER = 'build-release-binaries.ps1'",
        "& $env:RELEASE_BINARY_BUILDER",
        "@vulkanFeatureArgs",
        "@cpuFeatureArgs",
        "LEGACY_ONNX_REQUIRED",
        "onnxruntime*.dll",
        "build-portable-zip.ps1",
        "verify-inno-payload.ps1",
    ] {
        assert!(
            workflow.contains(required),
            "legacy-tag installer fallback is missing {required:?}"
        );
    }
    let test_workflow = read_repo(".github/workflows/test.yml");
    assert!(test_workflow.contains("legacy-installer:"));
    assert!(test_workflow.contains("test-legacy-installer.ps1"));
    assert!(test_workflow.contains("ref: ${{ github.workflow_sha }}"));
}

#[cfg(windows)]
#[test]
fn windows_installer_resolves_actual_v1_25_legacy_manifest() {
    let script = repo_root().join("scripts/windows/resolve-release-features.ps1");
    let manifest = repo_root().join("scripts/windows/tests/fixtures/Cargo.v1.25.0.features.toml");
    let output = Command::new("powershell")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(&script)
        .arg("-ManifestPath")
        .arg(&manifest)
        .arg("-ReleaseTag")
        .arg("v1.25.0")
        .arg("-AsJson")
        .output()
        .expect("run Windows release-feature resolver");
    assert!(
        output.status.success(),
        "release-feature resolver failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let plan: Value =
        serde_json::from_slice(&output.stdout).expect("release-feature resolver emits JSON");
    assert_eq!(plan["Mode"], "legacy");
    assert_eq!(
        plan["CpuFeatures"],
        serde_json::json!([
            "rust-injection",
            "rust-hotkeys",
            "audio-in-rust",
            "whisper-rs-local"
        ])
    );
    assert_eq!(
        plan["VulkanFeatures"],
        serde_json::json!([
            "rust-injection",
            "rust-hotkeys",
            "audio-in-rust",
            "whisper-rs-local",
            "whisper-rs-vulkan"
        ])
    );
    assert_eq!(plan["OnnxRuntimeRequired"], true);
}

#[cfg(windows)]
#[test]
fn windows_installer_rejects_actual_v1_15_manifest_before_artifact_staging() {
    let script = repo_root().join("scripts/windows/resolve-release-features.ps1");
    let manifest = repo_root().join("scripts/windows/tests/fixtures/Cargo.v1.15.0.features.toml");
    let output = Command::new("powershell")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(&script)
        .arg("-ManifestPath")
        .arg(&manifest)
        .arg("-ReleaseTag")
        .arg("v1.15.0")
        .output()
        .expect("run Windows release-feature resolver");
    assert!(
        !output.status.success(),
        "pre-v1.25 tag unexpectedly passed the release-feature resolver"
    );
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("v1.25.0 or newer"),
        "unsupported-tag error was not actionable: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn shipping_excludes_the_unused_vad_and_onnx_runtime() {
    assert!(
        !repo_root().join("assets/silero_vad.onnx").exists(),
        "the unused VAD model must not be bundled"
    );

    let manifest = read_repo("src/rust/Cargo.toml");
    let lockfile = read_repo("src/rust/Cargo.lock");
    for package in ["audio-in-rust", "vad-rs", "ort-sys"] {
        assert!(
            !manifest.contains(package),
            "removed audio dependency remains in Cargo.toml: {package}"
        );
    }
    for package in ["vad-rs", "ort", "ort-sys"] {
        assert!(
            !lockfile.contains(&format!("name = \"{package}\"")),
            "removed audio dependency remains in Cargo.lock: {package}"
        );
    }

    let package_surfaces = [
        ".github/workflows/release.yml",
        "scripts/windows/build-installer.ps1",
        "nix/package.nix",
    ];
    for path in package_surfaces {
        let source = read_repo(path).to_ascii_lowercase();
        for marker in ["onnxruntime", "ort_lib_location", "ort_strategy"] {
            assert!(
                !source.contains(marker),
                "{path} still contains removed runtime marker {marker}"
            );
        }
    }

    let windows_installer = read_repo("packaging/windows/inno/whisper-dictate.iss");
    assert!(
        windows_installer.contains("[InstallDelete]")
            && windows_installer
                .lines()
                .any(|line| line.trim() == "Type: files; Name: \"{app}\\onnxruntime*.dll\""),
        "Windows upgrades must remove obsolete ONNX Runtime sidecars"
    );
    assert!(
        !windows_installer.contains("Source: \"..\\..\\..\\target\\release\\onnxruntime"),
        "the Windows installer must not bundle ONNX Runtime"
    );

    let linux_installer = read_repo("scripts/linux/install-rust-ui.sh");
    assert!(
        linux_installer.contains("rm -f -- \"${LIB_DIR}\"/libonnxruntime.so*"),
        "Linux upgrades must remove obsolete ONNX Runtime sidecars"
    );
    assert!(
        !linux_installer.contains("install -m 0644 \"${onnx_lib}\""),
        "the Linux installer must not install ONNX Runtime"
    );
}

#[cfg(unix)]
#[test]
fn linux_installer_removes_obsolete_onnx_sidecars_on_upgrade() {
    use std::os::unix::fs::PermissionsExt;

    let distribution = tempfile::tempdir().expect("temporary distribution");
    let root = distribution.path();
    let scripts = root.join("scripts");
    let assets = root.join("assets");
    let home = root.join("home");
    let lib_dir = home.join(".local/lib/whisper-dictate");
    fs::create_dir_all(&scripts).expect("scripts directory");
    fs::create_dir_all(&assets).expect("assets directory");
    fs::create_dir_all(&lib_dir).expect("existing install directory");

    fs::copy(
        repo_root().join("scripts/linux/install-rust-ui.sh"),
        scripts.join("install-rust-ui.sh"),
    )
    .expect("copy installer");
    fs::copy(
        repo_root().join("assets/whisper-dictate-logo.svg"),
        assets.join("whisper-dictate-logo.svg"),
    )
    .expect("copy icon");

    let bundled_binary = root.join("wd");
    fs::write(&bundled_binary, "#!/usr/bin/env bash\nexit 0\n").expect("write bundled binary");
    fs::set_permissions(&bundled_binary, fs::Permissions::from_mode(0o755))
        .expect("make bundled binary executable");

    for name in ["libonnxruntime.so", "libonnxruntime.so.1"] {
        fs::write(lib_dir.join(name), "obsolete").expect("write obsolete sidecar");
    }

    let output = Command::new("bash")
        .arg(scripts.join("install-rust-ui.sh"))
        .env("HOME", &home)
        .env("SHELL", "/bin/bash")
        .output()
        .expect("run Linux installer");
    assert!(
        output.status.success(),
        "Linux installer failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    for name in ["libonnxruntime.so", "libonnxruntime.so.1"] {
        assert!(
            !lib_dir.join(name).exists(),
            "obsolete sidecar survived upgrade: {name}"
        );
    }
    assert!(
        lib_dir.join("wd-app").exists(),
        "new app binary was not installed"
    );
}

#[test]
fn package_recipes_and_ci_use_the_named_shipping_profiles() {
    let release = read_repo(".github/workflows/release.yml");
    let windows = format!(
        "{}\n{}",
        read_repo(".github/workflows/windows-installer-build.yml"),
        read_repo("scripts/windows/build-release-binaries.ps1")
    );
    let local_windows = read_repo("scripts/windows/build-installer.ps1");
    let linux = read_repo("scripts/linux/install-rust-ui.sh");
    let nix = read_repo("nix/package.nix");
    let test_workflow = read_repo(".github/workflows/test.yml");

    assert!(release.contains("--no-default-features --features shipping"));
    assert!(windows.contains(
        "$vulkanFeatureArgs = @('--no-default-features', '--features', 'shipping-vulkan')"
    ));
    assert!(
        windows.contains("$cpuFeatureArgs = @('--no-default-features', '--features', 'shipping')")
    );
    assert!(local_windows.contains("--no-default-features --features shipping-vulkan"));
    assert!(local_windows.contains("--no-default-features --features shipping"));
    assert!(linux.contains("--no-default-features --features shipping"));
    assert!(nix.contains("\"--no-default-features\"") && nix.contains("\"shipping\""));
    assert!(test_workflow.contains("Rust build (exact shipping profile)"));
    assert!(
        windows.contains("Verify whisper.cpp Vulkan backend is linked into the release binary")
            && windows.contains("Vulkan backend linked - found tokens"),
        "the Windows shipping-vulkan binary must retain its link-surface assertion"
    );
}

#[test]
fn windows_release_build_is_cold_safe_without_scheduled_warmer() {
    let release = read_repo(".github/workflows/release.yml");
    let windows = format!(
        "{}\n{}",
        read_repo(".github/workflows/windows-installer-build.yml"),
        read_repo("scripts/windows/build-release-binaries.ps1")
    );

    assert!(
        !repo_root()
            .join(".github/workflows/warm-release-cache.yml")
            .exists(),
        "do not spend scheduled Windows minutes on a cache warmer that cannot restore into the shipping target"
    );
    assert!(!release.contains("warm-release-cache"));
    assert!(windows.contains("D:\\t\\release\\.fingerprint"));
    assert!(windows.contains(
        "key: rust-release-windows-vulkan-shorttarget-v2-native-off-sdk-${{ env.VULKAN_SDK_VERSION }}-${{ hashFiles('src/rust/Cargo.lock') }}"
    ));
    assert!(!windows.contains("fail-on-cache-miss: true"));
    assert!(windows.contains(
        "cargo build --manifest-path src/rust/Cargo.toml --target-dir $shortTargetDir --release -p whisper-dictate-app --bins @vulkanFeatureArgs"
    ));
}

#[test]
fn windows_vulkan_sdk_pin_and_native_caches_share_one_version() {
    let workflow = read_repo(".github/workflows/windows-installer-build.yml");
    let builder = read_repo("scripts/windows/build-release-binaries.ps1");
    assert!(workflow.contains("VULKAN_SDK_VERSION: 1.4.357.0"));
    assert!(workflow.contains("-Version $env:VULKAN_SDK_VERSION"));
    assert!(!workflow.contains("1.3.290.0"));
    assert!(workflow.contains("shared-key: \"rust-release-windows-vulkan-ninja-native-off-v1-sdk-${{ env.VULKAN_SDK_VERSION }}\""));
    assert!(workflow.contains(
        "rust-release-windows-vulkan-shorttarget-v2-native-off-sdk-${{ env.VULKAN_SDK_VERSION }}-"
    ));
    assert!(!workflow
        .lines()
        .any(|line| line.trim() == "rust-release-windows-vulkan-shorttarget-v2-native-off-"));
    assert!(builder.contains("if (-not $glslc) { throw"));
    assert!(
        workflow.contains("Verify whisper.cpp Vulkan backend is linked into the release binary")
    );
    assert!(workflow.contains("VOICEPI_BUILD_VULKAN: ${{ vars.VOICEPI_BUILD_VULKAN || '1' }}"));
}

#[test]
fn windows_whisper_release_disables_host_native_instructions() {
    let workflow = format!(
        "{}\n{}",
        read_repo(".github/workflows/windows-installer-build.yml"),
        read_repo("scripts/windows/build-release-binaries.ps1")
    );
    let local = read_repo("scripts/windows/build-installer.ps1");

    assert!(workflow.contains("GGML_NATIVE: \"OFF\""));
    assert!(workflow.contains("rust-release-windows-vulkan-ninja-native-off-v1"));
    assert!(workflow.contains("rust-release-windows-vulkan-shorttarget-v2-native-off-"));
    assert!(workflow.contains("^GGML_NATIVE:BOOL=OFF$"));

    for required in [
        "$env:GGML_NATIVE = 'OFF'",
        "GetFullPath($TargetDir)",
        "Get-ChildItem -LiteralPath $container -Directory -Filter 'whisper-rs-sys-*'",
        "StartsWith($releasePrefix, [System.StringComparison]::OrdinalIgnoreCase)",
        "Assert-GgmlNativeDisabled $ggmlBuildTarget",
        "function Initialize-WhisperBuildPrerequisites",
        "function Restore-LibClangPath",
        "libclang.dll was not found",
        "Initialize-WhisperBuildPrerequisites",
        "-LiteralPath (Join-Path $env:LIBCLANG_PATH 'libclang.dll')",
        "$env:LIBCLANG_PATH = $libClangDirectory",
        "Restore-LibClangPath $false $null",
        "$env:GGML_NATIVE = $prevGgmlNative",
        "Remove-Item env:GGML_NATIVE",
        "^GGML_NATIVE:BOOL=OFF$",
    ] {
        assert!(
            local.contains(required),
            "local Windows build is missing portable whisper.cpp guard {required:?}"
        );
    }
}

#[test]
fn linux_installer_points_missing_dependencies_to_the_build_guide() {
    let installer = read_repo("scripts/linux/install-rust-ui.sh");
    assert!(
        installer.contains("packages listed in docs/dev/BUILDING.md"),
        "the missing-dependency diagnostic must point to the current source-build prerequisites"
    );
    assert!(
        !installer.contains("packages listed in docs/INSTALLATION.md"),
        "the missing-dependency diagnostic must not point to the obsolete package-list location"
    );
}

#[test]
fn linux_installer_checks_xdotool_before_prebuilt_or_source_routes() {
    let installer = read_repo("scripts/linux/install-rust-ui.sh");
    let prerequisite_check = installer
        .find("require_focus_probe_prerequisite\n")
        .expect("the installer must invoke the X11 focus-probe prerequisite check");
    let install_route = installer
        .find("if [[ -x \"${HERE}/wd\" ]]")
        .expect("the installer must retain the prebuilt/source route");

    assert!(
        prerequisite_check < install_route,
        "xdotool must be checked before both the prebuilt and source install routes"
    );
    assert!(installer.contains("${XDG_SESSION_TYPE:-}"));
    assert!(installer.contains("${WAYLAND_DISPLAY:-}"));
    assert!(installer.contains("-z \"${DISPLAY:-}\""));
    assert!(installer.contains("command -v xdotool"));
    assert!(installer.contains("sudo apt install xdotool"));
}

#[test]
fn linux_build_prerequisites_install_xdotool() {
    let building = read_repo("docs/dev/BUILDING.md");
    assert!(
        building.contains("xclip xdotool"),
        "the documented Linux build prerequisites must install the X11 focus probe"
    );
}

#[test]
fn release_stages_and_smokes_windows_before_any_publication() {
    let release = read_repo(".github/workflows/release.yml");
    let build = read_repo(".github/workflows/windows-installer-build.yml");
    let publisher = read_repo(".github/workflows/windows-installer-publish.yml");
    let manual = read_repo(".github/workflows/windows-installer.yml");
    let smoke = release
        .split("\n  install-smoke:")
        .nth(1)
        .and_then(|section| section.split("\n  publish-windows-channels:").next())
        .expect("install-smoke job");

    assert!(release.contains("force_build: true"));
    assert!(build.contains("actions/upload-artifact@v7"));
    assert!(!build.contains("gh release upload"));
    assert!(!build.contains("dotnet nuget push"));
    assert!(!build.contains("publish-chocolatey-feed.ps1"));
    assert!(smoke.contains("actions/download-artifact@v8"));
    assert!(!smoke.contains("gh release download"));
    assert!(!smoke.contains("gh release view"));
    assert!(smoke.contains("ref: ${{ github.workflow_sha }}"));
    for helper in [
        "smoke-installed-layout.ps1",
        "smoke-controller.ps1",
        "smoke-gui-launch.ps1",
    ] {
        assert!(smoke.contains(&format!(
            "pwsh -NoProfile -ExecutionPolicy Bypass -File scripts/windows/tests/{helper}"
        )));
    }
    assert!(release.contains("gh release create \"$TAG\" --repo \"$GITHUB_REPOSITORY\" --draft"));
    assert!(
        release.contains("gh release edit \"$TAG\" --repo \"$GITHUB_REPOSITORY\" --draft=false")
    );
    assert!(release.contains(
        "publish-windows-channels:\n    needs: [preflight, tests, release, install-smoke]"
    ));
    assert!(publisher.contains("actions/download-artifact@v8"));
    assert!(publisher.contains("dotnet nuget push"));
    assert!(publisher.contains("publish-chocolatey-feed.ps1"));
    assert!(manual.contains("uses: ./.github/workflows/windows-installer-publish.yml"));
}

#[test]
fn sonar_coverage_keeps_windows_release_helpers_under_rule_analysis() {
    let sonar = read_repo("sonar-project.properties");
    assert!(sonar.contains("sonar.sources=src/rust,scripts,packaging,nix"));
    let exclusions = sonar
        .lines()
        .find_map(|line| line.strip_prefix("sonar.coverage.exclusions="))
        .expect("coverage exclusions")
        .split(',')
        .collect::<Vec<_>>();
    let helpers = [
        "scripts/windows/build-release-binaries.ps1",
        "scripts/windows/install-vulkan-sdk.ps1",
        "scripts/windows/tests/smoke-controller.ps1",
        "scripts/windows/tests/smoke-gui-launch.ps1",
        "scripts/windows/tests/smoke-installed-layout.ps1",
        "scripts/windows/tests/smoke-release-binaries.ps1",
        "scripts/windows/tests/test-release-build-script.ps1",
    ];
    for helper in helpers {
        assert!(
            exclusions.contains(&helper),
            "missing exact exclusion {helper}"
        );
    }
    for excluded in exclusions {
        assert!(
            !excluded.starts_with("scripts/")
                || !excluded.contains('*')
                || ["scripts/dev/**", "scripts/benchmark/**"].contains(&excluded),
            "broad script coverage exclusion {excluded}"
        );
    }
    let rule_exclusions = sonar
        .lines()
        .find_map(|line| line.strip_prefix("sonar.exclusions="))
        .expect("rule exclusions");
    assert!(!rule_exclusions.contains("scripts/"));
    let gui = read_repo("scripts/windows/tests/smoke-gui-launch.ps1");
    assert!(gui.lines().any(|line| line.starts_with("Copy-Item ")
        && line.contains("-LiteralPath $mesaOpenGl -Destination ")
        && line.ends_with(" -Force")));
}

#[test]
fn extracted_release_smokes_retain_the_real_artifact_contracts() {
    let tests = read_repo(".github/workflows/test.yml");
    let release = tests
        .split("\n  rust-release:")
        .nth(1)
        .and_then(|section| section.split("\n  integration-ubuntu-2604:").next())
        .expect("rust-release job");
    let app_checkout = release
        .find("ref: ${{ inputs.ref }}")
        .expect("historical application checkout");
    let tooling_checkout = release
        .find("- name: Checkout reviewed Windows release smoke tooling")
        .expect("reviewed release smoke tooling checkout");
    let smoke_invocation = release
        .find("-File .release-tools/scripts/windows/tests/smoke-release-binaries.ps1")
        .expect("reviewed release smoke helper invocation");
    let tooling_step = &release[tooling_checkout..smoke_invocation];

    assert!(app_checkout < tooling_checkout && tooling_checkout < smoke_invocation);
    assert!(tooling_step.contains("if: env.RUN_RELEASE == 'true' && runner.os == 'Windows'"));
    assert!(tooling_step.contains("ref: ${{ github.workflow_sha }}"));
    assert!(tooling_step.contains("path: .release-tools"));
    assert!(
        tooling_step.contains("sparse-checkout: scripts/windows/tests/smoke-release-binaries.ps1")
    );
    assert!(tooling_step.contains("sparse-checkout-cone-mode: false"));
    assert!(!tooling_step.contains("ref: ${{ inputs.ref }}"));
    assert!(release.contains("pwsh -NoProfile -ExecutionPolicy Bypass -File .release-tools/scripts/windows/tests/smoke-release-binaries.ps1"));
    let binaries = read_repo("scripts/windows/tests/smoke-release-binaries.ps1");
    for required in [
        "Assert-PeSubsystem $exe 3",
        "Assert-PeSubsystem $guiExe 2",
        "self-test audio-capture --json --duration-ms 200",
        "audio_capture_self_test",
        "ConvertFrom-Json -ErrorAction Stop",
        "exit 0",
    ] {
        assert!(
            binaries.contains(required),
            "missing binary smoke {required}"
        );
    }
    let layout = read_repo("scripts/windows/tests/smoke-installed-layout.ps1");
    for required in [
        "/VERYSILENT",
        "/SUPPRESSMSGBOXES",
        "/NORESTART",
        "-Wait -PassThru",
        "'wd.exe'",
        "'wd-gui.exe'",
        "'benchmark\\corpus.json'",
        "'src\\python'",
        "'requirements'",
        "$installed -ne $expected",
        "APP_ROOT=$appRoot",
    ] {
        assert!(
            layout.contains(required),
            "missing installed layout {required}"
        );
    }
    let controller = read_repo("scripts/windows/tests/smoke-controller.ps1");
    for required in [
        "'--version'",
        "'config','path'",
        "'doctor','--json'",
        "$p3.ExitCode -notin @(0, 1)",
        "ConvertFrom-Json",
        "-WindowStyle Hidden",
    ] {
        assert!(
            controller.contains(required),
            "missing controller contract {required}"
        );
    }
    let gui = read_repo("scripts/windows/tests/smoke-gui-launch.ps1");
    for required in [
        "$expectedSha256 = '1f691c0c8bf386c05c294b8b799fb110e84890400aa3441b013790cb5f503033'",
        "26.1.5/mesa-llvmpipe-x64-26.1.5.7z",
        "$actualSha256 -ne $expectedSha256",
        "'llvmpipe'",
        "-WindowStyle Hidden",
        "$i -le 10",
        "$p.WaitForExit(5000)",
        "if ($survived)",
    ] {
        assert!(gui.contains(required), "missing GUI smoke {required}");
    }
}

#[test]
fn windows_release_fixture_runs_in_the_shipping_cell() {
    let workflow = read_repo(".github/workflows/test.yml");
    let rust_features = workflow
        .split("\n  rust-features:\n")
        .nth(1)
        .and_then(|job| job.split("\n  rust:\n").next())
        .expect("required Rust feature matrix");
    let fixture = rust_features
        .split("- name: Windows release-script fixture")
        .nth(1)
        .and_then(|step| step.split("\n      - name:").next())
        .expect("Windows fixture step");
    assert!(fixture.contains("runner.os == 'Windows'"));
    assert!(fixture.contains("matrix.profile.id == 'shipping'"));
    assert!(fixture.contains("--no-default-features --features shipping"));
    assert!(fixture.contains("--test repository_policy"));
    assert!(fixture.contains(
        "windows_extracted_release_scripts_parse_and_execute_cpu_fallback_fixture -- --exact"
    ));
    assert_eq!(
        workflow
            .matches("- name: Windows release-script fixture")
            .count(),
        1
    );
}

#[cfg(windows)]
#[test]
fn windows_extracted_release_scripts_parse_and_execute_cpu_fallback_fixture() {
    let output = Command::new("powershell")
        .current_dir(repo_root())
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg("scripts/windows/tests/test-release-build-script.ps1")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "release-script fixture failed: {} {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("Release build script fixture PASS"));
    for helper in [
        "scripts/windows/build-release-binaries.ps1",
        "scripts/windows/tests/smoke-release-binaries.ps1",
        "scripts/windows/tests/smoke-installed-layout.ps1",
        "scripts/windows/tests/smoke-controller.ps1",
        "scripts/windows/tests/smoke-gui-launch.ps1",
    ] {
        let output = Command::new("powershell").current_dir(repo_root()).args(["-NoProfile", "-Command", "[ScriptBlock]::Create([IO.File]::ReadAllText($env:WD_SCRIPT_PARSE_PATH)) | Out-Null"]).env("WD_SCRIPT_PARSE_PATH", helper).output().unwrap();
        assert!(
            output.status.success(),
            "PowerShell parse failed for {helper}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn release_preflight_checks_the_tag_against_source_versions() {
    let release = read_repo(".github/workflows/release.yml");
    let preflight = release
        .split("\n  tests:")
        .next()
        .expect("release workflow preflight");

    let tag_checkout = preflight
        .find("- name: Checkout release tag")
        .expect("release tag checkout");
    let tools_checkout = preflight
        .find("- name: Checkout release validation tooling")
        .expect("release tooling checkout");
    let validation = preflight
        .find("- name: Validate release tag and source versions")
        .expect("release version validation");
    assert!(tag_checkout < tools_checkout && tools_checkout < validation);
    assert!(preflight.contains("ref: ${{ github.event.inputs.tag || github.ref_name }}"));
    assert!(preflight.contains("ref: ${{ github.workflow_sha }}"));
    assert!(preflight.contains("path: .release-tools"));
    assert!(preflight.contains("sparse-checkout: scripts/dev/bump-version.ps1"));
    assert!(preflight.contains("sparse-checkout-cone-mode: false"));
    assert!(preflight.contains("if [[ ! \"$RELEASE_TAG\" =~ ^v ]]"));
    assert!(preflight.contains("expected_version=\"${RELEASE_TAG#v}\""));
    assert!(preflight.contains("pwsh -NoProfile -ExecutionPolicy Bypass"));
    assert!(preflight.contains("-File .release-tools/scripts/dev/bump-version.ps1"));
    assert!(preflight.contains("-Root \"$GITHUB_WORKSPACE\""));
    assert!(preflight.contains("-Check -ExpectedVersion \"$expected_version\""));
}

#[test]
fn claude_review_loads_scoped_agents_instructions() {
    let workflow = read_repo(".github/workflows/claude-review.yml");
    let test_workflow = read_repo(".github/workflows/test.yml");
    let root_agents = read_repo("AGENTS.md");
    let rust_agents = read_repo("src/rust/AGENTS.md");
    let docker_agents = read_repo("docker/AGENTS.md");
    assert!(
        workflow.contains("For every changed file, read the root `AGENTS.md` and every"),
        "Claude review must start from the root AGENTS.md"
    );
    assert!(
        workflow.contains("`AGENTS.md` in its parent directories. Apply all applicable"),
        "Claude review must load applicable scoped AGENTS.md files"
    );
    assert!(
        workflow.contains("most local file taking precedence"),
        "Claude review must honor local AGENTS.md precedence"
    );
    assert!(
        root_agents.contains("root `flake.nix`"),
        "root guidance must cover the public Nix entry point"
    );
    assert!(
        rust_agents.contains("entry point (`ui.rs`)"),
        "Rust guidance must cover the UI module root"
    );
    assert!(
        rust_agents.contains("left/right modifier identity"),
        "Rust guidance must cover UI hotkey validation"
    );
    assert!(
        rust_agents.contains("dictate/backends/whisper_local.rs"),
        "Rust guidance must cover the production local-Whisper wrapper"
    );
    assert!(
        docker_agents.contains("CI_BASE_IMAGE"),
        "Docker guidance must cover CI base-image resolution"
    );
    let repo_tests = paths_filter_block(&test_workflow, "repo_tests");
    assert!(
        repo_tests.contains("- 'AGENTS.md'"),
        "root AGENTS.md changes must run repository-policy tests"
    );
}

#[test]
fn paths_filter_blocks_do_not_match_neighbouring_filters() {
    let workflow = r#"
filters:
            code:
              - 'AGENTS.md'
            repo_tests:
              - 'src/rust/**'
"#;
    assert!(
        !paths_filter_block(workflow, "repo_tests").contains("- 'AGENTS.md'"),
        "entries in another filter must not satisfy repository-policy coverage"
    );
}

#[test]
fn native_probe_and_version_scripts_retain_regression_guards() {
    let probe = read_repo("scripts/dev/probe-key.ps1");
    assert!(
        probe.contains("key .*not supported"),
        "probe must classify native unsupported-key errors"
    );
    let bump = read_repo("scripts/dev/bump-version.ps1");
    assert!(
        bump.contains("\\[package\\]"),
        "Cargo version replacement must be package-scoped"
    );
    let generator = read_repo("scripts/dev/gen-settings-docs.ps1");
    assert!(
        generator.contains("-cne"),
        "generated docs comparison must be case-sensitive"
    );
}

#[test]
fn sonar_coverage_compiles_extracted_raw_hotkey_policy() {
    let workflow = read_repo(".github/workflows/test.yml");
    let coverage = workflow
        .lines()
        .find(|line| line.contains("run: cargo llvm-cov "))
        .expect("Sonar coverage command");
    let features = coverage
        .split("--features ")
        .nth(1)
        .and_then(|arguments| arguments.split_whitespace().next())
        .expect("explicit coverage features")
        .split(',')
        .collect::<Vec<_>>();
    // Coverage measures the shipping feature set, which compiles the
    // raw-hotkey policy modules.
    assert_eq!(features, ["shipping"]);
    let manifest = read_repo("src/rust/Cargo.toml");
    let shipping = manifest
        .split("\nshipping = [")
        .nth(1)
        .and_then(|rest| rest.split(']').next())
        .expect("shipping feature");
    assert!(shipping.contains("\"rust-hotkeys\""));
    assert!(workflow.contains("libxi-dev"));
    assert!(workflow.contains("libxtst-dev"));
    let sonar = read_repo("sonar-project.properties");
    let exclusions = sonar
        .lines()
        .find_map(|line| line.strip_prefix("sonar.coverage.exclusions="))
        .expect("coverage exclusions")
        .split(',')
        .collect::<Vec<_>>();
    assert!(exclusions.contains(&"src/rust/hotkey/manager/rdev_driver.rs"));
    assert!(!exclusions.contains(&"src/rust/hotkey/manager/rdev_driver/**"));
}

#[test]
fn production_changes_have_a_test_or_explicit_small_scope() {
    if !production_diff_is_required(std::env::var("GITHUB_EVENT_NAME").ok().as_deref()) {
        return;
    }
    let output = Command::new("git")
        .args(["diff", "--unified=0", "origin/main...HEAD", "--"])
        .current_dir(repo_root())
        .output()
        .expect("git is available");
    if !output.status.success() {
        panic!(
            "git diff origin/main...HEAD failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let diff = String::from_utf8_lossy(&output.stdout);
    let file_re = Regex::new(r"^\+\+\+ b/(.+)$").unwrap();
    let public_re = Regex::new(
        r"^\+\s*pub(?:\s*\([^)]*\))?\s+(?:async\s+)?(?:unsafe\s+)?(?:fn|struct|enum|trait|const|static)\s+([A-Za-z_][A-Za-z0-9_]*)",
    )
    .unwrap();
    let tracked = repository_files(&[]);
    let mut current = None;
    let mut added = 0;
    let mut public = Vec::new();
    let mut offenders = Vec::new();
    let flush =
        |path: Option<String>, added: usize, public: &[String], offenders: &mut Vec<String>| {
            let Some(path) = path else { return };
            // `test_support.rs` modules are `#[cfg(test)]` helpers shared by
            // sibling test files; they are test code, not production.
            if added < 20
                || path.contains("/tests/")
                || path.ends_with("/test_support.rs")
                || path.ends_with("/main.rs")
                || path.starts_with("docs/")
                || path.starts_with(".github/")
            {
                return;
            }
            let matching = path.ends_with(".rs") && has_matching_test_file(&path, &tracked);
            if !matching && !public.is_empty() {
                offenders.push(path);
            }
        };
    for line in diff.lines() {
        if let Some(capture) = file_re.captures(line) {
            flush(current.take(), added, &public, &mut offenders);
            current = Some(capture[1].to_owned());
            added = 0;
            public.clear();
        } else if line.starts_with('+') && !line.starts_with("+++") {
            added += 1;
            if let Some(capture) = public_re.captures(line) {
                public.push(capture[1].to_owned());
            }
        }
    }
    flush(current, added, &public, &mut offenders);
    assert!(
        offenders.is_empty(),
        "production changes need a matching test: {offenders:?}"
    );
}

#[test]
fn production_diff_guard_is_scoped_to_pull_requests() {
    assert!(production_diff_is_required(Some("pull_request")));
    assert!(!production_diff_is_required(Some("workflow_call")));
    assert!(!production_diff_is_required(Some("push")));
    assert!(!production_diff_is_required(None));
}

/// Full debug info makes the parallel links of the instrumented binaries
/// exhaust the runner's memory; no other build may lose its debug info.
#[test]
fn only_the_linux_coverage_build_uses_slim_debug_info() {
    let workflow = read_repo(".github/workflows/test.yml").replace("\r\n", "\n");
    let coverage = workflow
        .split("\n      - ")
        .find(|step| step.starts_with("name: Rust tests with coverage\n"))
        .expect("coverage step");
    for line in [
        "if: env.RUN_RUST == 'true' && runner.os == 'Linux' && matrix.profile.id == 'shipping'",
        "CARGO_LLVM_COV_TARGET_DIR: target/llvm-cov-target",
        "run: cargo llvm-cov nextest ",
    ] {
        assert!(coverage.contains(line), "coverage step lacks {line:?}");
    }
    for profile in ["TEST", "DEV"] {
        let setting = format!("CARGO_PROFILE_{profile}_DEBUG: line-tables-only");
        assert!(coverage.contains(&setting), "coverage step lacks {setting}");
        assert_eq!(
            workflow
                .matches(&format!("CARGO_PROFILE_{profile}_DEBUG"))
                .count(),
            1,
            "{setting} must stay confined to the coverage step"
        );
    }
}
