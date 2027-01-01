# Dokumen Desain Teknis & Arsitektur Sistem (DESIGN.md)

Dokumen ini menjabarkan arsitektur internal **CamCraft** (CamCraft Studio v2), pemilihan pustaka (*crates* & *libraries*), manajemen *thread*, optimasi sumber daya rendah (*"laptop kentang"*), serta panduan desain antarmuka pengguna (**ArtCraft Studio v2 Design System**) untuk aplikasi Android dan Desktop Fedora.

---

## 1. Arsitektur End-to-End Pipeline

```text
+-----------------------------------------------------------------------------+
| ANDROID SMARTPHONE (Native Kotlin, minSdk 29 / targetSdk 35+)               |
|                                                                             |
|  [CameraX Preview / ResolutionSelector] ---> (GPU Surface)                  |
|         |               ^                                |                  |
|         | (SurfaceView) | (Camera2Interop:               v                  |
|         v               |  AE FPS, Tap-to-Focus,   [MediaCodec H.264 HW]    |
|  [PreviewView UI]       |  Zoom, EV, Torch)        (Scratch Buffer Annex-B) |
|  (Detached on OLED Dim  |                                |                  |
|   or Activity ON_STOP)  |                                v                  |
|                   [Control Handler] <--------+     [CCFT Packet Framer]     |
|                                              |     (+ FLAG_MIRROR_H /       |
|  [AudioRecord 48kHz] ---> [AudioStreamEngine]|      FLAG_ROTATE_* metadata) |
|                           (Zero-alloc PCM) --+           |                  |
+----------------------------------------------|------------------|---------------+
                                               | (USB AOA v1 Bulk | Wi-Fi / ADB
                                               |  Plug & Play     | TCP Port 9876,
                                               |  16KiB Chunks)   | TCP_NODELAY)
                                               v                  v
+-----------------------------------------------------------------------------+
| LINUX DESKTOP (Native Rust, 2024 Edition — Fedora/Ubuntu AppImage/RPM/DEB)  |
|                                              |                              |
|  [CamCraft Studio GUI] <---------------------+     [Tokio / AOA Reader]     |
|  (eframe + glow OpenGL +                     |     (usbdevfs AOA bridge     |
|   winit wayland-csd-adwaita)                 |      or 256 KiB TCP socket)  |
|         ^                                    |               |              |
|         | (Recycled RGBA Buffer,             |               v              |
|         |  Event-Driven Repaint,             |     [CCFT Frame Demuxer]     |
|         |  Auto-Pause on Minimize)           |       /                \     |
|         |                                    v      v (Video)          v    |
|  [Video Decode Worker] <---------------------+ [Bounded Queue]  [Audio Worker]
|  (ffmpeg-next: slice threads=2,              | (Drop P-frame)   (48kHz PCM) |
|   AV_CODEC_FLAG2_FAST,                       |                        |     |
|   In-Pipeline YUV420P Mirror/Rotate)         |                        v     |
|         |                                    |           [PipeWire VMic]    |
|         v (YUV420P, 1:1 parity w/ Preview)   |           (pacat ->          |
|  [PipeWire Video/Source (Zero-Setup dlopen)] |            camcraft_virtual_mic)
|   `-> Fallback: [/dev/video10 v4l2loopback]  |                              |
+-----------------------------------------------------------------------------+
```

---

## 2. Desain Sisi Android (`android/`)

### 2.1 Komponen & Tanggung Jawab

1. **`CameraController` & `CameraStreamManager` (`camera/`):**
   - Mengelola `ProcessCameraProvider` dari [Jetpack CameraX](https://developer.android.com/training/camerax) dengan `ServiceLifecycleOwner` khusus agar kamera tetap aktif di dalam *Foreground Service* meskipun *Activity* sedang tidak di latar depan.
   - Mengekspos kapabilitas perangkat melalui `CameraEnumerator` (daftar kamera belakang/depan/ultrawide, daftar resolusi per lensa, rentang zoom, dan rentang *exposure compensation*).
   - **Pemilihan Resolusi Modern (`ResolutionSelector`):** Menggunakan `ResolutionSelector.Builder()` dengan `ResolutionStrategy(Size(width, height), ResolutionStrategy.FALLBACK_RULE_CLOSEST_HIGHER_THEN_LOWER)` (menggantikan API lama `setTargetResolution` yang *deprecated*) untuk mengonfigurasi *use-case* `Preview` encoder secara akurat.
   - **Target Frame Rate & `Camera2Interop`:** Menyetel `Preview.Builder.setTargetFrameRate(Range(fps, fps))` serta menyisipkan `CaptureRequest.CONTROL_AE_TARGET_FPS_RANGE` melalui `Camera2Interop.Extender` hanya apabila rentang `Range(fps, fps)` terverifikasi tersedia di `CameraCharacteristics.CONTROL_AE_AVAILABLE_TARGET_FPS_RANGES` (dengan fallback aman bagi sensor/lensa yang hanya mendukung 30 fps).
   - **Viewfinder Performa Tinggi & Detach Hemat Daya:** Layar UI memakai `PreviewView` dalam mode **`PreviewView.ImplementationMode.PERFORMANCE`** (`SurfaceView` + `ScaleType.FILL_CENTER`) agar komposisi gambar langsung ditangani *hardware overlay* tanpa *overhead* `TextureView`. Saat **OLED Saver** aktif (`isDimmed == true`) atau `Activity` memasuki `ON_STOP` (*backgrounded*), UI melepaskan `PreviewView` melalui `detachPreviewView()` (`DisposableEffect` / lifecycle observer) untuk memutus *surface* preview UI dan menekan pemakaian GPU, baterai, dan panas tanpa menghentikan streaming H.264 ke PC.
   - **Tap-to-Focus:** Sentuhan pengguna pada viewfinder dikonversi via `previewView.meteringPointFactory.createPoint(x, y)` dan dikirim ke `CameraStreamManager.focusAtPoint(point)` yang memanggil `cameraControl.startFocusAndMetering(FocusMeteringAction.Builder(point, FLAG_AF or FLAG_AE).setAutoCancelDuration(3, SECONDS).build())`.
   - **Zero-Restart Bitrate Update:** Saat `ConfigureStream` hanya mengubah `bitrateKbps` sementara `cameraId`, `width`, `height`, dan `fps` tetap sama, `rebindCamera` langsung memanggil `encoder.updateBitrate(bitrateKbps)` tanpa membongkar ulang sesi CameraX maupun `MediaCodec`.

2. **`HardwareVideoEncoder` / `H264SurfaceEncoder` (`encoder/`):**
   - Menginisialisasi `MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_VIDEO_AVC)` (H.264/AVC) dengan `COLOR_FormatSurface`, `KEY_I_FRAME_INTERVAL = 1`, `KEY_MAX_B_FRAMES = 0`, `BITRATE_MODE_CBR`, serta `KEY_LATENCY = 1` dan `KEY_PRIORITY = 0` (*real-time*). Encoder Qualcomm mengabaikan `KEY_LATENCY`, jadi `vendor.qti-ext-enc-low-latency.enable = 1` juga dipasang; encoder lain mengabaikan kunci ini.
   - Memanggil `createInputSurface()` untuk memasok `Surface` langsung ke `Preview` CameraX encoder, sehingga konversi warna ISP/GPU ke encoder berjalan 100% di perangkat keras tanpa menyalin byte YUV ke heap JVM.
   - **Zero-Allocation Reusable Output Scratch Buffer:** Pada *hot loop* `drainEncoderLoop` (`CamCraft-H264-Drain`), encoder memelihara satu **`ByteArray` *scratch buffer* yang dipakai berulang kali** (kapasitas awal 256 KiB, hanya diperbesar jika NAL frame melebihi kapasitas) dengan cadangan *offset* 4 byte di awal untuk menulis *start code* Annex-B (`00 00 00 01`) secara *in-place* apabila keluaran `MediaCodec` belum berformat Annex-B. Mekanisme ini meneruskan `(packetType, flags, ptsUs, payload, offset, length)` langsung ke penulis soket tanpa alokasi `ByteArray` per frame. Khusus `BUFFER_FLAG_CODEC_CONFIG` (`SPS/PPS`), konfigurasi tetap disalin ke `cachedConfig` terpisah agar siap dikirim ulang saat klien PC baru terhubung.
   - **Seleksi Profil & Level AVC Dinamis (`selectAvcLevel`):** Menetapkan `AVCProfileBaseline` bersama level AVC adaptif sesuai resolusi & FPS: `<= 1280x720@30` -> **`AVCLevel31`**, `<= 1920x1080@30` -> **`AVCLevel4`**, `<= 1920x1080@60` -> **`AVCLevel42`**, `<= 3840x2160@30` -> **`AVCLevel51`**, dan konfigurasi di atasnya -> **`AVCLevel52`**; disertai fallback aman tanpa `KEY_PROFILE`/`KEY_LEVEL`/`KEY_LATENCY` bila driver chipset menolak atribut opsional.
   - **Pembaruan Bitrate Dinamis Tanpa Restart:** `updateBitrate(bitrateKbps)` memanggil `mediaCodec.setParameters(Bundle)` dengan **`MediaCodec.PARAMETER_KEY_VIDEO_BITRATE`** sehingga perubahan bitrate berlaku seketika tanpa memutus aliran frame.
   - **Penandaan Transform Flags pada Header `VIDEO_FRAME` (`docs/PROTOCOL.md` §4):** `CamCraftStreamService` menyimpan `activeTransformFlags` (`computeTransformFlags(mirrorHorizontal, rotationDeg)`) dan menempelkan bitmask **`FLAG_MIRROR_H` (`0x0040`)** serta **`FLAG_ROTATE_90` (`0x0010`) / `FLAG_ROTATE_180` (`0x0020`) / `FLAG_ROTATE_270` (`0x0030`)** ke field `flags` header `VIDEO_FRAME (0x02)` (digabung dengan `FLAG_KEYFRAME` `0x0001` bila IDR).

3. **`AudioStreamEngine` (`encoder/`):**
   - Membaca sampel suara dari `AudioRecord` (`AudioSource.MIC`, 48.000 Hz, 16-bit PCM Mono, 960 sampel / 1.920 byte per frame 20 ms) menggunakan buffer PCM tetap dan buffer senyap terpra-alokasi saat kondisi *mute* (tanpa alokasi per-frame).
   - Mengirimkan `AUDIO_CONFIG (0x03)` (`"pcm_s16le"` sebagai baseline *ultra-low latency*, dengan dukungan ekstensi `"opus"`) diikuti aliran `AUDIO_FRAME (0x04)`.

4. **`CamCraftStreamService`, `UsbAccessoryTransport` & `MdnsAdvertiser` (`network/`):**
   - Berjalan sebagai **Android Foreground Service** (`foregroundServiceType="camera|microphone|connectedDevice"`) dengan ikon notifikasi monokrom `ic_stat_camcraft` dan teks status dinamis (`Connected (<ip|USB Direct>) • WxH @ FPS`).
   - **Mode Transport Ganda (USB AOA Plug & Play + Wi-Fi / ADB):** Membuka `ServerSocket(9876)` dengan `TCP_NODELAY = true` untuk Wi-Fi LAN (`<IP_HP>:9876`) maupun fallback ADB (`adb forward tcp:9876 tcp:9876`), sekaligus mendukung **Android Open Accessory (AOA v1)** melalui `UsbAccessoryTransport` (`accessory_filter.xml`: `ArtCraft/CamCraft/1.0`, `AoaChunkedOutputStream` berpotongan <= `16_384` byte, `ParcelFileDescriptor` dengan `AtomicBoolean` close guard, dan `ACTION_USB_ACCESSORY_DETACHED` receiver `RECEIVER_NOT_EXPORTED`) sehingga koneksi kabel USB berjalan *Plug & Play* tanpa mengaktifkan USB Debugging. Sesi USB AOA **tidak** membuka `ServerSocket(9876)` maupun iklan mDNS (server Wi-Fi hanya aktif bila dimulai dari aplikasi tanpa aksesori USB), dan service berhenti sendiri (`stopSelfResult` dengan `startId` terbaru) saat sesi USB berakhir tanpa server Wi-Fi aktif.
   - **`PairingGate` (Izin Wi-Fi):** Setiap koneksi non-*loopback* melewati pairing (`docs/PROTOCOL.md` §6) sebelum `handleClientSession`. Koneksi ditangani paralel (maks. 4 yang belum disetujui) agar permintaan yang menunggu tidak memblokir PC lain; `sessionMutex` tetap membatasi satu sesi streaming. `PairedDesktopStore` menyimpan PC yang disetujui, dan menghapus PC langsung memutus sesinya. Saat aplikasi di latar belakang, permintaan muncul sebagai notifikasi yang membuka dialog.
   - **`VideoSendQueue` (Antrean Kirim Non-Blocking):** Thread drain encoder hanya menyalin frame ke antrean terbatas 3 frame (buffer dari *pool*, tanpa alokasi saat stabil) lalu langsung kembali; thread `CamCraft-VideoWriter-<sessionId>` per sesi menulis ke soket lewat `sendStreamPacketForSession` (tetap memeriksa `isVideoPipelineCurrent` per paket, sehingga frame dari encoder lama tidak terkirim). Saat antrean penuh: `VIDEO_CONFIG` selalu dipertahankan, keyframe menggantikan semua frame antre, sedangkan P-frame yang meluap dibuang bersama P-frame antre lalu antrean menunggu IDR berikutnya sambil meminta keyframe (maks. tiap 300 ms). Klien LAN memakai `SO_SNDBUF = 128 KiB` dan `WifiStreamingLock` (`WIFI_MODE_FULL_LOW_LATENCY` + `WIFI_MODE_FULL_HIGH_PERF`, dihitung per koneksi agar koneksi lama yang ditutup tidak melepas lock koneksi baru).
   - **Mode Discovery (mDNS):** `MdnsAdvertiser` mengiklankan `_camcraft._tcp.local.` melalui `NsdManager` Android serta memilih alamat IPv4 LAN terbaik via `selectBestLocalIpv4`.
   - **Pemisahan Lifecycle UI:** `MainActivity` mengonsumsi `CamCraftStreamService.serviceState` melalui `collectAsStateWithLifecycle()`, mengamati baterai/suhu OS secara pasif lewat `BroadcastReceiver` (`ACTION_BATTERY_CHANGED`), dan hanya meneruskan state serta callback ke *composable* `ui/` yang bersifat *dumb UI* (`AGENTS.md` §5.1).

---

## 3. Desain Sisi Desktop Fedora (`desktop/`)

### 3.1 Struktur Workspace Cargo (4 Crates)

1. **`crates/camcraft-protocol`:**
   - Crate murni tanpa dependensi OS/FFI berat.
   - Berisi struktur header biner `PacketHeader` (20 byte Big-Endian sesuai `docs/PROTOCOL.md` §2), enum `PacketType`, bitmask `FrameFlags`, parser *zero-copy* berbasis `bytes`, serta tipe pesan JSON `ControlHello`, `ControlCmd`, `ControlAck`, dan `AudioConfigPayload` (`serde` + `serde_json`).
2. **`crates/camcraft-core`:**
   - **`latency`:** `LatencyTracker` menggabungkan jam HP dari `HEARTBEAT_PONG` (`docs/PROTOCOL.md` §3.1) dengan waktu tiba, decode, dan tulis ke kamera virtual untuk membagi latensi per tahap sekali per detik (`StreamStats::latency`). Pengukuran dimulai dari *timestamp* kamera dan berakhir saat frame selesai ditulis ke kamera virtual; aplikasi yang menampilkan kamera dan monitor tidak termasuk.
   - **`net` & `client`:** Klien asinkron Tokio berbasis stream generik `run_client_stream_loop<R, W>` (`run_client_loop` / `run_client_with_reconnect` untuk TCP `TCP_NODELAY = true` dan `run_aoa_client_loop` / `run_aoa_client_with_reconnect` untuk USB AOA, yang menunggu data pertama dari HP hingga 30 detik karena pengguna mungkin masih harus menjawab dialog USB Android) dengan kapasitas *read buffer* default **256 KiB (`262_144` byte)**, `tokio::select!` berprioritas (`biased;`) memakai `tokio::time::interval` persisten, serta pemindahan kepemilikan `Bytes` payload tanpa `.clone()` pada paket `VIDEO_CONFIG` dan `VIDEO_FRAME` menuju *bounded channel* (`crossbeam_channel::bounded`, membuang frame P non-keyframe saat terjadi *backpressure* agar latensi tetap *real-time*).
   - **`usb_aoa`:** Implementasi murni Rust untuk Linux `usbdevfs` AOA v1 (`/sys/bus/usb/devices` enumerator, `AOA_GET_PROTOCOL` / `AOA_SEND_STRING` / `AOA_START_ACCESSORY`, `O_CLOEXEC`, `UnixStream::pair` bridged oleh worker thread berbuffer 16 KiB tanpa alokasi per-transfer), disertai deteksi aturan udev (`is_udev_rule_installed`) dan penginstal Polkit 1-klik (`install_udev_rules_via_pkexec` untuk `70-camcraft-aoa.rules`).
   - **`adb`:** Wrapper opsional untuk mode warisan `adb devices` dan `adb forward tcp:9876 tcp:9876` (`--adb` / *Legacy ADB*).
   - **`discovery`:** Scanner mDNS RFC 6762/6763 UDP ringan (`_camcraft._tcp.local.`) tanpa dependensi DBus `avahi-daemon`. Mendukung `MdnsScanner::start_with_handler` (pemrosesan event langsung tanpa thread jembatan) serta `set_active_queries_paused(bool)`.
   - **`decoder`:** Dekoder H.264 berbasis `ffmpeg-next` (`libavcodec` + `libswscale`) pada thread `camcraft-vdec` yang memproses frame `YUV420P` (untuk V4L2/PipeWire) dan RGBA opsional (untuk preview GUI), dilengkapi `KeyframeRecoveryTracker` dan generator frame *standby/reconnecting*.
   - **`vcam` (`PipeWireCameraSink` + `V4l2LoopbackSink`):** Memilih backend melalui `open_virtual_camera(VcamBackendMode, ...)`: default `Auto` memprioritaskan **`PipeWireCameraSink`** (`vcam_pw.rs`, memuat `libpipewire-0.3.so.0` secara dinamis via `libc::dlopen`/`dlsym` tanpa `DT_NEEDED` dan mengekspor simpul `Video/Source` `"CamCraft Virtual Camera"` format `I420` secara *zero-setup*), menawarkan ukuran video saat ini, ukuran yang sedang dipakai aplikasi penerima, dan 1920×1080 sehingga aplikasi yang mengunci ukuran (mis. OBS) tetap menerima gambar (diskalakan dengan bilah hitam) saat resolusi atau rotasi berubah, membuka ulang stream yang masuk status ERROR dengan jeda bertahap, serta otomatis jatuh ke `V4l2LoopbackSink` (`/dev/videoX`, `YU12`, `FD_CLOEXEC`) bila PipeWire tidak tersedia. Selama ada aplikasi yang membaca kamera, `v4l2loopback` mempertahankan ukuran lama walau `VIDIOC_S_FMT` melaporkan sukses, sehingga sink memakai ukuran yang dikembalikan driver dan menskalakan frame ke ukuran itu, lalu membuka ulang perangkat tiap 2 detik untuk menegosiasikan ukuran video sampai aplikasi pembaca ditutup (handle lama selalu ditolak dengan `EBUSY`). Menyediakan `enable_v4l2loopback_via_pkexec()` untuk mengaktifkan `v4l2loopback` via Polkit serta memancarkan kartu *standby/reconnecting* agar aplikasi penerima (OBS, Discord/Vesktop, Google Meet/browser) tidak mengalami error I/O.
   - **`vmic` (PipeWire / PulseAudio Virtual Audio Sink):** Mengelola null sink `camcraft_sink` dan virtual microphone source `"CamCraft Virtual Mic"` (`camcraft_virtual_mic`) via `pactl`, menyalurkan PCM 48 kHz Mono S16LE ke `pacat` (fallback `pw-cat`) pada worker berkanal *bounded* (`camcraft-vmic`), serta menghitung metrik RMS/Peak dBFS secara langsung.
   - **`updater`:** Mendeteksi jenis instalasi (`InstallKind::{AppImage, RpmPackage, DebPackage, PortableArchive}`), memverifikasi `SHA256SUMS.txt`, mengganti `.AppImage`/tarball secara atomik (`InstallAction::ReplacedInPlace`), atau mengunduh paket `.rpm`/`.deb` terverifikasi lengkap dengan perintah instalasi (`InstallAction::DownloadedPackage`).
3. **`crates/camcraft-cli`:**
   - Binary ringan berbasis `clap` untuk menjalankan CamCraft dari terminal (`camcraft-cli connect --usb` menggunakan USB AOA + `--vcam-backend auto` secara default; `--adb` untuk fallback ADB forward; `--vcam-backend <auto|pipewire|v4l2>` untuk memilih sink virtual camera; serta `camcraft-cli update` yang menangani pembaruan in-place maupun paket `.rpm`/`.deb`).
4. **`crates/camcraft-gui`:**
   - Aplikasi desktop native berbasis `eframe` / `egui` yang dipecah bersih menjadi `main.rs` (*entry point* & *shortcut* keyboard), `session.rs` (*background session manager*), `theme.rs` (warna, font, ikon vektor, dan widget bersama), serta `panels/` (bilah atas, bilah status, layar sambungan, layar pengaturan, panggung video, dan inspector).

### 3.2 Optimasi Performa & Sumber Daya Rendah ("Laptop Kentang")

Untuk memenuhi target penggunaan CPU dan memori yang sangat ringan pada laptop spesifikasi terbatas di Fedora Linux:

1. **`eframe` + `glow` (OpenGL) + `winit` `wayland-csd-adwaita` (Tanpa `wgpu`):**
   - `desktop/Cargo.toml` menonaktifkan fitur default `eframe` dan hanya mengaktifkan `["accesskit", "default_fonts", "glow", "wayland", "x11"]` bersama `winit` berfitur `wayland-csd-adwaita`. Menghindari backend `wgpu` (Vulkan/shader pipeline berat) memangkas ukuran binary, pemakaian VRAM/RAM, waktu kompilasi, serta mencegah masalah driver GPU terintegrasi/lama sambil tetap menghadirkan dekorasi jendela Wayland native.
   - Profil `[profile.release]` menggunakan `opt-level = 3`, `lto = "thin"`, `codegen-units = 1`, dan `strip = "symbols"`.
2. **Lean `current_thread` Tokio Runtime untuk GUI:**
   - Workspace hanya mengaktifkan fitur `tokio` yang esensial (`rt`, `rt-multi-thread`, `net`, `io-util`, `time`, `sync`, `macros`, `signal`, `fs`) alih-alih `features = ["full"]`.
   - `GuiSession` memakai **`tokio::runtime::Builder::new_current_thread().enable_all().build()`** karena seluruh I/O jaringan GUI hanyalah satu soket TCP asinkron — menghindari alokasi *thread pool* Tokio multi-thread yang mubazir.
3. **Bounded FFmpeg Slice Threading & `AV_CODEC_FLAG2_FAST`:**
   - `DecoderOptions` menetapkan **`thread_count = 2` sebagai default** (di-*clamp* `1..=4`, tidak pernah `0` *auto-detect* yang berisiko menelurkan terlalu banyak thread FFmpeg dan membengkakkan memori/context switch) serta mengaktifkan **`AV_CODEC_FLAG2_FAST`** bersamaan dengan `AV_CODEC_FLAG_LOW_DELAY` untuk mempercepat dekode H.264 pada CPU hemat daya.
4. **Zero Bridge Threads:**
   - Menghilangkan seluruh thread perantara (*forwarding/bridge threads*) baik di `camcraft-gui` maupun `camcraft-cli`: `MdnsScanner::start_with_handler` langsung menyalurkan `DiscoveryEvent` ke callback pemanggil, dan `LowLatencyWorkerOptions::on_keyframe_request` mengirim permintaan IDR langsung ke kanal kontrol tanpa thread `*-mdns` maupun `*-kf`.
5. **Pencegahan Kebocoran File Descriptor (`FD_CLOEXEC`):**
   - Segera setelah `V4l2LoopbackSink::open()` membuka `/dev/video*`, Rust memanggil `fcntl(fd, F_SETFD, FD_CLOEXEC)` (pada target Unix). Langkah ini memastikan *child process* seperti `pacat`, `pactl`, atau `adb` tidak pernah mewarisi file descriptor `/dev/video10` yang berpotensi mengunci perangkat `exclusive_caps=1`.
6. **Event-Driven Repainting & Auto-Pause Preview saat Minimized:**
   - GUI tidak menjalankan loop timer `request_repaint_after(30ms)` secara membabi buta. `egui` hanya dibangunkan melalui callback `on_preview_pushed` saat frame preview baru tersedia, saat ada pembaruan `GuiUpdate`, atau saat meter VU Audio aktif/meluruh di tab `Audio`.
   - Saat jendela aplikasi diminimalkan (`viewport.minimized == true`), `GuiSession::set_window_hidden(true)` otomatis menunda pemrosesan konversi RGBA preview di `decoder` tanpa mengubah status preferensi `preview_enabled` milik pengguna, dan langsung memulihkannya ketika jendela ditampilkan kembali.
7. **Preview RGBA Buffer Recycling:**
   - `GuiSession` memelihara kanal daur ulang *bounded* berkapasitas 2 (`preview_recycle_tx` / `preview_recycle_rx`) melalui `recycle_frame_buffer(buf)`. Setelah tekstur RGBA selesai diunggah ke GPU oleh `egui`, buffer `Vec<u8>` lama dikembalikan ke *decoder worker* agar `copy_contiguous_rgba` langsung menulis ke kapasitas buffer tersebut (**zero per-frame heap allocation**).
8. **Pause Query Aktif mDNS Saat Terhubung:**
   - Ketika sesi berstatus `Connected`, `MdnsScanner::set_active_queries_paused(true)` menghentikan transmisi *query* multicast UDP periodik ke jaringan lokal (sambil tetap mendengarkan paket pasif dan tetap melayani pemicu manual *Refresh*), lalu mengaktifkannya kembali (`false`) saat sesi terputus.
9. **In-Pipeline YUV420P Mirror & Rotation (1:1 Parity dengan Preview):**
   - `decoder.rs` menerjemahkan bitmask `FrameFlags` (`FLAG_MIRROR_H`, `FLAG_ROTATE_90`/`180`/`270`) menjadi `VideoTransform` dan mengeksekusi transformasi langsung pada bidang piksel Y, U, dan V melalui `copy_transformed_yuv420p` (mirror horizontal diterapkan sebelum rotasi searah jarum jam). Dengan demikian, aplikasi penerima `/dev/video10` (OBS, Discord/Vesktop, browser) menerima gambar yang identik **1:1** dengan preview GPU di GUI, sementara `PreviewFrame` tetap membawa frame mentah agar transformasi tampilan di GUI tidak terjadi dua kali (*no double-transform*).

---

## 4. Desain Antarmuka Pengguna (UI/UX Guidelines — ArtCraft Studio v2 Design System)

### 4.1 Prinsip Visual, Token Warna & Tipografi

> Token dan aturan di bagian ini berlaku untuk Android. Desktop memakai token di §4.3.

Bidang datar berwarna netral, satu warna aksen, dan satu tugas per layar. Hal yang jarang dipakai ada di *Settings*. Paling banyak satu tombol utama per layar.

| Token (`ArtCraftColors`) | Nilai Hex | Penggunaan Utama |
| :--- | :--- | :--- |
| `Stage` | `#121213` | Di belakang gambar kamera |
| `Panel` | `#1B1B1D` | Header, kontrol, dan pengaturan |
| `Sheet` | `#232325` | Lembar persetujuan PC, baris pembaruan |
| `Control` | `#38383D` | Tombol sekunder, kontrol yang aktif |
| `Text` / `TextSecondary` | `#ECECEE` / `#A8A8AF` | Teks utama / penjelasan |
| `Accent` / `OnAccent` | `#62BDF2` / `#0C1A24` | Tombol utama / teks di atasnya |
| `Live` / `Warning` / `Danger` | `#3ECF8E` / `#F2B84B` / `#FF9D94` | Status, selalu bersama teks |
| `DangerSurface` | `#3A2626` | Tombol *Stop*, *Deny*, *Remove*, dan pesan gagal |

