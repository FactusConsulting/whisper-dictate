//! runtime lifecycle responsibilities for the desktop controller.

use super::*;

impl WhisperDictateApp {
    pub(in crate::ui) fn start_runtime(&mut self) {
        if self.background_task_label == Some(tasks::RUN_BENCHMARK_LABEL) {
            let message = "Cannot start the runtime while a benchmark is running.";
            self.settings_status = message.to_owned();
            self.runtime_error_revision = self.runtime_error_revision.wrapping_add(1);
            self.last_runtime_error_from_runtime = false;
            self.last_runtime_error = Some(message.to_owned());
            self.append_runtime_log(format!("[ui] start blocked: {message}"));
            return;
        }
        if self.transcript_action_running() {
            let message = "Cannot start the runtime while a transcript action is running.";
            self.settings_status = message.to_owned();
            self.runtime_error_revision = self.runtime_error_revision.wrapping_add(1);
            self.last_runtime_error_from_runtime = false;
            self.last_runtime_error = Some(message.to_owned());
            self.append_runtime_log(format!("[ui] start blocked: {message}"));
            return;
        }
        self.ensure_stt_api_key_loaded_for_runtime();
        if self.cloud_stt_missing_api_key() {
            let message = self.cloud_stt_missing_api_key_message();
            self.settings_status = message.clone();
            self.runtime_error_revision = self.runtime_error_revision.wrapping_add(1);
            self.last_runtime_error_from_runtime = false;
            self.last_runtime_error = Some(message.clone());
            self.append_runtime_log(format!("[ui] start blocked: {message}"));
            return;
        }
        if self.wait_for_model_check(WaitingStart::Start) {
            return;
        }
        if let Some(warning) = self.runtime_whisper_model_warning() {
            self.settings_status = warning.clone();
            self.runtime_error_revision = self.runtime_error_revision.wrapping_add(1);
            self.last_runtime_error_from_runtime = false;
            self.last_runtime_error = Some(warning.clone());
            self.append_runtime_log(format!("[ui] start blocked: {warning}"));
            return;
        }
        let Some(command) = self.command_for_start("start") else {
            return;
        };
        self.cancel_hotkey_verification("normal runtime start requested");
        self.installed_hotkey = None;
        self.worker_ready = false;
        self.last_injection_failed = false;
        self.last_runtime_error_from_runtime = false;
        self.last_runtime_error = None;
        self.active_target_title.clear();
        self.active_target_process.clear();
        self.active_target_id.clear();
        self.clear_audio_meter_and_device();
        self.append_runtime_log(format!("[ui] starting: {}", command.display()));
        if let Err(err) = self.supervisor.start(command) {
            self.pending_runtime_settings = None;
            self.runtime_error_revision = self.runtime_error_revision.wrapping_add(1);
            self.last_runtime_error_from_runtime = false;
            self.last_runtime_error = Some(err.to_string());
            self.append_runtime_log(format!("[ui] start failed: {err}"));
        } else {
            self.gpu_start.suspend();
            self.pending_runtime_settings = Some(self.settings.clone());
            self.worker_start_time = Some(std::time::Instant::now());
        }
        self.runtime_state = self.supervisor.state();
    }

    pub(in crate::ui) fn stop_runtime(&mut self) {
        self.cancel_waiting_start();
        self.pending_runtime_settings = None;
        self.worker_ready = false;
        self.last_injection_failed = false;
        self.last_runtime_error_from_runtime = false;
        self.last_runtime_error = None;
        self.installed_hotkey = None;
        self.active_target_title.clear();
        self.active_target_process.clear();
        self.active_target_id.clear();
        self.clear_audio_meter_and_device();
        self.clear_pipeline_progress();
        self.append_runtime_log("[ui] stopping runtime");
        if let Err(err) = self.supervisor.stop() {
            self.append_runtime_log(format!("[ui] stop failed: {err}"));
        }
        self.runtime_state = self.supervisor.state();
    }

    pub(in crate::ui) fn restart_runtime(&mut self) {
        self.restart_runtime_inner(false);
    }

