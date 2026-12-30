# Speech-to-text backends

whisper-dictate can transcribe on a supported local GPU or send audio to an
explicitly configured API endpoint. OpenAI, Groq, and custom providers use an
OpenAI-compatible request path for completed recordings. OpenAI Live streams
microphone audio while you hold the dictation key.

| Engine / provider | `stt_backend` | `stt_provider` | Configuration |
|---|---|---|---|
| Local Whisper | `whisper` | _(not used)_ | Use a Vulkan-capable build and GPU, select a model that fits, and optionally set `VOICEPI_WHISPER_MODEL_PATH`. |
| Local Hviske v5.3 and v6 | `openai` | `custom` | Start the [local CUDA service](#run-hviske-on-this-pc) and select a local GPU preset in Speech Settings. No API key is needed. |
| OpenAI | `openai` | `openai` | Set the OpenAI base URL, model, and API key. |
| Groq | `openai` | `groq` | Set `https://api.groq.com/openai/v1`, a supported Whisper model, and a Groq API key. |
| Custom OpenAI-compatible endpoint | `openai` | `custom` | Set the endpoint URL, the model name expected by that server, and its API key. |

Groq is not a separate `stt_backend` value because it speaks the same
OpenAI-compatible transcription API as OpenAI. The runtime still records the
provider separately so it can choose the correct URL, model list, credential,
prompt limit, and provenance label.

If your saved provider is no longer supported, open **Settings > Speech**.
The editor selects local Whisper and keeps your other preferences. Choose a
supported engine and save before starting dictation. The runtime rejects the
old provider instead of sending audio to another service.

Read selection and OpenAI dictation share the saved OpenAI key. If you replace
or remove it through **Read selected text aloud** while OpenAI dictation is running,
restart dictation to apply the change.

## When local transcription is unavailable

Local Whisper and local Hviske require a supported GPU.
Neither falls back to CPU or switches to a hosted provider. If your
GPU cannot fit the chosen model, close other GPU-heavy apps and retry or choose
a smaller supported model, if one is available. If you do not have a suitable
GPU, consider a [hosted provider](#cloud-providers) that supports your language.
The app does not switch providers or send audio just because it recommends
one. Choose and configure a hosted route yourself if you want to use it.
`VOICEPI_LOCAL_ONLY=1` continues to block remote routes; compatible loopback
endpoints remain available.

## Local Whisper

Local transcription uses whisper.cpp with GGML model files. The app must be
built with Vulkan support (`whisper-rs-vulkan` for source builds), and one
Vulkan adapter must have enough memory; the app does not combine memory
across GPUs. Whisper Turbo (`large-v3-turbo`) needs an estimated 2.75 GiB,
while Whisper Quality (`large-v3`) and a ~3.1 GB Edda GGML file need about
4.25 GiB. The estimate for a custom model depends on its file size.

The Windows installer enables Vulkan when built with the Vulkan SDK. The
published Linux bundle and current Nix package do not enable Vulkan for
Whisper. On Linux, build with `--features shipping-vulkan` for local Whisper,
or choose a hosted endpoint with the published bundle.

Settings uses total GPU memory to decide which models to offer. After saving
a local model, look next to **Start** for the estimated requirement and free
memory on one GPU. If there is not enough free memory, choose a smaller model
or explicitly select a hosted provider. The app checks again at startup and
when allocating inference memory; another app can use that memory in the
meantime. A shortfall is reported as a GPU memory error, not as missing speech.
When NVIDIA also reports free physical memory for the adapter, the startup
check uses the lower value rather than relying on Vulkan's process budget.
Whisper never falls back to CPU. The model loads on first use and can be
released after an idle period with `VOICEPI_WHISPER_IDLE_UNLOAD_S`.

### Danish Turbo and Danish Quality

In **Speech → Local Whisper**, choose **Danish Turbo** (`edda-v0.2`) or
**Danish Quality** (`edda-v0.2-large`), download the model, then save and
restart the runtime. Start with Turbo for Danish dictation. Quality uses
the full large-v3 model and requires more GPU memory. Neither model is
downloaded or selected automatically.

Both presets always transcribe in Danish, including preview and file
transcription. The app does not overwrite your language setting. Choose a
multilingual model to use it again. Both presets work offline once downloaded.

### Use an Edda model from a local file

If you already have a compatible Edda GGML file, select local Whisper, set the
device to Vulkan and language to Danish (`da`), and enable no-timestamps
decoding explicitly. A custom file takes precedence over any catalog preset
and does not lock the language. Exit the running app first, then launch it
from the same PowerShell session:

```powershell
$env:VOICEPI_STT_BACKEND = 'whisper'
$env:VOICEPI_DEVICE = 'vulkan'
$env:VOICEPI_WHISPER_MODEL_PATH = 'C:\models\edda.ggml.bin'
$env:VOICEPI_WHISPER_NO_TIMESTAMPS = '1'
$env:VOICEPI_LANG = 'da'
wd ui
```

Use the path to your own GGML file. If `config.json` already specifies the
speech engine, device, or language, set the corresponding values in Settings;
those saved values take precedence over the environment variables.
`VOICEPI_WHISPER_NO_TIMESTAMPS=1` disables timestamp generation during local
decoding, not just timestamp display. There is no automatic Edda detection:
this option applies to any local Whisper model loaded by that process.
Default decoding is unchanged when the variable is unset. When switching
back to a built-in model, remove the model path and no-timestamps variables
from the launch shell, restore your language setting, and restart the app.

## Cloud providers

The cloud engine accepts OpenAI-compatible `/v1/audio/transcriptions`
endpoints. Configure the provider, endpoint, and model in the Speech settings
tab or with environment variables. The supported built-in providers are:

- **OpenAI** — `https://api.openai.com/v1`. Choose `gpt-transcribe` for
  completed audio or `gpt-live-transcribe` for streaming push-to-talk.
- **Groq** — `https://api.groq.com/openai/v1`; models include
  `whisper-large-v3-turbo`, `whisper-large-v3`, and
  `distil-whisper-large-v3-en`.
- **Custom** — any reachable OpenAI-compatible server; enter its URL and
  model name directly.

### Choose an OpenAI mode

In **Settings > Speech**, choose an online option, review the data notice and
save the OpenAI API key. Both options incur [API charges](https://openai.com/api/pricing/).

- **OpenAI – Accurate** waits for key release. It sends one recording after
  the audio checks pass. Use it for `wd transcribe-file` and `wd bench` too.
- **OpenAI – Live** sends audio to OpenAI as you speak, even if you cancel
  later or a signal check rejects the clip. Set `preview_seconds` to `0` to
  hide previews. This does not stop streaming. Only final text is inserted.
  A connection failure does not trigger a second upload.

Select **Danish + English** (`lang=da,en`) for mixed-language dictation.
Use `initial_prompt` for context. With `stt_keywords` enabled, OpenAI also
receives bounded terms from the active dictionary. Disable this option to
omit those hints without changing local replacements. Use only terms that
you are comfortable sharing. See the [OpenAI transcription guide](https://developers.openai.com/api/docs/guides/transcription).

Saved OpenAI selections for discontinued file models use **Accurate**.
This does not change model names on custom servers or enable streaming.

### Third-party Hviske models

In **Speech → Online or your own server → Custom**, choose a **Hosted or external** or a
**Run on this PC** preset. The app shows a license and audio-routing notice
before changing the model.
The published weights are [CC BY-NC 4.0](https://creativecommons.org/licenses/by-nc/4.0/).
For commercial use, [contact syv.ai](https://syv.ai/kontakt).

#### Run Hviske on this PC

The local choices appear only when the app detects an NVIDIA GPU with native
BF16 support (compute capability 8.0 or newer) and enough total VRAM for that
model. v6 needs at least 3.5 GiB, and v5.3 needs at least 6 GiB, on one GPU.
The service checks that there is enough **free** VRAM before loading. A
Vulkan-only GPU cannot run these presets. Although v6 uses a Whisper encoder,
neither checkpoint can load into whisper.cpp.

1. Download the source archive for your Whisper Dictate release and open a
   terminal in the extracted source directory. Use a Python virtual environment
   with Python 3.13 and the correct NVIDIA driver. These dependency commands were
   used on Windows with a CUDA 12.8 wheel; use the
   [PyTorch installer selector](https://pytorch.org/get-started/locally/)
   if your platform requires a different CUDA build. Do not install a CPU wheel.

   ```sh
   python -m pip install --index-url https://download.pytorch.org/whl/cu128 torch==2.10.0
   python -m pip install "transformers==4.57.6" accelerate librosa soundfile sentencepiece protobuf
   ```

2. If you accept the noncommercial license, start the service and leave the
   terminal open:

   ```sh
   python scripts/hviske/service.py --model syvai/hviske-v6 --accept-noncommercial
   ```

   Replace the model ID with `syvai/hviske-v5.3` to run v5.3. Run one variant
   at a time. The first start downloads the pinned weights and model code
   anonymously. The service runs that code at the pinned revision. Add
   `--offline` after the download to use only the local cache. If necessary,
   `--cuda-device N` selects a specific visible CUDA device.

3. In **Speech → Online or your own server → Custom → Run on this PC**, choose the matching
   model and accept the notice. Click **Test local GPU service**, save, and
   start or restart dictation. No API key or custom URL is needed: the local
   preset uses only `http://127.0.0.1:18765`. It refuses to transcribe if the
   matching CUDA model is not loaded. `VOICEPI_LOCAL_ONLY=1` permits this route.
   The status next to **Start** distinguishes a ready service from one you
   still need to start. A service that already loaded the matching model
   does not need the same amount of free memory again.

Both presets transcribe in Danish. Local dictionary replacements still apply;
the models do not receive a custom speech prompt. If you enable a hosted text
post-processor, that is a separate route that can send the transcript off-device.

#### Use a hosted or external Hviske server

Run the model in a separate GPU-backed server that accepts
`POST /v1/audio/transcriptions` and returns JSON with a `text` field. See
the [v5.3 setup](https://huggingface.co/syvai/hviske-v5.3/blob/5d1a09822018702dc51d763e3a867b62d26b3501/README.md#run-with-vllm-openai-compatible-api)
and the [v6 plugin requirements](https://huggingface.co/syvai/hviske-v6/blob/323b5ffdf54ef22196340a0b37cb11e668fefc5a/vllm/README.md).
For v6, verify that your deployment can transcribe audio; a successful
server start alone does not establish compatibility.

Enter the server's `/v1` base URL and save. For a server on the same PC,
`http://127.0.0.1:8000/v1` is the usual URL. The two preset model IDs send
`da` and omit speech prompts to preserve the server's decoder controls;
local dictionary replacements still apply. For [syv.ai's hosted API](https://platform.syv.ai/docs),
use the model ID shown by that service and its API key; its model IDs can
differ from the self-hosted presets.

The UI stores provider credentials in the OS credential store. Headless runs
can use `VOICEPI_STT_API_KEY`, `OPENAI_API_KEY`, or `GROQ_API_KEY` as described
in [`CONFIGURATION.md`](CONFIGURATION.md).

Loopback endpoints remain local when `VOICEPI_LOCAL_ONLY=1` is enabled.

For the complete setting and command reference, see
[`CONFIGURATION.md`](CONFIGURATION.md).
