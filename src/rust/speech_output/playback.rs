//! Feed bounded 24 kHz mono chunks to the default device without blocking its callback.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, StreamConfig};
use crossbeam_channel::{
    bounded, Receiver, RecvTimeoutError, SendTimeoutError, Sender, TryRecvError,
};

use super::{Arc, AtomicBool, Duration, Instant, Ordering, Request, Result, AUDIO_ERROR, RATE};

const POLL: Duration = Duration::from_millis(20);

pub(super) struct Output {
    tx: Sender<Vec<u8>>,
    drained: Receiver<Instant>,
    failed: Arc<AtomicBool>,
    _stream: cpal::Stream,
}

impl Output {
    pub(super) fn open(request: &Request) -> Result<Self> {
        let device = cpal::default_host()
            .default_output_device()
            .ok_or(AUDIO_ERROR)?;
        let config = device.default_output_config().map_err(|_| AUDIO_ERROR)?;
        match config.sample_format() {
            SampleFormat::F32 => Self::build::<f32>(device, config.config(), request),
            SampleFormat::I16 => Self::build::<i16>(device, config.config(), request),
            SampleFormat::I32 => Self::build::<i32>(device, config.config(), request),
            SampleFormat::U16 => Self::build::<u16>(device, config.config(), request),
            _ => Err(AUDIO_ERROR),
        }
    }

    fn build<T: SizedSample + FromSample<f32>>(
        device: cpal::Device,
        config: StreamConfig,
        request: &Request,
    ) -> Result<Self> {
        let channels = usize::from(config.channels);
        let rate = config.sample_rate;
        let (tx, rx) = bounded(128);
        let (finished, drained) = bounded(1);
        let failed = Arc::new(AtomicBool::new(false));
        let on_error = Arc::clone(&failed);
        let stop = Arc::clone(&request.stop);
        let mut player = Player::new(rx, rate);
        let stream = device
            .build_output_stream::<T, _, _>(
                config,
                move |buffer, info| {
                    if stop.load(Ordering::Acquire) || player.done {
                        buffer.fill(T::EQUILIBRIUM);
                        return;
                    }
                    player.fill(buffer, channels);
                    if player.done {
                        // The callback supplies a future buffer. Keep the stream
                        // alive through that buffer, not just the last dequeue.
                        let time = info.timestamp();
                        let latency = time.playback.duration_since(time.callback);
                        let length = Duration::from_secs_f64(
                            (buffer.len() / channels) as f64 / f64::from(rate),
                        );
                        let _ = finished.try_send(Instant::now() + latency + length);
                    }
                },
                move |_| on_error.store(true, Ordering::Release),
                Some(Duration::from_secs(3)),
            )
            .map_err(|_| AUDIO_ERROR)?;
        stream.play().map_err(|_| AUDIO_ERROR)?;
        Ok(Self {
            tx,
            drained,
            failed,
            _stream: stream,
        })
    }

    pub(super) fn check(&self) -> Result<()> {
        if self.failed.load(Ordering::Acquire) {
            Err(AUDIO_ERROR)
        } else {
            Ok(())
        }
    }

    pub(super) fn enqueue(&self, mut pcm: Vec<u8>, request: &Request) -> Result<()> {
        loop {
            request.check()?;
            self.check()?;
            match self.tx.send_timeout(pcm, POLL) {
                Ok(()) => return Ok(()),
                Err(SendTimeoutError::Timeout(chunk)) => pcm = chunk,
                Err(SendTimeoutError::Disconnected(_)) => return Err(AUDIO_ERROR),
            }
        }
    }

    pub(super) fn finish(self, request: &Request) -> Result<()> {
        drop(self.tx);
        let mut end = None;
        loop {
            request.check()?;
            if self.failed.load(Ordering::Acquire) {
                return Err(AUDIO_ERROR);
            }
            if let Some(deadline) = end {
                if Instant::now() >= deadline {
                    return Ok(());
                }
                std::thread::sleep(POLL);
            } else {
                match self.drained.recv_timeout(POLL) {
                    Ok(deadline) => end = Some(deadline),
                    Err(RecvTimeoutError::Disconnected) => return Err(AUDIO_ERROR),
                    Err(RecvTimeoutError::Timeout) => {}
                }
            }
        }
    }
}

struct Player {
    rx: Receiver<Vec<u8>>,
    chunk: Vec<u8>,
    offset: usize,
    rate: u32,
    phase: u32,
    previous: Option<f32>,
    done: bool,
}