    pub(in crate::ui) fn restart_runtime_after_credential_change(&mut self) {
        self.restart_runtime_inner(true);
    }

    pub(super) fn restart_runtime_inner(&mut self, credential_restart: bool) {
        if self.transcript_action_running() {
            let message = "Cannot restart the runtime while a transcript action is running.";
            self.settings_status = message.to_owned();
            self.runtime_error_revision = self.runtime_error_revision.wrapping_add(1);
            self.last_runtime_error_from_runtime = false;
            self.last_runtime_error = Some(message.to_owned());
            self.append_runtime_log(format!("[ui] restart blocked: {message}"));
            return;
        }
        self.ensure_stt_api_key_loaded_for_runtime();
        if self.cloud_stt_missing_api_key() {
            let message = self.cloud_stt_missing_api_key_message();
            self.settings_status = message.clone();
            self.runtime_error_revision = self.runtime_error_revision.wrapping_add(1);
            self.last_runtime_error_from_runtime = false;
            self.last_runtime_error = Some(message.clone());
            self.append_runtime_log(format!("[ui] restart blocked: {message}"));
            return;
        }
        if self.wait_for_model_check(WaitingStart::Restart {
            credential: credential_restart,
        }) {
            return;
        }
        if let Some(warning) = self.runtime_whisper_model_warning() {
            let status = if self.local_only_change_pending() {
                format!("Restart pending: local-only change is not active. {warning}")
            } else if credential_restart {
                format!("Restart pending: credential change is not active. {warning}")
            } else {
                warning.clone()
            };
            self.settings_status = status.clone();
            self.runtime_error_revision = self.runtime_error_revision.wrapping_add(1);
            self.last_runtime_error_from_runtime = false;
            self.last_runtime_error = Some(status.clone());
            self.append_runtime_log(format!("[ui] restart blocked: {status}"));
            return;
        }
        let Some(command) = self.command_for_start("restart") else {
            return;
        };
        self.installed_hotkey = None;
        self.worker_ready = false;
        self.last_injection_failed = false;
        self.last_runtime_error_from_runtime = false;
        self.last_runtime_error = None;
        self.active_target_title.clear();
        self.active_target_process.clear();
        self.active_target_id.clear();
        self.clear_audio_meter_and_device();
        self.clear_pipeline_progress();
        self.append_runtime_log(format!("[ui] restarting: {}", command.display()));
        if let Err(err) = self.supervisor.restart(command) {
            self.pending_runtime_settings = None;
            self.runtime_error_revision = self.runtime_error_revision.wrapping_add(1);
            self.last_runtime_error_from_runtime = false;
            self.last_runtime_error = Some(err.to_string());
            self.append_runtime_log(format!("[ui] restart failed: {err}"));
        } else {
            self.pending_runtime_settings = Some(self.settings.clone());
        }
        self.runtime_state = self.supervisor.state();
    }

    fn command_for_start(&mut self, operation: &str) -> Option<WorkerCommand> {
        match self.runtime_worker_command() {
            Ok(command) => Some(command),
            Err(error) => {
                let message = format!("Cannot read speech configuration: {error}");
                self.settings_status = message.clone();
                self.runtime_error_revision = self.runtime_error_revision.wrapping_add(1);
                self.last_runtime_error_from_runtime = false;
                self.last_runtime_error = Some(message.clone());
                self.append_runtime_log(format!("[ui] {operation} blocked: {message}"));
                None
            }
        }
    }

    pub(in crate::ui) fn saved_worker_base_command(&self) -> Result<WorkerCommand> {
        // A malformed or unsupported persisted provider must not be replaced
        // by the default provider, which owns a different credential.
        let provider = config::load_explicit_stt_provider()?
            .unwrap_or_else(|| self.saved_settings.stt_provider.clone());
        let mut command = default_worker_command();
        command.runtime.set_stt_provider(provider);
        Ok(command)
    }

