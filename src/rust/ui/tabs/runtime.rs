use super::mic_meter::MIC_GAUGE_MIN_WIDTH;
use super::status_surface::focus_taking_actions_available;
use super::*;
use egui_material_icons::icons;

const MIC_INDICATOR_MAX_WIDTH: f32 = 330.0;
const MIC_INDICATOR_MIN_WIDTH: f32 = 150.0;
const MIC_GAUGE_MAX_WIDTH: f32 = 150.0;
const RUNTIME_LOG_TOP_MARGIN: f32 = 16.0;
const RUNTIME_LOG_CONTENT_TOP_PADDING: f32 = 10.0;
const RUNTIME_LOG_CONTENT_BOTTOM_PADDING: f32 = 14.0;

impl WhisperDictateApp {
    pub(in crate::ui) fn runtime_tab(&mut self, ui: &mut egui::Ui) {
        let palette = ui_palette(&self.settings.ui_theme);
        self.live_dictation_panel(ui, palette);
    }

    fn live_dictation_panel(&mut self, ui: &mut egui::Ui, palette: UiPalette) {
        ui.horizontal(|ui| {
            ui.label(
                icon_text(
                    icons::ICON_MIC.codepoint,
                    ui_text(&self.settings.ui_language, UiTextKey::LiveDictation),
                )
                .size(18.0)
                .strong()
                .color(palette.text),
            );
            runtime_status_badge(
                ui,
                self.display_runtime_state(),
                palette,
                &self.settings.ui_language,
            );
            // The hotkey chord moved to the sidebar (above Save settings) — the
            // header keeps only status + mic so long previews get the width.
            let mic_width = (ui.available_width() - 10.0).clamp(0.0, MIC_INDICATOR_MAX_WIDTH);
            if mic_width >= MIC_INDICATOR_MIN_WIDTH {
                ui.add_space(10.0);
                ui.allocate_ui_with_layout(
                    egui::vec2(mic_width, 30.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        let gauge_width =
                            (mic_width * 0.42).clamp(MIC_GAUGE_MIN_WIDTH, MIC_GAUGE_MAX_WIDTH);
                        let label_width = mic_width - gauge_width - 6.0;
                        ui.spacing_mut().item_spacing.x = 6.0;
                        self.mic_meter(
                            ui,
                            palette,
                            gauge_width,
                            label_width,
                            mic_label_char_budget(label_width),
                            true,
                        );
                    },
                );
            }
        });
        self.hotkey_conflict_banner(ui, palette);
        self.device_unusable_banner(ui, palette);
        self.selected_whisper_model_setup_banner(ui, palette);
        self.last_transcript_panel(ui, palette);
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            ui.label(ui_text(
                &self.settings.ui_language,
                UiTextKey::DictationOutput,
            ));
            self.log_mode_selector(ui, palette);
            self.runtime_log_actions(ui);
        });
        ui.add_space(10.0);

        // Fill the remaining height so the log card ends at the panel's content
        // bottom (a uniform EDGE_MARGIN gap via the CentralPanel) instead of being
        // forced taller than the window and overflowing below the bottom edge.
        let log_height = (ui.available_height() - (RUNTIME_LOG_TOP_MARGIN + 10.0)).max(0.0);
        runtime_log_frame(palette).show(ui, |ui| {
            ui.set_min_height(log_height);
            egui::ScrollArea::vertical()
                .id_salt("runtime_log_scroll")
                .auto_shrink([false, false])
                .stick_to_bottom(true)
                .max_height(log_height)
                .show(ui, |ui| {
                    // egui does not auto-scroll while drag-selecting text past
                    // the viewport edge — without this, a selection stops dead
                    // at the bottom/top of the box.
                    drag_autoscroll(ui);
                    self.render_log_entries(ui, palette);
                });
        });
    }

    /// A prominent red banner shown when the worker reports that the selected
    /// microphone is unusable (a `status` event with
    /// `state="error"`/`reason="device_unusable"`). The user picked a mic that
    /// can't be opened on any audio backend and must SEE that without opening the
    /// Debug log. Nothing is rendered when `device_error` is `None` (cleared on a
    /// subsequent working device / start / stop / exit).
    /// A prominent banner shown when this process was refused push-to-talk
    /// because another whisper-dictate process already owns the chord
    /// (`hotkey::ptt_lock`).
    ///
    /// Rendered ABOVE the microphone banner because it is the more
    /// confusing failure of the two: the app looks entirely healthy, the
    /// mic works, and the only symptom is that the hotkey does nothing.
    /// Without this the user's next clue would be corrupted text in
    /// another window, which is what the refusal exists to prevent.
    /// Nothing is rendered when `hotkey_conflict` is `None`, which is the
    /// case the moment a later install succeeds.
    fn hotkey_conflict_banner(&self, ui: &mut egui::Ui, palette: UiPalette) {
        let Some(message) = self.hotkey_conflict.as_deref() else {
            return;
        };
        let message = tr_text(ui, message);
        ui.add_space(8.0);
        egui::Frame::default()
            .fill(palette.surface_active_bg)
            .stroke(egui::Stroke::new(1.0, palette.error_text))
            .corner_radius(egui::CornerRadius::same(PANEL_RADIUS))
            .inner_margin(egui::Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(
                        icon_text(
                            icons::ICON_ERROR.codepoint,
                            ui_text(&self.settings.ui_language, UiTextKey::HotkeyConflictTitle),
                        )
                        .strong()
                        .color(palette.error_text),
                    );
                });
                ui.add_space(4.0);
                ui.add(egui::Label::new(egui::RichText::new(message).color(palette.text)).wrap());
            });
    }

    fn device_unusable_banner(&self, ui: &mut egui::Ui, palette: UiPalette) {
        let Some(message) = self.device_error.as_deref() else {
            return;
        };
        ui.add_space(8.0);
        egui::Frame::default()
            .fill(palette.surface_active_bg)
            .stroke(egui::Stroke::new(1.0, palette.error_text))
            .corner_radius(egui::CornerRadius::same(PANEL_RADIUS))
            .inner_margin(egui::Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(
                        icon_text(
                            icons::ICON_ERROR.codepoint,
                            ui_text(&self.settings.ui_language, UiTextKey::DeviceUnusableTitle),
                        )
                        .strong()
                        .color(palette.error_text),
                    );
                });
                ui.add_space(4.0);
                ui.add(egui::Label::new(egui::RichText::new(message).color(palette.text)).wrap());
            });
    }

    fn runtime_log_actions(&mut self, ui: &mut egui::Ui) {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .button(icon_text(
                    icons::ICON_COPY_ALL.codepoint,
                    ui_text(&self.settings.ui_language, UiTextKey::Copy),
                ))
                .clicked()
            {
                ui.ctx().copy_text(self.visible_runtime_log().to_owned());
            }
            if ui
                .button(icon_text(
                    icons::ICON_DELETE.codepoint,
                    ui_text(&self.settings.ui_language, UiTextKey::Clear),
                ))
                .clicked()
            {
                self.runtime_log.clear();
                self.runtime_log_cache.clear();
                self.runtime_log_scroll_to_bottom = true;
            }
        });
    }

    fn render_log_entries(&mut self, ui: &mut egui::Ui, palette: UiPalette) {
        ui.set_min_width(ui.available_width());
        ui.add_space(RUNTIME_LOG_CONTENT_TOP_PADDING);
        if self.runtime_log_view == LogViewMode::Debug {
            let visible_log = self.runtime_log_cache.text(LogViewMode::Debug);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(visible_log)
                        .monospace()
                        .color(palette.text),
                )
                .selectable(true)
                .wrap(),
            );
        } else {
            self.render_log_cards(ui, palette);
        }
        self.render_pipeline_progress(ui, palette);
        let bottom = ui.allocate_response(
            egui::vec2(ui.available_width(), RUNTIME_LOG_CONTENT_BOTTOM_PADDING),
            egui::Sense::hover(),
        );
        if self.runtime_log_scroll_to_bottom {
            bottom.scroll_to_me(Some(egui::Align::BOTTOM));
            self.runtime_log_scroll_to_bottom = false;
        }
    }

    fn render_log_cards(&self, ui: &mut egui::Ui, palette: UiPalette) {
        let cards = self.runtime_log_cache.cards(self.runtime_log_view);
        if cards.is_empty() {
            empty_log_state(
                ui,
                self.display_runtime_state(),
                palette,
                &self.settings.ui_language,
            );
            return;
        }
        let lang = &self.settings.ui_language;
        let dictation_badge = ui_text(lang, UiTextKey::Dictation).to_owned();
        let health_perfect_badge = ui_text(lang, UiTextKey::HealthPerfect).to_owned();
        let health_good_badge = ui_text(lang, UiTextKey::HealthGood).to_owned();
        let health_fair_badge = ui_text(lang, UiTextKey::HealthFair).to_owned();
        let health_poor_badge = ui_text(lang, UiTextKey::HealthPoor).to_owned();
        let copy_hover = ui_text(lang, UiTextKey::Copy);
        // The same gate as the last-transcript copy button: no clipboard write
        // while a dictation may be pasting through it.
        let copy_enabled =
            focus_taking_actions_available(self.pipeline_stage, self.audio_capture_opening);
        for card in cards {
            if card.title.trim().is_empty() {
                continue;
            }
            // Translate internal marker strings to user-visible localized badges
            // at render time so the log-parsing layer stays language-agnostic
            // and tests remain stable.
            let badge = match card.badge.as_str() {
                "Utterance" => dictation_badge.as_str(),
                "HealthPerfect" => health_perfect_badge.as_str(),
                "HealthGood" => health_good_badge.as_str(),
                "HealthFair" => health_fair_badge.as_str(),
                "HealthPoor" => health_poor_badge.as_str(),
                _ => card.badge.as_str(),
            };
            if let Some(text) = runtime_log_card(
                ui,
                card,
                badge,
                palette,
                Some((copy_enabled, copy_hover)),
                lang,
            ) {
                crate::injection::cancel_ui_clipboard_restore();
                ui.ctx().copy_text(text.to_owned());
            }
            ui.add_space(8.0);
        }
    }

    pub(in crate::ui) fn session_panel(&self, ui: &mut egui::Ui, palette: UiPalette) {
        panel_frame(palette).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(
                icon_text(
                    icons::ICON_TASK_ALT.codepoint,
                    ui_text(&self.settings.ui_language, UiTextKey::Session),
                )
                .strong(),
            );
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                metric_box(ui, "Backend", tr(ui, self.backend_summary()), palette)
                    .on_hover_text(tr(ui, "The active speech-to-text engine for this session."));
                metric_box(
                    ui,
                    "Post",
                    tr_known(
                        ui,
                        empty_as_disabled(
                            if post_processing_enabled(
                                &self.settings.post_processor,
                                &self.settings.post_mode,
                            ) {
                                &self.settings.post_processor
                            } else {
                                ""
                            },
                        ),
                    ),
                    palette,
                )
                .on_hover_text(tr(
                    ui,
                    "The active post-processing provider (see the Post tab).",
                ));
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                metric_box(ui, "Speech", self.runtime_log_cache.latest_stt(), palette)
                    .on_hover_text(tr(
                        ui,
                        "Last dictation: dur = how long you spoke, \
                     compute = transcription time, \
                     rtf = compute/duration (below 1.0 means faster than real time).",
                    ));
                metric_box(
                    ui,
                    "Insert",
                    self.runtime_log_cache.latest_injection(),
                    palette,
                )
                .on_hover_text(tr(
                    ui,
                    "How the text was inserted last: \
                     type = simulated keystrokes, \
                     paste = clipboard + Ctrl+V. \
                     Auto picks per target window.",
                ));
            });
        });
    }

    pub(in crate::ui) fn log_mode_selector(&mut self, ui: &mut egui::Ui, palette: UiPalette) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            for mode in LogViewMode::ALL {
                let selected = self.runtime_log_view == mode;
                let fill = if selected {
                    palette.accent_dark
                } else {
                    palette.surface_bg
                };
                let text = if selected {
                    egui::RichText::new(mode.label(&self.settings.ui_language))
                        .strong()
                        .color(palette.text)
                } else {
                    egui::RichText::new(mode.label(&self.settings.ui_language))
                        .color(palette.text_muted)
                };
                if ui
                    .add_sized(
                        egui::vec2(92.0, 30.0),
                        egui::Button::new(text)
                            .fill(fill)
                            .stroke(egui::Stroke::new(1.0, palette.border_soft)),
                    )
                    .clicked()
                {
                    self.set_log_view(mode);
                }
            }
        });
    }

    fn visible_runtime_log(&self) -> &str {
        self.runtime_log_cache.text(self.runtime_log_view)
    }

    pub(in crate::ui) fn status_settings(&self) -> &AppSettings {
        if self.runtime_state != RuntimeState::Stopped
            || self.supervisor.is_running_or_restarting()
            || self.supervisor.is_teardown_pending()
        {
            &self.applied_settings
        } else {
            &self.settings
        }
    }

    fn status_cloud_provider(&self, settings: &AppSettings) -> CloudProvider {
        CloudProvider::from_raw(&settings.stt_provider)
            .unwrap_or_else(|| CloudProvider::from_settings(settings))
    }

    pub(in crate::ui) fn backend_summary(&self) -> &str {
        let settings = self.status_settings();
        match settings.stt_backend.as_str() {
            "openai" => self.status_cloud_provider(settings).label(),
            _ => "Whisper",
        }
    }

    pub(in crate::ui) fn stt_detail_summary(&self) -> (&'static str, &'static str, String) {
        let settings = self.status_settings();
        match SttBackendMode::from_raw(&settings.stt_backend) {
            SttBackendMode::Cloud => (
                ui_text(&self.settings.ui_language, UiTextKey::Model),
                icons::ICON_MODEL_TRAINING.codepoint,
                compact_label(
                    if settings.stt_model.trim().is_empty() {
                        self.status_cloud_provider(settings).default_model()
                    } else {
                        settings.stt_model.trim()
                    },
                    28,
                ),
            ),
            SttBackendMode::Whisper => (
                ui_text(&self.settings.ui_language, UiTextKey::Compute),
                icons::ICON_MEMORY.codepoint,
                empty_as_auto(&settings.device).to_owned(),
            ),
        }
    }
}

