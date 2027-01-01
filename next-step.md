# Roadmap Penyelesaian & Audit CamCraft (`next-step.md`)

Dokumen ini merangkum hasil audit menyeluruh pasca-merge seluruh PR yang tertunda ke `main` (commit `0d4b57d`), disertai daftar pekerjaan bertahap untuk benar-benar menuntaskan **CamCraft** menuju rilis stabil **`v0.1.0`** dan roadmap **`v1.0+`**.

---

## Ringkasan Eksekutif & Status Pasca-Merge

- **Status Pull Request:** Seluruh **12 PR terbuka** telah berhasil diselesaikan dan di-merge ke `main` (**0 open PR** tersisa):
  - Dependabot & CI/Build: `#15` (`setup-python@v7`), `#23` (`anyhow 1.0.105`), `#24` (`AGP 9.5.3`), `#25` (`clap 4.6.10`), `#26` (`Gradle 9.9.2`), `#22` (`camerax 1.7.0` + upgrade `compileSdk` ke `37.2`), dan `#27` (`compose-bom 2026.11.01`).
  - Perbaikan Inti Desktop & Android: `#17` (`BUG-01..04, 13`), `#18` (`BUG-11..12`), `#19` (`BUG-05..07, 09..10, 14..16`), `#20` (`BUG-08, 18`), dan `#21` (`BUG-17, 19`).
- **Status CI `main`:** Run CI terbaru (`46613084615` pada `0d4b57d`) **100% hijau**:
  - `Rust (fmt, clippy, test)` ✅
  - `Android (test, lint, debug APK)` ✅
  - `PR Agent Unit Tests` ✅
- **Kondisi Aplikasi Saat Ini:**
  - Fondasi **Tahap 0–8** pada [PLAN.md](docs/PLAN.md) sudah terimplementasi (termasuk rilis `v0.0.3` dengan private minimal FFmpeg 7.1.3, PipeWire Virtual Camera zero-setup + V4L2 fallback, USB AOA Plug & Play + ADB fallback, Wi-Fi mDNS, Virtual Mic PCM 48kHz Mono, OLED Saver, GUI kontrol 2 arah, dan in-app updater).
  - Namun aplikasi **belum tuntas sepenuhnya** karena masih ada:
    1. **11 temuan review CodeRabbit / AI Agent yang belum ditindaklanjuti** dari PR `#17–#21` (termasuk **3 temuan Major** di jalur USB AOA & session GUI).
    2. **Issue `#28` (Open):** Dukungan **Audio Stereo** dan codec **Opus** / opsi kualitas audio.
    3. **Sisa cakupan MVP PRD:** Pairing **QR Code Wi-Fi** (`FR-03`) dan **Manual Focus** (`FR-05`).
    4. **Kesenjangan performa, modularitas, testing fisik, & kebersihan repo** sebelum layak dilabeli rilis `v0.1.0`.

---

## Tahap 1 — P0: Stabilitas, Concurrency & Sisa Temuan Review (SELESAI)

Fokus tahap ini adalah menutup seluruh bug race condition, integritas framing, dan deadlock potensial yang ditemukan selama review PR `#17–#21`.

### 1.1 Desktop USB AOA (`desktop/crates/camcraft-core/src/usb_aoa.rs`)
- [x] 1. **[Major] Hilangkan replay Bulk OUT dengan progres parsial yang tidak pasti (`ETIMEDOUT`):**
   - Jalur TX Bulk OUT telah diganti ke async URB (`USBDEVFS_SUBMITURB` / `UrbReapRouter` dengan `URB_TAG_RX` & `URB_TAG_TX`) sehingga `actual_length` selalu maju akurat tanpa pernah me-replay byte yang sudah terkirim.