- **Kontras:** semua pasangan teks dan latar memenuhi `>= 4.5:1` (diuji di `StatusTextTest`). Kontrol yang tidak aktif dikecualikan.
- **Font:** **Inter** Regular dan SemiBold (`res/font/`) dengan angka tabular, supaya angka yang berubah tidak bergeser. Lisensinya ada di `res/raw/ofl_inter.txt` dan bisa dibaca di *Settings*.
- **Jarak:** kelipatan `4dp`. Target sentuh minimal `48dp`.
- **Ikon:** gambar vektor sendiri (`CamCraftIcons`), selalu dengan label teks atau atribut semantik. **Dilarang** memakai warna saja sebagai penanda, ataupun emoji.

### 4.2 Spesifikasi UI Aplikasi Android (`android/.../ui/`)

1. **Header:** logo, judul yang menjelaskan keadaan (*Ready to start*, *Waiting for your PC*, *Live to your PC*, *Could not start*, *Video stopped*), satu baris rincian (jenis koneksi, alamat, atau resolusi dan FPS), dan tombol *Settings*. Teksnya berasal dari `statusText()`. Baris pembaruan muncul di bawahnya bila perlu.
2. **Panggung kamera (`CameraStage`):** selebar layar.
   - Saat tersambung: `PreviewView` (`PERFORMANCE`, `FILL_CENTER`), ketuk untuk fokus dengan penanda kotak, dan tombol kisi di kanan atas. `PreviewView` dilepas saat layar diredupkan, *Settings* terbuka, atau aplikasi di latar belakang.
   - Peringatan di kiri atas hanya muncul saat perlu: suhu `>= 40°C` (*warm*) atau `>= 44°C` (*hot*), baterai `<= 20%` tanpa pengisi daya, dan FPS di bawah 85% pilihan selama 3 detik.
   - Saat belum tersambung: satu petunjuk tentang langkah berikutnya, atau sebab kegagalannya.
