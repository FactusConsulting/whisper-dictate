# Benchmark corpus

The [benchmark manifest](../benchmark/corpus.json) contains reference text for Danish, English, technical terms, and terminal commands.
The repository does not include your recordings.

## Record audio

Use the native corpus recorder to capture missing samples one item at a time.
It writes to the per-user audio dir (`%APPDATA%\WhisperDictate\benchmark\audio`
on Windows, the XDG equivalent elsewhere), so recordings survive reinstalls:

```powershell
wd corpus-record <ID>
```

The System tab in the app has a UI equivalent (picker + Record button).

## Run a benchmark

Check your speech and post-processing endpoints before starting the benchmark.
A hosted speech provider receives the audio. A remote post-processor can receive the transcript.

```powershell
wd bench
```

The native runner resolves `benchmark/corpus.json` (app root first, then the
per-user appdata dir), runs the configured backend against every item and
prints per-item JSONL plus one `[benchmark]` summary line. The same code path
drives the System tab's "Run benchmark" button.

Each JSONL row includes backend/model timing plus corpus metadata:

- `reference_text`
- `wer`
- `cer`
- `term_hits`
- `term_misses`
- `exact_match`

Missing audio files are emitted as skipped rows, so it is safe to run the
benchmark before the whole corpus is recorded.
