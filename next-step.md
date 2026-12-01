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

## Tahap 1 — P0: Stabilitas, Concurrency & Sisa Temuan Review (Wajib Dikerjakan Pertama)

Fokus tahap ini adalah menutup seluruh bug race condition, integritas framing, dan deadlock potensial yang ditemukan selama review PR `#17–#21`.

### 1.1 Desktop USB AOA (`desktop/crates/camcraft-core/src/usb_aoa.rs` — 2.156 baris)
1. **[Major] Hilangkan replay Bulk OUT dengan progres parsial yang tidak pasti (`ETIMEDOUT`):**
   - Pada `USBDEVFS_BULK` TX (`run_aoa_tx_worker` / `usb_aoa.rs`), `ETIMEDOUT` dari kernel `usbdevfs` tidak melaporkan jumlah byte parsial yang sudah terkirim ke HP. Me-replay ulang dari offset `sent` yang sama berisiko mengirim prefix dua kali dan merusak framing biner `CCFT v1`.
   - **Solusi:** Ganti jalur TX dengan transfer URB asinkron (`USBDEVFS_SUBMITURB` / `USBDEVFS_REAPURB` dengan `actual_length` yang akurat) atau tutup stream seketika pada error timeout setelah handshake selesai alih-alih me-replay byte.
2. **[Major] Periksa `shutdown` di dalam `try_start_aoa_handshake`:**
   - Saat ini pembatalan user di tengah `AOA_SEND_STRING` atau sebelum `AOA_START_ACCESSORY` tetap dapat mengirim perintah switch mode ke HP.
   - **Solusi:** Teruskan `shutdown: &AtomicBool` ke `try_start_aoa_handshake` dan cek sebelum setiap transfer kontrol serta sebelum retry ioctl yang terinterupsi (`EINTR`).
3. **[Minor] Implementasikan `Drop` + `detach()` eksplisit pada `AoaStreamHandle`:**
   - Jika `client_task` dibatalkan paksa saat teardown, `AoaStreamHandle` yang ter-drop tanpa `stop_and_join()` harus tetap menyetel `worker_stop` dan mematikan `cleanup_stream`, sementara `into_tokio_stream` memanggil `handle.detach()`.

### 1.2 Desktop GUI Session (`desktop/crates/camcraft-gui/src/session.rs` — 2.019 baris)
4. **[Major] Tag `InternalEvent` dengan ID koneksi monotonik:**
   - Jika koneksi lama `A` sempat mengirim `InternalEvent::SessionEnded` ke antrean sebelum koneksi baru `B` terpasang, `run_session_supervisor` bisa keliru menghentikan koneksi `B`.
   - **Solusi:** Tambahkan `conn_id: u64` pada `InternalEvent` dan verifikasi kecocokannya dengan koneksi aktif sebelum menjalankan teardown atau pembaruan state.
5. **[Minor] Pastikan join thread worker USB AOA selesai sebelum koneksi pengganti dimulai:**
   - Ketika `stop_with_timeout` melewati deadline 250 ms dan meng-abort `client_task`, thread USB lama bisa masih memegang interface claim saat `ConnectUsb` berikutnya memanggil `claim_interface` (`EBUSY`).
   - **Solusi:** Simpan atau tunggu handle join AOA secara eksplisit sebelum mengizinkan klaim interface USB baru.

### 1.3 Desktop Client (`desktop/crates/camcraft-core/src/client.rs` — 1.353 baris)
6. **[Minor] Cek `shutdown` sebelum memproses hasil dial TCP:**
   - Samakan perilaku `run_client_loop` dengan jalur AOA: jika `shutdown` sudah aktif saat cabang `TcpStream::connect` menang `select!`, kembalikan `Ok(())` tanpa memancarkan `ClientEvent::Connected` atau error.
7. **[Minor] Jalur balasan `HeartbeatPong` khusus (jangan silent-drop saat antrean penuh):**
   - Sediakan channel/slot prioritas bounded khusus untuk balasan `HeartbeatPong` di writer loop (plus tracing log jika jenuh), sehingga `HeartbeatPing` tetap dibalas untuk perhitungan RTT tanpa memblokir receiver loop.
