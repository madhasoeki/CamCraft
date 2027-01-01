# Changelog

All notable changes to **CamCraft** are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.3.0] - 2026-12-31

### Before you update
- **Android:** uninstall the old CamCraft app once, then install this version. Releases up to `v0.2.1` used a different signing key each time, so Android refuses to update them. Later updates install normally.
- **Update the PC and the phone together.** Older desktop versions cannot connect to this Android version over Wi-Fi.

### Added
- **Wi-Fi pairing.** The phone now refuses unknown PCs on Wi-Fi. The first time a PC connects, both screens show a 4-digit code and you tap **Allow** on the phone; later connections are automatic. **Settings → Approved PCs** in the Android app lists approved PCs and removes them. USB is unchanged. **Update the PC and the phone together:** older desktop versions cannot connect to this Android version over Wi-Fi (`docs/PROTOCOL.md` §6).
- **Latency display.** The desktop status bar now shows the total latency from the phone's camera to the virtual camera. Hover over it to see where the time goes: camera, encoding, sending, network, decoding, and virtual camera. The color shows whether the latency added after the camera meets the target (35 ms over USB, 60 ms over Wi-Fi). The CLI prints the same numbers every second. Needs a working virtual camera and this version on both the PC and the phone; otherwise the status bar shows the round-trip time.

### Fixed
- **Virtual camera (Linux, PipeWire):** Changing the resolution or rotating the video no longer stops the picture in OBS and other apps that keep the size they started with. The video is now fitted to that size, with black bars when the shape differs. To use the new size, select it in the app. If the camera stream still fails, CamCraft reopens it by itself; before, you had to reconnect the phone.
- **Virtual camera (Linux, V4L2):** The picture no longer freezes or breaks in apps that are already using the camera when the resolution or rotation changes. It is scaled to the size the app is using, with black bars if needed. The camera switches to the new size once no app is using it.
- **Desktop:** The Disconnect button and the settings below it no longer disappear below the window edge.
- **Direct USB (Linux):** The PC now waits 30 seconds instead of 5 for the phone's first answer, so there is time to confirm Android's USB dialog. If the phone stays silent, the message says what to do.
- **Android:** Impossible `ConfigureStream` values (such as a zero width) are now rejected. Previously they stopped the video and were reused for every later connection until the settings were changed.

### Security
- Updated `zbus` and `zvariant`, used by the Linux GUI's accessibility support, to fix RUSTSEC-2026-0724, RUSTSEC-2026-0740 and RUSTSEC-2026-0741.

### Changed
- **New desktop interface.** The app now starts with one screen for connecting: the USB cable and every phone found on the Wi-Fi each have their own Connect button. While connected, the video fills the window, with quick actions below it and the camera and audio settings next to it. The live numbers moved to a status bar, and everything that is rarely needed moved to Settings.
- **Desktop: video settings apply at once.** Lens, resolution, frame rate and bitrate no longer need the Apply button. Changing them interrupts the video for a moment.
- **Desktop: clearer messages** when a phone cannot be found, reached or opened.
- **Android: new interface.** The header says in plain words what the phone is doing and how it is connected. The camera picture is larger, and with the phone on its side it uses the full height of the screen. The address, QR code, approved PCs, live numbers and updates moved to Settings.
- **Android: battery and temperature appear over the picture only when they need attention**: a low battery, a warm phone, or clearly fewer frames than chosen. The exact values are in Settings.
- **New logo.** CamCraft now has a tarsier, a small animal with huge eyes, drawn with camera lenses for pupils. The app icons on Android, Linux and Windows, the notification icon and the README banner all use it.
- **Android: lower latency on supported Qualcomm phones.** The app now asks the H.264 encoder to use its low-latency mode. Where the encoder supports it, this can save up to one frame (about 16 ms at 60 FPS).
- **Android releases now require a permanent signing key.** The Release workflow stops before tagging when the signing secrets are missing or invalid, and rejects a debug-signed APK. Releases up to `v0.2.1` were each signed with a different temporary debug key, so Android refuses to update between them. **Uninstall the app once before installing this release;** later updates install normally.
- **CI:** Pull requests now also build the minified (R8) Android release APK.

