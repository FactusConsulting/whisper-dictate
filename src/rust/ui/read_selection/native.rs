use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{bounded, Receiver, Sender, TryRecvError};

use super::{conflicts, egui, parse, validate, AppSettings, WhisperDictateApp};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as platform;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as platform;

const MAX_CHARS: usize = 3000;
const NO_SELECTION: &str = "Select text in a focused, accessible text control and try again.";
const LOCAL_ONLY: &str = "Local-only mode blocks reading aloud with OpenAI.";
const UNAVAILABLE: &str = "Could not register the read-aloud shortcut. Choose another shortcut.";
const STALE: &str = "Selection expired. Press the read-aloud shortcut again.";
const STOPPED: &str = "Reading stopped.";
const WORKER_ERROR: &str = "The read-aloud worker stopped unexpectedly.";

type Result<T, E = &'static str> = std::result::Result<T, E>;

struct Press {
    at: Instant,
    #[cfg(windows)]
    foreground: usize,
}

struct Listener {
    events: Receiver<Result<Press>>,
    // Dropping the only sender stops native event processing and releases the binding.
    _stop: Sender<()>,
}

impl Listener {
    fn start(raw: &str, ctx: &egui::Context) -> Result<Self> {
        let raw = raw.to_owned();
        let ctx = ctx.clone();
        let (tx, events) = bounded(2);
        let (stop, stopping) = bounded(1);
        std::thread::Builder::new()
            .name("read-selection-hotkey".to_owned())
            .spawn(move || {
                let wake = ctx.clone();
                let sender = tx.clone();
                let press = move || {
                    let _ = sender.try_send(Ok(Press {
                        at: Instant::now(),
                        #[cfg(windows)]
                        foreground: platform::foreground(),
                    }));
                    wake.request_repaint();
                };
                if let Err(message) = platform::listen(&raw, stopping, press) {
                    let _ = tx.try_send(Err(message));
                    ctx.request_repaint();
                }
            })
            .map_err(|_| UNAVAILABLE)?;
        Ok(Self {
            events,
            _stop: stop,
        })
    }
}

enum Progress {
    Speaking,
    Done(Result<()>),
}

struct Job {
    stop: Arc<AtomicBool>,
    updates: Receiver<Progress>,
    deadline: Instant,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

impl Job {
    fn start(press: Press, voice: String, ctx: &egui::Context) -> Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let cancel = Arc::clone(&stop);
        let ctx = ctx.clone();
        let (tx, updates) = bounded(2);
        let deadline = press.at + Duration::from_secs(3);
        std::thread::Builder::new()
            .name("read-selection".to_owned())
            .spawn(move || {
                let result = read(press, &voice, cancel, &tx);
                let _ = tx.send(Progress::Done(result));
                ctx.request_repaint();
            })
            .map_err(|_| WORKER_ERROR)?;
        Ok(Self {
            stop,
            updates,
            deadline,
        })
    }

    fn poll(&mut self) -> Option<Result<()>> {
        loop {
            match self.updates.try_recv() {
                Ok(Progress::Speaking) => {
                    self.deadline = Instant::now() + crate::speech_output::TOTAL_TIMEOUT;
                }
                Ok(Progress::Done(result)) => return Some(result),
                Err(TryRecvError::Disconnected) => return Some(Err(WORKER_ERROR)),
                Err(TryRecvError::Empty) if Instant::now() >= self.deadline => {
                    return Some(Err("Reading the selection timed out."));
                }
                Err(TryRecvError::Empty) => return None,
            }
        }
    }
}

fn selection_allowed(text: &str) -> Result<()> {
    if text.trim().is_empty() || text.contains('\0') {
        return Err(NO_SELECTION);
    }
    if text.chars().nth(MAX_CHARS).is_some() {
        return Err("Select at most 3000 characters to read aloud.");
    }
    Ok(())
}

fn read(press: Press, voice: &str, stop: Arc<AtomicBool>, tx: &Sender<Progress>) -> Result<()> {
    if press.at.elapsed() > Duration::from_millis(500) {
        return Err(STALE);
    }
    if stop.load(Ordering::Acquire) {
        return Err(STOPPED);
    }
    let text = platform::selection(&press)?;
    selection_allowed(&text)?;
    if stop.load(Ordering::Acquire) {
        return Err(STOPPED);
    }
    let key = WhisperDictateApp::read_selection_api_key()
        .filter(|key| !key.trim().is_empty())
        .ok_or("Save an OpenAI API key to read aloud.")?;
    // A keyring prompt or a blocked accessibility provider can outlive
    // the user's gesture. Never submit the passage after a delayed unlock.
    if press.at.elapsed() > Duration::from_secs(3) {
        return Err(STALE);
    }
    if env_local_only() {
        return Err(LOCAL_ONLY);
    }
    tx.send(Progress::Speaking).map_err(|_| STOPPED)?;
    crate::speech_output::speak(key.trim(), voice, &text, stop)
}

fn env_local_only() -> bool {
    match std::env::var("VOICEPI_LOCAL_ONLY") {
        Ok(value) => crate::privacy::truthy(Some(&value)),
        Err(std::env::VarError::NotUnicode(_)) => true,
        Err(std::env::VarError::NotPresent) => false,
    }
}

