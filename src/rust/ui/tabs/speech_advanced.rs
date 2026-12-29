//! Speech tab rows that are advanced-only (hidden in Simple settings mode).
//! Split out of `speech.rs` — already the largest tab file, and told to stay
//! that way — so wiring the Simple/Advanced gate into it doesn't grow it
//! further: each helper here decides its own visibility via
//! [`setting_visible`], so `core_tab` just calls it unconditionally.

use super::*;

impl WhisperDictateApp {
    /// The "Device" row in the Speech → General group (`device`; advanced
    /// see the schema change in settings_schema.json for #settings-simple-mode).
    pub(in crate::ui) fn speech_device_row(
        &mut self,
        ui: &mut egui::Ui,
        mode: SettingsMode,
        available: bool,
    ) {
        if !available || !setting_visible(mode, "device") {
            return;
        }
        let devices = local_speech_devices();
        combo_help_short(
            ui,
            "Device",
            &mut self.settings.device,
            devices,
            "GPU device for local speech recognition. Auto selects a compatible GPU. CPU inference is not supported.",
        );
    }

    /// The "Linux keyboard layout" row (`xkb_layout`; advanced, non-Windows
    /// only).
    pub(in crate::ui) fn speech_xkb_layout_row(&mut self, ui: &mut egui::Ui, mode: SettingsMode) {
        if cfg!(windows) || !setting_visible(mode, "xkb_layout") {
            return;
        }
        if let Some(selected) = combo_help_labeled_short_selection(
            ui,
            "Linux keyboard layout",
            &mut self.settings.xkb_layout,
            &[
                ("", "Auto"),
                ("dk", "Danish"),
                ("no", "Norwegian"),
                ("se", "Swedish"),
                ("de", "German"),
                ("pt", "Portuguese"),
                ("br", "Brazilian"),
                ("us", "US English"),
            ],
            "Wayland ydotool/XKB layout used for direct text injection on Linux. Auto detects GNOME layout when possible.",
        ) {
            self.record_nullable_selection("xkb_layout", &selected);
        }
    }

    /// A small note explaining why the cloud provider/model pickers above are
    /// greyed out: Local-only mode blocks cloud/BYOK backends at the runtime
    /// level (see `crate::privacy`), but the `local_only` toggle itself lives
    /// in System → Integration, which Simple mode hides — without this note a
    /// Simple-mode user has no way to discover why Start fails.
    ///
    /// Gated on [`WhisperDictateApp::desired_local_only`] (the same
    /// effective-state helper `local_only_enabled`/`local_only_change_pending`
    /// use), NOT the raw `self.settings.local_only` field: local-only can
    /// also come from an
    /// ambient `VOICEPI_LOCAL_ONLY` environment override with NO `local_only`
    /// key in config.json at all, in which case `self.settings.local_only`
    /// stays `false` even though the runtime and `desired_local_only` both
    /// already treat cloud STT as blocked — the note would be silently
    /// suppressed in exactly the case a Simple-mode user (who cannot see the
    /// Integration toggle either way) needs it most. The remedy text is also
    /// worded for the actual source of the block — see
    /// [`local_only_blocks_cloud_note_text`].
    pub(in crate::ui) fn local_only_blocks_cloud_note(
        &self,
        ui: &mut egui::Ui,
        palette: UiPalette,
        mode: SettingsMode,
        backend: SttBackendMode,
    ) {
        let local_only = self.desired_local_only();
        if !local_only_blocks_cloud_note_visible(mode, backend, local_only) {
            return;
        }
        ui.label("");
        ui.label(
            egui::RichText::new(tr(
                ui,
                local_only_blocks_cloud_note_text(self.local_only_ambient_env_override()),
            ))
            .color(palette.warn_text),
        );
        ui.end_row();
    }
}

fn local_speech_devices() -> &'static [&'static str] {
    use crate::whisper::device_options::{DEVICE_AUTO, DEVICE_VULKAN};
    &[DEVICE_AUTO, DEVICE_VULKAN]
}

/// Whether the local-only-blocks-cloud note should render: Simple mode, a
/// cloud backend selected, and `local_only` actually on. Pure so the decision
/// is unit-testable without an egui context.
pub(in crate::ui) fn local_only_blocks_cloud_note_visible(
    mode: SettingsMode,
    backend: SttBackendMode,
    local_only: bool,
) -> bool {
    mode == SettingsMode::Simple && backend == SttBackendMode::Cloud && local_only
}

/// The remedy text for [`WhisperDictateApp::local_only_blocks_cloud_note`],
/// worded for the actual SOURCE of the block: when an
/// ambient `VOICEPI_LOCAL_ONLY` environment override is active, pointing the
/// user at Advanced -> System -> Integration is actively wrong advice — that
/// toggle only edits the persisted `local_only` setting, it cannot clear an
/// environment variable, so following it would leave the user just as
/// blocked with no idea why. Pure so the two wordings are unit-testable
/// without an egui context; `ambient_env_override` takes priority whenever
/// it's true, since in that case the Settings toggle would not fix anything
/// regardless of the persisted setting's own value.
pub(in crate::ui) fn local_only_blocks_cloud_note_text(ambient_env_override: bool) -> &'static str {
    if ambient_env_override {
        "Local-only mode blocks cloud speech recognition (set by the VOICEPI_LOCAL_ONLY \
         environment variable). Unset or clear VOICEPI_LOCAL_ONLY in your environment, then \
         restart, to disable it."
    } else {
        "Local-only mode blocks cloud speech recognition. Switch to Advanced (top of the \
         sidebar), then System → Integration, to disable it."
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_speech_device_picker_only_offers_gpu_routes() {
        assert_eq!(local_speech_devices(), &["auto", "vulkan"]);
    }

    #[test]
    fn local_only_note_visible_only_when_simple_cloud_and_blocked() {
        assert!(local_only_blocks_cloud_note_visible(
            SettingsMode::Simple,
            SttBackendMode::Cloud,
            true,
        ));
        assert!(!local_only_blocks_cloud_note_visible(
            SettingsMode::Simple,
            SttBackendMode::Cloud,
            false,
        ));
        assert!(!local_only_blocks_cloud_note_visible(
            SettingsMode::Simple,
            SttBackendMode::Whisper,
            true,
        ));
        assert!(!local_only_blocks_cloud_note_visible(
            SettingsMode::Advanced,
            SttBackendMode::Cloud,
            true,
        ));
    }

    /// The remedy text must name the actual source of
    /// the block, since the Settings-toggle instruction is actively wrong
    /// (and unreachable in Simple mode either way) when the block comes from
    /// the environment instead.
    #[test]
    fn note_text_names_the_actual_source_of_the_block() {
        let from_env = local_only_blocks_cloud_note_text(true);
        assert!(
            from_env.contains("VOICEPI_LOCAL_ONLY"),
            "env-sourced block must name VOICEPI_LOCAL_ONLY, got: {from_env}"
        );
        assert!(
            !from_env.contains("System"),
            "env-sourced block must not point at the Integration setting, got: {from_env}"
        );

        let from_setting = local_only_blocks_cloud_note_text(false);
        assert!(
            from_setting.contains("System"),
            "setting-sourced block must still point at System -> Integration, got: {from_setting}"
        );
        assert!(
            !from_setting.contains("VOICEPI_LOCAL_ONLY"),
            "setting-sourced block must not mention the env var, got: {from_setting}"
        );
    }
}