## [0.2.1] - 2026-12-18

### Fixed
- **Android: respect requested 16:9 aspect ratio in CameraX `ResolutionSelector` (`#29`, `#46`).** Set explicit `AspectRatioStrategy` matching the target dimensions (instead of CameraX's 4:3 default) and added an exact-match-first `ResolutionFilter` to both the encoder and UI preview `ResolutionSelector`s, preventing devices such as Samsung Galaxy S20/S23/S26 from forcing `1920×1080` to `1920×1440` or `3840×2160` to `4000×3000`.

## [0.2.0] - 2026-12-18

### Added
- **Native Windows 10/11 Desktop Receiver & Installer:**
  - Added native Windows support across `camcraft-core`, `camcraft-gui`, and `camcraft-cli` with OpenH264 software decoding and full feature parity with Linux.
  - Added DirectShow virtual camera COM filter DLL (`camcraft-vcam-dshow`) with automatic registration and OBS Virtual Camera compatibility, plus WASAPI virtual microphone output device selection (`cpal`).
  - Added Windows installer (`camcraft-setup`, Inno Setup script `packaging/windows/camcraft.iss`), portable ZIP archive packaging, Windows CI (`rust-windows`), and automated Windows Release assets (`CamCraft-Setup-vX.Y.Z-x86_64.exe`, `camcraft-desktop-windows-x86_64.zip`).

### Changed
- **Android: Direct USB no longer exposes the phone on Wi-Fi (`#38`).** Starting a USB AOA session no longer opens the LAN TCP server (`9876`) or the mDNS advertisement; the service stops itself when the USB session ends and no Wi-Fi server was started.
- **Android: non-blocking video send queue (`VideoSendQueue`, `#38`).** The `MediaCodec` drain thread hands frames to a per-session writer thread through a 3-frame queue. On congestion, stale P-frames are dropped and an IDR is requested (rate-limited to 300 ms) instead of letting latency build up in the socket. LAN clients also use a 128 KiB `SO_SNDBUF`.
- **Android: Wi-Fi low-latency lock (`WifiStreamingLock`, `#38`).** LAN sessions hold `WIFI_MODE_FULL_LOW_LATENCY` + `WIFI_MODE_FULL_HIGH_PERF` locks to keep Wi-Fi out of power save (adds the `WAKE_LOCK` permission).
- **Dependencies & Tooling:** Upgraded `eframe`/`egui` to `0.38.0` (migrated `Visuals::code.bg_color` and `TextureHandle::resolution_vec2`, grouped `egui`/`eframe` in `.github/dependabot.yml`, `#31`), `ureq` `3.6.0` (`#35`), `sha2` `0.11.3` (`#30`), `serde` `1.0.230` (`#37`), Kotlin `2.5.0` (`#33`), Gradle Wrapper `9.9.3` (`#34`), and AndroidX Compose BOM `2026.12.00` (`#36`). Synced packaging version defaults to `0.2.0`.

### Fixed
- **Linux Clippy & VA-API Test Stability:** Gated Windows-only helpers in `adb.rs` and `decoder_transform.rs` for Linux `clippy` (`#38`) and forced software decoding in `h264_decoder_avoids_yuv_swscale_for_planar_420_streams` so the unit test passes on Linux hosts with working VA-API GPUs (`#39`).

## [0.1.0] - 2026-12-02

### Added
- **Stereo & Opus Audio Streaming (`#28` / `FR-06`):**
  - Extended `CCFT v1` control payloads (`AudioConfigPayload`, `ControlCmd::SetAudioState`, `ActiveCameraState`) with `channels`, `codec`, and `bitrate_kbps` while preserving backward compatibility via defaults.
  - Added Android `AudioRecord` Stereo (`CHANNEL_IN_STEREO`, 3,840 B/20 ms) with automatic Mono fallback and `MediaCodec` Opus encoding (32–256 kbps) with automatic `pcm_s16le` fallback.
  - Added `ensure_virtual_mic_with_channels` (PipeWire `front-left,front-right` remap) and FFmpeg built-in `OpusAudioDecoder` (`libavcodec` `--enable-decoder=opus`) in `camcraft-core`, plus Mono/Stereo, PCM/Opus, and bitrate controls in `camcraft-gui`.
- **Wi-Fi QR Code Pairing (`FR-03`) & True Manual Focus (`FR-05`):**
  - Added pure-Kotlin ISO/IEC 18004 Byte-mode `QrCodeEncoder`, `WifiPairingQrDialog`, and `camcraft://<ip>:<port>?name=<device>` endpoint parsing in `camcraft-gui` (`normalize_endpoint()`).
  - Exposed `min_focus_distance` (`LENS_INFO_MINIMUM_FOCUS_DISTANCE`) and `focus_distance` across `CCFT v1`, `CameraStreamManager`, `CamCraftStreamService`, and `camcraft-gui` with an `∞` reset control.
- **VA-API Hardware Decode Runtime Probe & Android Instrumented Tests:**
  - Added `DecoderOptions::prefer_hardware_decode` (`CAMCRAFT_DISABLE_HWDEC` override), `AV_HWDEVICE_TYPE_VAAPI` initialization, GPU-to-CPU surface transfer (`av_hwframe_transfer_data`), and automatic software fallback.
  - Added `androidTest` Compose UI & `CameraEnumerator` instrumented test suite (`CamCraftScreenInstrumentedTest.kt`).
- **PR Agent Multi-Model Fallback:** Added comma-separated model candidate fallback in `.github/scripts/pr_review_agent.py` so temporary `HTTP 404`/`503` model outages fail over cleanly.

### Changed
- **CameraX 1.7.0 Migration & Modular Architecture:**
  - Migrated deprecated Camera2 interop APIs in `CameraStreamManager.kt` (`cameraInfo.cameraId`, `applyCamera2InteropAsync`, `builder.camera2Interop`) and added `compatThreadId` helper in `CamCraftStreamServiceTest.kt`.
  - Modularized monolithic source files into `decoder_recovery.rs`/`decoder_transform.rs`, `camcraft-gui/src/panels/*`, and `android/.../ui/components/*`.
- **Packaging & Tooling (`0.1.0`):** Updated version defaults to `0.1.0` across `desktop/Cargo.toml`, `android/app/build.gradle.kts`, RPM/DEB/AppImage packaging scripts, and `Justfile` (`setup-vmic`, `build-rpm`, `run-cli-usb`, `run-cli-adb`).

### Fixed
- **Desktop USB AOA, Session Teardown, Heartbeat & Update Restart:**
  - Replaced synchronous `USBDEVFS_BULK` IN reads with async URB submission/reaping (`USBDEVFS_SUBMITURB`, `poll`, `USBDEVFS_REAPURBNDELAY`, `USBDEVFS_DISCARDURB`) and async `UrbReapRouter` TX/RX routing without replaying partial Bulk OUT writes (`BUG-01`, `BUG-02`).
  - Removed orphaned `net_handle` tasks, propagated shutdown into `connect_aoa_device_with_shutdown` and `try_start_aoa_handshake`, joined AOA RX/TX worker threads before releasing USB interfaces, added explicit `AoaStreamHandle::Drop`/`detach`, and tagged `camcraft-gui` internal session events with monotonic connection IDs (`BUG-04`).
  - Switched `HeartbeatPing` replies to dedicated prioritized `pong_tx`/`pong_rx` channels and checked `shutdown` immediately after TCP dial (`BUG-13`).
  - Preserved updated `binary_path` in `UpdateUiState::RestartRequired` (`BUG-03`).
- **Desktop Media Pipeline (`PipeWireCameraSink` & `DecoderSender`):**
  - Fixed `PwPropertiesNewFn` FFI signature to C variadic ABI, handled `A -> B -> A` PipeWire resolution bounce with `pw_stream_trigger_process`, and synchronized `DecoderSender` queue mutations behind `op_lock` (`BUG-11`, `BUG-12`).
- **Android CameraX, H.264 Encoder, Audio & Updater Lifecycle:**
  - Consolidated CameraX encoder restart on lens/geometry changes, idempotent preview attach/detach, off-main-thread encoder teardown (`DrainReleaseCoordinator`), session-isolated stream packet cleanup, serialized control ACKs, capability clamping, Wi-Fi/mDNS guards, `AudioLifecycleCoordinator` orphan cleanup, `CustomHFRFpsTable` stride disambiguation, `"USB Direct"` header status, and update download-state protection (`BUG-05..10`, `BUG-14..19`).

## [0.0.3] - 2026-11-21

### Fixed
- **Cross-Distro Linux Packaging & FFmpeg SONAME Compatibility:**
  - Bundled minimal LGPL FFmpeg 7.1.3 shared libraries (`h264` decoder/parser + `swscale` only) privately under `/usr/lib/camcraft/` with `$ORIGIN` RPATH (`packaging/linux/build-minimal-ffmpeg.sh`), eliminating cross-distro SONAME conflicts (`libavcodec.so.63` vs `.62`/`.60`/`.58`) across Fedora 40–45+, Ubuntu 22.04–26.04, Debian 12/13, and derivatives.
  - Updated `camcraft.spec` and `build-deb.sh` so `.rpm` and `.deb` packages require only `glibc >= 2.35` and audio utilities without locking to distro-specific `libav*` SONAMEs.
  - Updated `build-appimage.sh` and `.github/workflows/release.yml` to package the minimal private FFmpeg libraries directly instead of pulling host codec bloat, significantly reducing `.AppImage` size.

## [0.0.2] - 2026-11-21

### Added
- **Zero-Setup PipeWire Virtual Camera (`camcraft-core`):**
  - Added native PipeWire `Video/Source` sink (`PipeWireCameraSink`) loaded dynamically at runtime via `libc::dlopen("libpipewire-0.3.so.0")` with zero compile-time or `DT_NEEDED` PipeWire dependencies.
  - Added `VcamBackendMode` (`Auto` defaulting to PipeWire with automatic fallback to `v4l2loopback`, `PipeWire`, and `V4l2`) plus a 1-click Polkit helper (`enable_v4l2loopback_via_pkexec`) for legacy V4L2-only apps.
- **Plug-and-Play USB Without USB Debugging (`AOA v1`):**
  - Implemented pure-Rust Linux `usbdevfs` Android Open Accessory (`usb_aoa.rs`) and transport-agnostic async streaming (`run_client_stream_loop`, `run_aoa_client_loop`, `run_aoa_client_with_reconnect`), plus 1-click udev permission installation (`70-camcraft-aoa.rules` / `install_udev_rules_via_pkexec`).
  - Implemented Android `UsbAccessory` transport (`UsbAccessoryTransport.kt`, `accessory_filter.xml`, `AoaChunkedOutputStream` with 16 KiB chunking, `ACTION_USB_ACCESSORY_DETACHED` cleanup, and concurrent Wi-Fi + USB session handling in `CamCraftStreamService`).
  - Updated GUI and CLI defaults to **Direct USB (Plug & Play)** while preserving **Legacy ADB** (`--adb`) as fallback.
- **Multi-Distro Linux Packaging & Install-Aware Updater:**
  - Added RPM (`packaging/linux/camcraft.spec`, `just build-rpm`), Debian/Ubuntu `.deb` (`packaging/linux/build-deb.sh`), universal `.AppImage` (`packaging/linux/build-appimage.sh` built on Ubuntu 22.04), and udev rules (`70-camcraft-aoa.rules`).
  - Updated `updater.rs`, `camcraft-gui`, and `camcraft-cli` to detect `InstallKind` (`AppImage`, `RpmPackage`, `DebPackage`, `PortableArchive`), update AppImages in place, and verify/open downloaded `.rpm`/`.deb` packages cleanly without permission errors.

### Changed
- **Slimmed FFmpeg Runtime Linking:** Disabled unused `ffmpeg-next` features (`device`, `filter`, `software-resampling`), leaving only `libavcodec`, `libavutil`, and `libswscale` in release binary `DT_NEEDED` entries.
- **Documentation:** Updated `README.md` and `docs/DESIGN.md` to feature `.AppImage`, `.rpm`, `.deb`, and universal `.apk` downloads without end-user setup scripts.
- **Dependencies:** Consolidated Dependabot updates including `eframe`/`egui` 0.37.0, `bytes` 1.12.2, `clap` 4.6.9, Gradle Wrapper 9.9.1, AGP 9.5.2, Kotlin 2.4.21, `kotlinx-coroutines-android` 1.11.0, `kotlinx-serialization-json` 1.13.0, and GitHub Actions (`checkout@v7`, `setup-java@v6`, `gradle/actions@v6`, `upload-artifact@v7`, `download-artifact@v8`).

## [0.0.1] - 2026-11-20

### Added
- **CCFT v1 Binary Wire Protocol (`camcraft-protocol` & Android `protocol/`):**
  - 20-byte big-endian binary header framing (`MAGIC = "CCFT"`, `PROTOCOL_VERSION = 1`, `MAX_PAYLOAD_LEN = 16 MiB`) with partial-read streaming decode and cross-language test parity.
  - Typed JSON control channel (`ControlHello`, `ControlCmd`, `ControlAck`) and heartbeat `PING`/`PONG` RTT measurement.
- **Android Mobile Sender (`android/`):**
  - Hardware-accelerated CameraX + `MediaCodec` H.264 surface encoding supporting 720p, 1080p, and 4K UHD up to 60 FPS across detected front/back/ultrawide lenses.
  - Foreground streaming service (`CamCraftStreamService`) over USB ADB (`127.0.0.1:9876`) and Wi-Fi LAN with automatic `NsdManager` mDNS discovery (`_camcraft._tcp.`).
  - Low-latency 48 kHz mono 16-bit PCM microphone streaming (`AudioStreamEngine`) with remote mute/enable control.
  - ArtCraft Studio v2 Compose UI with tap-to-focus, rule-of-thirds overlay, battery/thermal telemetry, and **OLED Battery Saver** (`#000000` burn-in-safe dim screen mode).
  - **In-app update notifier & self-installer (`AppUpdater` / `AppUpdateManager`):** automatically checks GitHub Releases, verifies `SHA256SUMS.txt`, and launches Android package installation via `FileProvider`.
- **Linux Desktop Receiver (`desktop/`):**
  - `camcraft-core`: Async Tokio TCP receiver with bounded real-time frame queues, zero-swscale fast-path YUV420P decode, IDR keyframe recovery, `v4l2loopback` virtual camera sink (`/dev/video10`), PipeWire virtual microphone (`CamCraft Virtual Mic`), dual-NIC mDNS scanner, and 2-second auto-reconnect with Standby Frame keepalive.
  - `camcraft-gui`: Native ArtCraft Studio v2 dark-mode `eframe`/`egui` studio with live preview, Eco/Balanced/Crisp performance profiles, two-way lens/resolution/FPS/bitrate/zoom/EV/torch/flip/rotate controls, dBFS LED VU meter, and **in-app self-updater** banner.
  - `camcraft-cli`: Headless CLI runner (`connect`, `discover`, `update`, `status`) with `--dump-h264` diagnostics.
- **Open-Source Infrastructure & Automation:**
  - GitHub Actions CI (`rustfmt`, `clippy -D warnings`, workspace tests, Android unit tests/lint/debug build, PR Agent unit tests).
  - Maintainer-controlled GitHub Release CD (manual `workflow_dispatch` or `vX.Y.Z` tag push) producing Fedora x86_64 tarballs, generic Linux x86_64 tarballs, signed/fallback Android APKs, and `SHA256SUMS.txt`.
  - Secret-configured AI PR Review Agent (`AI_API_ENDPOINT`, `AI_API_KEY`, `AI_MODEL`).

[Unreleased]: https://github.com/madhasoeki/CamCraft/compare/v0.3.0...HEAD
[0.3.0]: https://github.com/madhasoeki/CamCraft/releases/tag/v0.3.0
[0.2.1]: https://github.com/madhasoeki/CamCraft/releases/tag/v0.2.1
[0.2.0]: https://github.com/madhasoeki/CamCraft/releases/tag/v0.2.0
[0.1.0]: https://github.com/madhasoeki/CamCraft/releases/tag/v0.1.0
[0.0.3]: https://github.com/madhasoeki/CamCraft/releases/tag/v0.0.3
[0.0.2]: https://github.com/madhasoeki/CamCraft/releases/tag/v0.0.2
[0.0.1]: https://github.com/madhasoeki/CamCraft/releases/tag/v0.0.1