8. **[Minor] Buat unit test `heartbeat_ping_does_not_block_receiver_when_writer_stalled_and_cmd_tx_full` deterministik:**
   - Kirim paket lanjutan yang menghasilkan `ClientEvent` setelah ping dan tunggu event tersebut sebelum menyetel `shutdown` agar test benar-benar membuktikan receiver loop tidak terblokir.

### 1.4 Desktop PipeWire Virtual Camera (`desktop/crates/camcraft-core/src/vcam_pw.rs` — 2.216 baris)
9. **[Minor] Tangani bounce resolusi `A -> B -> A` saat renegotiation & trigger frame transisi:**
   - Jika resolusi memantul `A -> B -> A` sebelum `on_add_buffer` untuk `B` terpanggil, PipeWire bisa melewati realokasi buffer untuk `A` dan membiarkan `renegotiating` tetap `true`. Reset/verifikasi state pada `on_param_changed` dan picu `pw_stream_trigger_process` bila sudah ada `LatestFrame` siap saat `on_add_buffer` membersihkan `renegotiating`.

### 1.5 Android Camera, Service, Audio & Updater
10. **[Minor] `android/.../camera/CameraStreamManager.kt` (2.995 baris):**
    - Pada `cachedConfigForSession` / handler `RequestKeyframe`, baca `cachedConfig` di dalam `outputLock` yang sama dengan publikasi `VIDEO_CONFIG` baru agar pergantian lensa pada sesi yang sama tidak menyisipkan SPS/PPS lama setelah config baru.
11. **[Minor] `android/.../network/CamCraftStreamService.kt` (3.327 baris):**
    - Di `switchCameraFromUi()`, pindahkan `setZoomRatio`, `setExposureEv`, dan `setTorch` dari `Dispatchers.Main` (`onCommittedLocked`) ke task `encoderExecutor` bersama `rebindCamera` sesuai aturan arsitektur `AGENTS.md` §5.1.
12. **[Minor] `android/.../encoder/AudioStreamEngineTest.kt` (237 baris):**
    - Pindahkan `stopStarted.countDown()` pada `lifecycleCoordinatorSerializesRapidStopStartWithoutResourceOverlap` ke dalam `stopResource` agar bebas race scheduling CI, serta tambahkan unit test pemulihan `onWorkerExit`.
13. **[Minor] `android/.../update/AppUpdateManager.kt` (247 baris):**
    - Di `UpdateCheckCoordinator.check()`, jaga penulisan `stateFlow` di blok akhir `launchedJob` agar check latar belakang yang selesai terlambat tidak menimpa `UpdateUiState.Downloading`, `ReadyToInstall`, atau `NeedsInstallPermission`.

---

## Tahap 2 — P1: Audio Stereo (Issue `#28`) & Codec Opus (`FR-06`)

Menutup GitHub Issue **`#28` (`[Feature]: Stereo audio`)** dan melengkapi **PLAN Tahap 7 / PRD FR-06**:

1. **Perluasan Wire Protocol (`docs/PROTOCOL.md`, `camcraft-protocol`, `ControlModels.kt`):**
   - Tambahkan field opsi `channels` (`1` = Mono, `2` = Stereo), `codec` (`"pcm_s16le"` / `"opus"`), dan `bitrate_kbps` pada `SetAudioState` / `ActiveStreamState` (serta tetap kompatibel mundur lewat `#[serde(default)]` dan default Kotlin).
2. **Android Sender (`AudioStreamEngine.kt`):**
   - Dukung `AudioFormat.CHANNEL_IN_STEREO` (48 kHz, 16-bit interleaved PCM, 3.840 byte per frame 20 ms) dengan fallback otomatis ke `CHANNEL_IN_MONO` bila perangkat hanya mendukung mono atau terjadi kegagalan inisialisasi `AudioRecord`.
   - Tambahkan opsi enkoder **Opus** (via `MediaCodec` `MediaFormat.MIMETYPE_AUDIO_OPUS` pada API 29+ atau binding ringan) untuk menekan bandwidth Wi-Fi sambil menjaga mode `pcm_s16le` untuk latensi USB minimum.