    pub(in crate::ui) fn runtime_worker_command(&self) -> Result<WorkerCommand> {
        if crate::diag::trace_enabled() {
            crate::diag::log!("[ui/trace] building isolated native runtime settings snapshot");
        }
        let mut command = self.saved_worker_base_command()?;
        if let Some(xkb_layout) = effective_xkb_layout(&self.settings) {
            command
                .runtime
                .set(XKB_LAYOUT_ENV, xkb_layout)
                .expect("xkb layout is a schema-backed runtime setting");
        }
        let local_hviske =
            self.settings.stt_backend == "openai" && self.local_hviske_model().is_some();
        if self.settings.stt_backend == "openai" && !local_hviske {
            let key = self.stt_api_key_input.trim();
            if !key.is_empty() {
                command
                    .runtime
                    .set(STT_API_KEY_ENV, key)
                    .expect("STT credential is a scoped runtime value");
            }
        }
        // Bind each credential to the endpoint it was resolved for.
        use crate::runtime::cloud_api_keys::PostKeyProvenance;
        let mut post_key_provenance = PostKeyProvenance::None;
        if matches!(self.settings.post_processor.as_str(), "openai" | "groq") {
            let post_key = self.post_api_key_input.trim();
            let stt_key = self.stt_api_key_input.trim();
            // A keyless STT route must drop only an actual STT fallback, not
            // an independently configured post key with the same value.
            let loaded_stt_fallback = self.post_api_key_from_stt_fallback
                && post_key == self.saved_post_api_key_input.trim();
            let (key, provenance) = if local_hviske {
                if loaded_stt_fallback {
                    ("", PostKeyProvenance::None)
                } else {
                    (post_key, PostKeyProvenance::PostSpecific)
                }
            } else if post_key.is_empty() {
                (stt_key, PostKeyProvenance::SttMirror)
            } else if loaded_stt_fallback || (!stt_key.is_empty() && post_key == stt_key) {
                (post_key, PostKeyProvenance::SttMirror)
            } else {
                (post_key, PostKeyProvenance::PostSpecific)
            };
            if !key.is_empty() {
                // If the value we are about to push equals the ambient
                // `VOICEPI_POST_API_KEY` (i.e. it was loaded from the
                // process env via `load_post_api_key_state`'s env fallback
                // in `ui/api_keys.rs`), the runtime snapshot already
                // carries it as an ambient credential. Skipping the push
                // AND the marker preserves the documented "explicit env
                // keys own their resolution" compatibility contract -- an
                // env-provided key intentionally travels marker-free, and
                // a marker stamped for the current endpoint would
                // otherwise reject the user's own key after any live
                // provider/profile change, with a restart producing the
                // same rejection because the same env value would load and
                // stamp again.
                if command.runtime_credential_is_ambient(POST_API_KEY_ENV, key) {
                    // Caller-owned via the boundary snapshot; keep provenance
                    // unset so endpoint ownership remains with the caller.
                } else {
                    command
                        .runtime
                        .set(POST_API_KEY_ENV, key)
                        .expect("post credential is a scoped runtime value");
                    post_key_provenance = provenance;
                }
            }
        }
        // The UI Start button builds the worker command separately from
        // terminal credential resolution, so without this shim
        // `VOICEPI_POST_API_KEY_ENDPOINT` is never stamped for the primary
        // Windows tray path -- the Groq-to-OpenAI/custom live-change leak
        // stays exploitable through the shipping default flow. This shim
        // stamps the marker with the same saved-credential rules, so
        // `require_endpoint_matches_marker` in the worker enforces the
        // endpoint check regardless of which entry point launched it.
        crate::runtime::cloud_api_keys::stamp_post_api_key_endpoint_marker(
            &mut command,
            post_key_provenance,
            &self.settings.post_processor,
            &self.settings.post_base_url,
            &self.settings.stt_backend,
            &self.settings.stt_base_url,
        );
        Ok(command)
    }

    pub(in crate::ui) fn transcript_action_running(&self) -> bool {
        self.background_task.is_some()
            && matches!(
                self.background_task_label,
                Some(crate::ui::tasks::REINJECT_LAST_LABEL | crate::ui::tasks::RETRY_LAST_LABEL)
            )
    }
}