- [x] 2. **[Major] Periksa `shutdown` di dalam `try_start_aoa_handshake`:**
   - `shutdown: &AtomicBool` diteruskan ke `try_start_aoa_handshake` dan `usbdevfs_control_raw`, dicek sebelum setiap transfer kontrol (`AOA_GET_PROTOCOL`, `AOA_SEND_STRING`, `AOA_START_ACCESSORY`) dan sebelum retry `EINTR`.
- [x] 3. **[Minor] Implementasikan `Drop` + `detach()` eksplisit pada `AoaStreamHandle`:**
   - `Drop` menyetel `worker_stop` dan mematikan `cleanup_stream`, sementara `into_tokio_stream` memanggil `handle.detach()`.

### 1.2 Desktop GUI Session (`desktop/crates/camcraft-gui/src/session.rs`)
- [x] 4. **[Major] Tag `InternalEvent` dengan ID koneksi monotonik:**
   - `TaggedInternalEvent { conn_id, event }` dan `is_current_connection` memastikan event lama (termasuk `SessionEnded`) dari koneksi yang sudah diganti tidak mengganggu sesi aktif.
- [x] 5. **[Minor] Pastikan join thread worker USB AOA selesai sebelum koneksi pengganti dimulai:**
   - `AoaWorkerGuard` / `ACTIVE_AOA_WORKERS` + `wait_for_active_aoa_workers` memastikan worker USB AOA sebelumnya selesai melepas `InterfaceReleaseGuard` sebelum koneksi pengganti mengklaim interface USB.

### 1.3 Desktop Client (`desktop/crates/camcraft-core/src/client.rs`)
- [x] 6. **[Minor] Cek `shutdown` sebelum memproses hasil dial TCP:**
   - `run_client_loop_inner` memeriksa `shutdown` setelah `select!` dial TCP sebelum memakai stream.
- [x] 7. **[Minor] Jalur balasan `HeartbeatPong` khusus (jangan silent-drop saat antrean penuh):**
   - Ditambahkan kanal bounded khusus `pong_tx`/`pong_rx` berprioritas (`biased;` di `writer_task`) plus log diagnostik bila penuh.
- [x] 8. **[Minor] Buat unit test `heartbeat_ping_does_not_block_receiver_when_writer_stalled_and_cmd_tx_full` deterministik:**
   - Test kini menunggu `ClientEvent::VideoConfig` sesudah 5 ping sebelum menyetel `shutdown`, ditambah test `heartbeat_pong_delivered_when_cmd_tx_full_and_writer_resumes`.

### 1.4 Desktop PipeWire Virtual Camera (`desktop/crates/camcraft-core/src/vcam_pw.rs`)
- [x] 9. **[Minor] Tangani bounce resolusi `A -> B -> A` saat renegotiation & trigger frame transisi:**
   - Ditambahkan `parse_video_format_and_size_from_pod`, `allocated_width`/`allocated_height`, `should_clear_renegotiating_on_param_changed`, serta `pw_stream_trigger_process` saat `renegotiating` dibersihkan pada `on_add_buffer`/`on_param_changed`.

