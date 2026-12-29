//! The Shortcuts page: every keyboard shortcut, starting with the one for
//! dictation. Read-aloud is here because a shortcut is what starts it.

use super::*;

#[cfg(windows)]
fn windows_shortcut_row(
    ui: &mut egui::Ui,
    palette: UiPalette,
    label: &str,
    shortcut: &mut String,
    help: &str,
    validate: impl FnOnce(&str) -> Result<(), String>,
) {
    text_help_short(ui, label, shortcut, help);
    if shortcut.trim().is_empty() {
        return;
    }
    let (message, color) = match validate(shortcut) {
        Ok(()) => ("Shortcut syntax is valid".to_owned(), palette.ok_text),
        Err(error) => (error, palette.warn_text),
    };
    ui.label("");
    ui.label(egui::RichText::new(tr_text(ui, &message)).color(color));
    ui.end_row();
}

impl WhisperDictateApp {
    pub(in crate::ui) fn shortcuts_tab(&mut self, ui: &mut egui::Ui) {
        let palette = ui_palette(&self.settings.ui_theme);
        let mode = SettingsMode::from_raw(&self.settings.ui_settings_mode);
        ui.heading(tr(ui, "Shortcuts"));
        ui.add_space(6.0);
        self.dictation_shortcut_group(ui, palette, mode);
        ui.add_space(6.0);
        self.read_selection_group(ui, palette);
        #[cfg(windows)]
        if setting_visible(mode, "copy_last_hotkey") {
            ui.add_space(6.0);
            let heading = tr(ui, "Other shortcuts");
            scope_group(ui, palette, heading, "other_shortcuts", |ui| {
                self.windows_shortcut_rows(ui, mode, palette);
            });
        }
    }

    fn dictation_shortcut_group(
        &mut self,
        ui: &mut egui::Ui,
        palette: UiPalette,
        mode: SettingsMode,
    ) {
        let heading = tr(ui, "Dictation");
        scope_group(ui, palette, heading, "dictation_shortcut", |ui| {
            if setting_visible(mode, "key") {
                shortcut_field(
                    ui,
                    palette,
                    "Dictation shortcut",
                    &mut self.settings.key,
                    "The key or keys you hold down while you speak. Put '+' between keys, for example ctrl+f9.",
                    self.installed_hotkey.as_ref(),
                );
                ui.label("");
                ui.vertical(|ui| self.shortcut_tools(ui, palette));
                ui.end_row();
            }
            self.toggle_mode_row(ui, mode);
        });
    }

    /// Choose the shortcut by pressing it, or test it. Only one of the two
    /// can be in progress.
    fn shortcut_tools(&mut self, ui: &mut egui::Ui, palette: UiPalette) {
        if self.hotkey_verification_session.is_some() {
            self.hotkey_test_progress(ui, palette);
            return;
        }
        match self.hotkey_capture.clone() {
            HotkeyCaptureState::Idle => {
                self.shortcut_tool_buttons(ui, palette);
                self.hotkey_test_result(ui, palette);
            }
            HotkeyCaptureState::Listening { .. } => {
                let text = tr(ui, "Listening - press and release the complete shortcut");
                ui.label(
                    egui::RichText::new(text)
                        .strong()
                        .color(palette.accent_blue),
                );
                if ui.button(tr(ui, "Cancel")).clicked() {
                    self.cancel_hotkey_capture();
                }
            }
            HotkeyCaptureState::Pending(chord) => {
                ui.label(tr_text(ui, &format!("Captured: {chord}")));
                ui.horizontal(|ui| {
                    if ui.button(tr(ui, "Apply")).clicked() {
                        self.apply_captured_hotkey(&chord);
                    }
                    if ui.button(tr(ui, "Cancel")).clicked() {
                        self.cancel_hotkey_capture();
                    }
                });
            }
        }
    }

    fn shortcut_tool_buttons(&mut self, ui: &mut egui::Ui, palette: UiPalette) {
        let stopped = self.runtime_state == RuntimeState::Stopped;
        let can_test = self.can_start_hotkey_test();
        ui.horizontal_wrapped(|ui| {
            let capture = egui::Button::new(tr(ui, "Capture shortcut"));
            if ui
                .add_enabled(stopped, capture)
                .on_hover_text(tr(
                    ui,
                    "Choose the shortcut by pressing it instead of typing it.",
                ))
                .clicked()
            {
                self.start_hotkey_capture();
            }
            let test = egui::Button::new(tr(ui, "Test shortcut"));
            if ui
                .add_enabled(can_test, test)
                .on_hover_text(tr(ui, "Checks that the shortcut works both here and in other programs. Nothing is recorded."))
                .clicked()
            {
                self.start_hotkey_verification(ui.ctx());
            }
        });
        let (note, color) = if !stopped {
            (
                "Stop dictation to capture or test the shortcut.",
                palette.warn_text,
            )
        } else if !crate::platform::foreground_window::focus_attribution_available() {
            (
                "The shortcut cannot be tested on this desktop.",
                palette.text_muted,
            )
        } else {
            (
                "Press the shortcut instead of typing it, or test that it works here and in other programs.",
                palette.text_muted,
            )
        };
        ui.label(egui::RichText::new(tr(ui, note)).color(color));
    }

