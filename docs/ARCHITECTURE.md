# whisper-dictate architecture

## Product boundary

whisper-dictate is one native Rust application with two user entry points:

| Surface | Responsibility |
|---|---|
| `wd` CLI | Terminal dictation, configuration, diagnostics, model management, calibration, transcription, history, and text injection. |
| `wd-gui` desktop app | Settings, runtime lifecycle, tray integration, compact status, model downloads, and live diagnostics. |

Both entry points use the same modules under `src/rust`. Shipping builds contain
the complete runtime; reduced developer builds report missing features instead
of selecting a different implementation.

`cli.rs` owns the public parser and stable type re-exports. Command definitions
are grouped by family under `src/rust/cli/`, with matching compatibility tests
under `cli/tests/`. The public commands, arguments and dispatch contracts are
unchanged by these module boundaries.

## Runtime ownership

The desktop app owns one managed in-process runtime. Start, stop, and restart
are explicit state transitions shown in the UI. The compact status surface and
tray are views and controls over that runtime; they do not create additional
instances.

`wd run` owns the same runtime components for the lifetime of its terminal
session. A cross-process lock allows only one active push-to-talk listener per
user when its per-user lock can be acquired. If its directory or file cannot
be created or opened, or the filesystem cannot provide the advisory lock, the
runtime logs a warning and deliberately starts unguarded, so multiple listeners
remain possible in that degraded state.
Stopping the desktop runtime releases a held lock so a terminal session can
take ownership; starting the desktop runtime can be refused while another
process owns it.

## Dictation flow

```text
hotkey press
    -> capture audio
hotkey release
    -> finish the recording boundary
    -> validate and normalize audio
    -> transcribe locally, upload the clip, or commit a live stream
    -> apply dictionary replacements and optional post-processing
    -> inject or print the text
```

The controller serializes lifecycle actions so a session cannot record,
transcribe, and restart concurrently. Errors are surfaced to the UI or terminal
and leave the runtime in an explicit stopped or error state.

`dictate/session/mod.rs` owns the session state and stable public API. Focused
children handle construction, live settings, profile overlays, recording,
cancellation and dictionary application. The transcript pipeline has explicit
decode/classify, replacement, post-processing/formatting and injection phases;
recording teardown still claims the utterance before external work, and the
recording boundary always restores Idle after a completed attempt.

## Settings and credentials

The desktop app and CLI read the same JSON configuration:

- Windows: `%APPDATA%\WhisperDictate\config.json`
- Linux: `${XDG_CONFIG_HOME:-~/.config}/whisper-dictate/config.json`

CLI flags override saved settings for one run. Environment variables provide a
headless compatibility surface. Settings marked live are applied at recording
boundaries; model, backend, device, and hotkey changes require an explicit
runtime restart.

The desktop app uses the operating-system credential store as its primary API
key store. It falls back to `api-keys.json` in the platform configuration
directory when the keyring is disabled, unavailable, or fails verification;
non-Windows platforms also retain that file after a successful keyring write.
Headless sessions can supply the documented API-key environment variables.
Credential values are excluded from normal logs and configuration exports.

## Audio capture and preprocessing

Native capture produces mono 16 kHz frames for the dictation session. The
platform device layer resolves the configured microphone, and the shared DSP
layer applies duration, level, signal-to-noise, gain, and trailing-silence
checks before transcription.

OpenAI Live streams audio during recording, before the final signal checks.
Cancelling discards the result but cannot retract audio already sent.
Live previews are display-only. Only the completed transcript passes through
replacements, post-processing, history and injection.

The microphone is open only while recording. Runtime start (including a
settings restart) only checks, by enumerating devices, which input exists; it
never opens a stream, and with no input device at all the runtime still starts
and reports the missing microphone. The capture device opens when push-to-talk
is pressed (or toggled on); the `recording` status, the start cue and audio
ducking follow only once it is open. It closes when the recording ends, after
the short release tail and before the final transcription pass. Explicit runtime Stop
interrupts that tail and discards the pending recording without starting
transcription. Teardown and the Recording-to-Transcribing decision share a
short lifecycle guard: Stop winning that decision prevents a new pass; a pass
already accepted may finish, but the stopped runtime cannot inject its output.
The guard is released before cues, preview cleanup, STT or other I/O.
This keeps shutdown responsive, and the operating
system's microphone-in-use indicator is off while the runtime is idle. If the
configured microphone cannot be opened, the system-default input is used for
that recording only. A device error during a recording, or reaching
`max_record_s`, closes capture immediately; the recording itself ends at the
next release or toggle press, and nothing reopens a stream in the background.
Opening can take a noticeable moment on some devices (Bluetooth headsets
switching profile); opens slower than 300 ms are reported in the runtime log.
An open that times out inside the audio driver is retried once, then that
device is skipped until the runtime restarts.

