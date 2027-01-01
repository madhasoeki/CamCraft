<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/branding/svg/camcraft-readme-banner-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="assets/branding/svg/camcraft-readme-banner-light.svg">
  <img alt="CamCraft — Ultra-low-latency local smartphone webcam and microphone" src="assets/branding/svg/camcraft-readme-banner-dark.svg" width="760">
</picture>

**Turn your Android smartphone into an ultra-low-latency 1080p–4K @ 60 FPS Linux webcam and microphone — 100% locally, with zero paywalls or cloud relays.**

[![CI](https://github.com/madhasoeki/CamCraft/actions/workflows/ci.yml/badge.svg)](https://github.com/madhasoeki/CamCraft/actions/workflows/ci.yml)
[![Latest Release](https://img.shields.io/github/v/release/madhasoeki/CamCraft?include_prereleases&sort=semver)](https://github.com/madhasoeki/CamCraft/releases)
[![License](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](LICENSE-MIT)
[![Rust 2024](https://img.shields.io/badge/Desktop-Rust%202024-orange.svg)](desktop/Cargo.toml)
[![Android Kotlin](https://img.shields.io/badge/Android-API%2029%2B%20Compose-3DDC84.svg)](android/app/build.gradle.kts)

</div>

---

## Highlights

- **High-Resolution, 60 FPS Hardware Pipeline:** Streams `1280x720`, `1920x1080`, and `3840x2160` (device-dependent) up to **60 FPS** using Android CameraX + `MediaCodec` hardware H.264 surface encoding and FFmpeg `AV_CODEC_FLAG_LOW_DELAY` decoding in Rust (with runtime VA-API hardware decode probing and automatic software fallback).
- **USB & Wireless Transport:**
  - **USB Direct (AOA v1 Plug & Play):** Zero-config direct USB bulk transport — no Developer Options or USB Debugging required (just plug in USB and tap **Allow** on Android; Legacy ADB `--adb` remains available as an option).
  - **Wi-Fi LAN & QR Pairing:** Automatic `_camcraft._tcp.` mDNS discovery (with dual-NIC subnet routing), QR Code pairing (`camcraft://<ip>:<port>?name=<device>`), manual `IP:Port` fallback, and instant IDR keyframe recovery.
- **Native Linux Virtual Devices:**
  - **Zero-Setup PipeWire Virtual Camera (+ Legacy V4L2 Fallback):** Streams directly into PipeWire as `"CamCraft Virtual Camera"` via runtime-loaded `libpipewire-0.3` (no kernel modules required!), with automatic fallback to `v4l2loopback` (`/dev/video10`) when needed — ready for OBS Studio, Discord / Vesktop, Chromium, Firefox, and Zoom.
  - **Virtual Microphone (Mono / Stereo, PCM / Opus):** Forwards 48 kHz mono or stereo microphone audio (`pcm_s16le` or Opus 32–256 kbps via `MediaCodec` + FFmpeg Opus decoder) into a PipeWire/PulseAudio virtual source (`"CamCraft Virtual Mic"`) with a live dBFS LED VU meter.
- **Two-Way Studio Controls:** Switch lenses (front / back / ultrawide), resolution, FPS, bitrate (4–40 Mbps), zoom, exposure compensation (EV), autofocus or True Manual Focus (`LENS_FOCUS_DISTANCE`), torch, horizontal mirror, 90° rotation, audio layout/codec/bitrate, and mute from either desktop GUI or phone.
- **Live Latency Display:** The desktop status bar shows the total latency from the phone's camera to the virtual camera. Hover over it to see how long each step takes. The color shows whether the latency added after the camera meets the target: 35 ms over USB, 60 ms over Wi-Fi.
- **Built for Long Sessions:** Automatic 2-second reconnection with a non-freezing Standby Frame (`"CAMCRAFT - RECONNECTING..."`), **Eco / Balanced / Crisp** laptop preview profiles, and an **OLED Battery Saver** black overlay (`0.01f` brightness + anti-burn-in drift) on Android.
- **Seamless In-App Updates:** Desktop (`camcraft-gui` / `camcraft-cli`) and Android check GitHub Releases automatically and verify `SHA256SUMS.txt` — AppImages and portable archives update in place, `.rpm`/`.deb` packages download cleanly with ready-to-run install commands, and Android launches the APK installer directly.

---

## Architecture Overview

CamCraft is a single monorepo sharing a custom **CCFT v1** binary wire protocol (`docs/PROTOCOL.md`) across Rust and Kotlin:

```text
CamCraft/
├── desktop/                     # Rust 2024 Cargo workspace (Linux receiver)
│   └── crates/
│       ├── camcraft-protocol/   # CCFT v1 20-byte framing & JSON control schemas
│       ├── camcraft-core/       # Tokio client, USB AOA v1, ADB fallback, mDNS, H.264 decode, PipeWire/V4L2 vcam, PipeWire vmic, updater
│       ├── camcraft-cli/        # Headless daemon & CLI (`connect`, `discover`, `update`, `status`)
│       └── camcraft-gui/        # Native eframe/egui studio UI with live preview & remote controls
├── android/                     # Native Kotlin + Jetpack Compose sender (minSdk 29, targetSdk 35)
│   └── app/src/main/java/org/artcraft/camcraft/
│       ├── protocol/            # Byte-identical CCFT v1 serializer & JSON models
│       ├── camera/              # CameraX lifecycle, lens & FPS capability enumerator
│       ├── encoder/             # MediaCodec H.264 surface encoder & AudioRecord 48kHz PCM
│       ├── network/             # Foreground service (USB AOA + TCP server) & NsdManager mDNS
│       ├── update/              # GitHub Releases update checker, SHA-256 verifier & APK installer
│       └── ui/                  # Stateless ArtCraft Studio v2 Compose UI + OLED Battery Saver
├── packaging/linux/             # RPM spec, DEB builder, AppImage builder & `70-camcraft-aoa.rules`
├── assets/branding/             # Tarsier logo, app icons, banners & .desktop entry
├── scripts/setup-fedora-dev.sh  # Developer-only Fedora source build & optional V4L2 setup script
└── docs/                        # Architecture (`DESIGN.md`), Wire Spec (`PROTOCOL.md`), PRD (`PRD.md`)
```

---

## Installation

### 1. Download Prebuilt Releases (Recommended)

Download the latest release assets from [**GitHub Releases**](https://github.com/madhasoeki/CamCraft/releases/latest):

| Platform | Package | Quick Install |
| :--- | :--- | :--- |
| **Windows 10/11 (x86_64 Installer)** | `CamCraft-Setup-vX.Y.Z-x86_64.exe` | Run Setup wizard — installs app, shortcuts & registers Virtual Camera automatically |
| **Windows 10/11 (Portable ZIP)** | `camcraft-desktop-windows-x86_64.zip` | Extract ZIP, run `register-vcam.bat` once (Admin), launch `camcraft-gui.exe` |
| **Any Linux (Universal)** | `CamCraft-vX.Y.Z-x86_64.AppImage` | `chmod +x CamCraft-*.AppImage && ./CamCraft-*.AppImage` |
| **Fedora / RHEL / Nobara (x86_64)** | `camcraft-X.Y.Z-1.x86_64.rpm` | `sudo dnf install -y ./camcraft-*.rpm` |
| **Ubuntu / Debian / Linux Mint (amd64)** | `camcraft_X.Y.Z_amd64.deb` | `sudo apt install -y ./camcraft_*_amd64.deb` |
| **Android (Universal APK, ~2.8 MB)** | `camcraft-android-vX.Y.Z.apk` | Install directly on Android 10+ (API 29+) |

Portable archives (`camcraft-desktop-windows-x86_64.zip`, `camcraft-desktop-fedora-x86_64.tar.gz`, `camcraft-desktop-linux-x86_64.tar.gz`) and `SHA256SUMS.txt` are also published on every release.

#### Updating from v0.2.1 or older
- **Android:** Uninstall the old CamCraft app once, then install the new APK. Older releases used a different signing key each time, so Android refuses to update them. Later updates install normally.
- **Update the PC and the phone together.** Older desktop versions cannot connect to the new Android app over Wi-Fi.

### 2. Virtual Camera, Virtual Mic & USB Setup

#### Windows (No OBS or External Codecs Required)
- **Standalone DirectShow Virtual Camera:** Click **Install** once under **Settings → Virtual camera** (or run `register-vcam.bat` / `camcraft-cli register-vcam`). Zoom, Discord, Chrome/Edge, Teams, and OBS will detect **CamCraft Virtual Camera** directly. If you already use OBS 30+, CamCraft can also fall back to **OBS Virtual Camera** (`--vcam-backend obs`).
- **Virtual Microphone (WASAPI):** Install a virtual audio cable driver such as [VB-Audio Virtual Cable](https://vb-audio.com/Cable/) or VoiceMeeter. CamCraft auto-detects `CABLE Input` / virtual cables (or pick any playback device under **Settings → Virtual microphone** / `--vmic-device`). Select the corresponding **CABLE Output** as your microphone in Discord, Zoom, or OBS.
- **USB & Wi-Fi:** Connect over Wi-Fi LAN (`mDNS` auto-discovery) or USB via ADB (`adb` on `PATH` / Android Studio `platform-tools`, with **USB Debugging** enabled on your phone).

#### Linux (Zero-Setup Virtual Camera & Plug-and-Play USB)
End users installing the `.AppImage`, `.rpm`, or `.deb` do **not** need `setup-fedora-dev.sh`, manual `v4l2loopback` setup, or Android USB Debugging:

- **Zero-Setup PipeWire Virtual Camera:** By default, CamCraft exposes `"CamCraft Virtual Camera"` natively through PipeWire (`libpipewire-0.3` loaded dynamically at runtime). If your system lacks PipeWire or an app requires a `/dev/video*` node, choose **V4L2** under **Virtual camera** in **Settings** (or pass `--vcam-backend v4l2` in CLI) and click **Set up** if `v4l2loopback` is not yet loaded.
- **Plug-and-Play USB (AOA v1):** Direct USB works out of the box without enabling Developer Options or ADB. Native `.rpm` and `.deb` packages install `70-camcraft-aoa.rules` automatically. If you run the universal `.AppImage` (or a portable tarball) without udev rules installed, click **Allow USB access** below **USB cable** once.

### 3. Build from Source (Developers Only)

On **Windows**, CamCraft uses pure-Rust/self-contained `openh264`, `opus1`, and `cpal` (WASAPI) — no FFmpeg or libclang setup required:

```powershell
# Build Windows installer (dist\CamCraft-Setup-vX.Y.Z-x86_64.exe) + portable ZIP:
.\packaging\windows\build-installer.ps1

# Or build binaries directly:
cd desktop
cargo build --release --locked -p camcraft-gui -p camcraft-cli -p camcraft-vcam-dshow -p camcraft-setup
```

On **Fedora Linux**, `scripts/setup-fedora-dev.sh` installs Rust/Clang/FFmpeg development headers and optional `v4l2loopback` tooling:

```bash
# Optional: Fedora developer dependencies for building from source
chmod +x scripts/setup-fedora-dev.sh
./scripts/setup-fedora-dev.sh

# Desktop (Rust 2024)
cd desktop
cargo build --release --locked -p camcraft-gui -p camcraft-cli

# Android (Debug or Release APK)
cd android
./gradlew assembleDebug
```

---

## Usage

### Desktop GUI (`camcraft-gui`)
1. Open **CamCraft** on your Android phone (for Wi-Fi, tap **Start**; for USB, simply plug in the cable).
2. Launch `camcraft-gui` on Linux (or `./CamCraft-*.AppImage`):
   - **USB (Plug & Play):** Plug in your phone via USB, click **Connect** next to **USB cable**, and tap **Allow** on the phone. (If you prefer ADB forwarding, change **USB mode** in **Settings**.)
   - **Wi-Fi:** Click **Connect** next to your phone, or choose **Enter address** and type `<phone-ip>:9876`. The first time, compare the 4-digit code on both screens and tap **Allow** on the phone; later connections are automatic.
3. Select **CamCraft Virtual Camera** and **CamCraft Virtual Mic** inside OBS Studio, Discord / Vesktop, Chromium, or Firefox.

The camera and audio settings are next to the video, and changes apply at once. Changing the lens, resolution, frame rate or bitrate interrupts the video for a moment.

#### Changing the resolution while OBS is open (Linux)
OBS and some other apps keep the video size they started with. If you rotate the video or change the resolution, CamCraft fits the picture to that size and adds black bars when the shape differs.

To get real 4K, choose **4K** in CamCraft before you open the other app. If it is already open:
- **PipeWire:** select the new size in that app's camera settings.
- **V4L2:** close every app that uses the camera, switch CamCraft to another resolution and back to **4K**, then open the app again.

**Keyboard shortcuts (GUI):** `[M]` Mute Mic · `[P]` Pause/Resume Preview (lowest CPU latency) · `[H]` Horizontal Mirror · `[R]` Rotate +90° CW.

### Headless CLI (`camcraft-cli`)
```bash
# Inspect detected virtual cameras, ADB devices, and Windows WASAPI audio outputs
camcraft-cli status

# Windows: Register standalone DirectShow Virtual Camera once (prompts Admin UAC)
camcraft-cli register-vcam

# Connect via USB (Plug & Play AOA on Linux; ADB on Windows or with --adb)
camcraft-cli connect --usb

# Windows: Force DirectShow or OBS Virtual Camera + target VB-Audio Virtual Cable
camcraft-cli connect --usb --vcam-backend dshow --vmic-device "CABLE Input"

# Linux: Force Legacy V4L2 virtual camera (/dev/video10) or PipeWire explicitly
camcraft-cli connect --usb --vcam-backend v4l2 --vcam /dev/video10
camcraft-cli connect --usb --vcam-backend pipewire

# Use ADB port forwarding explicitly
camcraft-cli connect --usb --adb

# Discover Android devices on Wi-Fi LAN via mDNS
camcraft-cli discover --timeout 5

# Connect over Wi-Fi
camcraft-cli connect --wifi 192.168.1.42:9876

# Check for or apply desktop updates from GitHub Releases
camcraft-cli update --check
camcraft-cli update
```

### In-App Updates
- **Desktop GUI:** Checks GitHub Releases silently at startup and shows a non-intrusive top banner when a new version is available. AppImage and portable installs update in place with a **Restart** prompt; `.rpm` / `.deb` installs download and verify the package with `SHA256SUMS.txt`, launch your system installer, and display the exact terminal command if needed. You can also check manually under **Settings → Updates**.
- **Desktop CLI:** Run `camcraft-cli update` (updates AppImage/portable binaries in place, or downloads and verifies the `.rpm`/`.deb` package and prints the install command).
- **Android:** Checks GitHub Releases at startup (or tap **Check now** in **Settings**), verifies `SHA256SUMS.txt`, and opens the Android installer directly.

---

## Maintainer Operations (GitHub CI/CD, PR Agent & Releases)

### AI PR Review Agent Setup (3 Secrets Only)

> **Status:** Disabled by default (`.github/workflows/pr-agent.yml` is disabled in GitHub Actions and automatic Pull Request / `/review` comment triggers have been removed). To run it on demand, re-enable the workflow in **Actions → AI PR Review Agent** and trigger it manually via `workflow_dispatch` (`pr_number`).

When enabled, `.github/workflows/pr-agent.yml` runs `.github/scripts/pr_review_agent.py` against any OpenAI-compatible Chat Completions endpoint configured via **Settings → Secrets and variables → Actions → Repository secrets**:

| Secret Name | Required | Description & Examples |
| :--- | :--- | :--- |
| `AI_API_ENDPOINT` | Yes | Base URL or full `/chat/completions` URL (e.g. `https://api.openai.com/v1`, `https://openrouter.ai/api/v1`, `https://generativelanguage.googleapis.com/v1beta/openai`, `https://api.deepseek.com/v1`) |
| `AI_API_KEY` | Yes | Provider API key / Bearer token |
| `AI_MODEL` | Yes | Model identifier string or comma-separated fallback list (e.g. `gpt-4.1-mini,gemini-2.5-flash`) |

If any of these three secrets are unset (including on external fork PRs where secrets are withheld), the PR Agent exits cleanly without failing the workflow.

### Cutting Releases (Maintainer-Controlled Only)

Merging a Pull Request into `main` **never** publishes a release automatically. Releases are only built and published by `.github/workflows/release.yml` when you explicitly trigger one:

- **Option A — Tag Push:**
  ```bash
  git tag -a v0.3.0 -m "Release v0.3.0"
  git push origin v0.3.0
  ```
- **Option B — GitHub Actions UI:**
  Go to **Actions → Release → Run workflow**, enter the SemVer tag (e.g. `v0.3.0`), and choose whether to mark it as draft/prerelease.

#### Required: Android Release Signing Secrets
Android only installs an update signed with the same key as the installed app, so every release must use one permanent keystore. The Release workflow stops before creating a tag if any of the four secrets below is missing or does not match the keystore.

Create the keystore **once**, outside the repository:

```bash
keytool -genkeypair -v -keystore ~/camcraft-release.jks -alias camcraft \
  -keyalg RSA -keysize 4096 -validity 10000
```

Then store the secrets (`gh` prompts for the passwords, so they stay out of your shell history). `keytool` creates a PKCS12 keystore, so the key password is the same as the keystore password:

```bash
base64 -w 0 ~/camcraft-release.jks | gh secret set ANDROID_KEYSTORE_BASE64
gh secret set ANDROID_KEY_ALIAS --body camcraft
gh secret set ANDROID_KEYSTORE_PASSWORD
gh secret set ANDROID_KEY_PASSWORD
```

> **Back up the keystore file and its password somewhere safe.** GitHub secrets cannot be read back. If the key is lost, every user has to uninstall the app before installing the next release.

| Secret Name | Value |
| :--- | :--- |
| `ANDROID_KEYSTORE_BASE64` | Single-line base64 output of your `.jks` keystore |
| `ANDROID_KEYSTORE_PASSWORD` | Keystore password |
| `ANDROID_KEY_ALIAS` | Key alias (e.g. `camcraft`) |
| `ANDROID_KEY_PASSWORD` | Key password |

---

## Contributing & Security

- Contributions are welcome! See [CONTRIBUTING.md](CONTRIBUTING.md) and our [Code of Conduct](CODE_OF_CONDUCT.md).
- To report a security issue privately, see [SECURITY.md](SECURITY.md).

## License

CamCraft is dual-licensed under either of:

- **MIT License** ([LICENSE-MIT](LICENSE-MIT))
- **Apache License, Version 2.0** ([LICENSE-APACHE](LICENSE-APACHE))

at your option.

The desktop app includes the [Inter](https://rsms.me/inter/) font, licensed under the [SIL Open Font License 1.1](desktop/crates/camcraft-gui/assets/fonts/OFL-Inter.txt).