#[derive(Default)]
pub(super) struct State {
    configured: String,
    listener: Option<Listener>,
    job: Option<Job>,
}

impl State {
    fn bind(&mut self, settings: &AppSettings, ctx: &egui::Context) -> Result<()> {
        self.listener = None;
        self.job = None;
        self.configured.clone_from(&settings.read_selection_hotkey);
        validate(settings).map_err(|_| UNAVAILABLE)?;
        self.listener = Some(Listener::start(&self.configured, ctx)?);
        Ok(())
    }

    fn next_press(&mut self) -> Result<Option<Press>> {
        let Some(listener) = self.listener.as_ref() else {
            return Ok(None);
        };
        let event = match listener.events.try_recv() {
            Ok(Ok(press)) => {
                // A rapid start/stop pair must not start a late upload.
                if self.job.take().is_some() {
                    let _ = listener.events.try_recv();
                    return Err(STOPPED);
                }
                if listener.events.try_recv().is_ok() {
                    return Err(STOPPED);
                }
                return Ok(Some(press));
            }
            Ok(Err(message)) => message,
            Err(TryRecvError::Disconnected) => UNAVAILABLE,
            Err(TryRecvError::Empty) => return Ok(None),
        };
        self.listener = None;
        self.job = None;
        Err(event)
    }
}

impl WhisperDictateApp {
    pub(super) fn poll_native_selection(&mut self, ctx: &egui::Context) {
        let raw = &self.saved_settings.read_selection_hotkey;
        let controller = &mut self.read_selection;
        if raw.trim().is_empty()
            || self.hotkey_capture.is_listening()
            || self.hotkey_verification_session.is_some()
        {
            *controller = Default::default();
            return;
        }
        if self.saved_settings.local_only || self.settings.local_only || env_local_only() {
            controller.native = State::default();
            controller.status = Some(LOCAL_ONLY);
            return;
        }
        let state = &mut controller.native;
        if *raw != state.configured {
            controller.status = state.bind(&self.saved_settings, ctx).err();
        }
        // Process a stop before a concurrent completion, never as a new upload.
        let press = match state.next_press() {
            Ok(Some(press)) => press,
            Ok(None) => {
                if let Some(result) = state.job.as_mut().and_then(Job::poll) {
                    controller.status = result.err();
                    state.job = None;
                }
                return;
            }
            Err(message) => {
                controller.status = Some(message);
                return;
            }
        };
        // A saved replacement for a running PTT binding may still be pending a restart.
        if self.runtime_state != crate::runtime::RuntimeState::Stopped
            && parse(raw, false).is_some_and(|binding| conflicts(&binding, &self.applied_settings))
        {
            controller.status = Some("Restart dictation before using this read-aloud shortcut.");
            return;
        }
        match Job::start(press, self.saved_settings.tts_voice.clone(), ctx) {
            Ok(job) => {
                state.job = Some(job);
                controller.status = Some("Reading selection. Press the shortcut again to stop.");
            }
            Err(message) => controller.status = Some(message),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_binary_and_oversized_selections_cannot_reach_speech() {
        for value in ["", " \t\n", "word\0hidden"] {
            assert_eq!(selection_allowed(value), Err(NO_SELECTION));
        }
        let mut text = "ø".repeat(MAX_CHARS);
        assert_eq!(selection_allowed(&text), Ok(()));
        text.push('a');
        assert!(selection_allowed(&text).is_err());
    }

    fn active_job(stop: &Arc<AtomicBool>) -> Job {
        let (_tx, updates) = bounded(1);
        Job {
            stop: Arc::clone(stop),
            updates,
            deadline: Instant::now() + Duration::from_secs(3),
        }
    }

    fn press() -> Press {
        Press {
            at: Instant::now(),
            #[cfg(windows)]
            foreground: 0,
        }
    }

    #[test]
    fn local_only_cancels_an_active_request_before_key_or_selection_access() {
        let mut app = crate::ui::test_support::test_app(AppSettings {
            read_selection_hotkey: "ctrl+shift+f7".into(),
            local_only: false,
            ..Default::default()
        });
        let stop = Arc::new(AtomicBool::new(false));
        app.read_selection.native.job = Some(active_job(&stop));
        app.settings.local_only = true;
        app.poll_read_selection(&egui::Context::default());
        assert!(stop.load(Ordering::Acquire));
        assert_eq!(app.read_selection.status(), Some(LOCAL_ONLY));
    }

    #[test]
    fn second_press_cancels_even_if_the_worker_just_disconnected() {
        let (tx, events) = bounded(2);
        let (shutdown, _rx) = bounded(1);
        let stop = Arc::new(AtomicBool::new(false));
        let mut state = State {
            listener: Some(Listener {
                events,
                _stop: shutdown,
            }),
            job: Some(active_job(&stop)),
            ..Default::default()
        };
        tx.send(Ok(press())).unwrap();
        assert!(matches!(state.next_press(), Err(STOPPED)));
        assert!(stop.load(Ordering::Acquire));
        tx.send(Ok(press())).unwrap();
        tx.send(Ok(press())).unwrap();
        assert!(matches!(state.next_press(), Err(STOPPED)));
        assert!(matches!(state.next_press(), Ok(None)));
    }
}
