//! Start and restart wait for the background check of the local model. The
//! file is several gigabytes, so the check can take a while after launch.

use super::*;

/// What to do once the model has been checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum WaitingStart {
    Start,
    Restart { credential: bool },
}

impl WhisperDictateApp {
    /// Whether there is something for Stop to stop, including a waiting start.
    pub(in crate::ui) fn can_stop(&self) -> bool {
        self.runtime_state != crate::runtime::RuntimeState::Stopped || self.waiting_start.is_some()
    }

    pub(super) fn cancel_waiting_start(&mut self) {
        if self.waiting_start.take().is_some() {
            self.settings_status.clear();
            self.append_runtime_log("[ui] waiting start cancelled");
        }
    }

    /// Remember `start` and tell the user if the model is still being checked.
    pub(super) fn wait_for_model_check(&mut self, start: WaitingStart) -> bool {
        if !self.runtime_model_check_pending() {
            self.waiting_start = None;
            return false;
        }
        if self.waiting_start.replace(start).is_none() {
            let message = "Checking the model. Dictation starts when that is done.";
            self.settings_status = message.to_owned();
            self.append_runtime_log(format!("[ui] {message}"));
        }
        true
    }

    /// Continue a waiting start. If the check failed, the start itself reports
    /// what is wrong with the model.
    pub(in crate::ui) fn poll_waiting_start(&mut self) {
        let Some(start) = self.waiting_start else {
            return;
        };
        if self.runtime_model_check_pending() {
            return;
        }
        self.waiting_start = None;
        self.settings_status.clear();
        match start {
            WaitingStart::Start => self.start_runtime(),
            WaitingStart::Restart { credential } => self.restart_runtime_inner(credential),
        }
    }
}

#[cfg(test)]
#[path = "model_wait_tests.rs"]
mod tests;
