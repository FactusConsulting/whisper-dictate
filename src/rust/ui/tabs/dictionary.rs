use super::*;

impl WhisperDictateApp {
    pub(in crate::ui) fn dictionary_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading(tr(ui, "Dictionary"));
        ui.horizontal(|ui| {
            if ui.button(tr(ui, "Create file")).clicked() {
                self.ensure_dictionary();
            }
            if ui.button(tr(ui, "Open")).clicked() {
                self.open_dictionary();
            }
            if ui.button(tr(ui, "Preview")).clicked() {
                self.preview_dictionary();
            }
        });
        let language = self.settings.ui_language.clone();
        settings_grid("dictionary_settings")
            .show(ui, |ui| {
                checkbox_help(
                    ui,
                    "Use the dictionary",
                    &mut self.settings.dictionary_enabled,
                    "Uses the words in the dictionary to improve recognition, and makes its replacements in the text.",
                );
                if !self.settings.dictionary_enabled {
                    return;
                }
                let dictionary_before = self.settings.dictionary.clone();
                text_help(
                    ui,
                    "Dictionary file",
                    &mut self.settings.dictionary,
                    "JSON file with words and fixed replacements.",
                );
                let dictionary_after = self.settings.dictionary.clone();
                self.record_nullable_text_edit(
                    "dictionary",
                    &dictionary_before,
                    &dictionary_after,
                );
                numeric_help(
                    ui,
                    &language,
                    "dictionary_max_terms",
                    "Most words to send",
                    &mut self.settings.dictionary_max_terms,
                    "How many words from the dictionary are sent to the model at most.",
                );
                numeric_help(
                    ui,
                    &language,
                    "dictionary_prompt_chars",
                    "Most characters to send",
                    &mut self.settings.dictionary_prompt_chars,
                    "How many characters the words may take up, so they do not affect the model too much.",
                );
            });
        self.initial_prompt_field(ui);
        if !self.dictionary_preview.is_empty() {
            ui.label(tr(ui, "What is sent to the model"));
            ui.add(
                egui::TextEdit::multiline(&mut self.dictionary_preview)
                    .font(egui::TextStyle::Monospace)
                    .desired_rows(8)
                    .desired_width(f32::INFINITY)
                    .interactive(false),
            );
        }
    }

    /// Free-text hints work with or without the dictionary.
    fn initial_prompt_field(&mut self, ui: &mut egui::Ui) {
        const HELP: &str = "Names, terms and context that help recognition, for example: Meeting about Kubernetes with Søren and Aarhus Kommune. Keep it short. Local Whisper and cloud models both use it, together with the dictionary terms.";
        ui.add_space(12.0);
        let show_help = label_with_help(ui, "Words and context", HELP);
        inline_help(ui, show_help, HELP);
        let before = self.settings.initial_prompt.clone();
        ui.add(
            egui::TextEdit::multiline(&mut self.settings.initial_prompt)
                .desired_rows(4)
                .desired_width(f32::INFINITY),
        );
        let after = self.settings.initial_prompt.clone();
        self.record_nullable_text_edit("initial_prompt", &before, &after);
        ui.add_space(8.0);
    }
}
