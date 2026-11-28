# Installation

Use this page when the README's quick install is not enough.

## Windows 10 / 11

### Installer

Download the `.exe` installer from the
[latest release](https://github.com/FactusConsulting/whisper-dictate/releases/latest):

- `whisper-dictate-windows-setup-<version>.exe`

By default, the installer uses `%LOCALAPPDATA%\Programs\WhisperDictate`. It adds the installation folder to your user PATH.
Use the Start menu or desktop shortcut to open the app.
Use its controls to start, stop, or restart dictation.

Select a local Whisper model in **Settings > Speech recognition**, then download
it from the model section before starting dictation. An existing model file set
through `VOICEPI_WHISPER_MODEL_PATH` takes precedence over the download cache.

When `VOICEPI_LOCAL_ONLY=1` (or **Settings > System > Local-only mode**) is
enabled, network downloads are disabled. Install a catalog model manually into
the user cache, then select it in Settings:

- Windows: `%LOCALAPPDATA%\whisper-dictate\whisper-models\`
- Linux: `${XDG_CACHE_HOME:-$HOME/.cache}/whisper-dictate/whisper-models/`
- macOS: `~/Library/Caches/whisper-dictate/whisper-models/`

The filename must match the catalog entry, for example
`ggml-large-v3.bin`. The application verifies the SHA-256 before treating the
file as available. Alternatively, disable local-only mode, use the model
download section once, and enable the privacy lock again afterward.

### Chocolatey

Windows quick install with Chocolatey CLI 2.x:

```powershell
choco source add -n=whisper-dictate -s="https://factusconsulting.github.io/whisper-dictate/chocolatey/index.json"
choco install whisper-dictate --source=whisper-dictate -y
```

The public source does not require a GitHub account or token. It uses
Chocolatey CLI 2.x NuGet v3 feed support.

Common package commands:

```powershell
choco source list
choco install whisper-dictate --source=whisper-dictate -y
choco upgrade whisper-dictate --source=whisper-dictate -y
choco pin add -n=whisper-dictate
choco uninstall whisper-dictate -y
choco --version
```

The release workflow can also publish to GitHub Packages NuGet or another
configured feed through `CHOCOLATEY_NUGET_SOURCE` and
`CHOCOLATEY_NUGET_API_KEY`.

### Winget Local Manifests

The official `winget-pkgs` path is not active yet. Each release ships a
`whisper-dictate-winget-<version>.zip` asset with local manifests:

```powershell
winget settings --enable LocalManifestFiles
winget install --manifest .\winget
```

Extract the winget archive before running these commands. Use the path to the extracted manifests after `--manifest`.
The installer is unsigned. If SmartScreen warns you, [verify the download](#verify-windows-downloads) before you continue.

### Portable Zip

Extract the Windows ZIP from the release page. Open PowerShell in the extracted `whisper-dictate` folder and run:

```powershell
.\wd-gui.exe
```

Use `wd-gui.exe` for the desktop app. Use `wd.exe` for terminal commands.

The `.exe` installer is still the recommended Windows path.

### Updating From The App

When the update check finds a newer version, the sidebar shows a
"vX.Y.Z available" badge. On Windows, clicking it asks for confirmation
(whisper-dictate closes during the update) and then:

- **Chocolatey install:** opens an administrator PowerShell window (UAC
  prompt) that runs `choco upgrade whisper-dictate --source=whisper-dictate
  --version=X.Y.Z -y` (plus `--prerelease` for a release candidate), then
  starts whisper-dictate again. A failure shows the exit code and waits for
  Enter.
- **Installer install:** downloads `whisper-dictate-windows-setup-X.Y.Z.exe`
  and `sha256sums.txt` from the release, refuses to continue unless the
  SHA-256 matches, and opens the setup wizard.
- **winget install:** opens a PowerShell window that runs
  `winget upgrade --id FactusConsulting.WhisperDictate --exact`, then starts
  whisper-dictate again.

Portable builds open the release page instead. Nothing is downloaded until you
confirm, and the update is blocked while Local-only mode is on.

### Terminal Start

```powershell
wd run --key ctrl_r --lang da
wd.exe run --key ctrl_r --lang da --device vulkan
```

With the installer, the Start-menu **whisper-dictate** shortcut runs the Rust
UI and hosts the dictation runtime natively in-process — the hotkey listener,
coordinator, and session sink all run inside the Rust binary. Set
`VOICEPI_LOG=debug` or `VOICEPI_LOG=trace` before launch to capture
progressively deeper native diagnostics in
`%LOCALAPPDATA%\WhisperDictate\gui-diagnostic.log`.

## Ubuntu 24.04 / 26.04 - Wayland

Requires [Homebrew](https://brew.sh):

```bash
brew tap factusconsulting/tap
brew install whisper-dictate
wd setup-ubuntu
```

`wd setup-ubuntu` installs the Wayland input tools, creates a GNOME launcher, enables login autostart, and opens the app.
If setup adds you to the `input` group, log out and log in again.

The Homebrew package cannot run local Whisper because it lacks Vulkan support for Whisper.
Before you click **Start**, [choose a supported speech backend](STT_BACKENDS.md#when-local-transcription-is-unavailable).
Hold your configured shortcut while speaking. Release it to insert the transcript.

### Update an existing Homebrew installation

Close Whisper Dictate. Run these commands in a terminal:

```bash
brew update && brew upgrade factusconsulting/tap/whisper-dictate
wd --version
```

Check the version against the release you want. Run `wd ui` to open the updated app.

### Start dictation from a terminal

```bash
wd run --key shift_r+ctrl_r --lang da
```

If Wayland hotkeys or injection fail:

```bash
wd doctor
```

## Linux X11

For a release ZIP, replace `X.Y.Z` with the release version:

```bash
unzip whisper-dictate-linux-X.Y.Z.zip
cd whisper-dictate
./wd ui
```

From a source checkout:

```bash
git clone https://github.com/FactusConsulting/whisper-dictate.git
cd whisper-dictate
scripts/linux/install-rust-ui.sh
wd ui
```

The source installer checks for the required compiler, development libraries, and the X11 `xdotool` helper.
It builds the same `shipping` profile as the Linux release. Neither build can transcribe with local Whisper.

The installer creates the `wd` launch wrapper at `~/.local/bin/wd`, places the
Rust binary at `~/.local/lib/whisper-dictate/wd-app`, and adds a desktop entry.
Ensure `~/.local/bin` is on your `PATH` before running `wd ui`.
Developers who need compiler and system-library details
should use the [source build guide](dev/BUILDING.md).

## NixOS / Nix

Run without installing:

```bash
nix run github:FactusConsulting/whisper-dictate -- run --key shift_r+ctrl_r --lang da
```

Install into a profile:

```bash
nix profile install github:FactusConsulting/whisper-dictate
wd run --key shift_r+ctrl_r --lang da
```

NixOS module:

```nix
inputs.whisper-dictate.url = "github:FactusConsulting/whisper-dictate";
```

```nix
imports = [ inputs.whisper-dictate.nixosModules.default ];

services.whisperDictate = {
  enable = true;
  users = [ "yourname" ];
};
```

The module enables Wayland text injection support, adds the udev rule for
`/dev/uinput`, and installs the package system-wide. Log out and back in after
the first activation if group membership changed.

## Verify Windows Downloads

Each release publishes `sha256sums.txt`.

```powershell
(Get-FileHash .\whisper-dictate-windows-setup-<version>.exe -Algorithm SHA256).Hash.ToLower()
```

Unsigned installers may trigger antivirus or SmartScreen warnings because the
app combines microphone capture, a global hotkey, and text injection. Verify the
SHA256 before allowing the installer.
