<p align="center">
  <img src="assets/whisper-dictate-logo.svg" width="112" height="112" alt="whisper-dictate logo">
</p>

<h1 align="center">whisper-dictate</h1>

<p align="center"><strong>Speak prompts instead of typing them.</strong></p>

<p align="center">
  <img src="assets/live-dictation.png" width="820" alt="Live dictation showing transcripts and microphone signal quality">
</p>

Hold the push-to-talk key and speak. Release the key to insert the transcript into the active text field.

Local Whisper is the default engine. It transcribes on your computer and requires a Vulkan build and a suitable GPU.
The published Linux and Nix packages do not include Vulkan support for Whisper.
Choose a [supported speech backend](docs/STT_BACKENDS.md) before downloading a model.
The app does not switch to a hosted provider automatically.

For online dictation, choose **OpenAI – Accurate** to send each completed recording or **OpenAI – Live** to stream while you speak.
Both support Danish and English in the same recording and can use your dictionary as vocabulary hints.
To hear selected text, set a [read-aloud shortcut](docs/CONFIGURATION.md#read-selected-text-aloud).
These options require an OpenAI API key and incur charges.

## Start dictating

1. **Install**

   - Windows: download the installer from the
     [latest release](https://github.com/FactusConsulting/whisper-dictate/releases/latest),
     or use Chocolatey:

     ```powershell
     choco source add -n=whisper-dictate -s="https://factusconsulting.github.io/whisper-dictate/chocolatey/index.json"
     choco install whisper-dictate --source=whisper-dictate -y
     ```

   - Ubuntu Wayland:

     ```bash
     brew tap factusconsulting/tap
     brew install whisper-dictate
     wd setup-ubuntu
     ```

   - Nix: open the UI without installing a package:

     ```bash
     nix run github:FactusConsulting/whisper-dictate -- ui
     ```

2. **Open the app**

   - Windows: open **whisper-dictate** from the Start menu.
   - Linux: if setup did not open the app, run `wd ui` from an installed package.

3. **Choose your settings.** Select your microphone, push-to-talk key, speech engine, and language.
   Use **Simple** for common settings or **Advanced** for all settings.

4. **Prepare the speech engine.** For local Whisper, download the selected model in **Settings > Speech**.
   Wait for verification to finish. For a hosted provider, configure the endpoint and credentials instead.

5. **Start dictation.** Click **Start**. Put the cursor in the target text field.
   Hold the configured key while you speak. Release it to insert the transcript.

## Terminal use

The UI is the easiest path. The same native runtime is available from a
terminal:

```bash
wd run --key f9 --lang en
```

Useful diagnostics and one-shot commands:

```powershell
wd doctor
wd setup
wd calibrate-mic 5 --json
wd transcribe-file .\recording.wav --json
wd models list
```

`transcribe-file` accepts a 16 kHz mono WAV. Use the configuration reference
for all commands, flags, settings, dictionary options, and backend recipes.

## Supported platforms

| Platform | Recommended installation |
|---|---|
| Windows 10 / 11 | Installer or Chocolatey |
| Ubuntu 24.04 / 26.04 Wayland | Homebrew plus `wd setup-ubuntu` |
| Linux X11 | Release archive or source installer |
| NixOS / Nix | Flake package or NixOS module |

## Documentation

| Task | Documentation |
|---|---|
| Install on Windows, Linux, or Nix | [Installation](docs/INSTALLATION.md) |
| Configure settings, commands, profiles, or post-processing | [Configuration reference](docs/CONFIGURATION.md) |
| Choose local or cloud speech recognition | [Speech-to-text backends](docs/STT_BACKENDS.md) |
| Diagnose microphone quality | [Microphone guide](docs/MICROPHONE.md) |
| Understand the native runtime | [Architecture](docs/ARCHITECTURE.md) |
| Build, test, or contribute | [Contributing](CONTRIBUTING.md) |

## License

MIT - see [LICENSE](LICENSE).
