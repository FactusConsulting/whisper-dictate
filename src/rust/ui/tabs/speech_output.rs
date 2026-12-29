//! Read selection uses the OpenAI credential, not the dictation provider's key.

use super::*;

impl WhisperDictateApp {
    /// Voice and key are shown once a shortcut turns read-aloud on.
    pub(super) fn read_selection_group(&mut self, ui: &mut egui::Ui, palette: UiPalette) {
        let blocked = self.speech_remote_blocked();
        let heading = tr(ui, "Read selected text aloud");
        scope_group(ui, palette, heading, "read_selection_settings", |ui| {
            text_help_short(
                ui,
                "Read-aloud shortcut",
                &mut self.settings.read_selection_hotkey,
                "Select text in another program and press the shortcut, for example ctrl+alt+r. Press it again to stop. Leave it empty to turn this off.",
            );
            self.read_selection_status(ui, palette, blocked);
            if self.settings.read_selection_hotkey.trim().is_empty() {
                return;
            }
            self.read_selection_voice(ui);
            self.read_selection_key_row(ui);
        });
        self.openai_key_dialog(ui);
    }

    /// One line under the shortcut: a problem, what the last use did, or what
    /// read-aloud costs.
    fn read_selection_status(&self, ui: &mut egui::Ui, palette: UiPalette, blocked: bool) {
        let empty = self.settings.read_selection_hotkey.trim().is_empty();
        let status = self.read_selection.status().filter(|_| !empty);
        let (message, color) = if blocked {
            (
                "Local-only mode is active. No selected text will be sent.".to_owned(),
                palette.warn_text,
            )
        } else if let Err(problem) = read_selection::validate(&self.settings) {
            (problem, palette.warn_text)
        } else if let Some((message, failed)) = status {
            let color = if failed {
                palette.warn_text
            } else {
                palette.text_muted
            };
            (message.to_owned(), color)
        } else {
            (String::new(), palette.text_muted)
        };
        if !message.is_empty() {
            ui.label("");
            wrapped(ui, egui::RichText::new(tr_text(ui, &message)).color(color));
            ui.end_row();
        }
        ui.label("");
        let notice = tr(
            ui,
            "This paid feature sends selected text to OpenAI and plays an AI-generated voice.",
        );
        wrapped(ui, egui::RichText::new(notice).color(palette.text_muted));
        ui.end_row();
    }

    fn read_selection_voice(&mut self, ui: &mut egui::Ui) {
        ui.label(tr(ui, "AI voice"));
        let voice = &mut self.settings.tts_voice;
        egui::ComboBox::from_id_salt("tts_voice")
            .selected_text(voice.as_str())
            .show_ui(ui, |ui| {
                let voices = &config::runtime_settings()
                    .iter()
                    .find(|row| row.key == "tts_voice")
                    .expect("tts_voice is a schema setting")
                    .choices;
                for name in voices {
                    if ui.selectable_label(voice == name, name).clicked() {
                        voice.clone_from(name);
                    }
                }
            });
        ui.end_row();
    }

    fn read_selection_key_row(&mut self, ui: &mut egui::Ui) {
        ui.label(tr(ui, "OpenAI API key"));
        ui.horizontal_wrapped(|ui| {
            let editing_openai = self.current_cloud_provider() == CloudProvider::OpenAi
                && self.stt_api_key_input != self.saved_stt_api_key_input;
            let manage = egui::Button::new(tr(ui, "Manage OpenAI key…"));
            if ui
                .add_enabled(!editing_openai, manage)
                .on_disabled_hover_text(tr(
                    ui,
                    "Save or discard the pending OpenAI dictation key first.",
                ))
                .clicked()
            {
                self.read_selection_key = Some(String::new());
            }
            ui.hyperlink_to(tr(ui, "Get an OpenAI key"), OPENAI_KEYS_URL);
        });
        ui.end_row();
    }

    fn openai_key_dialog(&mut self, ui: &mut egui::Ui) {
        let Some(key) = self.read_selection_key.as_mut() else {
            return;
        };
        let dialog = egui::Modal::new(ui.scope_id().with("read_selection_key")).show(ui.ctx(), |ui| {
            ui.set_max_width(520.0);
            ui.heading(tr(ui, "OpenAI API key"));
            ui.label(tr(ui, "Read selection and OpenAI dictation share this key. Saving it does not switch dictation providers. You can also set OPENAI_API_KEY."));
            settings_grid("openai_key_edit").show(ui, |ui| {
                password_enabled(ui, true, "New key", key, &mut self.read_selection_key_reveal_until,
                    "Replace the saved OpenAI key. Keys are not written to config.json.");
            });
            ui.horizontal_wrapped(|ui| {
                let save = ui.add_enabled(!key.trim().is_empty(), egui::Button::new(tr(ui, "Save OpenAI key"))).clicked();
                (save, ui.button(tr(ui, "Remove saved key")).clicked(), ui.button(tr(ui, "Cancel")).clicked())
            }).inner
        });
        let (save, remove, cancel) = dialog.inner;
        if save || remove {
            if remove {
                key.clear();
            }
            self.save_read_selection_key();
        } else if cancel || dialog.should_close() {
            self.read_selection_key = None;
            self.read_selection_key_reveal_until = None;
        }
    }