fn runtime_log_frame(palette: UiPalette) -> egui::Frame {
    egui::Frame::default()
        .fill(palette.bg)
        .stroke(egui::Stroke::new(0.8, palette.border_soft))
        .corner_radius(egui::CornerRadius::same(PANEL_RADIUS))
        .inner_margin(egui::Margin {
            // egui 0.34: `Margin` fields are `i8` (were `f32`).
            left: 12,
            right: 12,
            top: RUNTIME_LOG_TOP_MARGIN as i8,
            bottom: 10,
        })
}

fn runtime_status_badge(
    ui: &mut egui::Ui,
    state: RuntimeState,
    palette: UiPalette,
    raw_language: &str,
) {
    let (fill, stroke, text) = match state {
        RuntimeState::Stopped => (palette.surface_bg, palette.border, palette.text_muted),
        RuntimeState::Starting => (
            palette.accent_dark,
            palette.accent_blue,
            palette.accent_blue,
        ),
        RuntimeState::Running => (palette.surface_active_bg, palette.ok_text, palette.ok_text),
    };
    egui::Frame::default()
        .fill(fill)
        .stroke(egui::Stroke::new(0.8, stroke))
        .corner_radius(egui::CornerRadius::same(PILL_RADIUS))
        .inner_margin(egui::Margin::symmetric(10, 4))
        .show(ui, |ui| {
            ui.label(
                egui::RichText::new(format!(
                    "{}: {}",
                    ui_text(raw_language, UiTextKey::Status),
                    runtime_state_label(state, raw_language)
                ))
                .strong()
                .color(text),
            );
        });
}
