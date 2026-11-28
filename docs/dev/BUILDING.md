# Building from source

Use a published installer or archive for normal installation. This page is for
developers building the Rust application from a checkout.

## Build profiles

The crate keeps reduced development features separate from supported shipping
profiles:

| Feature/profile | Purpose |
|---|---|
| default (`ui-egui-glow`) | Fast UI/CLI development build without the complete dictation backend. |
| `audio-capture` | Native microphone capture, device enumeration, and resampling. |
| `rust-hotkeys` | Native global hotkey listeners and coordinator. |
| `rust-injection` | Native typing and clipboard injection. |
| `whisper-rs-local` | Build the whisper.cpp adapter. Local Whisper dictation also requires `whisper-rs-vulkan` and a suitable GPU. |
| `nemotron-local` | In-process Nemotron 3.5 decoding through the dynamically loaded NeMo-Speech.cpp C ABI. Official runtime/model assets are cached and verified automatically on first use. |
| `shipping` | Linux release and Nix profile. Includes native capture and injection but not Vulkan for Whisper. |
| `shipping-vulkan` | Adds Vulkan for local Whisper dictation. The Windows installer normally uses this profile. |

Build the Linux release profile with:

```bash
cargo build --locked --release --manifest-path src/rust/Cargo.toml \
  --no-default-features --features shipping
```

A default `cargo run` is intentionally reduced. Use a named shipping profile
when validating an installable application.

## Dev container

The repository dev container supplies the Linux compiler and native libraries
used by CI. From VS Code, use **Dev Containers: Reopen in Container**. From a
terminal:

```bash
npm install -g @devcontainers/cli
devcontainer up --workspace-folder .
devcontainer exec --workspace-folder . cargo test --manifest-path src/rust/Cargo.toml
```

On Windows, start Rancher Desktop with the Moby engine enabled. Open PowerShell at the checkout root.
Make sure `git` and `docker` are on `PATH`. Run the full Linux shipping gate:

```powershell
pwsh -NoProfile -File scripts/dev/dev-check.ps1
```

The script uses the Docker `default` context. The first run needs network access for the image, Rust toolchain, and dependencies.
The script checks Rust formatting. It runs Clippy on all targets with warnings denied, then runs nextest and doctests.
All three Cargo checks use the locked `shipping` profile with default features disabled. Nextest includes the repository policy tests.
It checks `wd --help`, `wd --version`, and `wd config path` with the binary from the test build.

Build state lives in Docker named volumes rather than on the 9p bind mount:
`whisper-dictate-dev-cargo-home` and `whisper-dictate-dev-rustup-home` (registry
and pinned toolchain, shared by every checkout) and one
`whisper-dictate-dev-target-<hash>` per checkout (the script prints the name).
`docker volume rm` them for a clean rebuild.

## Linux native prerequisites

Ubuntu/Debian builds need the Rust toolchain plus the native UI, audio,
whisper.cpp, and input libraries:

```bash
sudo apt install \
  build-essential pkg-config cmake clang libclang-dev \
  libdbus-1-dev libwayland-dev libx11-dev \
  libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev \
  libxkbcommon-dev libxi-dev libxtst-dev libasound2-dev \
  libportaudio2 alsa-utils xclip xdotool
```

The source installer builds and installs the canonical shipping profile:

```bash
scripts/linux/install-rust-ui.sh
wd ui
```

## Windows native prerequisites

Native Windows builds use Rust's MSVC target and require:

1. Visual Studio Build Tools with **Desktop development with C++** and a
   Windows SDK;
2. CMake on `PATH`;
3. LLVM/libclang for bindgen. Set `LIBCLANG_PATH` to the LLVM `bin` directory
   if it is not detected automatically.

The Vulkan shipping profile additionally requires the Vulkan SDK and Ninja on
`PATH` (or a Developer PowerShell environment that provides it). Normal Windows
development can use the default/reduced profile. The installer built locally or
on Windows CI is unsigned, so Windows may show a SmartScreen warning.

For local installer testing:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/windows/build-installer.ps1
```

The generated installer and portable archive are written under `Output\`.

## Verification

Use [testing-native-runtime.md](testing-native-runtime.md) for the complete
test matrix, dependency checks, diagnostics, and platform smoke procedures.
Release packaging and tag rules are documented in [RELEASING.md](RELEASING.md).
