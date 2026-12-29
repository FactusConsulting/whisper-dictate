//! The dictation shortcut field: the key itself and one line that says whether
//! it can be used. Supported keys and the listener are in the field's help.

use super::*;
use egui_material_icons::icons;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tone {
    Ok,
    Info,
    Warning,
}

pub(in crate::ui) fn shortcut_field(
    ui: &mut egui::Ui,
    palette: UiPalette,
    label: &str,
    value: &mut String,
    help: &str,
    installed: Option<&InstalledHotkeyStatus>,
) {
    let capability = hotkey_capability(value);
    let help = shortcut_help(ui, help, &capability, installed);
    let show_help = label_cell(ui, true, label, &help);
    ui.add(egui::TextEdit::singleline(value).desired_width(text_input_width(ui)));
    ui.end_row();

    let capability = hotkey_capability(value);
    let (tone, message) = shortcut_status(value, &capability, installed);
    let (icon, color) = match tone {
        Tone::Ok => (icons::ICON_CHECK_CIRCLE, palette.ok_text),
        Tone::Info => (icons::ICON_INFO, palette.accent_blue),
        Tone::Warning => (icons::ICON_WARNING, palette.warn_text),
    };
    let message = format!("{}  {}", icon.codepoint, tr_text(ui, &message));
    ui.label("");
    wrapped(ui, egui::RichText::new(message).color(color));
    ui.end_row();
    help_row(ui, show_help, &help);
}

/// The one thing the user needs to know about the shortcut now. Problems come
/// first, then whether the running dictation uses this shortcut.
fn shortcut_status(
    value: &str,
    capability: &HotkeyCapability,
    installed: Option<&InstalledHotkeyStatus>,
) -> (Tone, String) {
    let problem = match capability {
        HotkeyCapability::Invalid(HotkeyError::Empty) => "Choose a shortcut.".to_owned(),
        HotkeyCapability::Invalid(HotkeyError::EmptyToken) => {
            "A key is missing next to a '+'.".to_owned()
        }
        HotkeyCapability::Invalid(HotkeyError::UnknownToken(key)) => {
            format!("The key \"{key}\" cannot be used. See ? for the keys you can choose.")
        }
        HotkeyCapability::Invalid(HotkeyError::DuplicateToken(key)) => {
            format!("The key \"{key}\" is there twice.")
        }
        HotkeyCapability::Unsupported(reason) => {
            format!("This shortcut cannot be used: {reason}")
        }
        HotkeyCapability::FallbackRisk { .. } | HotkeyCapability::Installable { .. } => {
            return usable_status(value, capability, installed);
        }
    };
    (Tone::Warning, problem)
}

fn usable_status(
    value: &str,
    capability: &HotkeyCapability,
    installed: Option<&InstalledHotkeyStatus>,
) -> (Tone, String) {
    let in_use =
        installed.map(|installed| canonical_hotkey(&installed.chord) == canonical_hotkey(value));
    let (tone, message) = match (in_use, capability) {
        (Some(false), _) => (Tone::Info, "Save settings to start using this shortcut."),
        (_, HotkeyCapability::FallbackRisk { .. }) => (
            Tone::Warning,
            "This shortcut may not work in every window. Test it below.",
        ),
        (Some(true), _) => (Tone::Ok, "This shortcut is in use."),
        (None, _) => (Tone::Ok, "This shortcut can be used."),
    };
    (tone, message.to_owned())
}

/// The help text with the supported keys and, for troubleshooting, the listener.
fn shortcut_help(
    ui: &egui::Ui,
    help: &str,
    capability: &HotkeyCapability,
    installed: Option<&InstalledHotkeyStatus>,
) -> String {
    let mut lines = vec![
        tr(ui, help).to_owned(),
        format!("{}: {REFERENCE_KEYS}", tr(ui, "Keys")),
        format!("{}: {REFERENCE_MODIFIERS}", tr(ui, "Modifier keys")),
        tr(ui, "Letters and digits cannot be used. F13 and up, and navigation, media and lock keys, do not work on every computer.").to_owned(),
    ];
    if let Some(installed) = installed {
        let text = format!("In use now: {} ({})", installed.chord, installed.driver);
        lines.push(tr_text(ui, &text));
    } else if let HotkeyCapability::FallbackRisk { planned_driver, .. }
    | HotkeyCapability::Installable { planned_driver } = capability
    {
        lines.push(tr_text(ui, &format!("Method: {planned_driver}")));
    }
    if let HotkeyCapability::FallbackRisk {
        reason: Some(reason),
        ..
    } = capability
    {
        lines.push(reason.clone());
    }
    lines.join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(value: &str, capability: HotkeyCapability, in_use: Option<&str>) -> (Tone, String) {
        let installed = in_use.map(|chord| InstalledHotkeyStatus {
            chord: chord.to_owned(),
            driver: "driver".to_owned(),
        });
        shortcut_status(value, &capability, installed.as_ref())
    }

    fn installable() -> HotkeyCapability {
        HotkeyCapability::Installable {
            planned_driver: "driver".to_owned(),
        }
    }

    fn risky() -> HotkeyCapability {
        HotkeyCapability::FallbackRisk {
            planned_driver: "driver".to_owned(),
            reason: None,
        }
    }

    #[test]
    fn a_usable_shortcut_says_whether_it_is_in_use() {
        for (value, in_use, tone, text) in [
            ("f9", None, Tone::Ok, "This shortcut can be used."),
            ("ctrl + f9", Some("ctrl+f9"), Tone::Ok, "is in use"),
            ("f10", Some("f9"), Tone::Info, "Save settings"),
        ] {
            let (actual, message) = status(value, installable(), in_use);
            assert_eq!(actual, tone, "{value} {in_use:?}");
            assert!(message.contains(text), "{message}");
        }
    }

    #[test]
    fn a_shortcut_that_may_fail_is_a_warning_even_when_in_use() {
        for in_use in [None, Some("ctrl_r")] {
            let (tone, message) = status("ctrl_r", risky(), in_use);
            assert_eq!(tone, Tone::Warning);
            assert!(message.contains("Test it below"), "{message}");
        }
        // Until it is saved, the running dictation uses the other shortcut.
        assert_eq!(status("ctrl_r", risky(), Some("f9")).0, Tone::Info);
    }

    #[test]
    fn a_shortcut_that_cannot_be_used_says_why() {
        for (capability, text) in [
            (HotkeyCapability::Invalid(HotkeyError::Empty), "Choose"),
            (
                HotkeyCapability::Invalid(HotkeyError::UnknownToken("å".to_owned())),
                "\"å\"",
            ),
            (
                HotkeyCapability::Unsupported("no listener".to_owned()),
                "no listener",
            ),
        ] {
            let (tone, message) = status("x", capability, Some("x"));
            assert_eq!(tone, Tone::Warning);
            assert!(message.contains(text), "{message}");
        }
    }
}
