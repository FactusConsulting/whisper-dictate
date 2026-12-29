use super::*;

impl WhisperDictateApp {
    pub(in crate::ui) fn core_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading(tr(ui, "Speech recognition"));
        let stock_model_fits = self.whisper_stock_model_fits();
        let fitting_custom_bytes = self.whisper_custom_model_bytes().filter(|bytes| {
            self.whisper_model_fits(crate::model_capacity::whisper_required_mib(*bytes))
        });
        let whisper_available =
            if std::env::var_os(crate::ui::app::WHISPER_MODEL_PATH_ENV).is_some() {
                fitting_custom_bytes.is_some()
            } else {
                stock_model_fits
            };
        let mode = SettingsMode::from_raw(&self.settings.ui_settings_mode);
        self.speech_choices(ui, mode, whisper_available);
        ui.add_space(6.0);

        let backend = SttBackendMode::from_raw(&self.settings.stt_backend);
        if backend == SttBackendMode::Whisper {
            let capacity_warning =
                self.whisper_capacity_warning(self.pending_whisper_model().trim());
            if self.cpu_speech_device_selected()
                && (whisper_available || capacity_warning.is_none())
            {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    tr(ui, "The saved CPU device cannot run local speech recognition. Select a GPU device in Advanced Speech settings."),
                );
            }
            if let Some(warning) = capacity_warning {
                ui.colored_label(ui.visuals().warn_fg_color, tr_text(ui, &warning));
            } else {
                self.show_whisper_model_warning(ui, backend);
            }
        } else if !whisper_available {
            let message = if self.gpu_probe.is_some() {
                "Checking for a GPU compatible with local Whisper…"
            } else {
                "Local Whisper is not offered: no compatible GPU has enough memory for a listed model or the configured custom GGML file."
            };
            ui.label(egui::RichText::new(tr(ui, message)).weak());
        }

        // Each engine's controls render only while that engine is selected.
        match backend {
            SttBackendMode::Whisper if whisper_available => {
                self.whisper_group(ui, stock_model_fits, fitting_custom_bytes);
            }
            SttBackendMode::Whisper => {}
            SttBackendMode::Cloud => self.online_stt_group(ui),
        }
        ui.add_space(6.0);
        self.general_group(ui, whisper_available);
        ui.add_space(6.0);
        self.shortcuts_group(ui);
        self.read_selection_group(ui);
    }

    /// The Whisper group: the VRAM-hinted model picker, the model/VRAM
    /// mismatch warning, and the in-app GGML downloader.
    fn whisper_group(
        &mut self,
        ui: &mut egui::Ui,
        stock_model_fits: bool,
        custom_bytes: Option<u64>,
    ) {
        let palette = ui_palette(&self.settings.ui_theme);
        let language = self.settings.ui_language.clone();
        let mode = SettingsMode::from_raw(&self.settings.ui_settings_mode);
        let model_fallback = self.pending_whisper_model_env_fallback();
        scope_group(
            ui,
            palette,
            ui_text(&language, UiTextKey::SpeechGroupWhisper),
            "speech_whisper",
            |ui| {
                if !setting_visible(mode, "model") {
                    return;
                }
                if let Some(bytes) = custom_bytes {
                    let required = crate::model_capacity::whisper_required_mib(bytes);
                    ui.label(tr(ui, "Whisper model"));
                    ui.label(tr_text(ui, &format!("Custom GGML file (VOICEPI_WHISPER_MODEL_PATH) — about {required} MiB VRAM required")));
                    ui.end_row();
                    return;
                }
                if !stock_model_fits {
                    return;
                }
                let mut whisper_models = whisper_model_choices();
                if mode == SettingsMode::Simple {
                    let fixed = self
                        .pending_whisper_model_entry()
                        .and_then(|entry| entry.fixed_language);
                    whisper_models.retain(|name| {
                        crate::whisper::model_manager::find(name)
                            .is_some_and(|entry| entry.fixed_language == fixed)
                    });
                }
                let gpu_total_mb = self.gpu_total_mb;
                let model_downloads = &self.whisper_model_downloads;
                combo_model_vram(
                    ui,
                    true,
                    "Whisper model",
                    &mut self.settings.model,
                    model_fallback.as_deref(),
                    &whisper_models,
                    whisper_model_hint,
                    |model| {
                        crate::whisper::model_manager::find(model).map_or(
                            crate::ui::whisper_models_state::ModelAvailability::Missing,
                            |entry| model_downloads.availability_fast(entry),
                        )
                    },
                    gpu_total_mb,
                    "Estimated GPU memory required to load each model. Models larger than the \
                     largest compatible GPU are disabled. The runtime checks available VRAM \
                     again before loading. Local Whisper does not fall back to CPU.",
                );
            },
        );
        if mode == SettingsMode::Advanced {
            self.whisper_model_download_section(ui);
        } else if let Some(entry) = self.pending_whisper_model_entry() {
            self.render_whisper_model_row(
                ui,
                entry,
                self.whisper_model_downloads.any_in_progress(),
                self.local_only_downloads_blocked(),
            );
        }
    }

    fn online_stt_group(&mut self, ui: &mut egui::Ui) {
        let palette = ui_palette(&self.settings.ui_theme);
        let language = self.settings.ui_language.clone();
        let mode = SettingsMode::from_raw(&self.settings.ui_settings_mode);
        let backend = SttBackendMode::from_raw(&self.settings.stt_backend);
        let provider = self.current_cloud_provider();
        let title = if self.local_hviske_model().is_some() {
            tr(ui, "Local Hviske")
        } else {
            ui_text(&language, UiTextKey::SpeechGroupOnline)
        };
        scope_group(ui, palette, title, "speech_online", |ui| {
            if provider == CloudProvider::Custom && mode == SettingsMode::Advanced {
                let before = self.settings.stt_model.clone();
                self.custom_model_field(ui, true, &before);
                self.hviske_model_options(ui, true, false);
                if self.settings.stt_model != before {
                    let model = self.settings.stt_model.clone();
                    self.record_nullable_selection("stt_model", &model);
                }
            }
            let local_hviske = self.local_hviske_model().is_some();
            if !local_hviske {
                self.local_only_blocks_cloud_note(ui, palette, mode, backend);
                if mode == SettingsMode::Advanced {
                    text_enabled(
                        ui, provider == CloudProvider::Custom,
                        "Cloud STT API URL", &mut self.settings.stt_base_url,
                        "Only Custom accepts a user-managed URL. Dictation sends audio and the configured key to this endpoint.",
                    );
                } else if provider == CloudProvider::Custom {
                    ui.label(tr(ui, "Custom endpoint"));
                    ui.label(tr(
                        ui,
                        "Switch to Advanced to review the server and model before dictating.",
                    ));
                    ui.end_row();
                }
                if self.supports_openai_hints() {
                    checkbox_help(
                        ui, "Send dictionary keywords", &mut self.settings.stt_keywords,
                        "Send selected dictionary terms as keyword hints to OpenAI. Local replacements are independent.",
                    );
                    if self.openai_live_selected() {
                        ui.label("");
                        let notice = tr(ui, "OpenAI Live streams audio as you speak, including cancelled recordings.");
                        wrapped(ui, egui::RichText::new(notice).color(palette.warn_text));
                        ui.end_row();
                    }
                }
            }
            if setting_visible(mode, "stt_timeout_ms") {
                numeric_enabled(
                    ui,
                    &language,
                    true,
                    "stt_timeout_ms",
                    "Cloud STT timeout ms",
                    &mut self.settings.stt_timeout_ms,
                    "Network timeout for transcription requests.",
                );
            }
            if local_hviske {
                self.local_hviske_test_row(ui);
            } else if setting_visible(mode, "stt_api_key") {
                password_enabled(
                    ui,
                    true,
                    "Cloud STT API key",
                    &mut self.stt_api_key_input,
                    &mut self.stt_api_key_reveal_until,
                    "Save this provider’s key separately from config.json.",
                );
                self.cloud_stt_key_section(ui, provider);
            }
        });
    }

    fn general_group(&mut self, ui: &mut egui::Ui, whisper_available: bool) {
        let palette = ui_palette(&self.settings.ui_theme);
        let language = self.settings.ui_language.clone();
        let mode = SettingsMode::from_raw(&self.settings.ui_settings_mode);
        let backend = SttBackendMode::from_raw(&self.settings.stt_backend);
        let whisper_entry = self.pending_whisper_model_entry();
        let whisper_device_available = backend == SttBackendMode::Whisper
            && (whisper_available
                || whisper_entry
                    .is_some_and(|entry| self.whisper_model_fits(entry.required_gpu_mib())));
        let fixed_danish = (backend == SttBackendMode::Whisper
            && whisper_entry.and_then(|entry| entry.fixed_language) == Some("da"))
            || (backend == SttBackendMode::Cloud && self.local_hviske_model().is_some());
        scope_group(
            ui,
            palette,
            ui_text(&language, UiTextKey::SpeechGroupGeneral),
            "speech_general",
            |ui| {
                // Device (advanced; hidden by `setting_visible` in Simple mode)
                // is extracted into `speech_device_row` in speech_advanced.rs
                // so gating it doesn't grow this already-large file.
                self.speech_device_row(ui, mode, whisper_device_available);
                if setting_visible(mode, "audio_device") {
                    self.microphone_settings(ui);
                }
                if setting_visible(mode, "lang") {
                    let language_options = self.speech_languages();
                    if fixed_danish {
                        ui.label(tr(ui, "Language"));
                        ui.label(tr(ui, "Danish (fixed by model)"));
                        ui.end_row();
                    } else if let Some(selected) = combo_help_labeled_short_selection(
                        ui,
                        "Language",
                        &mut self.settings.lang,
                        language_options,
                        "Auto detects the spoken language. Danish + English is available with the latest OpenAI models.",
                    ) {
                        self.record_nullable_selection("lang", &selected);
                    }
                }
                // Linux keyboard layout (advanced, non-Windows only) is
                // extracted into speech_advanced.rs alongside the Device row.
                self.speech_xkb_layout_row(ui, mode);
            },
        );
    }

    /// Every keyboard shortcut except read-aloud, which stays with its notice
    /// that text is sent to OpenAI.
    fn shortcuts_group(&mut self, ui: &mut egui::Ui) {
        let palette = ui_palette(&self.settings.ui_theme);
        let language = self.settings.ui_language.clone();
        let mode = SettingsMode::from_raw(&self.settings.ui_settings_mode);
        scope_group(
            ui,
            palette,
            ui_text(&language, UiTextKey::SpeechGroupShortcuts),
            "speech_shortcuts",
            |ui| {
                if setting_visible(mode, "key") {
                    hotkey_help(
                        ui,
                        &language,
                        palette,
                        "Dictation shortcut",
                        &mut self.settings.key,
                        "Hold-to-talk key or chord. Native choices include pause, f1-f12, space, \
                         esc, tab, enter, and generic ctrl/shift/alt/cmd/win modifiers. \
                         Join keys with '+'. Capability is checked against this session's selected driver.",
                        self.installed_hotkey.as_ref(),
                    );
                    self.hotkey_capture_controls(ui, palette);
                    self.hotkey_verification_controls(ui, palette);
                }
                self.speech_toggle_mode_row(ui, mode);
                #[cfg(windows)]
                self.speech_windows_shortcut_rows(ui, mode, palette);
            },
        );
    }

    fn hotkey_capture_controls(&mut self, ui: &mut egui::Ui, palette: UiPalette) {
        ui.label("");
        ui.vertical(|ui| {
            match self.hotkey_capture.clone() {
                HotkeyCaptureState::Idle => {
                    let capture_enabled = self.hotkey_verification_session.is_none();
                    if ui
                        .add_enabled(capture_enabled, egui::Button::new(tr(ui, "Capture shortcut")))
                        .clicked()
                    {
                        self.start_hotkey_capture();
                    }
                    ui.label(
                        egui::RichText::new(
                            tr(ui, "Capture records supported keys exposed by the window. Use `wd hotkey capture` for global diagnostics."),
                        )
                        .color(palette.text_muted),
                    );
                }
                HotkeyCaptureState::Listening { .. } => {
                    ui.label(
                        egui::RichText::new(tr(ui, "Listening - press and release the complete shortcut"))
                            .strong()
                            .color(palette.accent_blue),
                    );
                    if ui.button(tr(ui, "Cancel")).clicked() {
                        self.hotkey_capture.cancel();
                        self.settings_status.clear();
                    }
                }
                HotkeyCaptureState::Pending(chord) => {
                    ui.label(tr_text(ui, &format!("Captured: {chord}")));
                    ui.horizontal(|ui| {
                        if ui.button(tr(ui, "Apply")).clicked() {
                            self.apply_captured_hotkey(&chord);
                        }
                        if ui.button(tr(ui, "Cancel")).clicked() {
                            self.hotkey_capture.cancel();
                            self.settings_status.clear();
                        }
                    });
                }
            }
        });
        ui.end_row();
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

    /// The Microphone picker: a combo over "(System default)" + the refreshed
    /// device list (with the saved value preserved even if absent), plus a
    /// "Refresh devices" button that runs the worker's `--list-audio-devices`.
    /// Visible on every speech backend — capture is backend-independent.
    fn microphone_settings(&mut self, ui: &mut egui::Ui) {
        const MIC_HELP: &str = "Input device for recording. (System default) uses the OS default \
            microphone. Otherwise the worker matches your saved value against device names \
            (case-insensitive substring) or treats a number as a device index. Refresh devices \
            asks the worker to list the inputs it can see.";
        let options = self.microphone_options();
        // Snapshot the selected device so we can detect a combo change below: the
        // device-test result belongs to the previously-selected device, so a
        // different selection must clear the stale ✓/✗ rather than leave it
        // pinned next to the new device.
        let device_before = self.settings.audio_device.clone();
        if let Some(selected) = combo_help_dynamic_selection(
            ui,
            "Microphone",
            &mut self.settings.audio_device,
            &options,
            MIC_HELP,
        ) {
            self.record_nullable_selection("audio_device", &selected);
        }
        self.clear_device_test_result_if_device_changed(&device_before);

        let language = self.settings.ui_language.clone();
        let palette = ui_palette(&self.settings.ui_theme);
        let testing = self.background_task_label == Some(crate::ui::tasks::TEST_AUDIO_DEVICE_LABEL);
        ui.label("");
        ui.horizontal(|ui| {
            if ui
                .add_enabled(
                    self.background_task.is_none(),
                    egui::Button::new(ui_text(&language, UiTextKey::MicRefresh)),
                )
                .on_hover_text(ui_text(&language, UiTextKey::MicRefreshHelp))
                .clicked()
            {
                self.run_list_audio_devices();
            }
            if ui
                .add_enabled(
                    self.background_task.is_none(),
                    egui::Button::new(ui_text(&language, UiTextKey::MicTest)),
                )
                .on_hover_text(ui_text(&language, UiTextKey::MicTestHelp))
                .clicked()
            {
                self.run_test_audio_device();
            }
            self.microphone_test_status(ui, &language, palette, testing);
        });
        ui.end_row();
    }

    /// Clear the inline microphone-test result when the selected device changed
    /// since `device_before`. The ✓/✗ outcome was produced for the previous
    /// device, so leaving it pinned next to a newly-picked device would show a
    /// stale, misleading verdict. A new test must be run for the new device.
    pub(in crate::ui) fn clear_device_test_result_if_device_changed(
        &mut self,
        device_before: &str,
    ) {
        if self.settings.audio_device != device_before {
            self.device_test_result = None;
        }
    }

    /// Render the inline microphone-test status next to the Test button: a
    /// "Testing…" spinner while the worker runs, then the ✓/⚠/✗ outcome (or an
    /// error message) once it finishes. Reads `device_test_result` (transient UI
    /// state, never persisted).
    fn microphone_test_status(
        &self,
        ui: &mut egui::Ui,
        language: &str,
        palette: UiPalette,
        testing: bool,
    ) {
        if testing {
            ui.add_space(4.0);
            ui.add(egui::Spinner::new().size(14.0));
            ui.label(
                egui::RichText::new(ui_text(language, UiTextKey::MicTesting))
                    .color(palette.text_muted),
            );
            return;
        }
        let Some(result) = self.device_test_result.as_ref() else {
            return;
        };
        ui.add_space(4.0);
        match result {
            Ok(display) => {
                let (icon, color, text) = microphone_test_parts(display, language, palette);
                ui.label(icon_text(icon, text).color(color));
            }
            Err(message) => {
                ui.label(
                    icon_text(egui_material_icons::icons::ICON_WARNING.codepoint, message)
                        .color(palette.warn_text),
                );
            }
        }
    }

    /// Build the Microphone combo entries: "(System default)" → "" first, then
    /// the refreshed device names, and finally the saved value as an extra entry
    /// when it is non-empty and not already listed (so a custom/offline device
    /// is never silently dropped).
    pub(in crate::ui) fn microphone_options(&self) -> Vec<(String, String)> {
        let mut options: Vec<(String, String)> =
            vec![(String::new(), "(System default)".to_owned())];
        for name in &self.audio_device_options {
            options.push((name.clone(), name.clone()));
        }
        let saved = self.settings.audio_device.trim();
        if !saved.is_empty() && !options.iter().any(|(value, _)| value == saved) {
            options.push((saved.to_owned(), format!("{saved} (saved)")));
        }
        options
    }

    fn local_hviske_test_row(&mut self, ui: &mut egui::Ui) {
        ui.label("");
        ui.horizontal(|ui| {
            if ui
                .add_enabled(
                    self.local_hviske_can_test(),
                    egui::Button::new(tr(ui, "Test local GPU service")),
                )
                .on_hover_text(tr(
                    ui,
                    "Checks the selected CUDA model without sending microphone audio.",
                ))
                .clicked()
            {
                self.run_cloud_api_check();
            }
            self.test_cloud_api_indicator(ui);
        });
        ui.end_row();
    }

    fn cloud_stt_key_section(&mut self, ui: &mut egui::Ui, provider: CloudProvider) {
        let remote_allowed = !self.speech_remote_blocked()
            || (provider == CloudProvider::Custom
                && crate::privacy::is_loopback_url(&self.settings.stt_base_url));
        ui.label("");
        ui.horizontal_wrapped(|ui| {
            if ui
                .button(tr(ui, "Save API key"))
                .on_hover_text(
                    tr(ui, "Stores the current API key in the platform credential store and remembers the selected cloud provider. Clear the field and save to remove it."),
                )
                .clicked()
            {
                self.save_stt_api_key_now();
            }
            if ui
                .add_enabled(
                    remote_allowed && self.background_task.is_none(),
                    egui::Button::new(tr(ui, "Test cloud API")),
                )
                .on_hover_text(tr(ui, "Checks the selected provider key and model from Rust without starting dictation."))
                .clicked()
            {
                self.run_cloud_api_check();
            }
            self.test_cloud_api_indicator(ui);
            if provider == CloudProvider::Groq
                && ui
                    .link(tr(ui, "Open Groq API keys"))
                    .on_hover_text(tr(ui, "Open the Groq API key page."))
                    .clicked()
            {
                self.open_groq_keys_page_stt(provider);
            }
            if provider == CloudProvider::OpenAi {
                ui.hyperlink_to(tr(ui, "Open OpenAI API keys"), provider.key_url());
            }
        });
        ui.end_row();
        ui.label("");
        let key_help = if self.saved_stt_api_key_input.trim().is_empty() {
            "Paste your provider key here, then select Save API key."
        } else {
            "Edit or clear the saved key, then select Save API key."
        };
        wrapped(ui, tr(ui, key_help)).on_hover_text(
            tr(ui, "API keys are stored in the platform credential store when possible. If that fails, the app reports the fallback location in the runtime log."),
        );
        ui.end_row();
    }

    /// Render the inline ✓/✗/testing indicator next to the cloud/local test
    /// action from the stored `stt_api_key_status` and whether the check is in
    /// flight.
    /// Delegates to the shared `render_api_check_indicator` shell.
    fn test_cloud_api_indicator(&self, ui: &mut egui::Ui) {
        let palette = ui_palette(&self.settings.ui_theme);
        let in_flight = self.background_task_label == Some("cloud API check");
        render_api_check_indicator(ui, &self.stt_api_key_status, in_flight, palette);
    }

    fn open_groq_keys_page_stt(&mut self, provider: CloudProvider) {
        match open_url(provider.key_url()) {
            Ok(()) => {
                self.stt_api_key_status = "Opened Groq API keys page.".to_owned();
            }
            Err(err) => {
                self.stt_api_key_status = format!("Could not open Groq API keys page: {err}");
            }
        }
    }
}

