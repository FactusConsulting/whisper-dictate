//! One OpenAI transcription socket per push-to-talk recording. Network I/O
//! stays off the capture thread, including the initial TLS handshake.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};

use crate::realtime::{self, Intent};

mod pcm;
#[cfg(test)]
mod tests;

// A stalled socket must not accumulate unbounded audio, or silently inject
// a transcript with missing words. The capture thread never waits for space.
const BACKLOG_SAMPLES: usize = 10 * crate::dictate::SR as usize;
const MAX_SESSION: Duration = Duration::from_secs(60 * 60);
const STOP_POLL: Duration = Duration::from_millis(50);

type Preview = Arc<dyn Fn(String) + Send + Sync>;

pub(crate) struct LiveSession {
    shared: Arc<Shared>,
    result: Receiver<Result<String>>,
    timeout: Duration,
}

#[derive(Default)]
struct Shared {
    pending: Mutex<Pending>,
    cancelled: AtomicBool,
    activity: OnceLock<Arc<AtomicBool>>,
}

#[derive(Default)]
struct Pending {
    samples: Vec<f32>,
    released: bool,
    overflow: bool,
    closed: bool,
}

impl Shared {
    fn check_active(&self) -> Result<()> {
        ensure!(
            !self.cancelled.load(Ordering::Acquire)
                && self
                    .activity
                    .get()
                    .is_none_or(|a| a.load(Ordering::Acquire)),
            "live transcription cancelled"
        );
        Ok(())
    }

    fn take_audio(&self, buffer: &mut Vec<f32>) -> Result<bool> {
        buffer.clear();
        let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        ensure!(!pending.overflow, "live transcription audio queue overflow");
        std::mem::swap(buffer, &mut pending.samples);
        Ok(pending.released)
    }
}

impl LiveSession {
    pub(crate) fn start(
        api_key: String,
        timeout_ms: u64,
        language: Option<String>,
        prompt: Option<String>,
        keywords: Vec<String>,
        preview: Preview,
    ) -> Result<Self> {
        ensure!(!api_key.trim().is_empty(), "OpenAI API key is missing");
        let timeout = Duration::from_millis(timeout_ms).min(MAX_SESSION);
        let endpoint = Intent::Transcription.endpoint();
        let shared = Arc::new(Shared::default());
        let worker = Arc::clone(&shared);
        let (tx, result) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("live-transcription".into())
            .spawn(move || {
                let update = session_update(language.as_deref(), prompt, keywords);
                let result = run(&worker, endpoint, &api_key, timeout, update, preview);
                // Stop accepting samples on a connection or API failure. A
                // later overflow must not hide the original error on release.
                worker
                    .pending
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .closed = true;
                let _ = tx.send(result);
            })
            .context("start live transcription worker")?;
        Ok(Self {
            shared,
            result,
            timeout,
        })
    }

    pub(crate) fn with_runtime_activity(self, active: Arc<AtomicBool>) -> Self {
        let _ = self.shared.activity.set(active);
        self
    }

    pub(crate) fn push(&self, pcm: &[f32]) {
        let mut pending = self
            .shared
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if !pending.overflow && !pending.closed {
            if pcm.len() > BACKLOG_SAMPLES - pending.samples.len() {
                pending.overflow = true;
            } else {
                pending.samples.extend_from_slice(pcm);
            }
        }
    }

    pub(crate) fn finish(self) -> Result<String> {
        let deadline = Instant::now() + self.timeout;
        {
            let mut pending = self
                .shared
                .pending
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            ensure!(!pending.overflow, "live transcription audio queue overflow");
            pending.released = true;
        }
        loop {
            self.shared.check_active()?;
            let remaining = deadline.saturating_duration_since(Instant::now());
            ensure!(!remaining.is_zero(), "live transcription timed out");
            match self.result.recv_timeout(remaining.min(STOP_POLL)) {
                Ok(result) => {
                    self.shared.check_active()?;
                    return result;
                }
                Err(RecvTimeoutError::Disconnected) => bail!("live transcription worker exited"),
                Err(RecvTimeoutError::Timeout) => continue,
            }
        }
    }
}

impl Drop for LiveSession {
    fn drop(&mut self) {
        // Never block the capture lifecycle on DNS, TLS or a stalled writer.
        self.shared.cancelled.store(true, Ordering::Release);
    }
}