impl Player {
    fn new(rx: Receiver<Vec<u8>>, rate: u32) -> Self {
        Self {
            rx,
            chunk: Vec::new(),
            offset: 0,
            rate,
            phase: 0,
            previous: None,
            done: false,
        }
    }

    fn peek(&mut self) -> Option<f32> {
        if self.offset == self.chunk.len() {
            match self.rx.try_recv() {
                Ok(chunk) => {
                    self.chunk = chunk;
                    self.offset = 0;
                }
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => {
                    self.done = true;
                    return None;
                }
            }
        }
        let bytes = &self.chunk[self.offset..];
        Some(f32::from(i16::from_le_bytes([bytes[0], bytes[1]])) / 32768.0)
    }

    // Rational phase avoids drift at 44.1 kHz. A network underrun inserts
    // silence without skipping source samples or resetting the fractional phase.
    fn sample(&mut self) -> Option<f32> {
        while self.phase >= self.rate || self.previous.is_none() {
            self.previous = Some(self.peek()?);
            self.offset += 2;
            self.phase = self.phase.saturating_sub(self.rate);
        }
        let previous = self.previous?;
        let sample = if self.phase == 0 {
            previous
        } else {
            previous + (self.peek()? - previous) * (self.phase as f32 / self.rate as f32)
        };
        self.phase += RATE;
        Some(sample)
    }

    fn fill<T: SizedSample + FromSample<f32>>(&mut self, buffer: &mut [T], channels: usize) {
        for (index, frame) in buffer.chunks_exact_mut(channels).enumerate() {
            let Some(sample) = self.sample() else {
                buffer[index * channels..].fill(T::EQUILIBRIUM);
                return;
            };
            frame.fill(T::from_sample(sample));
        }
    }
}

/// ALSA caches its configuration process-wide. Use a private default device
/// in a child so other audio tests and the user's speakers are never involved.
#[cfg(all(test, target_os = "linux"))]
pub(super) fn with_null_device(test_name: &str, run: impl FnOnce()) {
    const CHILD: &str = "WD_ALSA_NULL_TEST";
    let config = "pcm.!default { type null }\n";
    if std::env::var(CHILD).as_deref() == Ok(test_name) {
        let path = std::env::var_os("ALSA_CONFIG_PATH").unwrap();
        assert_eq!(std::fs::read_to_string(path).unwrap(), config);
        run();
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("alsa.conf");
    std::fs::write(&path, config).unwrap();
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test_name, "--nocapture"])
        .env(CHILD, test_name)
        .env("ALSA_CONFIG_PATH", path)
        .output()
        .unwrap();
    assert!(
        output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
        "{output:?}"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn playback_drains_queued_audio_and_stop_interrupts_producers() {
        with_null_device(
            "speech_output::playback::tests::playback_drains_queued_audio_and_stop_interrupts_producers",
            || {
                let request = Request {
                    stop: Arc::new(AtomicBool::new(false)),
                    deadline: Instant::now() + Duration::from_secs(5),
                };
                let output = Output::open(&request).unwrap();
                for _ in 0..3 {
                    output.enqueue(vec![16; 960], &request).unwrap();
                }
                output.finish(&request).expect("device drained before timeout");

                let output = Output::open(&request).unwrap();
                output.enqueue(vec![16; 960], &request).unwrap();
                request.stop.store(true, Ordering::Release);
                assert_eq!(output.enqueue(vec![16; 960], &request), Err(super::super::CANCELLED));
                assert_eq!(output.finish(&request), Err(super::super::CANCELLED));
            },
        );
    }

    #[test]
    fn stereo_interpolation_survives_network_gaps_and_drains_only_at_eof() {
        let (tx, rx) = bounded(2);
        let mut player = Player::new(rx, 48_000);
        tx.send(vec![0, 0x80]).unwrap();
        let mut buffer = [1.0_f32; 4];
        player.fill(&mut buffer, 2);
        assert_eq!(buffer, [-1.0, -1.0, 0.0, 0.0]);
        assert!(!player.done);
        tx.send(vec![0, 0x40]).unwrap();
        drop(tx);
        player.fill(&mut buffer, 2);
        assert_eq!(buffer, [-0.25, -0.25, 0.5, 0.5]);
        player.fill(&mut buffer, 2);
        assert_eq!(buffer, [0.0; 4]);
        assert!(player.done);
    }
}
