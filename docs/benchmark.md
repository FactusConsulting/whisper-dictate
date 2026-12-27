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

## Compare dictation models

Record the same Danish, English and mixed technical phrases once. Set post-processing
to **Raw**. For each run, select the model in Speech and save. Use `wd bench`
with a different output file for each run, for example `wd bench > edda.jsonl`.
Compare only recorded items shared by the models. Use Danish items for
Danish-only models such as Edda and Hviske.

For OpenAI, select **Accurate** and **Danish + English**. Run once with
`stt_keywords` off and once with it on. Each run uploads the recordings and
incurs charges. The bilingual setting sends both hints instead of giving the
model each reference language. Keep the dictionary and initial prompt fixed.

Compare `raw_text` before replacements, `term_misses`, `exact_match`, `wer`,
`cer`, `compute_s` and `is_hallucination`. The flag indicates a local detector
match, not a human judgment. Check unexpected extra words manually. The JSON
rows identify the model and keyword setting. **Live** needs a microphone
session: compare release-to-insertion delay separately with push-to-talk.