| Platform | Capture contract |
|---|---|
| Windows | Native WASAPI/CPAL capture and Windows device enumeration. |
| Linux | CPAL capture with PipeWire-compatible device selection. |

Calibration commands use the same decoding and signal-quality calculations as
normal dictation, so their recommendations match the runtime gate.

## Speech recognition

The supported engines are:

- `whisper`: local whisper.cpp inference using GGML model files;
- `openai`: OpenAI, Groq or a custom HTTP endpoint, including the local
  Hviske service. OpenAI Live uses a dedicated transcription WebSocket.

Live sessions, file transcription and benchmarking resolve typed settings
and provider credentials before they construct the selected backend.
Only push-to-talk supports streaming. Files and benchmarks require a recorded-audio model.

Catalog-managed local models are downloaded only after an explicit user action
and are verified with SHA-256 before use. A model supplied through
`VOICEPI_WHISPER_MODEL_PATH` is checked for a supported file shape but is not
hash-verified, so its integrity remains the user's responsibility. The selected
model is loaded lazily and can be unloaded after the configured idle period.
Shipping builds include the local backend; Windows shipping artifacts also
include Vulkan acceleration.

Cloud credentials are resolved for the configured endpoint, and endpoint
provenance is checked before a stored key is sent. Local-only mode blocks
external speech and post-processing endpoints.

See [STT_BACKENDS.md](STT_BACKENDS.md) for the user-facing backend contract.

## Dictionary and post-processing

Dictionary terms are fitted into bounded term and character budgets before
being added to the transcription prompt. Replacements are applied separately
to the returned text. This keeps prompt size bounded while allowing exact
product-name and vocabulary corrections.

OpenAI receives the base prompt and a separate bounded keyword list.
Disabling keyword hints does not disable local replacements.
Other compatible providers continue to receive their existing prompt format.

Optional post-processing runs after transcription and dictionary replacements.
It can use local Ollama or a configured OpenAI-compatible chat endpoint. The
result then follows the normal history and injection path.

## Text injection

| Platform | Injection contract |
|---|---|
| Windows | Native typing and clipboard paste with focused-window metadata. |
| Linux X11 | Native X11 typing/paste helpers and target-window restoration. |
| Linux Wayland | `ydotool`, `dotool`, or `wtype`, subject to compositor and input-device permissions. |

The runtime captures target metadata when recording begins. Windows and X11
can use an opaque target identifier to inject the text again. Wayland does not
provide a portable target-window identifier, so actions that require restoring
an old target remain unavailable there.

External typing and paste-key helpers have a ten-second deadline, including
stdin writes and output draining. Cancellation terminates their process tree;
captured diagnostics retain only the newest 64 KiB per output stream. A timed-out
helper is not retried through another backend because it may already have typed
part of the transcript. Clipboard reads stop after two seconds and reject
backups over 1 MiB rather than restoring truncated text. Successful clipboard
writers preserve the background selection owner required by Wayland/X11;
failed or timed-out writers are cleaned up.

## Hotkeys

Windows selects among native hotkey drivers according to the requested chord.
Linux X11 uses the native global listener. Linux Wayland uses evdev and requires
read access to keyboard input devices, normally through the `input` group.

The Windows `RegisterHotKey` driver owns one native listener and its
registration lifecycle. Side-specific chords fall back to the raw listener;
switching drivers does not install additional listeners.

The listener emits press and release events into the shared coordinator. The
coordinator owns recording boundaries and ignores duplicate or invalid
transitions. `wd doctor` reports platform permissions and helper readiness;
`wd hotkey` provides bounded listener diagnostics.

`hotkey/capture.rs` retains the diagnostic command's public facade. Its
`capture/events`, `capture/actions`, `capture/command`, and `capture/raw_tap`
children separate chord recognition/output, coordinator decisions, CLI
orchestration, and feature-gated OS-event collection. These use the same
single-owner listener installation path as the dictation runtime.

## UI and observability

