//! Optional desktop shortcut. Selection access and playback are kept separate
//! from dictation: no PTT owner, synthetic keystroke or clipboard is involved.

use super::{egui, AppSettings, WhisperDictateApp};
use crate::hotkey::modifier_match::modifier_family;

#[cfg(all(
    feature = "audio-capture",
    feature = "rust-hotkeys",
    any(windows, target_os = "linux")
))]
mod native;

const READING: &str = "Reading selection. Press the shortcut again to stop.";
const STOPPED: &str = "Reading stopped.";

#[derive(Default)]
pub(super) struct Controller {
    status: Option<&'static str>,
    #[cfg(all(
        feature = "audio-capture",
        feature = "rust-hotkeys",
        any(windows, target_os = "linux")
    ))]
    native: native::State,
}

impl Controller {
    /// What the last use did, and whether it failed.
    pub(super) fn status(&self) -> Option<(&'static str, bool)> {
        let status = self.status?;
        Some((status, !matches!(status, READING | STOPPED)))
    }
}

impl WhisperDictateApp {
    pub(super) fn poll_read_selection(&mut self, ctx: &egui::Context) {
        #[cfg(all(
            feature = "audio-capture",
            feature = "rust-hotkeys",
            any(windows, target_os = "linux")
        ))]
        self.poll_native_selection(ctx);
        #[cfg(not(all(
            feature = "audio-capture",
            feature = "rust-hotkeys",
            any(windows, target_os = "linux")
        )))]
        {
            let _ = ctx;
            self.read_selection.status =
                (!self.saved_settings.read_selection_hotkey.trim().is_empty()).then_some(
                    "Reading aloud requires a Windows or Linux build with audio and hotkeys.",
                );
        }
    }
}

const ALT: u8 = 1;
const CTRL: u8 = 2;
const SHIFT: u8 = 4;
const META: u8 = 8;

#[derive(PartialEq, Eq)]
struct Binding<'a> {
    mods: u8,
    trigger: &'a str,
}

fn parse(raw: &str, allow_sided: bool) -> Option<Binding<'_>> {
    let mut mods = 0;
    let mut trigger = None;
    for key in raw.split('+').map(str::trim) {
        if let Some(family) = modifier_family(key) {
            if !allow_sided && key != family && key != "win" {
                return None;
            }
            let bit = match family {
                "ctrl" => CTRL,
                "alt" => ALT,
                "shift" => SHIFT,
                "cmd" => META,
                _ => return None,
            };
            if mods & bit != 0 {
                return None;
            }
            mods |= bit;
        } else if key.is_empty() || trigger.replace(key).is_some() {
            return None;
        }
    }
    Some(Binding {
        mods,
        trigger: trigger?,
    })
}

fn conflicts(binding: &Binding<'_>, settings: &AppSettings) -> bool {
    [
        &settings.key,
        &settings.copy_last_hotkey,
        &settings.paste_last_hotkey,
        &settings.cycle_mode_hotkey,
        &settings.raw_mode_hotkey,
        &settings.clean_mode_hotkey,
    ]
    .iter()
    .any(|other| parse(&other.to_ascii_lowercase(), true).as_ref() == Some(binding))
}

pub(super) fn validate(settings: &AppSettings) -> Result<(), String> {
    let raw = settings.read_selection_hotkey.trim();
    if raw.is_empty() {
        return Ok(());
    }
    let invalid =
        "Use a read-aloud shortcut such as ctrl+shift+f8, with generic modifiers and one key.";
    let binding = parse(raw, false).ok_or(invalid)?;
    let key = binding.trigger;
    let function_key = key.strip_prefix('f').is_some_and(|number| {
        !number.starts_with('0') && matches!(number.parse::<u8>(), Ok(1..=12))
    });
    let ordinary_key = matches!(key, "space" | "enter" | "tab" | "esc")
        || matches!(key.as_bytes(), [b'a'..=b'z' | b'0'..=b'9']);
    if !(function_key || key == "pause" || (ordinary_key && binding.mods & !SHIFT != 0)) {
        return Err(invalid.to_owned());
    }
    if cfg!(windows) && key == "f12" {
        return Err("Windows reserves F12. Choose another read-aloud shortcut.".to_owned());
    }
    if (binding.mods == CTRL && matches!(key, "c" | "v" | "x")) || conflicts(&binding, settings) {
        return Err(
            "Choose a read-aloud shortcut distinct from clipboard and dictation shortcuts."
                .to_owned(),
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_accidental_upload_from_typing_paste_or_another_shortcut() {
        let mut settings = AppSettings {
            key: "ctrl_l+f8".into(),
            cycle_mode_hotkey: "win+shift+r".into(),
            ..Default::default()
        };
        for raw in [
            "a",
            "shift+a",
            "ctrl+v",
            "c+ctrl",
            "ctrl++r",
            "ctrl",
            "ctrl_r+f7",
            "f8+ctrl",
            "cmd+r+shift",
            "ctrl+f7+f9",
            "ctrl+ctrl+a",
        ] {
            settings.read_selection_hotkey = raw.into();
            assert!(validate(&settings).is_err(), "{raw}");
        }
        for raw in ["", "ctrl+shift+f7", "alt+shift+r", "f10"] {
            settings.read_selection_hotkey = raw.into();
            assert_eq!(validate(&settings), Ok(()), "{raw}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_reserved_function_key_is_not_installable() {
        let settings = AppSettings {
            read_selection_hotkey: "ctrl+f12".into(),
            ..Default::default()
        };
        assert!(validate(&settings).is_err());
    }
}
