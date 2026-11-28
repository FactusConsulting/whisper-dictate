use super::runtime_format::{audio_device_label, live_audio_level_summary};
use super::*;
use std::time::Duration;

pub(super) const MIC_GAUGE_MIN_WIDTH: f32 = 86.0;

impl WhisperDictateApp {
    pub(super) fn mic_meter(
        &self,
        ui: &mut egui::Ui,
        palette: UiPalette,
        gauge_width: f32,
        label_width: f32,
        label_chars: usize,
        show_status: bool,
    ) {
        let language = &self.settings.ui_language;
        let settings = self.status_settings();
        let running = self.runtime_state == RuntimeState::Running;
        let opening = running && self.audio_capture_opening;
        let capped = running && self.pipeline_stage == Some("recording_limit");
        let device_error = self.device_error.as_deref();
        let active = running && self.audio_capture_active && !opening && device_error.is_none();
        if active {
            ui.ctx().request_repaint_after(Duration::from_millis(80));
        }

        let system_default = ui_text(language, UiTextKey::MicSystemDefault);
        let configured = match settings.audio_device.trim() {
            "" => system_default,
            name => name,
        };
        // A device observed on the last recording is not an open stream now.
        // Use the applied selection until the worker starts capturing again.
        let device = if active || capped {
            match self.active_audio_device.trim() {
                "" => ui_text(language, UiTextKey::MicInputPending),
                "System default" => system_default,
                name => name,
            }
        } else {
            configured
        };

        let hint = if capped {
            Some(if settings.toggle_mode {
                (UiTextKey::MicPressToFinish, UiTextKey::MicPressToTranscribe)
            } else {
                (
                    UiTextKey::MicReleaseToFinish,
                    UiTextKey::MicReleaseToTranscribe,
                )
            })
        } else if running
            && self.worker_ready
            && !active
            && !opening
            && device_error.is_none()
            && self.pipeline_stage.is_none()
            && self.hotkey_conflict.is_none()
        {
            Some(if settings.toggle_mode {
                (UiTextKey::MicPressShortcut, UiTextKey::MicPressForLevel)
            } else {
                (UiTextKey::MicHoldShortcut, UiTextKey::MicHoldForLevel)
            })
        } else {
            None
        };
        let tooltip = |ui: &mut egui::Ui| {
            let configured_label = ui_text(language, UiTextKey::MicConfiguredInput);
            ui.label(format!("{configured_label}: {configured}"));
            if active || capped {
                let recording_label = ui_text(language, UiTextKey::MicRecordingInput);
                ui.label(format!("{recording_label}: {device}"));
            }
            if let Some(error) = device_error {
                ui.label(error);
            }
            if let Some((_, help)) = hint {
                ui.label(ui_text(language, help));
            } else {
                ui.label(live_audio_level_summary(
                    self.audio_meter_raw_dbfs,
                    self.audio_meter_peak,
                    active,
                    language,
                ));
            }
            if show_status {
                ui.label(format!(
                    "Capture: {}",
                    self.runtime_log_cache.latest_capture()
                ));
                ui.label(format!("Gate: {}", self.runtime_log_cache.latest_gate()));
            }
        };

        level_gauge(
            ui,
            palette,
            audio_meter_level(self.audio_meter_level, self.runtime_state, active),
            gauge_width,
            hint.map(|(short, _)| ui_text(language, short)),
        )
        .on_hover_ui(tooltip);

        let device_label = audio_device_label(device, label_chars);
        let text = if show_status {
            let status = if active {
                UiTextKey::Recording
            } else if device_error.is_some() {
                UiTextKey::CompactError
            } else if capped {
                UiTextKey::MicLimitReached
            } else if opening {
                UiTextKey::MicOpening
            } else {
                match self.display_runtime_state() {
                    RuntimeState::Stopped => UiTextKey::CompactIdle,
                    RuntimeState::Starting => UiTextKey::Starting,
                    RuntimeState::Running => UiTextKey::Ready,
                }
            };
            format!("{} - {device_label}", ui_text(language, status))
        } else {
            device_label
        };
        let color = if device_error.is_some() {
            palette.error_text
        } else if active {
            palette.accent_blue
        } else {
            palette.text_muted
        };
        ui.add_sized(
            egui::vec2(label_width, 18.0),
            egui::Label::new(
                icon_text(icons::ICON_MIC.codepoint, text)
                    .size(12.0)
                    .color(color),
            )
            .truncate(),
        )
        .on_hover_ui(tooltip);
    }
}

