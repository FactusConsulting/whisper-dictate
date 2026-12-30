use super::*;

pub(in crate::ui) const INSERT_OPTIONS: &[(&str, &str)] = &[
    ("auto", "Automatic"),
    ("type", "Typing"),
    ("paste", "Pasting"),
    ("print", "Only print it (no inserting)"),
];
const SPOKEN_PUNCTUATION_OPTIONS: &[(&str, &str)] = &[
    ("off", "Off"),
    ("en", "English"),
    ("da", "Danish"),
    ("both", "English and Danish"),
];

impl WhisperDictateApp {
    pub(in crate::ui) fn output_tab(&mut self, ui: &mut egui::Ui) {
        let palette = ui_palette(&self.settings.ui_theme);
        let mode = SettingsMode::from_raw(&self.settings.ui_settings_mode);
        ui.heading(tr(ui, "Output"));
        ui.add_space(8.0);
        self.session_panel(ui, palette);
        ui.add_space(14.0);
        ui.separator();
        ui.add_space(8.0);
        let language = self.settings.ui_language.clone();
        settings_grid("output_settings")
            .show(ui, |ui| {
                if setting_visible(mode, "inject_mode") {
                    combo_help_labeled(
                        ui,
                        "Insert text by",
                        &mut self.settings.inject_mode,
                        INSERT_OPTIONS,
                        "How the text gets into the program you are using. Automatic picks the safest way.",
                    );
                }
                if setting_visible(mode, "format_commands") {
                    combo_help_labeled(
                        ui,
                        "Spoken punctuation",
                        &mut self.settings.format_commands,
                        SPOKEN_PUNCTUATION_OPTIONS,
                        "Say for example \"comma\" or \"new line\" to insert it.",
                    );
                }
                if setting_visible(mode, "command_hook") {
                    let command_hook_before = self.settings.command_hook.clone();
                    text_help(
                        ui,
                        "Run a command",
                        &mut self.settings.command_hook,
                        "A command that runs after each dictation. Leave it empty for none.",
                    );
                    let command_hook_after = self.settings.command_hook.clone();
                    self.record_nullable_text_edit(
                        "command_hook",
                        &command_hook_before,
                        &command_hook_after,
                    );
                }
                if !self.settings.command_hook.trim().is_empty()
                    && setting_visible(mode, "command_hook_timeout_ms")
                {
                    numeric_help(
                        ui,
                        &language,
                        "command_hook_timeout_ms",
                        "Longest time for the command (ms)",
                        &mut self.settings.command_hook_timeout_ms,
                        "How long the command may run before it is stopped.",
                    );
                }
                if setting_visible(mode, "history_enabled") {
                    checkbox_help(
                        ui,
                        "Save history",
                        &mut self.settings.history_enabled,
                        "Keeps your dictations on this computer, so you can see and copy them and get suggestions for the dictionary.",
                    );
                }
                if self.settings.history_enabled && setting_visible(mode, "history_jsonl") {
                    let history_jsonl_before = self.settings.history_jsonl.clone();
                    text_help(
                        ui,
                        "History file",
                        &mut self.settings.history_jsonl,
                        "Where the history is saved. Leave it empty for the usual place.",
                    );
                    let history_jsonl_after = self.settings.history_jsonl.clone();
                    self.record_nullable_text_edit(
                        "history_jsonl",
                        &history_jsonl_before,
                        &history_jsonl_after,
                    );
                }
                if self.settings.history_enabled && setting_visible(mode, "history_max_entries") {
                    numeric_help(ui, &language, "history_max_entries", "Dictations to keep", &mut self.settings.history_max_entries,
                        "0 keeps everything. Otherwise the newest are kept, with a backup of the previous file. Do not use the same file for metrics.");
                }
            });
        if setting_visible(mode, "history_enabled") {
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button(tr(ui, "Preview history")).clicked() {
                    self.preview_history();
                }
                if ui.button(tr(ui, "Open history")).clicked() {
                    self.open_history();
                }
            });
            if !self.history_preview.is_empty() {
                ui.label(tr(ui, "History preview"));
                let response = ui.add(
                    egui::TextEdit::multiline(&mut self.history_preview)
                        .font(egui::TextStyle::Monospace)
                        .desired_rows(8)
                        .desired_width(f32::INFINITY)
                        .interactive(false),
                );
                // The settings body lives in a vertical ScrollArea, so a freshly
                // loaded preview renders below the fold and the click reads as
                // "did nothing". Scroll the preview into view on the frame it
                // loads, then clear the one-shot flag (mirrors
                // `runtime_log_scroll_to_bottom`).
                if self.scroll_to_history_preview {
                    response.scroll_to_me(Some(egui::Align::Center));
                    self.scroll_to_history_preview = false;
                }
            }
        }
    }
}
