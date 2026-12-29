//! Speech routes are pending form edits. An online choice (including a
//! switch to streaming) is not applied until the user accepts the disclosure.

use super::*;
use crate::cloud_api::OPENAI_LIVE_MODEL;

#[derive(Clone, Copy)]
struct OnlineChoice {
    provider: CloudProvider,
    model: &'static str,
}

impl OnlineChoice {
    fn notice(self) -> &'static str {
        match self.provider {
            CloudProvider::OpenAi if self.model == OPENAI_LIVE_MODEL =>
                "OpenAI Live streams microphone audio while you speak, even if you later cancel. OpenAI charges for streaming audio. Partial text is shown only as a preview.",
            CloudProvider::OpenAi =>
                "OpenAI Accurate sends recorded audio to OpenAI after you finish speaking. OpenAI charges for transcription.",
            CloudProvider::Groq =>
                "Dictation sends recorded audio to Groq after you finish speaking. Provider charges may apply.",
            CloudProvider::Custom =>
                "Dictation sends recorded audio to the server you configure. Only a server on this computer keeps audio on this computer. Use a trusted endpoint. Provider charges may apply.",
        }
    }
}

const LANGUAGES: &[(&str, &str)] = &[
    ("", "Auto"),
    ("da", "Danish"),
    ("en", "English"),
    ("de", "German"),
    ("fr", "French"),
    ("sv", "Swedish"),
    ("nb", "Norwegian"),
    ("nl", "Dutch"),
    ("es", "Spanish"),
    ("it", "Italian"),
    ("da,en", "Danish + English"),
];

