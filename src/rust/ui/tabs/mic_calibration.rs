//! "Calibrate microphone": measure a few seconds of speech and set the levels
//! that decide whether a recording counts as speech.

use super::super::BackgroundTaskResult;
use super::*;

pub(in crate::ui) const CALIBRATE_MICROPHONE_LABEL: &str = "calibrate microphone";
const CALIBRATION_SECONDS: f64 = 5.0;

/// Outcome of the last calibration, shown next to the button.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::ui) struct MicCalibration {
    pub(in crate::ui) ok: bool,
    pub(in crate::ui) message: String,
}

impl MicCalibration {
    fn failed(message: impl Into<String>) -> Self {
        Self {
            ok: false,
            message: message.into(),
        }
    }
}

impl WhisperDictateApp {
    pub(in crate::ui) fn mic_calibration_row(&mut self, ui: &mut egui::Ui, palette: UiPalette) {
        let running = self.background_task_label == Some(CALIBRATE_MICROPHONE_LABEL);
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    self.background_task.is_none(),
                    egui::Button::new(tr(ui, "Calibrate microphone")),
                )
                .on_hover_text(
                    tr(ui, "Records 5 seconds from the selected microphone and sets the levels below. The recording is not saved or sent anywhere."),
                )
                .clicked()
            {
                self.start_mic_calibration();
            }
            if running {
                ui.add(egui::Spinner::new().size(14.0));
                ui.label(tr(ui, "Speak normally for 5 seconds..."));
            } else if let Some(result) = &self.mic_calibration {
                let color = if result.ok {
                    palette.ok_text
                } else {
                    palette.warn_text
                };
                ui.colored_label(color, tr_text(ui, &result.message));
            }
        });
        ui.add_space(6.0);
    }

    /// The settings a measurement is for; a newer edit to any of them wins.
    fn calibration_inputs(&self) -> [String; 4] {
        [
            self.settings.audio_device.clone(),
            self.settings.min_input_dbfs.clone(),
            self.settings.min_snr_db.clone(),
            self.settings.target_dbfs.clone(),
        ]
    }

    fn start_mic_calibration(&mut self) {
        self.start_mic_calibration_with(crate::calibration::measure_microphone);
    }

    pub(in crate::ui) fn start_mic_calibration_with(
        &mut self,
        measure: fn(&str, f64) -> anyhow::Result<crate::calibration::CalibrationReport>,
    ) {
        self.mic_calibration = None;
        self.mic_calibration_inputs = Some(self.calibration_inputs());
        let device = self.settings.audio_device.trim().to_owned();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let measured = measure(&device, CALIBRATION_SECONDS)
                .and_then(|report| Ok(serde_json::to_string(&report)?));
            let (stdout, error) = match measured {
                Ok(report) => (report, None),
                Err(error) => (String::new(), Some(format!("{error:#}"))),
            };
            let _ = tx.send(BackgroundTaskResult {
                label: CALIBRATE_MICROPHONE_LABEL,
                command: format!("calibrate microphone {device:?} (native)"),
                stdout,
                stderr: String::new(),
                success: error.is_none(),
                code: None,
                error,
            });
        });
        self.background_task = Some(rx);
        self.background_task_label = Some(CALIBRATE_MICROPHONE_LABEL);
    }

    /// Fill in the levels as an unsaved edit. A measurement may only make the
    /// defaults more permissive: one loud sample must not cause later, quieter
    /// speech to be ignored.
    pub(in crate::ui) fn apply_mic_calibration(&mut self, result: &BackgroundTaskResult) {
        let unchanged = self.mic_calibration_inputs.take() == Some(self.calibration_inputs());
        let outcome = match &result.error {
            Some(error) => MicCalibration::failed(format!("Calibration failed: {error}")),
            None if !unchanged => MicCalibration::failed(
                "Nothing was changed: the microphone or the levels were edited during calibration.",
            ),
            None => self.calibrated_levels(&result.stdout),
        };
        self.append_runtime_log(format!("[ui] calibration: {}", outcome.message));
        self.mic_calibration = Some(outcome);
    }

    fn calibrated_levels(&mut self, report: &str) -> MicCalibration {
        let report: serde_json::Value = serde_json::from_str(report).unwrap_or_default();
        let warnings = report["warnings"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(serde_json::Value::as_str)
            .collect::<Vec<_>>()
            .join(", ");
        if report["status"] == "fail" {
            return MicCalibration::failed(format!(
                "Nothing was changed: {warnings}. Move closer, raise the microphone volume or reduce the noise, then try again."
            ));
        }
        let defaults = AppSettings::default();
        let Some(min_input) = permissive_level(
            report["recommended"]["VOICEPI_MIN_INPUT_DBFS"].as_str(),
            &defaults.min_input_dbfs,
        ) else {
            return MicCalibration::failed("Calibration failed: the measurement was not readable");
        };
        self.settings.min_input_dbfs = min_input;
        self.settings.min_snr_db = defaults.min_snr_db;
        self.settings.target_dbfs = defaults.target_dbfs;
        let message = if warnings.is_empty() {
            "Your microphone works well. The levels are set. Save settings to keep them.".to_owned()
        } else {
            format!("Usable, but {warnings}. The levels are set. Save settings to keep them.")
        };
        MicCalibration { ok: true, message }
    }
}

/// The lower of the measured and the default level, as a settings value.
fn permissive_level(measured: Option<&str>, default: &str) -> Option<String> {
    let measured: f64 = measured?.trim().parse().ok()?;
    let limit: f64 = default.trim().parse().ok()?;
    measured
        .is_finite()
        .then(|| format!("{:.0}", measured.min(limit)))
}

#[cfg(test)]
#[path = "mic_calibration_tests.rs"]
mod tests;