Capture queues stay bounded and retain the newest audio during overload. When
a recording loses audio, the normal runtime log warns that its transcript may
be incomplete. Both Minimal and Diagnostic UI log views retain one amber
recording-health warning with the separate queue counts, even alongside a
structured transcript. Debug logging is not required, and copying the final
transcript does not include the warning. `wd dictate-run --json-events` also
emits one `audio_overflow` worker event for that recording with `capture_chunks_dropped`,
`pipeline_events_dropped`, and `pending_frames_dropped`. These count separate
queues; they are not durations and must not be added as a count of samples.
Lossless recordings emit no warning. The notice does not replace the current
recording/transcribing state or mark a working microphone as unavailable.
After capture closes and its forwarder joins, the same three counters are
attached to that recording's `utterance` JSON event and retained in its history
and metrics row. Healthy native captures explicitly carry zero counts; sessions
without capture omit them. Cancelled or rejected recordings do not transfer
their diagnostics to a later transcript. None of these counters represent a
duration or an additional sample count.

The desktop runtime publishes structured state to the main and compact UI:
starting, listening, recording, transcribing, injecting, stopped, or error.
Transcript cards, copy/reinject actions, microphone health, and progress are
derived from that state and retained within bounded session history.

`wd run --json` and `wd dictate-run --json-events` expose non-utterance worker
events as
`{"kind":"worker","event":"status","state":"...","payload":{...}}`.
Alongside the normal pipeline states, microphone status uses these stable
states:

- `audio-fallback`: the configured microphone could not be opened when a
  recording started, so the system-default microphone is used for that
  recording; it is announced once until the configured microphone works again;
- `audio-recovered`: the configured (or system-default) microphone opened again
  after an earlier fallback or failure;
- `error` with `payload.reason="device_unusable"`: capture is currently
  unavailable. `payload.error` reports either that the microphone could not be
  opened (or stopped during a recording) and will be tried again when the next
  recording starts — in toggle mode the current recording must end first, so
  that is the press after next — or, when opens timed out inside the driver twice for
  every candidate, that capture is paused and the runtime must be restarted;
  consumers must not assume retry continues from the reason alone. This status
  is orthogonal to the utterance pipeline state.

Consumers should ignore unknown states for forward compatibility and inspect
`payload.reason` when handling an `error` status.

A `status` event with `state="no_text"` ends a recording that produced no text.
`payload.reason` tells silence apart from failure:

| `payload.reason` | Meaning |
|---|---|
| `no_audio`, `too_short` | Nothing usable was recorded; no transcription was attempted. |
| `too_quiet`, `no_speech` | The audio gate or the transcript filter found no speech. |
| `empty` | Transcription succeeded but returned no text. |
| `transcription_failed` | The model or provider request failed. `payload.error` has the full cause, such as `HTTP 429 ...`. |
| `insufficient_gpu_memory` | The local model did not fit in free GPU memory. `payload.error` has the amounts. |

`payload.error` is present only for the last two. Its wording is for people and can
change; match on `payload.reason`.

Accepted utterances can also be emitted as JSON (`--json` or
`VOICEPI_JSON=1`) and appended to JSONL through `VOICEPI_METRICS_JSONL`. Records
include timing, model/backend, observed acceleration, language confidence,
dictionary changes, injection strategy, and available target metadata.

`VOICEPI_LOG=debug` records lifecycle and backend decisions.
`VOICEPI_LOG=trace` adds detailed hotkey, audio, and session diagnostics. Normal
diagnostics retain output redaction, but Windows trace mode also enables a raw
keyboard hook whose virtual-key and scan codes can reconstruct passwords or
tokens. Treat Windows trace logs as sensitive and share them only privately.

## Platform capability matrix

| Capability | Windows 10/11 | Linux Wayland | Linux X11 |
|---|---|---|---|
| Desktop settings and runtime control | Yes | Yes | Yes |
| Global push-to-talk | Native drivers | evdev with device permission | Native X11 listener |
| Native audio capture | Yes | Yes | Yes |
| Local whisper.cpp | Vulkan GPU | Vulkan GPU with a `whisper-rs-vulkan` build | Vulkan GPU with a `whisper-rs-vulkan` build |
| Cloud OpenAI-compatible STT | Yes | Yes | Yes |
| Text injection | Native type/paste | Helper chain | Native X11 helpers |
| Restore a previous target | Yes | No portable compositor API | Yes |
| Tray integration | Yes | StatusNotifierItem (Waybar, KDE, GNOME with the AppIndicator extension) | StatusNotifierItem |

## Repository ownership

Runtime code lives under `src/rust`, distribution inputs under `packaging`,
automation under `scripts`, and CI/release workflows under `.github/workflows`.
The detailed source boundaries are documented in
[dev/SOURCE_OWNERSHIP.md](dev/SOURCE_OWNERSHIP.md).
