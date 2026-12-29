use super::*;

impl WhisperDictateApp {
    pub(in crate::ui) fn quality_tab(&mut self, ui: &mut egui::Ui) {
        let palette = ui_palette(&self.settings.ui_theme);
        ui.heading(tr(ui, "Quality"));
        ui.add_space(6.0);
        let language = self.settings.ui_language.clone();

        // --- All backends: capture, normalization, and anti-hallucination gates
        // enforced by the native in-process session.
        self.mic_calibration_row(ui, palette);

        scope_group(
            ui,
            palette,
            ui_text(&language, UiTextKey::QualityGroupAllBackends),
            "quality_all_backends",
            |ui| {
                numeric_help(
                    ui,
                    &language,
                    "min_record_seconds",
                    "Ignore recordings shorter than (s)",
                    &mut self.settings.min_record_seconds,
                    "Discard recordings shorter than this (seconds) as accidental key taps before transcription. Clamped to a 0.3 s floor so even 0 keeps misfire protection. Helps avoid hallucinated subtitle/caption credits on quiet taps.",
                );
                numeric_help(
                    ui,
                    &language,
                    "max_chars_per_second",
                    "Fastest believable speech (characters/s)",
                    &mut self.settings.max_chars_per_second,
                    "Drop a transcript whose characters-per-second is humanly impossible (real speech is ~15-25; default 30). Catches hallucinated subtitle/caption credits on quiet input. 0 disables this guard.",
                );
                numeric_help(
                    ui,
                    &language,
                    "release_tail_ms",
                    "Keep recording after release (ms)",
                    &mut self.settings.release_tail_ms,
                    "Extra audio kept after releasing the hotkey so word endings are not clipped.",
                );
                numeric_help(
                    ui,
                    &language,
                    "max_record_s",
                    "Longest recording (s)",
                    &mut self.settings.max_record_s,
                    "Maximum recording length in seconds. If a key is held down longer than this, further audio is silently dropped and a warning is logged. 0 disables the cap.",
                );
                text_help_short(
                    ui,
                    "Volume to aim for (dBFS)",
                    &mut self.settings.target_dbfs,
                    "Quiet speech is raised towards this level before transcription. Closer to 0 is louder.",
                );
                text_help_short(
                    ui,
                    "Quietest speech to accept (dBFS)",
                    &mut self.settings.min_input_dbfs,
                    "Quieter recordings are ignored as silence. Lower this, for example from -55 to -60, if quiet speech is ignored.",
                );
                text_help_short(
                    ui,
                    "Speech above background noise (dB)",
                    &mut self.settings.min_snr_db,
                    "How much louder speech must be than the background. Lower this if speech is ignored in a noisy room.",
                );
                if cfg!(windows) {
                    checkbox_help(
                        ui,
                        "Lower other apps while recording",
                        &mut self.settings.audio_ducking,
                        "Temporarily lowers other app audio while recording, then restores it.",
                    );
                    if self.settings.audio_ducking {
                        numeric_help(
                            ui,
                            &language,
                            "audio_ducking_level",
                            "Volume of other apps (0-1)",
                            &mut self.settings.audio_ducking_level,
                            "Target volume for other apps while recording. 0.25 means 25%.",
                        );
                    }
                }
            },
        );

        self.live_preview_group(ui, palette, &language);
    }

    /// The live-preview interval. Local Whisper re-transcribes at this interval;
    /// for OpenAI Live only zero/non-zero matters. Other cloud models have no
    /// preview, so the group is hidden for them.
    fn live_preview_group(&mut self, ui: &mut egui::Ui, palette: UiPalette, language: &str) {
        let (heading, help) = match SttBackendMode::from_raw(&self.settings.stt_backend) {
            SttBackendMode::Whisper => (
                ui_text(language, UiTextKey::QualityGroupWhisper),
                "While recording, transcribe the buffer this often (seconds) so the live card shows the sentence growing. 0 disables. The final result at key release is unchanged.",
            ),
            SttBackendMode::Cloud if self.openai_live_selected() => (
                "OpenAI Live",
                "0 hides the live preview; any other value shows text as OpenAI returns it. Hiding the preview does not stop audio streaming.",
            ),
            SttBackendMode::Cloud => return,
        };
        ui.add_space(10.0);
        scope_group(ui, palette, heading, "quality_live_preview", |ui| {
            numeric_help(
                ui,
                language,
                "preview_seconds",
                "Live preview every (s)",
                &mut self.settings.preview_seconds,
                help,
            );
        });
    }
}