3. **Kontrol:** *Lens*, *Torch*, *Mic*, dan *Dim*, lalu satu tombol selebar layar, *Start* atau *Stop*. Kontrol yang belum bisa dipakai diredupkan.
   - **Mendatar** (lebar melebihi tinggi): panggung di kiri setinggi layar, header dan kontrol di kolom kanan `300dp`.
4. **Persetujuan PC (`PairingRequestDialog`):** lembar di bagian bawah dengan nama PC, alamat, dan kode 4 digit. *Deny* berada paling bawah, di tempat tombol *Start*/*Stop*, supaya ketukan yang terlanjur tidak pernah menyetujui PC. Ketukan diabaikan selama aplikasi lain menutupi lembar ini.
5. **Settings (`SettingsScreen`):** alamat Wi-Fi dengan tombol *Copy* dan kode QR, PC yang disetujui, angka siaran langsung, baterai dan suhu, pembaruan, dan lisensi font.
6. **Pure-Black OLED Saver (`#000000`):**
   - Menggunakan latar hitam murni `#000000`, menurunkan kecerahan layar ke `0.01f`, menyembunyikan bilah sistem, dan **melepas (`detach`) `PreviewView`** sepenuhnya agar GPU dan panel OLED tidak membuang daya selama streaming berjalan.
   - Menampilkan info minimalis (status stream, resolusi/FPS, dan **`batterySummary`** baterai & suhu) yang bergeser antar 8 *waypoint* setiap 30 detik untuk mencegah *burn-in*; ketuk dua kali (*double-tap*) untuk membuka kembali layar kontrol.
   - Menghormati pengaturan aksesibilitas **Reduced Motion** (`Settings.Global.ANIMATOR_DURATION_SCALE == 0f`) dengan memindahkan posisi teks secara instan (*snap*) tanpa interpolasi animasi.

### 4.3 Spesifikasi UI Aplikasi Desktop (`desktop/crates/camcraft-gui/`)

**Prinsip:** bidang datar berwarna netral yang dipisahkan garis tipis, satu warna aksen, dan satu tugas per layar. Pengaturan yang jarang dipakai ada di layar *Settings*. Paling banyak satu tombol utama (*Primary*) per layar.

| Token (`theme.rs`) | Hex | Penggunaan |
| :--- | :--- | :--- |
| `COLOR_STAGE` | `#121213` | Latar video dan layar terpusat |
| `COLOR_PANEL` | `#232325` | Bilah atas, bilah status, inspector |
| `COLOR_FIELD` | `#19191B` | Pilihan, input teks, pengukur suara |
| `COLOR_CONTROL` | `#38383D` | Tombol sekunder, rel slider |
| `COLOR_DIVIDER` | `#303034` | Garis pemisah `1px` |
| `COLOR_TEXT` / `COLOR_TEXT_SECONDARY` | `#ECECEE` / `#A8A8AF` | Teks utama / penjelasan |
| `COLOR_ACCENT` | `#62BDF2` | Tombol utama, slider, sakelar, tab terpilih |
| `COLOR_LIVE` / `COLOR_WARNING` / `COLOR_DANGER` | `#3ECF8E` / `#F2B84B` / `#FF9D94` | Status, selalu bersama teks |

Semua pasangan teks dan latar memenuhi kontras `>= 4.5:1` (diuji di `theme.rs`). Font: **Inter** Regular dan SemiBold, disertakan di `assets/fonts/`. Jarak mengikuti kelipatan `4px`; radius `6`, `10`, dan `12`.

1. **Bilah atas (48px):** logo, lalu nama HP dan jenis koneksinya saat tersambung, tombol *Settings*, dan *Disconnect* (*Stop trying* saat menyambung ulang). Di bawahnya muncul baris pesan: masalah terakhir (bisa ditutup) dan pembaruan (*Update*, *Restart*, atau *Copy command* untuk paket `.rpm`/`.deb`).
2. **Bilah status (32px):** saat tersambung berisi resolusi dan FPS, Mbps, dan **Latency** total, lalu status kamera virtual dan mikrofon. Warna Latency mengikuti latensi tambahan di luar kamera: hijau sampai target PRD (35 ms USB / 60 ms Wi-Fi), kuning sampai dua kali target, lalu merah. *Tooltip*-nya merinci waktu per tahap dan RTT. Tahap yang tidak bisa dipastikan ditulis `unknown`, dan tanpa waktu kamera warnanya netral. Jika latensi total tidak tersedia, *Round trip* ditampilkan sebagai gantinya. Angka memakai kolom selebar nilai terbesarnya supaya tidak bergeser.
3. **Layar sambungan** (belum tersambung): satu baris untuk kabel USB dan satu baris untuk tiap HP di Wi-Fi, masing-masing dengan tombol *Connect*, lalu *Search again* dan *Enter address*. *Allow USB access* (`install_udev_rules_via_pkexec()`) hanya muncul saat izin USB ditolak atau aturan udev belum terpasang.
4. **Layar menunggu:** dari *Connect* sampai HP mengirim `ControlHello`. Saat pairing, layar ini menampilkan kode 4 digit untuk dicocokkan dengan HP. Selalu ada tombol *Cancel*.
5. **Layar video:** video sebesar mungkin, dengan enam aksi cepat di bawahnya sehingga tidak menutupi gambar: mikrofon, cermin, putar, senter, kisi, dan jeda preview. Saat koneksi putus, panggung menjelaskan sebabnya. Preview terjeda otomatis ketika jendela diminimalkan.
   - **Pintasan** (saat fokus tidak di input teks): **`M`** mute, **`P`** jeda preview, **`H`** cermin, **`R`** putar +90°.
6. **Inspector (280–420px)** dengan dua tab:
   - **`Camera`:** lensa, resolusi, dan FPS yang didukung kamera aktif, serta bitrate. Perubahan dikirim sebagai `ConfigureStream` setelah nilainya diam 300 ms dan tombol tetikus dilepas, karena setiap perubahan memulai ulang kamera; bila HP menolak, nilai yang dipakai HP ditampilkan lagi. Zoom, exposure, fokus, senter, cermin, dan rotasi dikirim dengan *debounce* 50 ms tanpa memulai ulang kamera. Angka slider bisa diklik untuk mengetik nilai.
   - **`Audio`:** pakai mikrofon HP, mute, pengukur level (`-60` hingga `0 dB`) dengan *peak hold* dan penanda *clipping*, jumlah kanal, format, dan bitrate Opus.
7. **Layar Settings:** mode USB (*Direct USB* / *ADB*), sambung ulang otomatis, output kamera virtual (`Automatic` / `PipeWire` / `V4L2`; di Windows `Automatic` / `CamCraft` / `OBS`) beserta pemasangannya, output mikrofon (Windows), kualitas preview (`Eco` / `Balanced` / `Crisp`), pembaruan, daftar pintasan, dan lisensi font. Pengaturan koneksi dan perangkat virtual terkunci selama HP tersambung.