impl WhisperDictateApp {
    fn show_whisper_model_warning(&self, ui: &mut egui::Ui, backend: SttBackendMode) {
        let warning = (backend == SttBackendMode::Whisper
            && !self.has_external_whisper_model_path())
        .then(|| self.selected_whisper_model_warning())
        .flatten();
        if let Some(warning) = warning {
            ui.colored_label(ui.visuals().warn_fg_color, tr_text(ui, &warning));
        }
    }
}

/// Map a parsed microphone-test display model to its inline (icon, colour,
/// localized text) for rendering next to the Test button:
///   ✓ green  "Works"
///   ✓ green  "Works via DirectSound (48 kHz, resampled)" (works via a fallback
///            path — the caveat is informational text, not a warning)
///   ✗ red    "Cannot be used: <reason>"
/// Pure aside from the localization lookup, so the works/cannot branching and
/// the caveat-detail assembly are unit-testable without an egui context.
pub(in crate::ui) fn microphone_test_parts(
    display: &DeviceTestDisplay,
    language: &str,
    palette: UiPalette,
) -> (&'static str, egui::Color32, String) {
    use egui_material_icons::icons;
    match display.outcome {
        DeviceTestOutcome::Works => (
            icons::ICON_CHECK_CIRCLE.codepoint,
            palette.ok_text,
            ui_text(language, UiTextKey::MicTestWorks).to_owned(),
        ),
        // A device that opens via a fallback (DirectSound/MME) or at a resampled
        // rate still WORKS — render it as a green check, not an amber warning, so
        // the user isn't misled into thinking there's a problem. The "via
        // DirectSound / resampled" detail is informational, carried in the text.
        DeviceTestOutcome::WorksWithCaveat => (
            icons::ICON_CHECK_CIRCLE.codepoint,
            palette.ok_text,
            microphone_test_caveat_text(display, language),
        ),
        DeviceTestOutcome::Cannot => {
            let reason = display
                .reason
                .as_deref()
                .map(str::trim)
                .filter(|reason| !reason.is_empty());
            let text = match reason {
                Some(reason) => {
                    format!("{}: {reason}", ui_text(language, UiTextKey::MicTestCannot))
                }
                None => ui_text(language, UiTextKey::MicTestCannot).to_owned(),
            };
            (icons::ICON_WARNING.codepoint, palette.error_text, text)
        }
    }
}