    pub(in crate::ui) fn save_read_selection_key(&mut self) {
        let Some(key) = self.read_selection_key.as_deref() else {
            return;
        };
        let provider = CloudProvider::OpenAi;
        match save_stt_api_key(provider, key.trim()) {
            Ok(report) => {
                let mut message = if key.trim().is_empty() {
                    "Removed the saved OpenAI key.".to_owned()
                } else {
                    format!("Saved OpenAI key in {}.", report.status_label())
                };
                self.read_selection_key = None;
                self.read_selection_key_reveal_until = None;
                if self.current_cloud_provider() == provider {
                    self.reload_stt_api_key();
                }
                // The worker holds a credential snapshot. Don't implicitly apply
                // unrelated, unsaved Speech edits by restarting from this dialog.
                if self.supervisor.is_running_or_restarting()
                    && (self.applied_settings.uses_official_openai_stt()
                        || self
                            .pending_runtime_settings
                            .as_ref()
                            .is_some_and(AppSettings::uses_official_openai_stt))
                {
                    message.push_str(" | Restart dictation to apply the OpenAI key change.");
                }
                self.append_runtime_log(format!("[ui] {message} {}", report.log_details()));
                self.settings_status = message;
            }
            Err(err) => {
                self.settings_status = format!("Could not save OpenAI key: {err}");
            }
        }
    }

    #[cfg(any(
        test,
        all(
            feature = "audio-capture",
            feature = "rust-hotkeys",
            any(windows, target_os = "linux")
        )
    ))]
    pub(in crate::ui) fn read_selection_api_key() -> Option<String> {
        let saved = load_secret(CloudProvider::OpenAi.credential_user()).ok()?;
        if !saved.trim().is_empty() {
            return Some(saved);
        }
        // VOICEPI_STT_API_KEY can belong to a different dictation provider.
        std::env::var("OPENAI_API_KEY")
            .ok()
            .map(|value| value.trim().to_owned())
            .filter(|key| !key.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::test_support::{test_app, EnvVarGuard};

    #[test]
    fn changing_shared_key_warns_the_active_provider_even_with_unsaved_local_edits() {
        let _lock = crate::test_env_lock::lock_env();
        let dir = tempfile::tempdir().unwrap();
        let _store = EnvVarGuard::set(
            SECRET_STORE_ENV,
            &dir.path().join("keys.json").to_string_lossy(),
        );
        let _disable = EnvVarGuard::set(DISABLE_OS_KEYRING_ENV, "1");
        let mut app = test_app(AppSettings {
            stt_backend: "openai".into(),
            stt_provider: "openai".into(),
            stt_base_url: OPENAI_STT_BASE_URL.into(),
            ..Default::default()
        });
        app.supervisor.set_running_for_tests();
        app.settings.stt_backend = "whisper".into();
        for key in ["replacement-fixture", ""] {
            app.read_selection_key = Some(key.into());
            app.save_read_selection_key();
            assert!(app.settings_status.contains("Restart dictation"));
            assert!(app.has_unsaved_settings());
            assert!(!app.runtime_log.contains("replacement-fixture"));
        }
        assert!(app.runtime_log.contains("Restart dictation"));
        assert!(!app.runtime_log.contains("[ui] restarting:"));
    }

    #[test]
    fn removing_read_aloud_key_preserves_the_groq_credential() {
        let _lock = crate::test_env_lock::lock_env();
        let dir = tempfile::tempdir().unwrap();
        let _store = EnvVarGuard::set(
            SECRET_STORE_ENV,
            &dir.path().join("keys.json").to_string_lossy(),
        );
        let _disable = EnvVarGuard::set(DISABLE_OS_KEYRING_ENV, "1");
        let _openai = EnvVarGuard::remove("OPENAI_API_KEY");
        let mut app = test_app(AppSettings {
            stt_provider: "groq".into(),
            stt_base_url: GROQ_STT_BASE_URL.into(),
            ..Default::default()
        });
        save_stt_api_key(CloudProvider::Groq, "groq-fixture").unwrap();
        save_stt_api_key(CloudProvider::OpenAi, "speech-fixture").unwrap();
        app.read_selection_key = Some(String::new());
        app.save_read_selection_key();
        assert!(WhisperDictateApp::read_selection_api_key().is_none());
        assert_eq!(
            load_secret(CloudProvider::Groq.credential_user()).unwrap(),
            "groq-fixture"
        );
    }
}