3. **Desktop Virtual Mic (`desktop/crates/camcraft-core/src/vmic.rs` & decoder audio):**
   - Catatan audit: `validate_pcm_format` dan argumen `pacat`/`pw-cat` di `vmic.rs` sudah mendukung `1..=2` channel (`MONO` / `Stereo`), namun `ensure_virtual_mic_nodes` masih men-hardcode `channels=1` dan `channel_map=mono` saat membuat `camcraft_sink` dan `camcraft_virtual_mic`.
   - Ubah `ensure_virtual_mic_nodes` agar dinamis membuat/me-reconfigure node PipeWire stereo (`channels=2 channel_map=front-left,front-right` / `stereo`) saat stream stereo aktif.
   - Tambahkan dekoder Opus di `camcraft-core` agar paket `AUDIO_FRAME` berformat `"opus"` bisa di-decode menjadi PCM S16LE sebelum masuk ke `vmic`.
   - Perbarui `compute_pcm_s16le_level` & UI tab `Audio` di `camcraft-gui/src/panels.rs` untuk kontrol **Mono / Stereo**, **Codec (`PCM` / `Opus`)**, dan tampilan meter VU (L/R atau gabungan).

---

## Tahap 3 — P1: Kelengkapan Fitur MVP PRD (`FR-03` & `FR-05`)

1. **Wi-Fi QR Code Pairing (`PRD.md` FR-03):**
   - Saat mDNS terblokir oleh router/AP isolation (kampus/kantor/hotspot), pengguna saat ini hanya bisa mengetik `IP:Port` secara manual.
   - Tambahkan generator **QR Code** di layar Android (mengenkode payload `camcraft://<ip>:<port>?name=...`) dan opsi scan/paste atau tampilkan pairing code ringkas di `camcraft-gui` tab `Connect`.
2. **True Manual Focus & Kontrol Pro Camera2 (`PRD.md` FR-05):**
   - Saat ini kontrol fokus baru berupa toggle **Autofocus** (`FLAG_AF`) dan **Tap-to-Focus**.
   - Implementasikan slider **Manual Focus Distance** (`CONTROL_AF_MODE_OFF` + `LENS_FOCUS_DISTANCE` via `Camera2CameraControl` & rentang `LENS_INFO_MINIMUM_FOCUS_DISTANCE`), termasuk penambahan field opsional di `ControlCmd::SetCameraParams` dan slider di tab `Camera` pada `camcraft-gui`.
   - *(Opsional P1/P2)*: Tambah kontrol manual ISO (`SENSOR_SENSITIVITY`), shutter speed, dan white balance lock untuk kebutuhan studio/streaming.

---

## Tahap 4 — P1: Performa Hardware Decode, Refactoring Monolit & Pengujian Nyata

### 4.1 Akselerasi Hardware Decode (`desktop/crates/camcraft-core/src/decoder.rs`)
- **Temuan audit:** `decoder.rs` saat ini baru mengonfigurasi decoding software (`AV_CODEC_FLAG_LOW_DELAY` + `AV_CODEC_FLAG2_FAST`, `thread_count = 2`), belum ada implementasi VA-API / NVDEC / QSV.
- **Tindakan:**
  - Evaluasi dukungan VA-API / hardware decode bersama `packaging/linux/build-minimal-ffmpeg.sh` (pastikan apakah minimal LGPL FFmpeg tetap ringan bila mengaktifkan hwaccel VA-API + `libva` runtime probe dengan fallback otomatis ke software `h264`).
  - Benchmark pemakaian CPU & RAM di Fedora agar memenuhi target `PRD.md` §5 (`CPU < 8%`, `RSS < 80 MB`, latensi USB `<= 35 ms`, Wi-Fi `<= 60 ms`).