/// Build the ⚠ caveat detail line, e.g. "Works via DirectSound (48 kHz,
/// resampled)". The endpoint and rate come straight from the worker result; the
/// "via <endpoint>" clause is dropped for the plain `default`/`wasapi` path so a
/// resample-only caveat reads "Works (48 kHz, resampled)".
fn microphone_test_caveat_text(display: &DeviceTestDisplay, language: &str) -> String {
    let mut detail: Vec<String> = Vec::new();
    if let Some(rate) = display.samplerate {
        detail.push(samplerate_khz_label(rate));
    }
    if display.resampled {
        detail.push(ui_text(language, UiTextKey::MicTestResampled).to_owned());
    }
    let suffix = if detail.is_empty() {
        String::new()
    } else {
        format!(" ({})", detail.join(", "))
    };
    let via_fallback = matches!(
        display.endpoint.as_deref(),
        Some("directsound") | Some("mme")
    );
    if via_fallback {
        let endpoint = endpoint_label(display.endpoint.as_deref().unwrap_or("default"));
        format!(
            "{} {endpoint}{suffix}",
            ui_text(language, UiTextKey::MicTestWorksVia)
        )
    } else {
        format!("{}{suffix}", ui_text(language, UiTextKey::MicTestWorks))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::theme::ui_palette;

    fn works(endpoint: &str, samplerate: Option<u32>, resampled: bool) -> DeviceTestDisplay {
        DeviceTestDisplay {
            outcome: if resampled || matches!(endpoint, "directsound" | "mme") {
                DeviceTestOutcome::WorksWithCaveat
            } else {
                DeviceTestOutcome::Works
            },
            endpoint: Some(endpoint.to_owned()),
            samplerate,
            resampled,
            reason: None,
        }
    }

    #[test]
    fn clean_wasapi_renders_green_works() {
        let palette = ui_palette("dark");
        let display = works("wasapi", Some(16000), false);
        let (icon, color, text) = microphone_test_parts(&display, "en", palette);
        assert_eq!(
            icon,
            egui_material_icons::icons::ICON_CHECK_CIRCLE.codepoint
        );
        assert_eq!(color, palette.ok_text);
        assert_eq!(text, "Works");
    }

    #[test]
    fn directsound_renders_green_works_via() {
        let palette = ui_palette("dark");
        let display = works("directsound", Some(48000), false);
        let (icon, color, text) = microphone_test_parts(&display, "en", palette);
        // Works-via-fallback is still success: green check, not an amber warning.
        assert_eq!(
            icon,
            egui_material_icons::icons::ICON_CHECK_CIRCLE.codepoint
        );
        assert_eq!(color, palette.ok_text);
        assert_eq!(text, "Works via DirectSound (48 kHz)");
    }

    #[test]
    fn resampled_wasapi_renders_green_with_resampled_note() {
        let palette = ui_palette("dark");
        let display = works("wasapi", Some(48000), true);
        let (icon, color, text) = microphone_test_parts(&display, "en", palette);
        assert_eq!(
            icon,
            egui_material_icons::icons::ICON_CHECK_CIRCLE.codepoint
        );
        assert_eq!(color, palette.ok_text);
        // Plain WASAPI path → no "via", just the rate + resampled note.
        assert_eq!(text, "Works (48 kHz, resampled)");
    }

    #[test]
    fn cannot_renders_red_with_reason() {
        let palette = ui_palette("dark");
        let display = DeviceTestDisplay {
            outcome: DeviceTestOutcome::Cannot,
            endpoint: None,
            samplerate: None,
            resampled: false,
            reason: Some("device not found".to_owned()),
        };
        let (icon, color, text) = microphone_test_parts(&display, "en", palette);
        assert_eq!(icon, egui_material_icons::icons::ICON_WARNING.codepoint);
        assert_eq!(color, palette.error_text);
        assert_eq!(text, "Cannot be used: device not found");
    }

    #[test]
    fn danish_localizes_the_outcome_words() {
        let palette = ui_palette("dark");
        assert_eq!(
            microphone_test_parts(&works("wasapi", Some(16000), false), "da", palette).2,
            "Virker"
        );
        assert_eq!(
            microphone_test_parts(&works("directsound", Some(48000), false), "da", palette).2,
            "Virker via DirectSound (48 kHz)"
        );
        let cannot = DeviceTestDisplay {
            outcome: DeviceTestOutcome::Cannot,
            endpoint: None,
            samplerate: None,
            resampled: false,
            reason: Some("device not found".to_owned()),
        };
        assert_eq!(
            microphone_test_parts(&cannot, "da", palette).2,
            "Kan ikke bruges: device not found"
        );
    }
}