    fn cancel_hotkey_capture(&mut self) {
        self.hotkey_capture.cancel();
        self.settings_status.clear();
    }

    pub(in crate::ui) fn start_hotkey_capture(&mut self) {
        if self.runtime_state != RuntimeState::Stopped {
            self.settings_status = "Stop the runtime before capturing a shortcut.".to_owned();
            return;
        }
        if self.hotkey_verification_session.is_some() {
            self.settings_status =
                "Stop the guided shortcut test before capturing a new shortcut.".to_owned();
            return;
        }
        self.hotkey_capture.start();
        self.settings_status = "Press and release the complete shortcut.".to_owned();
    }

    pub(in crate::ui) fn apply_captured_hotkey(&mut self, chord: &str) {
        if validate_hotkey(chord).is_valid() {
            self.settings.key = chord.to_owned();
            self.hotkey_capture.apply_pending();
            self.settings_status = format!("Shortcut set to {chord}. Save settings to persist it.");
        } else {
            self.settings_status =
                "The captured shortcut is not supported by this build.".to_owned();
            self.hotkey_capture.cancel();
        }
    }

    /// The "Toggle mode" row (`toggle_mode`; advanced).
    fn toggle_mode_row(&mut self, ui: &mut egui::Ui, mode: SettingsMode) {
        if !setting_visible(mode, "toggle_mode") {
            return;
        }
        checkbox_help(
            ui,
            "Press to start, press to stop",
            &mut self.settings.toggle_mode,
            "Press the shortcut once to start recording and once more to stop, instead of holding it.",
        );
    }

    #[cfg(windows)]
    fn windows_shortcut_rows(&mut self, ui: &mut egui::Ui, mode: SettingsMode, palette: UiPalette) {
        let settings = &mut self.settings;
        if setting_visible(mode, "copy_last_hotkey") {
            windows_shortcut_row(
                ui,
                palette,
                "Copy last shortcut",
                &mut settings.copy_last_hotkey,
                "Optional Windows shortcut, such as ctrl+shift+f8. Copies the most recent local-history transcript without starting dictation. Leave blank to disable; restart the runtime after changing it.",
                |shortcut| validate_copy_last_hotkey(shortcut, &settings.key, &settings.paste_last_hotkey),
            );
        }
        if setting_visible(mode, "paste_last_hotkey") {
            windows_shortcut_row(
                ui,
                palette,
                "Paste last shortcut",
                &mut settings.paste_last_hotkey,
                "Optional Windows shortcut, such as ctrl+shift+f9. Re-injects the most recent local-history transcript into the focused window, including transcripts whose original injection failed. Leave blank to disable; restart the runtime after changing it.",
                |shortcut| validate_paste_last_hotkey(shortcut, &settings.key, &settings.copy_last_hotkey),
            );
        }
        if setting_visible(mode, "cycle_mode_hotkey") {
            windows_shortcut_row(
                ui,
                palette,
                "Cycle mode shortcut",
                &mut settings.cycle_mode_hotkey,
                "Optional Windows shortcut, such as ctrl+shift+f10. Rotates the post-processing mode through raw, clean, prompt, terminal, slack, email, and bullets, saves it, and reports the new mode on the runtime log. Leave blank to disable; restart the runtime after changing it.",
                |shortcut| validate_mode_hotkey(shortcut, &settings.key, "cycle mode"),
            );
        }
        if setting_visible(mode, "raw_mode_hotkey") {
            windows_shortcut_row(
                ui,
                palette,
                "Raw mode shortcut",
                &mut settings.raw_mode_hotkey,
                "Optional Windows shortcut, such as ctrl+shift+f11. Switches the post-processing mode to raw, saves it, and reports the change on the runtime log. Leave blank to disable; restart the runtime after changing it.",
                |shortcut| validate_mode_hotkey(shortcut, &settings.key, "raw mode"),
            );
        }
        if setting_visible(mode, "clean_mode_hotkey") {
            windows_shortcut_row(
                ui,
                palette,
                "Clean mode shortcut",
                &mut settings.clean_mode_hotkey,
                "Optional Windows shortcut, such as ctrl+shift+f6. Switches the post-processing mode to clean, saves it, and reports the change on the runtime log. Leave blank to disable; restart the runtime after changing it.",
                |shortcut| validate_mode_hotkey(shortcut, &settings.key, "clean mode"),
            );
        }
    }
}