### 4.2 Migrasi Deprecation CameraX 1.7.0
- Build pasca-upgrade `camerax 1.7.0` menghasilkan 2 warning deprecation baru di `CameraStreamManager.kt`:
  - Line ~1670: `Camera2Interop.Extender` → migrasi ke `builder.camera2Interop { ... }` / `SessionConfig.Builder`.
  - Line ~2186: `Camera2CameraInfo` → migrasi ke extension properties `cameraInfo.cameraId` / `cameraInfo.cameraCharacteristics`.
- Serta warning deprecated `Thread.id` di `CamCraftStreamServiceTest.kt` (ganti ke `threadId()` atau helper kompatibel minSdk 29).

### 4.3 Pemecahan File Monolit (Ukuran Pasca-Merge Aktual)
Beberapa file inti telah tumbuh sangat besar dan perlu dipecah agar mudah dirawat oleh developer & agen AI:

| File | Baris | Rencana Pemecahan |
| :--- | ---: | :--- |
| `android/.../network/CamCraftStreamService.kt` | 3.327 | Pisah transport server (`TcpStreamServer`, `AoaSessionRunner`), state/control dispatcher (`ControlCommandHandler`), dan Android `Service` lifecycle. |
| `android/.../camera/CameraStreamManager.kt` | 2.995 | Pisah slot/generation state machine, CameraX binding/interop, dan listener/control handler. |
| `desktop/crates/camcraft-core/src/decoder.rs` | 2.618 | Pisah `standby.rs` (standby frame generator), `transform.rs` (YUV420P mirror/rotate), dan `decoder.rs` (FFmpeg worker & queue). |
| `desktop/crates/camcraft-core/src/vcam_pw.rs` | 2.216 | Pisah raw FFI bindings (`pw_ffi.rs`), format/POD builder (`pw_pod.rs`), dan sink lifecycle (`vcam_pw.rs`). |
| `desktop/crates/camcraft-core/src/usb_aoa.rs` | 2.156 | Pisah raw `usbdevfs` URB/ioctl (`aoa_urb.rs`), device enumerator/udev (`aoa_udev.rs`), dan worker stream (`usb_aoa.rs`). |
| `desktop/crates/camcraft-gui/src/panels.rs` | 2.024 | Pisah per tab: `panels/header.rs`, `panels/preview.rs`, `panels/connect.rs`, `panels/camera.rs`, `panels/audio.rs`. |
| `desktop/crates/camcraft-gui/src/session.rs` | 2.019 | Pisah state snapshot/command types dan supervisor loop. |
| `desktop/crates/camcraft-core/src/updater.rs` | 1.778 | Pisah install-kind detector, verifier/downloader, dan installer/restart executor. |
| `desktop/crates/camcraft-core/src/discovery.rs` | 1.696 | Pisah wire parser RFC 6762/6763 dan scanner runtime. |
| `android/.../ui/CamCraftScreen.kt` | 1.497 | Pisah sub-komponen ke `ui/components/` (`StatusHeader.kt`, `ViewfinderStage.kt`, `ControlDock.kt`, `UpdateBanner.kt`). |

### 4.4 Pengujian End-to-End & Hardware Nyata
- Tambahkan suite **`androidTest`** (saat ini direktori `android/app/src/androidTest` belum ada) untuk menguji binding CameraX, Compose UI semantics/OLED Saver, dan `MediaCodec` surface di emulator/device nyata.
- Lakukan checklist verifikasi perangkat nyata (Fedora Linux + HP Android):
  1. USB AOA Plug & Play: tancap kabel -> klik Connect sebelum tap Allow di HP -> tap Allow -> stream 1080p@60fps jalan mulus, plus rapid disconnect/reconnect 10x tanpa `EBUSY`.
  2. Switch lensa (depan/belakang/ultrawide) pada resolusi & FPS identik + toggle OLED Saver + app background/foreground.
  3. Verifikasi `CamCraft Virtual Camera` (PipeWire & V4L2 fallback) dan `CamCraft Virtual Mic` di OBS Studio, Vesktop/Discord, Chromium (Google Meet), dan Firefox.
  4. Uji ketahanan (**soak test ≥ 4 jam**) untuk memastikan tidak ada memory leak (`RSS < 80 MB`) atau audio-video drift (`PRD.md` §5).

---