fn level_gauge(
    ui: &mut egui::Ui,
    palette: UiPalette,
    level: f32,
    width: f32,
    idle_hint: Option<&str>,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 18.0), egui::Sense::hover());
    if !ui.is_rect_visible(rect) {
        return response;
    }

    let painter = ui.painter_at(rect);
    painter.rect(
        rect,
        8.0,
        palette.header_bg,
        egui::Stroke::new(0.8, palette.border_soft),
        egui::StrokeKind::Inside,
    );
    // Use the gauge itself for the idle prompt so it needs no additional space.
    if let Some(hint) = idle_hint {
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            hint,
            egui::FontId::proportional(10.0),
            palette.text_muted,
        );
        return response;
    }

    let segments = 18;
    let gap = 2.0;
    let segment_width = (rect.width() - gap * (segments - 1) as f32) / segments as f32;
    for index in 0..segments {
        let start_x = rect.left() + index as f32 * (segment_width + gap);
        let segment_rect = egui::Rect::from_min_size(
            egui::pos2(start_x, rect.top() + 3.0),
            egui::vec2(segment_width, rect.height() - 6.0),
        );
        let threshold = (index + 1) as f32 / segments as f32;
        let color = if level >= threshold {
            gauge_color_for_position(index as f32 / (segments - 1) as f32, palette)
        } else {
            palette.border_soft
        };
        painter.rect_filled(segment_rect, 3.0, color);
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::test_support::test_app;

    fn view_labels(app: &mut WhisperDictateApp, compact: bool) -> Vec<String> {
        let palette = ui_palette(&app.settings.ui_theme);
        let mut frame = egui::Context::default().run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(680.0, 420.0),
                )),
                ..Default::default()
            },
            |ui| {
                if compact {
                    app.compact_panel(ui, palette);
                } else {
                    app.runtime_tab(ui);
                }
            },
        );
        frame.textures_delta.clear();
        frame
            .shapes
            .into_iter()
            .filter_map(|paint| match paint.shape {
                egui::Shape::Text(text) => Some(
                    text.galley
                        .rows
                        .iter()
                        .flat_map(|row| row.glyphs.iter().map(|glyph| glyph.chr))
                        .collect(),
                ),
                _ => None,
            })
            .collect()
    }

    // Paint only the meter. Compare its fills with its own silent baseline,
    // independent of the theme, widget height, and number of segments.
    fn meter_fills(app: &WhisperDictateApp) -> Vec<egui::Color32> {
        let palette = ui_palette(&app.settings.ui_theme);
        let mut frame = egui::Context::default().run_ui(Default::default(), |ui| {
            ui.horizontal(|ui| app.mic_meter(ui, palette, 120.0, 180.0, 24, true));
        });
        frame.textures_delta.clear();
        frame
            .shapes
            .into_iter()
            .filter_map(|paint| match paint.shape {
                egui::Shape::Rect(rect) => Some(rect.fill),
                _ => None,
            })
            .collect()
    }

    fn worker_event(app: &mut WhisperDictateApp, payload: serde_json::Value) {
        app.handle_worker_event(&WorkerEvent {
            event: payload["event"].as_str().unwrap().to_owned(),
            state: payload["state"].as_str().map(str::to_owned),
            payload,
        });
    }

    fn assert_painted(labels: &[String], expected: &str) {
        assert!(
            labels.iter().any(|text| text.contains(expected)),
            "expected {expected:?} in {labels:?}",
        );
    }

    #[test]
    fn ready_live_meter_paints_applied_microphone_and_shortcut_without_a_capture() {
        let mut app = test_app(AppSettings {
            audio_device: "USB Mic".to_owned(),
            ui_language: "en".to_owned(),
            toggle_mode: false,
            ..AppSettings::default()
        });
        app.runtime_state = RuntimeState::Running;
        // A pending settings edit is not used by the running worker yet.
        app.settings.audio_device = "Pending Mic".to_owned();
        worker_event(
            &mut app,
            serde_json::json!({"event":"status", "state":"ready"}),
        );

        let labels = view_labels(&mut app, false);
        assert_painted(&labels, "Ready - USB Mic");
        assert_painted(&labels, "Hold shortcut");

        app.applied_settings.audio_device.clear();
        app.applied_settings.toggle_mode = true;
        let labels = view_labels(&mut app, false);
        assert_painted(&labels, "Ready - System default");
        assert_painted(&labels, "Press shortcut");
    }

    #[test]
    fn live_meter_paints_worker_levels_and_capture_device_only_during_capture() {
        let mut app = test_app(AppSettings {
            audio_device: "USB Mic".to_owned(),
            ui_language: "en".to_owned(),
            ..AppSettings::default()
        });
        app.runtime_state = RuntimeState::Running;
        worker_event(
            &mut app,
            serde_json::json!({"event":"status", "state":"opening"}),
        );
        let labels = view_labels(&mut app, false);
        assert_painted(&labels, "Opening - USB Mic");

        worker_event(
            &mut app,
            serde_json::json!({"event":"status", "state":"audio-fallback", "audio_device":"Desk Mic"}),
        );
        worker_event(
            &mut app,
            serde_json::json!({"event":"status", "state":"recording"}),
        );
        let silent = meter_fills(&app);
        let mut previous = 0;
        for level in [0.25, 0.8] {
            worker_event(
                &mut app,
                serde_json::json!({"event":"audio", "state":"recording", "level":level}),
            );
            let labels = view_labels(&mut app, false);
            assert_painted(&labels, "Recording - Desk Mic");
            let filled = meter_fills(&app)
                .iter()
                .zip(&silent)
                .filter(|(now, quiet)| now != quiet)
                .count();
            assert!(
                filled > previous,
                "a louder frame must light more of the meter"
            );
            previous = filled;
        }

        worker_event(
            &mut app,
            serde_json::json!({"event":"status", "state":"ready"}),
        );
        let labels = view_labels(&mut app, false);
        assert_painted(&labels, "Ready - USB Mic");

        worker_event(
            &mut app,
            serde_json::json!({
                "event":"status", "state":"error", "reason":"device_unusable",
                "error":"Cannot open USB Mic"
            }),
        );
        let labels = view_labels(&mut app, false);
        assert_painted(&labels, "Error - USB Mic");
        assert_painted(&labels, "Microphone unavailable");
    }

    #[test]
    fn fresh_recordings_show_the_opened_input_in_both_views() {
        for (configured, opened, danish) in [
            ("USB", "USB", "USB"),
            ("", "System default", "Systemstandard"),
        ] {
            let mut app = test_app(AppSettings {
                audio_device: configured.to_owned(),
                ui_language: "da".to_owned(),
                ..AppSettings::default()
            });
            app.runtime_state = RuntimeState::Running;
            worker_event(
                &mut app,
                serde_json::json!({
                    "event":"status","state":"recording","audio_device":opened
                }),
            );
            assert_painted(
                &view_labels(&mut app, false),
                &format!("Optager - {danish}"),
            );
            let labels = view_labels(&mut app, true);
            assert_painted(&labels, "Optager");
            assert_painted(&labels, danish);
        }
    }

    #[test]
    fn full_and_compact_show_the_limit_and_the_correct_finish_shortcut() {
        for (language, toggle, limit, finish, start) in [
            (
                "en",
                false,
                "Limit reached",
                "Release to finish",
                "Hold shortcut",
            ),
            (
                "en",
                true,
                "Limit reached",
                "Press to finish",
                "Press shortcut",
            ),
            (
                "da",
                false,
                "Grænse nået",
                "Slip for at afslutte",
                "Hold genvejen",
            ),
            (
                "da",
                true,
                "Grænse nået",
                "Tryk for at afslutte",
                "Tryk på genvejen",
            ),
        ] {
            let mut app = test_app(AppSettings {
                ui_language: language.to_owned(),
                toggle_mode: toggle,
                audio_device: "USB".to_owned(),
                ..AppSettings::default()
            });
            app.runtime_state = RuntimeState::Running;
            // An unapplied edit must not change what the shortcut does.
            app.settings.toggle_mode = !toggle;
            worker_event(
                &mut app,
                serde_json::json!({"event":"status","state":"opening"}),
            );
            worker_event(
                &mut app,
                serde_json::json!({
                    "event":"audio","state":"recording","audio_device":"Desk","level":0.8
                }),
            );
            worker_event(
                &mut app,
                serde_json::json!({"event":"audio","state":"recording_limit"}),
            );
            // The session and capture forwarder publish on separate threads.
            worker_event(
                &mut app,
                serde_json::json!({"event":"status","state":"recording"}),
            );
            assert!(!app.audio_capture_active);
            assert_eq!(app.audio_meter_level, 0.0);
            for compact in [false, true] {
                let labels = view_labels(&mut app, compact);
                assert_painted(&labels, limit);
                assert_painted(&labels, "Desk");
                assert_painted(&labels, finish);
                assert!(!labels.iter().any(|text| text.contains(start)));
            }
            worker_event(
                &mut app,
                serde_json::json!({"event":"status","state":"transcribing"}),
            );
            assert_eq!(app.pipeline_stage, Some("transcribing"));
            worker_event(
                &mut app,
                serde_json::json!({"event":"status","state":"ready"}),
            );
            for compact in [false, true] {
                let labels = view_labels(&mut app, compact);
                assert_painted(&labels, start);
                assert_painted(&labels, "USB");
                assert!(!labels.iter().any(|text| text.contains(finish)));
            }
        }
    }
}
