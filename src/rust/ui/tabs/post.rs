pub(super) const GROQ_POST_MODEL_HELP: &str = "Groq chat model used for the optional final text cleanup pass. Choose the recommended fast cleanup model or the heavier highest-quality model. STT Whisper models are not listed here because they transcribe audio, not text.";
use super::*;

impl WhisperDictateApp {
    /// The Post-processing tab. `post_mode` is the on/off choice: `raw` is
    /// shown as "Off", and nothing else applies until another choice is made.
    /// The provider is never picked automatically, because a cloud provider
    /// receives the dictated text.
    pub(in crate::ui) fn post_processing_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading(tr(ui, "Post-processing"));
        let mode = SettingsMode::from_raw(&self.settings.ui_settings_mode);
        let previous_post_provider = PostProvider::from_settings(&self.settings);
        let language = self.settings.ui_language.clone();
        settings_grid("post_processing_settings")
            .show(ui, |ui| {
                if setting_visible(mode, "post_mode") {
                    combo_help_labeled(
                        ui,
                        "Rewrite text",
                        &mut self.settings.post_mode,
                        POST_MODE_OPTIONS,
                        "What a language model does with your dictation before it is inserted. Clean up fixes punctuation, casing and obvious mistakes. The other choices also format the text for where you use it.",
                    );
                }
                if matches!(self.settings.post_mode.trim(), "" | "raw") {
                    return;
                }
                if setting_visible(mode, "post_processor") {
                    combo_help_labeled(
                        ui,
                        "Provider",
                        &mut self.settings.post_processor,
                        POST_PROCESSOR_OPTIONS,
                        "Local Ollama runs on the server you configure. OpenAI and Groq receive the dictated text.",
                    );
                }
                if self.settings.post_processor == "none" {
                    ui.label("");
                    let notice = egui::RichText::new(tr(ui, "Choose a provider. Until then your text is inserted unchanged.")).color(ui.visuals().warn_fg_color);
                    wrapped(ui, notice);
                    ui.end_row();
                    return;
                }
                // Redaction applies only to text sent to a cloud processor.
                let redaction_applies = self.settings.post_processor != "ollama";
                if setting_visible(mode, "post_model") {
                    self.post_model_field(ui);
                }
                let post_redact_terms_before = self.settings.post_redact_terms.clone();
                if setting_visible(mode, "post_base_url") {
                    text_enabled(
                        ui,
                        true,
                        "Post base URL",
                        &mut self.settings.post_base_url,
                        "Base URL for the post-processing provider. Ollama normally uses http://localhost:11434; Groq/OpenAI use OpenAI-compatible HTTPS endpoints.",
                    );
                }
                if setting_visible(mode, "post_timeout_ms") {
                    numeric_enabled(
                        ui,
                        &language,
                        true,
                        "post_timeout_ms",
                        "Post timeout ms",
                        &mut self.settings.post_timeout_ms,
                        "Base (floor) time for post-processing. The effective timeout scales with the transcript length (longer text gets more time) up to a 30-second ceiling, then falls back to the uncleaned text.",
                    );
                }
                if setting_visible(mode, "post_max_input_chars") {
                    numeric_enabled(
                        ui,
                        &language,
                        true,
                        "post_max_input_chars",
                        "Post max input chars",
                        &mut self.settings.post_max_input_chars,
                        "Maximum transcript length sent to the post-processor.",
                    );
                }
                if setting_visible(mode, "post_max_output_chars") {
                    numeric_enabled(
                        ui,
                        &language,
                        true,
                        "post_max_output_chars",
                        "Post max output chars",
                        &mut self.settings.post_max_output_chars,
                        "Maximum accepted length of post-processed output.",
                    );
                }
                if setting_visible(mode, "post_api_key") {
                    if let Some(provider) = PostProvider::from_settings(&self.settings) {
                        self.post_api_key_section(ui, provider);
                    }
                }
                if redaction_applies && setting_visible(mode, "post_redact") {
                    checkbox_enabled(
                        ui,
                        true,
                        "Cloud redaction",
                        &mut self.settings.post_redact,
                        "Before OpenAI-compatible post-processing, replace sensitive local text with placeholders and restore it afterward when possible.",
                    );
                }
                if redaction_applies
                    && self.settings.post_redact
                    && setting_visible(mode, "post_redact_terms")
                {
                    text_enabled(
                        ui,
                        true,
                        "Redaction terms",
                        &mut self.settings.post_redact_terms,
                        "Comma-separated names or terms to redact before cloud post-processing. Emails, phone numbers and common tokens are detected automatically.",
                    );
                }
                let post_redact_terms_after = self.settings.post_redact_terms.clone();
                self.record_nullable_text_edit(
                    "post_redact_terms",
                    &post_redact_terms_before,
                    &post_redact_terms_after,
                );
            });
        self.apply_post_provider_change(previous_post_provider);
    }

    /// Normalize the post-processing endpoint/model and reload the cached
    /// API key the instant `post_processor` changes to a different provider
    /// — mirrors `set_cloud_provider`'s instant-apply pattern for the STT
    /// side, rather than leaving the endpoint stale until
    /// an explicit Save.
    ///
    /// This matters ESPECIALLY in Simple mode (Opus review P1, 2026-09-16):
    /// `post_base_url` is an Advanced-only row, hidden in Simple, so before
    /// this fix it stayed pointed at the OLD provider's endpoint until Save
    /// — but "Save post API key" and "Test post API" (both reachable from
    /// the Simple-visible key block) fire immediately. Changing Post
    /// processor from openai to groq (the two rows Simple DOES show) and
    /// clicking "Test post API" sent the newly pasted Groq key straight to
    /// `api.openai.com`. `normalize_postprocessor_settings` forces
    /// `post_base_url`/`post_model` onto the new provider's own values for
    /// groq/openai (a hosted provider has exactly one valid endpoint, so
    /// there is nothing user-managed to preserve there — unlike `ollama`,
    /// whose self-hosted URL the same function already leaves untouched
    /// unless it still holds an old hosted default), so the request the key
    /// actually goes to always matches the provider the picker shows.
    pub(in crate::ui) fn apply_post_provider_change(
        &mut self,
        previous_post_provider: Option<PostProvider>,
    ) {
        if PostProvider::from_settings(&self.settings) == previous_post_provider {
            return;
        }
        self.normalize_postprocessor_settings();
        self.reload_post_api_key();
    }

    fn post_model_field(&mut self, ui: &mut egui::Ui) {
        match self.settings.post_processor.as_str() {
            "groq" => combo_enabled_labeled(
                ui,
                true,
                "Post model",
                &mut self.settings.post_model,
                GROQ_POST_MODELS,
                GROQ_POST_MODEL_HELP,
            ),
            "openai" => combo_enabled(
                ui,
                true,
                "Post model",
                &mut self.settings.post_model,
                OPENAI_POST_MODELS,
                "OpenAI chat model used for the optional final text cleanup pass.",
            ),
            _ => text_enabled(
                ui,
                true,
                "Post model",
                &mut self.settings.post_model,
                "Model name for post-processing, for example an Ollama model.",
            ),
        }
    }

    fn post_api_key_section(&mut self, ui: &mut egui::Ui, provider: PostProvider) {
        password_enabled(
            ui,
            true,
            "Post API key",
            &mut self.post_api_key_input,
            &mut self.post_api_key_reveal_until,
            "Optional separate API key for cloud post-processing. Stored in the OS credential store as VOICEPI_POST_API_KEY. If empty, the worker falls back to the speech recognition key when available.",
        );
        ui.label("");
        ui.horizontal_wrapped(|ui| {
            if ui
                .button(tr(ui, "Save post API key"))
                .on_hover_text(tr(ui, "Stores only the post-processing API key in the OS credential store."))
                .clicked()
            {
                self.save_post_api_key_now();
            }
            if ui
                .button(tr(ui, "Test post API"))
                .on_hover_text(tr(ui, "Sends a tiny chat-completions request to the selected post-processing provider and model."))
                .clicked()
            {
                self.run_post_api_check();
            }
            self.test_post_api_indicator(ui);
            if provider == PostProvider::Groq
                && ui
                    .link(tr(ui, "Open Groq API keys"))
                    .on_hover_text(tr(ui, "Open the Groq API key page."))
                    .clicked()
            {
                self.open_groq_keys_page(provider);
            }
        });
        ui.end_row();
        ui.label("");
        let key_help = if self.saved_post_api_key_input.trim().is_empty() {
            "Optional separate post-processing key. Leave empty to reuse the speech recognition key when available."
        } else {
            "Saved post-processing key loaded. Edit and save to replace it, or clear the field and save to remove it."
        };
        wrapped(ui, tr(ui, key_help)).on_hover_text(
            tr(ui, "Post-processing API keys are stored in the platform credential store when possible. If that fails, the app reports the fallback location in the runtime log."),
        );
        ui.end_row();
    }

    /// Render the inline ✓/✗/testing indicator next to "Test post API" from the
    /// stored `post_api_key_status` and whether the post-API check is in flight.
    /// Delegates to the shared `render_api_check_indicator` shell.
    fn test_post_api_indicator(&self, ui: &mut egui::Ui) {
        let palette = ui_palette(&self.settings.ui_theme);
        let in_flight = self.background_task_label == Some("post API check");
        render_api_check_indicator(ui, &self.post_api_key_status, in_flight, palette);
    }

    fn open_groq_keys_page(&mut self, provider: PostProvider) {
        match open_url(provider.key_url()) {
            Ok(()) => {
                self.post_api_key_status = "Opened Groq API keys page.".to_owned();
            }
            Err(err) => {
                self.post_api_key_status = format!("Could not open Groq API keys page: {err}");
            }
        }
    }
}
