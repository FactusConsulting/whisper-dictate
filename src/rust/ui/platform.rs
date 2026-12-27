//! Platform glue for the desktop UI: the STT backend mode enum, Wayland/XKB
//! keyboard-layout detection, and the OS "open URL" shell-out.

use super::*;
use anyhow::Result;
use std::process::Command;

pub(in crate::ui) const XKB_LAYOUT_ENV: &str = "VOICEPI_XKB_LAYOUT";
const SUPPORTED_XKB_LAYOUTS: &[&str] = &[
    "dk", "no", "se", "de", "fi", "es", "pt", "br", "pl", "ua", "us",
];

/// The enum is (Whisper, Cloud); the
/// legacy `"parakeet"` raw value migrates to Whisper at config-load time
/// (see crate::config::load::migrate_parakeet_backend), so the UI never
/// sees it after one save round-trip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum SttBackendMode {
    Whisper,
    Cloud,
}

impl SttBackendMode {
    pub(in crate::ui) fn from_raw(raw: &str) -> Self {
        match raw {
            "openai" => Self::Cloud,
            _ => Self::Whisper,
        }
    }
}

pub(in crate::ui) fn effective_xkb_layout(settings: &AppSettings) -> Option<String> {
    if let Some(configured) = normalize_xkb_layout(&settings.xkb_layout) {
        return Some(configured);
    }
    detect_gnome_xkb_layout()
}

pub(in crate::ui) fn normalize_xkb_layout(raw: &str) -> Option<String> {
    let layout = match raw.trim() {
        "da" => "dk",
        "sv" => "se",
        "nb" | "nn" => "no",
        "uk" => "ua",
        value => value,
    };
    if SUPPORTED_XKB_LAYOUTS.contains(&layout) {
        Some(layout.to_owned())
    } else {
        None
    }
}

fn detect_gnome_xkb_layout() -> Option<String> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let mut command = Command::new("gsettings");
    command.args(["get", "org.gnome.desktop.input-sources", "sources"]);
    crate::runtime::settings_snapshot::scrub_credentials_from_child(&mut command);
    let output = command.output().ok()?;
    if !output.status.success() {
        return None;
    }
    let raw = String::from_utf8_lossy(&output.stdout);
    parse_gnome_xkb_sources(&raw)
}

pub(in crate::ui) fn parse_gnome_xkb_sources(raw: &str) -> Option<String> {
    for entry in raw.split('(').skip(1) {
        let Some(entry) = entry.split(')').next() else {
            continue;
        };
        let mut values = entry
            .split(',')
            .map(|part| part.trim().trim_matches('\'').trim_matches('"'));
        let kind = values.next().unwrap_or_default();
        let layout = values.next().unwrap_or_default();
        let layout = normalize_xkb_layout(layout);
        if kind == "xkb" && layout.as_deref().is_some_and(|value| value != "us") {
            return layout;
        }
    }
    None
}

/// Open an `http(s)` URL in the default browser.
pub(in crate::ui) fn open_url(url: &str) -> Result<()> {
    let mut command = browser_command(url)?;
    crate::runtime::settings_snapshot::scrub_credentials_from_child(&mut command);
    command.spawn()?;
    Ok(())
}

/// The URL is passed as a plain argument and never through a shell, which
/// would interpret characters such as `&`.
fn browser_command(url: &str) -> Result<Command> {
    let is_web = ["https://", "http://"].iter().any(|scheme| {
        url.get(..scheme.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(scheme))
    });
    if !is_web || url.contains(|c: char| c.is_whitespace() || c.is_control() || c == '"') {
        anyhow::bail!("not a valid web link");
    }
    let mut command = if cfg!(windows) {
        let mut command = Command::new("rundll32.exe");
        command.arg("url.dll,FileProtocolHandler");
        command
    } else if cfg!(target_os = "macos") {
        Command::new("open")
    } else {
        Command::new("xdg-open")
    };
    command.arg(url);
    Ok(command)
}

#[cfg(test)]
#[path = "platform_tests.rs"]
mod tests;