impl WhisperDictateApp {
    pub(super) fn speech_languages(&self) -> &'static [(&'static str, &'static str)] {
        if self.supports_openai_hints() {
            LANGUAGES
        } else {
            &LANGUAGES[..LANGUAGES.len() - 1]
        }
    }

    pub(in crate::ui) fn speech_remote_blocked(&self) -> bool {
        self.settings.local_only || self.desired_local_only() || self.local_only_enabled()
    }

    pub(super) fn speech_choices(
        &mut self,
        ui: &mut egui::Ui,
        mode: SettingsMode,
        available: bool,
    ) {
        let dialog_id = ui.scope_id().with("speech-online-consent");
        let blocked = self.speech_remote_blocked();
        let mut pending = None;
        egui::Frame::NONE
            .inner_margin(egui::Margin::symmetric(SCOPE_GROUP_INNER_MARGIN_H, 0))
            .show(ui, |ui| {
                settings_grid("speech_engine_selector").show(ui, |ui| {
                    pending = match mode {
                        SettingsMode::Simple => self.simple_speech_choices(ui, available, blocked),
                        SettingsMode::Advanced => self.advanced_speech_choices(ui, available),
                    };
                });
            });
        if let Some(choice) = pending {
            ui.ctx()
                .data_mut(|data| data.insert_temp(dialog_id, choice));
        }
        let Some(choice) = ui
            .ctx()
            .data(|data| data.get_temp::<OnlineChoice>(dialog_id))
        else {
            return;
        };
        let allowed = !blocked || choice.provider == CloudProvider::Custom;
        let dialog = egui::Modal::new(dialog_id).show(ui.ctx(), |ui| {
            ui.set_max_width(440.0);
            ui.heading(tr_text(ui, &format!("Use {} for dictation?", choice.provider.label())));
            ui.label(tr(ui, choice.notice()));
            ui.label(tr(ui, "Prompts and dictionary hints may also be sent. Save your choice before starting dictation."));
            if blocked {
                ui.colored_label(ui.visuals().warn_fg_color, tr(ui, "Local-only mode blocks remote servers."));
            }
            ui.horizontal(|ui| {
                let accept = ui.add_enabled(allowed, egui::Button::new(tr(ui, "Use this provider"))).clicked();
                (accept, ui.button(tr(ui, "Cancel")).clicked())
            }).inner
        });
        let (accept, cancel) = dialog.inner;
        if accept {
            self.set_cloud_provider(choice.provider);
            if !choice.model.is_empty() {
                self.settings.stt_model = choice.model.to_owned();
                self.record_nullable_selection("stt_model", choice.model);
            }
            if mode == SettingsMode::Simple && choice.provider == CloudProvider::Custom {
                self.set_settings_mode(SettingsMode::Advanced);
            }
        }
        if accept || cancel || dialog.should_close() {
            ui.ctx()
                .data_mut(|data| data.remove::<OnlineChoice>(dialog_id));
        }
    }

    fn simple_speech_choices(
        &mut self,
        ui: &mut egui::Ui,
        available: bool,
        blocked: bool,
    ) -> Option<OnlineChoice> {
        let local = SttBackendMode::from_raw(&self.settings.stt_backend) == SttBackendMode::Whisper;
        if available {
            ui.label(tr(ui, "On this computer"));
            ui.horizontal_wrapped(|ui| {
                if std::env::var_os(crate::ui::app::WHISPER_MODEL_PATH_ENV).is_some() {
                    if self.has_external_whisper_model_path()
                        && ui
                            .selectable_label(local, tr(ui, "Whisper – custom file"))
                            .clicked()
                    {
                        self.select_local_whisper();
                    }
                    return;
                }
                let active = self.pending_whisper_model_entry();
                for (language, label) in [(None, "Whisper"), (Some("da"), "Edda – Danish")] {
                    let fits = |entry: &&crate::whisper::model_manager::ModelEntry| {
                        entry.fixed_language == language
                            && self.whisper_model_fits(entry.required_gpu_mib())
                    };
                    let Some(model) = active
                        .filter(fits)
                        .or_else(|| crate::whisper::model_manager::visible_catalog().find(fits))
                    else {
                        continue;
                    };
                    if ui
                        .selectable_label(
                            local && active.is_some_and(|entry| entry.name == model.name),
                            tr(ui, label),
                        )
                        .clicked()
                    {
                        self.select_local_whisper();
                        self.settings.model = model.name.to_owned();
                    }
                }
            });
            ui.end_row();
        }
        self.hviske_model_options(ui, true, true);
        let mut pending = None;
        ui.label(tr(ui, "Online"));
        ui.horizontal_wrapped(|ui| {
            for (provider, model, label) in [
                (CloudProvider::OpenAi, OPENAI_STT_MODEL, "OpenAI – Accurate"),
                (CloudProvider::OpenAi, OPENAI_LIVE_MODEL, "OpenAI – Live"),
                (
                    CloudProvider::Groq,
                    self.preferred_model(CloudProvider::Groq),
                    "Groq",
                ),
            ] {
                let selected = self.settings.stt_backend == "openai"
                    && self.current_cloud_provider() == provider
                    && (self.settings.stt_model == model
                        || (self.settings.stt_model.trim().is_empty()
                            && model == provider.default_model()));
                let choice = OnlineChoice { provider, model };
                if ui
                    .add_enabled(!blocked, egui::Button::selectable(selected, tr(ui, label)))
                    .on_hover_text(tr(ui, choice.notice()))
                    .on_disabled_hover_text(tr(ui, "Local-only mode blocks online dictation."))
                    .clicked()
                    && !selected
                {
                    pending = Some(choice);
                }
            }
        });
        ui.end_row();
        let custom = self.settings.stt_backend == "openai"
            && self.current_cloud_provider() == CloudProvider::Custom
            && self.local_hviske_model().is_none();
        ui.label(tr(ui, "Advanced"));
        if ui
            .selectable_label(custom, tr(ui, "Custom endpoint…"))
            .clicked()
        {
            if custom {
                self.set_settings_mode(SettingsMode::Advanced);
            } else {
                pending = Some(OnlineChoice {
                    provider: CloudProvider::Custom,
                    model: "",
                });
            }
        }
        ui.end_row();
        pending
    }

    fn preferred_model(&self, provider: CloudProvider) -> &'static str {
        provider
            .model_options()
            .iter()
            .copied()
            .find(|model| *model == self.settings.stt_model)
            .unwrap_or_else(|| provider.default_model())
    }

    fn select_local_whisper(&mut self) {
        self.settings.stt_backend = "whisper".to_owned();
        self.reset_unsupported_language();
    }

    fn advanced_speech_choices(
        &mut self,
        ui: &mut egui::Ui,
        available: bool,
    ) -> Option<OnlineChoice> {
        let engines = if available {
            STT_BACKEND_OPTIONS
        } else {
            &STT_BACKEND_OPTIONS[1..]
        };
        let mut engine = self.settings.stt_backend.clone();
        if combo_enabled_labeled_selection(
            ui,
            true,
            "Speech engine",
            &mut engine,
            engines,
            "Use a local Whisper model, an online provider, or your own OpenAI-compatible server.",
        )
        .is_some()
            && engine != self.settings.stt_backend
        {
            if engine == "whisper" {
                self.select_local_whisper();
                return None;
            }
            let provider = self.current_cloud_provider();
            if self.local_hviske_model().is_some() {
                self.set_cloud_provider(provider);
                return None;
            }
            return Some(OnlineChoice {
                provider,
                model: self.preferred_model(provider),
            });
        }
        if SttBackendMode::from_raw(&self.settings.stt_backend) != SttBackendMode::Cloud {
            return None;
        }
        let provider = self.current_cloud_provider();
        let mut provider_id = provider.id().to_owned();
        combo_enabled_labeled_short(
            ui,
            true,
            "Cloud STT provider",
            &mut provider_id,
            CLOUD_PROVIDER_OPTIONS,
            "Use OpenAI, Groq, or a custom server. Local Hviske presets are under Custom.",
        );
        if let Some(selected) =
            CloudProvider::from_raw(&provider_id).filter(|selected| *selected != provider)
        {
            return Some(OnlineChoice {
                provider: selected,
                model: self.preferred_model(selected),
            });
        }
        if provider == CloudProvider::Custom {
            return None;
        }
        let mut model = self.settings.stt_model.clone();
        combo_enabled(ui, true, "Cloud STT model", &mut model, provider.model_options(),
            "GPT-Transcribe sends completed recordings. GPT-Live-Transcribe streams audio while you speak, including cancelled recordings.");
        if model != self.settings.stt_model {
            let model = provider
                .model_options()
                .iter()
                .copied()
                .find(|id| *id == model)?;
            return Some(OnlineChoice { provider, model });
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use crate::ui::{test_support::test_app, AppSettings};

    #[test]
    fn returning_to_whisper_clears_only_the_openai_specific_language_pair() {
        for (original, expected) in [("da,en", ""), ("da", "da"), ("en", "en")] {
            let mut app = test_app(AppSettings {
                stt_backend: "openai".into(),
                stt_provider: "openai".into(),
                stt_model: "gpt-live-transcribe".into(),
                lang: original.into(),
                ..Default::default()
            });
            assert!(app
                .speech_languages()
                .iter()
                .any(|(code, _)| *code == "da,en"));
            app.select_local_whisper();
            assert_eq!(app.settings.lang, expected);
            assert!(!app
                .speech_languages()
                .iter()
                .any(|(code, _)| *code == "da,en"));
        }
    }
}