## Tahap 5 — P1: Kebersihan Repo, Dokumentasi, Packaging & Rilis `v0.1.0`

1. **Sinkronisasi Dokumentasi & Skrip:**
   - [docs/PROTOCOL.md](docs/PROTOCOL.md) §2: perbaiki typo judul `18 Bytes Fixed` dan teks `18 byte` menjadi **`20 Bytes Fixed`** agar sesuai dengan tabel offset `0..20` dan kode `PacketHeader`.
   - [Justfile](Justfile):
     - Perbaiki `build-rpm` agar meneruskan `--define "_privlibdir ..."` (atau membangun minimal FFmpeg) agar sesuai dengan `camcraft.spec`.
     - Perbaiki `run-cli-usb` agar tidak memaksa `usb-tunnel` (ADB) ketika default CLI adalah USB AOA (buat target terpisah `run-cli-adb` bila perlu).
     - Perbarui `setup-vmic` agar mendukung parameter stereo bila dibutuhkan.
   - [packaging/linux/camcraft.spec](packaging/linux/camcraft.spec), [build-deb.sh](packaging/linux/build-deb.sh), [build-appimage.sh](packaging/linux/build-appimage.sh): sinkronkan versi fallback (`0.0.1` -> `0.1.0`) dan perbarui entri `%changelog` pada `camcraft.spec`.
   - [README.md](README.md): perbarui contoh versi (`v0.0.1` / `v0.0.2`) dan dokumentasikan opsi audio stereo/Opus bila Tahap 2 selesai.
2. **Perbaikan AI PR Review Agent CI:**
   - Pada run PR `#22`, job `AI Code Review` (`.github/scripts/pr_review_agent.py`) sempat gagal dengan `HTTP 503` / `[antigravity/gemini-4-argon-high] [404] Entity not found`. Periksa secret repository `AI_MODEL` / `AI_API_ENDPOINT` agar menggunakan model yang aktif atau fallback yang tangguh.
3. **Graphify Baseline & Pembersihan Worktree:**
   - Jalankan `graphify .` (`just graph`) untuk menghasilkan `graphify-out/GRAPH_REPORT.md` & `graphify-out/graph.json` sesuai aturan di [AGENTS.md](AGENTS.md).
   - Bersihkan worktree git lokal yang sudah tidak terpakai (`fix_pr_19_camera_stream`, `tcp_usb_retirement_logic`).
4. **Persiapan Rilis `v0.1.0`:**
   - Konfigurasikan repository secrets Android release signing (`ANDROID_KEYSTORE_BASE64`, `ANDROID_KEYSTORE_PASSWORD`, `ANDROID_KEY_ALIAS`, `ANDROID_KEY_PASSWORD`) agar APK rilis `.github/workflows/release.yml` tidak memakai debug fallback key.
   - Bump versi ke `0.1.0` di [desktop/Cargo.toml](desktop/Cargo.toml), [android/app/build.gradle.kts](android/app/build.gradle.kts), dan [CHANGELOG.md](CHANGELOG.md), lalu tag & terbitkan rilis `v0.1.0`.

---

## Tahap 6 — P2: Roadmap `v1.0+` (Cross-Platform & Codec Generasi Baru)

- **Dukungan Codec Video HEVC (H.265) & AV1 (`PRD.md` FR-09):** `FLAG_CODEC_HEVC` (`0x0002`) sudah direservasi di `CCFT v1`; implementasikan negosiasi kapabilitas codec di `CONTROL_HELLO`, encoder HEVC di `H264SurfaceEncoder` (rename menjadi `HardwareVideoEncoder`), dan decoder HEVC/AV1 di `camcraft-core`.
- **Ekspansi Platform Desktop & Mobile (`PRD.md` FR-10):**
  - **Windows:** Virtual Camera (DirectShow / Media Foundation Frame Server) & Virtual Audio Driver.
  - **macOS:** CoreMediaIO Camera Extension & AudioDriverKit / virtual audio device.
  - **iOS Sender:** Aplikasi Swift + AVFoundation + VideoToolbox menggunakan protokol `CCFT v1` yang sama.