### 1.5 Android Camera, Service, Audio & Updater
- [x] 10. **[Minor] `android/.../camera/CameraStreamManager.kt`:**
    - *(Terverifikasi sudah terpasang di `main` dari PR #19 round 12)*: `handleRequestKeyframeCommand` membaca `cachedConfigProvider()` di dalam `synchronized(session.outputLock)`.
- [x] 11. **[Minor] `android/.../network/CamCraftStreamService.kt`:**
    - *(Terverifikasi sudah terpasang di `main` dari PR #19 round 12)*: `switchCameraFromUi()` dan `setTorch()` meneruskan parameter kamera ke `encoderExecutor` lewat `rebindCamera` / `executeOnEncoderExecutor`.
- [x] 12. **[Minor] `android/.../encoder/AudioStreamEngineTest.kt`:**
    - `stopStarted.countDown()` dipindahkan ke dalam `stopResource`, ditambah test `lifecycleCoordinatorCleansUpOnUnexpectedWorkerExitAndAllowsRestart`.
- [x] 13. **[Minor] `android/.../update/AppUpdateManager.kt`:**
    - Penulisan `stateFlow` pada penyelesaian `UpdateCheckCoordinator` kini menjaga agar tidak menimpa `Downloading`, `ReadyToInstall`, atau `NeedsInstallPermission` (beserta unit test di `AppUpdaterTest.kt`).

---

## Tahap 2 — P1: Audio Stereo (Issue `#28`) & Codec Opus (`FR-06`)

Menutup GitHub Issue **`#28` (`[Feature]: Stereo audio`)** dan melengkapi **PLAN Tahap 7 / PRD FR-06**:

- [x] 1. **Perluasan Wire Protocol (`docs/PROTOCOL.md`, `camcraft-protocol`, `ControlModels.kt`):**
   - Menambahkan `audio_channels`, `audio_codec`, dan `audio_bitrate_kbps` di `ActiveCameraState`, serta opsi `channels`, `codec`, dan `bitrate_kbps` pada `ControlCmd::SetAudioState` dan `bitrate_kbps` pada `AudioConfigPayload` (kompatibel mundur via `#[serde(default)]` dan default Kotlin, beserta unit test lintas-bahasa).
- [x] 2. **Android Sender (`AudioStreamEngine.kt`, `CamCraftStreamService.kt`):**
   - Mendukung `AudioFormat.CHANNEL_IN_STEREO` (48 kHz, 3.840 byte/20 ms) dan fallback otomatis ke `CHANNEL_IN_MONO` bila perangkat tidak mendukung.
   - Menambahkan enkoder `MediaCodec` (`MediaFormat.MIMETYPE_AUDIO_OPUS`) dengan pilihan bitrate 32–256 kbps serta fallback otomatis ke `pcm_s16le` bila enkoder tidak tersedia.
- [x] 3. **Desktop Virtual Mic, Decoder Opus & GUI (`vmic.rs`, `build-minimal-ffmpeg.sh`, `camcraft-gui`):**
   - Menambahkan `ensure_virtual_mic_with_channels` (re-create node PipeWire `channels=2 channel_map=front-left,front-right` saat beralih ke stereo) dan `--channel-map` di `pacat`.
   - Menambahkan `OpusAudioDecoder` berbasis decoder Opus bawaan FFmpeg (`libavcodec` `--enable-decoder=opus`, tanpa library pihak ketiga baru) + dekode real-time di `run_audio_worker_loop`.
   - Menambahkan kontrol **Mono / Stereo**, **Codec (`PCM` / `Opus`)**, dan **Opus Bitrate (`64k`/`96k`/`128k`/`192k`)** di tab `Audio` `camcraft-gui/src/panels.rs`. *(Pengujian dengar fisik di device Android + Fedora dapat dilakukan pada mesin target.)*

---

## Tahap 3 — P1: Kelengkapan Fitur MVP PRD (`FR-03` & `FR-05`)

- [x] 1. **Wi-Fi QR Code Pairing (`PRD.md` FR-03):**
   - Menambahkan `QrCodeEncoder.kt` (ISO/IEC 18004 Byte-mode murni Kotlin, Level L Versi 1–5) beserta unit test di `QrCodeEncoderTest.kt` dan dialog `WifiPairingQrDialog` di `CamCraftScreen.kt` (ikon `QR` di status bar dan tombol `Show Pairing QR Code` di idle stage) yang mengenkode URI `camcraft://<ip>:<port>?name=<device>`.
   - Memperbarui `normalize_endpoint()` di `camcraft-gui/src/session.rs` (beserta unit test) dan tab `Connect` di `panels.rs` agar menerima URI `camcraft://...` secara langsung maupun menempelkannya manual.
- [x] 2. **True Manual Focus (`PRD.md` FR-05):**
   - Menambahkan `min_focus_distance` di `CameraInfo` (`CameraEnumerator.kt` dari `LENS_INFO_MINIMUM_FOCUS_DISTANCE` & `CONTROL_AF_MODE_OFF`) dan `focus_distance` di `ActiveCameraState` / `SetCameraParams` (`docs/PROTOCOL.md`, `camcraft-protocol`, `ControlModels.kt`).
   - Mengimplementasikan `setFocusDistance` & `applyFocusToActiveCamera` di `CameraStreamManager.kt` (`CONTROL_AF_MODE_OFF` + `LENS_FOCUS_DISTANCE` saat autofocus dimatikan, kembali ke continuous AF saat dinyalakan) dengan clamping aman di `CamCraftStreamService.kt`.
   - Menambahkan slider **Manual Focus** (diopter / meter + tombol reset `∞`) di tab `Camera` pada `camcraft-gui/src/panels.rs`.
   - *(Opsional P2)*: Kontrol manual ISO (`SENSOR_SENSITIVITY`), shutter speed, dan white balance lock dapat ditambahkan sebagai penyempurnaan pasca-MVP bila dibutuhkan.

---

## Tahap 4 — P1: Performa Hardware Decode, Refactoring Monolit & Pengujian Nyata

### 4.1 Akselerasi Hardware Decode (`desktop/crates/camcraft-core/src/decoder.rs`)
- [x] **Runtime Probe VA-API & Fallback Otomatis ke Software (`h264`):**
  - Menambahkan `DecoderOptions::prefer_hardware_decode` (default `true`, dapat dimatikan via `CAMCRAFT_DISABLE_HWDEC=1`/`true`), inisialisasi `AV_HWDEVICE_TYPE_VAAPI` (`av_hwdevice_ctx_create`), transfer surface GPU (`av_hwframe_transfer_data`), dan fallback otomatis ke decoder software tanpa memutus stream bila VA-API tidak tersedia.
  - Menambahkan komentar dokumentasi pada `packaging/linux/build-minimal-ffmpeg.sh` terkait trade-off `--disable-autodetect` pada build minimal FFmpeg yang portabel.
- [ ] **Benchmark Fisik di Mesin Fedora Target:**
  - Mengukur pemakaian CPU (`< 8%`), RAM (`RSS < 80 MB`), serta latensi tambahan di luar kamera (USB `<= 35 ms`, Wi-Fi `<= 60 ms`) pada host Fedora dengan GPU nyata.

### 4.2 Migrasi Deprecation CameraX 1.7.0
- [x] **Eliminasi Warning Deprecation `CameraStreamManager.kt` & `CamCraftStreamServiceTest.kt`:**
  - Memigrasikan `Camera2CameraInfo` ke extension property `cameraInfo.cameraId`.
  - Memigrasikan `Camera2CameraControl` & `CaptureRequestOptions` ke `control.applyCamera2InteropAsync { ... }`.
  - Memigrasikan `setStreamUseCase` ke `builder.camera2Interop { this.streamUseCase = ... }` dan menambahkan `@Suppress("DEPRECATION")` terarah pada jalur `Camera2Interop.Extender` untuk `TEMPLATE_RECORD` / capture callback hingga migrasi penuh ke `SessionConfig`.
  - Menambahkan helper `compatThreadId(thread: Thread)` di `CamCraftStreamServiceTest.kt` untuk menghilangkan warning `Thread.id` sekaligus tetap kompatibel dengan `minSdk = 29` dan JDK 17/21.

### 4.3 Pemecahan File Monolit (Bertahap Tanpa Breaking Public API)
- [x] **Modularisasi Awal Core & UI (`decoder.rs`, `panels.rs`, `CamCraftScreen.kt`):**
  - `desktop/crates/camcraft-core/src/decoder.rs` → mengekstrak `decoder_recovery.rs` dan `decoder_transform.rs` (beserta re-export `pub use`).
  - `desktop/crates/camcraft-gui/src/panels.rs` → dipecah ke modul `panels/` (`mod.rs`, `header.rs`, `preview.rs`, `connect.rs`, `camera.rs`, `audio.rs`).
  - `android/.../ui/CamCraftScreen.kt` → mengekstrak `ui/components/` (`WifiPairingQrDialog.kt`, `ControlDock.kt`, `UpdateBanner.kt`).
- [ ] *(Opsional Pasca-`v0.1.0`)* Pemecahan lanjutan file besar lainnya (`CamCraftStreamService.kt`, `CameraStreamManager.kt`, `vcam_pw.rs`, `usb_aoa.rs`, `session.rs`, `updater.rs`, `discovery.rs`) sesuai kebutuhan pemeliharaan:

| File | Fokus Pemecahan Lanjutan |
| :--- | :--- |
| `android/.../network/CamCraftStreamService.kt` | Pisah transport server (`TcpStreamServer`, `AoaSessionRunner`), control dispatcher, dan Android `Service` lifecycle. |
| `android/.../camera/CameraStreamManager.kt` | Pisah slot/generation state machine, CameraX binding/interop, dan control handler. |
| `desktop/crates/camcraft-core/src/vcam_pw.rs` | Pisah raw FFI bindings, format/POD builder, dan sink lifecycle. |
| `desktop/crates/camcraft-core/src/usb_aoa.rs` | Pisah raw `usbdevfs` URB/ioctl, device enumerator/udev, dan worker stream. |
| `desktop/crates/camcraft-gui/src/session.rs` | Pisah state snapshot/command types dan supervisor loop. |
| `desktop/crates/camcraft-core/src/updater.rs` | Pisah install-kind detector, verifier/downloader, dan installer executor. |
| `desktop/crates/camcraft-core/src/discovery.rs` | Pisah wire parser RFC 6762/6763 dan scanner runtime. |

### 4.4 Pengujian End-to-End & Hardware Nyata
- [x] **Suite `androidTest` Compose UI & CameraEnumerator:**
  - Menambahkan dependensi test Compose UI / AndroidX Test Runner di `gradle/libs.versions.toml` & `android/app/build.gradle.kts` serta membuat `android/app/src/androidTest/java/org/artcraft/camcraft/ui/CamCraftScreenInstrumentedTest.kt` (`assembleDebugAndroidTest` terverifikasi hijau).
- [ ] **Checklist Verifikasi Perangkat Fisik (Fedora Linux + HP Android):**
  1. USB AOA Plug & Play: tancap kabel -> klik Connect sebelum tap Allow di HP -> tap Allow -> stream 1080p@60fps jalan mulus, plus rapid disconnect/reconnect 10x tanpa `EBUSY`.
  2. Switch lensa (depan/belakang/ultrawide) pada resolusi & FPS identik + toggle OLED Saver + app background/foreground.
  3. Verifikasi `CamCraft Virtual Camera` (PipeWire & V4L2 fallback) dan `CamCraft Virtual Mic` di OBS Studio, Vesktop/Discord, Chromium (Google Meet), dan Firefox.
  4. Uji ketahanan (**soak test ≥ 4 jam**) untuk memastikan tidak ada memory leak (`RSS < 80 MB`) atau audio-video drift (`PRD.md` §5).

---

## Tahap 5 — P1: Kebersihan Repo, Dokumentasi, Packaging & Rilis `v0.1.0`

- [x] **1. Sinkronisasi Dokumentasi & Skrip:**
  - [docs/PROTOCOL.md](docs/PROTOCOL.md) §2 sudah disinkronkan menjadi **`20 Bytes Fixed`** dan **`20 byte`**.
  - [Justfile](Justfile): memperbarui `build-rpm` (membangun minimal private FFmpeg + `$ORIGIN` RPATH + `--define "_privlibdir ..."`), memisahkan `run-cli-usb` (USB AOA default) dan `run-cli-adb` (legacy ADB), serta menambahkan parameter opsional `channels="1"`/`"2"` di `setup-vmic`.
  - [packaging/linux/camcraft.spec](packaging/linux/camcraft.spec), [build-deb.sh](packaging/linux/build-deb.sh), [build-appimage.sh](packaging/linux/build-appimage.sh): menyinkronkan versi fallback (`0.0.1` -> `0.1.0`) dan menambahkan entri `%changelog` `0.1.0-1` pada `camcraft.spec`.
  - [README.md](README.md): memperbarui contoh versi ke `v0.1.0` serta mendokumentasikan audio Stereo/Opus, pairing QR Code `camcraft://`, True Manual Focus, VA-API probe, dan daftar model fallback `AI_MODEL`.
- [x] **2. Fallback Multi-Model AI PR Review Agent:**
  - Memperbarui `.github/scripts/pr_review_agent.py` dan unit test di `test_pr_review_agent.py` untuk mendukung daftar model dipisah koma (`parse_model_candidates`, `call_ai_chat_completion_with_fallback`) dengan fail-fast pada `HTTP 401/403` dan failover otomatis pada `HTTP 404/503`.
- [x] **PR Agent Dimatikan Secara Default:** Workflow `.github/workflows/pr-agent.yml` dinonaktifkan di GitHub Actions dan trigger otomatis PR/komentar diubah menjadi manual `workflow_dispatch` saja.
- [x] **3. Graphify Baseline & Pembersihan Worktree:**
  - Menjalankan `graphify update . --no-cluster` + `graphify cluster-only . --no-label --no-viz` untuk menghasilkan `graphify-out/graph.json` & `graphify-out/GRAPH_REPORT.md`.
  - Membersihkan worktree git lama yang sudah ter-merge (`fix_pr_19_camera_stream`, `tcp_usb_retirement_logic` sudah tidak terdaftar).
- [x] **4a. Bump Versi & Changelog `v0.1.0`:**
  - Memperbarui versi default ke `0.1.0` (Android `versionCode = 100`) pada [desktop/Cargo.toml](desktop/Cargo.toml), `desktop/Cargo.lock`, [android/app/build.gradle.kts](android/app/build.gradle.kts), dan [CHANGELOG.md](CHANGELOG.md).
- [ ] **4b. Tindakan Maintainer — Signing & Publikasi Tag `v0.1.0`:**
  - **(Wajib)** Konfigurasikan repository secrets Android release signing (`ANDROID_KEYSTORE_BASE64`, `ANDROID_KEYSTORE_PASSWORD`, `ANDROID_KEY_ALIAS`, `ANDROID_KEY_PASSWORD`) sesuai panduan di [README.md](README.md). `.github/workflows/release.yml` menolak rilis tanpa secrets ini.
  - Uji checklist perangkat fisik pada sub-bab 4.1 & 4.4 di mesin Fedora + Android target, lalu buat dan push tag `v0.1.0` (atau jalankan workflow **Actions → Release**) untuk menerbitkan GitHub Release resmi.

---

## Tahap 6 — P2: Roadmap `v1.0+` (Cross-Platform & Codec Generasi Baru)

- **Dukungan Codec Video HEVC (H.265) & AV1 (`PRD.md` FR-09):** `FLAG_CODEC_HEVC` (`0x0002`) sudah direservasi di `CCFT v1`; implementasikan negosiasi kapabilitas codec di `CONTROL_HELLO`, encoder HEVC di `H264SurfaceEncoder` (rename menjadi `HardwareVideoEncoder`), dan decoder HEVC/AV1 di `camcraft-core`.
- **Ekspansi Platform Desktop & Mobile (`PRD.md` FR-10):**
  - **Windows:** Virtual Camera (DirectShow / Media Foundation Frame Server) & Virtual Audio Driver.
  - **macOS:** CoreMediaIO Camera Extension & AudioDriverKit / virtual audio device.
  - **iOS Sender:** Aplikasi Swift + AVFoundation + VideoToolbox menggunakan protokol `CCFT v1` yang sama.