fn session_update(language: Option<&str>, prompt: Option<String>, keywords: Vec<String>) -> Value {
    let mut transcription = json!({"model": crate::cloud_api::OPENAI_LIVE_MODEL});
    let languages: Vec<_> = language
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if !languages.is_empty() {
        transcription["languages"] = json!(languages);
    }
    if let Some(prompt) = prompt.filter(|s| !s.trim().is_empty()) {
        transcription["prompt"] = Value::String(prompt);
    }
    if !keywords.is_empty() {
        transcription["keywords"] = Value::from(keywords);
    }
    json!({
        "type": "session.update",
        "session": {
            "type": "transcription",
            "audio": {"input": {
                "format": {"type": "audio/pcm", "rate": 24000},
                "transcription": transcription,
                "turn_detection": null
            }}
        }
    })
}

fn run(
    shared: &Shared,
    endpoint: realtime::Endpoint,
    key: &str,
    timeout: Duration,
    update: Value,
    preview: Preview,
) -> Result<String> {
    let start = Instant::now();
    shared.check_active()?;
    let mut socket = realtime::connect(key, endpoint, timeout)?;
    shared.check_active()?;
    socket.send(update)?;
    let mut stream = Stream::default();
    loop {
        shared.check_active()?;
        // The request timeout bounds setup and the wait after release, not
        // the time the user can spend speaking. Cap the entire session too.
        ensure!(start.elapsed() < MAX_SESSION, "live session expired");
        match stream.phase {
            Phase::Opening => ensure!(start.elapsed() < timeout, "live session setup timed out"),
            Phase::Recording => stream.flush(shared, |event| socket.send(event))?,
            Phase::Committed => {}
        }
        if let Some(event) = socket.receive()? {
            shared.check_active()?;
            if let Some(text) = stream.on_event(event, &*preview)? {
                return Ok(text);
            }
        }
    }
}

#[derive(Default, PartialEq)]
enum Phase {
    #[default]
    Opening,
    Recording,
    Committed,
}

#[derive(Default)]
struct Stream {
    phase: Phase,
    buffer: Vec<f32>,
    audio: pcm::Encoder,
    partial: String,
}

impl Stream {
    fn flush(&mut self, shared: &Shared, mut send: impl FnMut(Value) -> Result<()>) -> Result<()> {
        let released = shared.take_audio(&mut self.buffer)?;
        if let Some(encoded) = self.audio.encode(&self.buffer, released) {
            shared.check_active()?;
            let mut append = json!({"type": "input_audio_buffer.append"});
            append["audio"] = Value::String(encoded);
            send(append)?;
        }
        if released {
            shared.check_active()?;
            send(json!({"type": "input_audio_buffer.commit"}))?;
            self.phase = Phase::Committed;
        }
        Ok(())
    }

    fn on_event(&mut self, mut event: Value, preview: &dyn Fn(String)) -> Result<Option<String>> {
        match event["type"].as_str() {
            Some("session.updated") if self.phase == Phase::Opening => {
                self.phase = Phase::Recording;
            }
            Some("conversation.item.input_audio_transcription.delta")
                if self.phase == Phase::Recording =>
            {
                if let Some(delta) = event["delta"].as_str().filter(|s| !s.is_empty()) {
                    self.partial.push_str(delta);
                    // Keep the most recent display window, never a second
                    // unbounded transcript. Only `completed` can be injected.
                    let cap = crate::dictate::session::PREVIEW_TEXT_CHARS;
                    if let Some((offset, _)) = self.partial.char_indices().rev().nth(cap - 1) {
                        self.partial.drain(..offset);
                    }
                    preview(self.partial.clone());
                }
            }
            Some("conversation.item.input_audio_transcription.completed") => {
                ensure!(
                    self.phase == Phase::Committed,
                    "unexpected early transcript"
                );
                let Value::String(text) = event["transcript"].take() else {
                    bail!("live transcription completed without a transcript");
                };
                return Ok(Some(text));
            }
            Some("conversation.item.input_audio_transcription.failed") => {
                bail!("OpenAI could not transcribe the audio");
            }
            _ => {}
        }
        Ok(None)
    }
}
