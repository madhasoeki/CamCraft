# Spesifikasi Wire Protocol CamCraft v1 (`PROTOCOL.md`)

> **PERINGATAN UNTUK AGEN AI:** Dokumen ini adalah **Single Source of Truth** untuk komunikasi jaringan antara pengirim Android (`android/app/.../protocol/`) dan penerima Desktop Rust (`desktop/crates/camcraft-protocol/`). Setiap perubahan byte offset, endianness, atau nama field JSON di satu sisi **WAJIB** diikuti perubahan identik di sisi lainnya.

---

## 1. Arsitektur Transport & Port Default
- **Transport Utama:** Satu koneksi TCP tunggal yang di-multiplex pada **Port `9876`** (baik untuk USB via `adb forward tcp:9876 tcp:9876` maupun untuk Wi-Fi LAN via `<android_ip>:9876`).
- **Alasan Pemilihan TCP Multiplexed pada MVP:**
  - Di atas USB (`adb forward`), TCP memiliki *zero packet loss* dan *overhead* yang dapat diabaikan (< 1 ms).
  - Di atas Wi-Fi lokal dengan socket flag `TCP_NODELAY = true`, satu koneksi TCP memudahkan sinkronisasi paket `SPS/PPS`, video H.264, audio Opus, dan pesan kontrol JSON tanpa kerumitan *NAT traversal* atau penyusunan ulang paket UDP yang terpecah (*fragmented NAL units*).
- **Socket Options Wajib:** Baik Kotlin `Socket` maupun Rust `TcpStream` **WAJIB** mengaktifkan `setTcpNoDelay(true)` (`TCP_NODELAY`) agar algoritma Nagle tidak menahan paket kecil.
- **Byte Order (Endianness):** Seluruh field integer multi-byte di dalam header biner menggunakan **Big-Endian (Network Byte Order)**.
- **Skema URI Pairing Wi-Fi (QR Code):** Android mengekspos payload `camcraft://<ip>:<port>?name=<url-encoded-name>` agar dapat dipindai atau ditempel langsung ke penerima desktop.

---

## 2. Format Header Biner (`CCFT` Frame Header — 20 Bytes Fixed)

Setiap paket yang dikirim dari Android ke Desktop maupun dari Desktop ke Android **WAJIB** diawali dengan header berukuran tepat **20 byte** berikut:

```text
 0                   1                   2                   3
 0 1 2 3 4 5 6 7 8 9 0 1 2 3 4 5 6 7 8 9 0 1 2 3 4 5 6 7 8 9 0 1
+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
|         Magic Bytes: "CCFT" (0x43, 0x43, 0x46, 0x54)          |  Bytes 0..3   (4B)
+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
|  Version (1)  |  Packet Type  |        Flags (u16 BE)         |  Bytes 4..7   (4B)
+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
|                                                               |
+               Timestamp Microseconds (u64 BE)                 +  Bytes 8..15  (8B)
|                                                               |
+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
|                  Payload Length in Bytes (u32 BE)             |  Bytes 16..19 -> WAIT: see exact layout below!
+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
```

### Tabel Rincian Offset Byte (Total Header = 20 Bytes)
Agar selaras dengan batas *alignment* 4-byte, ukuran header ditetapkan tepat **20 Bytes**:

| Byte Offset | Nama Field | Tipe Data | Ukuran | Deskripsi |
| :--- | :--- | :--- | :--- | :--- |
| `0..4` | `magic` | `[u8; 4]` | 4 Bytes | Selalu berisi ASCII `"CCFT"` (`[0x43, 0x43, 0x46, 0x54]`). Jika tidak cocok, koneksi harus direset. |
| `4` | `version` | `u8` | 1 Byte | Versi protokol. Saat ini selalu `0x01`. |
| `5` | `packet_type` | `u8` | 1 Byte | Jenis muatan paket (lihat tabel `PacketType` di bawah). |
| `6..8` | `flags` | `u16` (BE) | 2 Bytes | Bitmask flag (mis. `0x0001` = Keyframe / IDR, `0x0002` = End of Stream). |
| `8..16` | `pts_us` | `u64` (BE) | 8 Bytes | *Presentation Timestamp* dalam mikrodetik (`microseconds`) dari `System.nanoTime() / 1000` atau `MediaCodec.BufferInfo.presentationTimeUs`. |
| `16..20` | `payload_len` | `u32` (BE) | 4 Bytes | Panjang byte `payload` yang mengikuti langsung setelah byte ke-19. Maksimum yang diizinkan: `16_777_216` (16 MB). |
| `20..(20 + payload_len)` | `payload` | `[u8]` | Variabel | Data biner (H.264 Annex-B NAL unit, frame Opus/PCM, atau string UTF-8 JSON). |

---

## 3. Daftar Nilai `PacketType` (`u8` pada Offset 5)

| Nilai Hex | Nama Konstanta | Arah Aliran | Format Payload | Deskripsi |
| :--- | :--- | :--- | :--- | :--- |
| `0x01` | `VIDEO_CONFIG` | Android -> PC | Raw H.264 Annex-B (`SPS` + `PPS`) | Dikirim di awal sesi dan setiap kali resolusi/kamera berubah. Berisi *Codec Specific Data* (`csd-0` dan `csd-1` yang digabung dalam format Annex-B dengan *start code* `00 00 00 01`). |
| `0x02` | `VIDEO_FRAME` | Android -> PC | Raw H.264 Annex-B NAL Unit |Satu frame video terkompresi. Jika frame tersebut adalah *IDR Keyframe*, bit `0x0001` pada `flags` wajib diset (`flags = 0x0001`). |
| `0x03` | `AUDIO_CONFIG` | Android -> PC | UTF-8 JSON | Konfigurasi stream audio: `sample_rate` (default `48000`), `channels` (`1` = Mono, `2` = Stereo), `codec` (`"pcm_s16le"` atau `"opus"`), dan opsional `bitrate_kbps` (`64`/`96`/`128`/`192`, hanya untuk Opus). |
| `0x04` | `AUDIO_FRAME` | Android -> PC | Raw Opus Packet / PCM S16LE | Satu paket audio (default: durasi 20 ms @ 48.000 Hz). |
| `0x10` | `CONTROL_HELLO` | Dua Arah | UTF-8 JSON | Dikirim saat koneksi TCP pertama kali terbentuk untuk bertukar kemampuan perangkat (`DeviceCapabilities`). |
| `0x11` | `CONTROL_CMD` | PC -> Android (atau sebaliknya) | UTF-8 JSON | Perintah kontrol kamera secara real-time (ganti lensa, resolusi, FPS, zoom, EV, torch, mute). |
| `0x12` | `CONTROL_ACK` | Android -> PC | UTF-8 JSON | Konfirmasi status terbaru kamera setelah menjalankan `CONTROL_CMD`. |
| `0x20` | `PAIR_CHALLENGE` | Android -> PC | UTF-8 JSON | Komitmen (hash) atas nonce HP di awal sesi Wi-Fi (lihat §6). |
| `0x21` | `PAIR_RESPONSE` | PC -> Android | UTF-8 JSON | Kunci publik, nonce PC, dan tanda tangan atas tantangan (lihat §6). |
| `0x22` | `PAIR_REVEAL` | Android -> PC | UTF-8 JSON | Membuka nonce HP; persetujuan pengguna sedang ditunggu (lihat §6). |
| `0x23` | `PAIR_STATUS` | Android -> PC | UTF-8 JSON | Hasil: disetujui, ditolak, atau gagal (lihat §6). |
| `0xFE` | `HEARTBEAT_PING` | Dua Arah | Kosong (`payload_len = 0`) | Dikirim setiap 1.000 ms jika tidak ada lalu lintas kontrol untuk mendeteksi putusnya koneksi. |
| `0xFF` | `HEARTBEAT_PONG` | Dua Arah | Kosong, atau 40 byte waktu video dari Android (§3.1) | Balasan langsung terhadap `HEARTBEAT_PING` dengan menyalin `pts_us` dari ping (digunakan untuk menghitung *Round-Trip Time* dan latensi). |

### 3.1 Waktu Video di `HEARTBEAT_PONG` (Opsional)

Jam HP dan jam PC tidak berhubungan, jadi PC tidak bisa menghitung latensi dari `pts_us` frame saja. Karena itu Android menyertakan payload berikut (semua *Big-Endian*) saat video sedang dikirim:

| Byte Offset | Nama Field | Tipe Data | Deskripsi |
| :--- | :--- | :--- | :--- |
| `0..8` | `clock_us` | `u64` | Waktu sekarang, dalam mikrodetik, dari **jam yang sama** dengan `pts_us` frame video. Dibaca tepat sebelum PONG ditulis ke soket. |
| `8..16` | `first_pts_us` | `u64` | `pts_us` frame tertua yang dicakup rata-rata di bawah. |
| `16..24` | `last_pts_us` | `u64` | `pts_us` frame terbaru yang dicakup. |
| `24..28` | `frames` | `u32` | Jumlah frame yang dicakup, yaitu semua frame yang dikirim dari `first_pts_us` sampai `last_pts_us`. |
| `28..32` | `camera_us` | `u32` | Rata-rata waktu dari *timestamp* kamera sampai kamera selesai memproses frame (`onCaptureCompleted`). `0` jika tidak diketahui untuk semua frame; waktunya lalu termasuk di `encode_us`. |
| `32..36` | `encode_us` | `u32` | Rata-rata waktu dari titik itu sampai frame selesai dikodekan. |
| `36..40` | `send_us` | `u32` | Rata-rata waktu dari frame selesai dikodekan sampai selesai ditulis ke soket. |

- Setiap laporan mencakup frame setelah laporan sebelumnya. Frame yang jamnya tidak bisa dipastikan tidak pernah berada di dalam rentang laporan. PC mengabaikan frame di luar rentang.
- Jika jumlah frame dalam rentang yang sampai ke kamera virtual berbeda dari `frames` (misalnya ada yang dibuang PC), PC tidak memakai ketiga rata-rata dari HP; latensi total tetap berlaku.
- Payload kosong berarti latensi tidak diketahui: belum ada frame terkirim sejak laporan sebelumnya, jam frame tidak bisa dipastikan, atau aplikasi versi lama. Penerima tidak boleh menganggapnya kesalahan.
- Payload yang lebih pendek dari 40 byte diperlakukan sebagai kosong. Byte setelah ke-40 diabaikan.
- Selama pairing (§6), PONG selalu kosong karena PC belum disetujui.
- PC menghitung selisih jam sebagai `clock_us - (waktu ping dikirim + RTT / 2)` dan memakai sampel terbaik dalam sekitar satu menit terakhir. Kesalahan sebuah sampel paling besar setengah RTT-nya, ditambah pergeseran kedua jam sejak sampel itu diambil (diasumsikan 50 µs per detik).

---

## 4. Definisi Bitmask `flags` (`u16` pada Offset 6..8)

```rust
pub const FLAG_NONE: u16        = 0x0000;
pub const FLAG_KEYFRAME: u16    = 0x0001; // Frame video ini adalah IDR Keyframe
pub const FLAG_CODEC_HEVC: u16  = 0x0002; // Jika diset, payload video adalah H.265/HEVC (default 0 = H.264/AVC)
pub const FLAG_ROTATE_90: u16   = 0x0010; // Metadata rotasi 90 derajat searah jarum jam
pub const FLAG_ROTATE_180: u16  = 0x0020; // Metadata rotasi 180 derajat
pub const FLAG_ROTATE_270: u16  = 0x0030; // Metadata rotasi 270 derajat
pub const FLAG_MIRROR_H: u16    = 0x0040; // Flip horizontal
```

---

## 5. Skema JSON untuk Kanal Kontrol (`0x10`, `0x11`, `0x12`)

Semua payload untuk paket `0x10` (`CONTROL_HELLO`), `0x11` (`CONTROL_CMD`), dan `0x12` (`CONTROL_ACK`) dikodekan sebagai UTF-8 JSON tanpa *trailing null byte*.

### 5.1 `CONTROL_HELLO` (`0x10`) — Dikirim Android ke PC Saat Terhubung
```json
{
  "device_name": "Pixel 8 Pro",
  "protocol_version": 1,
  "cameras": [
    {
      "id": "0",
      "facing": "back",
      "label": "Rear Main Wide",
      "resolutions": [
        { "width": 1280, "height": 720, "max_fps": 60 },
        { "width": 1920, "height": 1080, "max_fps": 60 },
        { "width": 3840, "height": 2160, "max_fps": 60 }
      ],
      "max_zoom": 8.0,
      "ev_range": [-4.0, 4.0],
      "has_flash": true,
      "min_focus_distance": 10.0
    },
    {
      "id": "1",
      "facing": "front",
      "label": "Front Selfie",
      "resolutions": [
        { "width": 1280, "height": 720, "max_fps": 60 },
        { "width": 1920, "height": 1080, "max_fps": 60 }
      ],
      "max_zoom": 2.0,
      "ev_range": [-2.0, 2.0],
      "has_flash": false,
      "min_focus_distance": 0.0
    }
  ],
  "active_state": {
    "camera_id": "0",
    "width": 1920,
    "height": 1080,
    "fps": 60,
    "bitrate_kbps": 12000,
    "zoom_ratio": 1.0,
    "exposure_ev": 0.0,
    "autofocus": true,
    "focus_distance": 0.0,
    "torch_on": false,
    "mirror_horizontal": false,
    "rotation_deg": 0,
    "audio_enabled": true,
    "audio_muted": false,
    "audio_channels": 1,
    "audio_codec": "pcm_s16le",
    "audio_bitrate_kbps": 96
  }
}
```

### 5.2 `CONTROL_CMD` (`0x11`) — Dikirim PC ke Android untuk Mengubah Pengaturan
Menggunakan representasi *tagged enum* (`"cmd"`):

```json
{
  "cmd": "ConfigureStream",
  "camera_id": "0",
  "width": 1920,
  "height": 1080,
  "fps": 60,
  "bitrate_kbps": 15000
}
```

Daftar lengkap varian `"cmd"` yang wajib didukung:
1. **`ConfigureStream`**: Mengubah `camera_id`, `width`, `height`, `fps`, `bitrate_kbps`. (Memicu re-inisialisasi `MediaCodec` dan pengiriman paket `VIDEO_CONFIG (0x01)` baru). Batas nilai: `width` dan `height` 16–8192, `fps` 1–240, `bitrate_kbps` 100–200000. Di luar itu Android membalas `CONTROL_ACK` dengan `ok: false` dan mempertahankan konfigurasi yang sedang berjalan.
2. **`SetCameraParams`**: Mengubah parameter instan tanpa merestart encoder:
   ```json
   {
     "cmd": "SetCameraParams",
     "zoom_ratio": 1.5,
     "exposure_ev": 0.5,
     "autofocus": true,
     "focus_distance": 2.5,
     "torch_on": false,
     "mirror_horizontal": false,
     "rotation_deg": 0
   }
   ```
3. **`SetAudioState`**:
   *(Field `channels`, `codec`, dan `bitrate_kbps` bersifat opsional agar kompatibel mundur)*:
   ```json
   {
     "cmd": "SetAudioState",
     "enabled": true,
     "muted": false,
     "channels": 2,
     "codec": "opus",
     "bitrate_kbps": 96
   }
   ```
4. **`RequestKeyframe`**:
   ```json
   {
     "cmd": "RequestKeyframe"
   }
   ```
   *(Saat diterima Android, panggil `mediaCodec.setParameters(Bundle().apply { putInt(MediaCodec.PARAMETER_KEY_REQUEST_SYNC_FRAME, 0) })` agar decoder PC yang baru terhubung langsung mendapat IDR frame).*

### 5.3 `CONTROL_ACK` (`0x12`) — Balasan Status dari Android
```json
{
  "ok": true,
  "error": null,
  "active_state": {
    "camera_id": "0",
    "width": 1920,
    "height": 1080,
    "fps": 60,
    "bitrate_kbps": 15000,
    "zoom_ratio": 1.5,
    "exposure_ev": 0.5,
    "autofocus": true,
    "focus_distance": 0.0,
    "torch_on": false,
    "mirror_horizontal": false,
    "rotation_deg": 0,
    "audio_enabled": true,
    "audio_muted": false,
    "audio_channels": 1,
    "audio_codec": "pcm_s16le",
    "audio_bitrate_kbps": 96
  }
}
```

---

## 6. Pairing Wi-Fi (`0x20`–`0x23`)

> **Implementasi:** `PairingGate.kt` (Android) dan `camcraft-core/src/pairing.rs` (desktop).

Setiap PC memiliki satu pasangan kunci ECDSA P-256 permanen. Pengguna menyetujui PC satu kali di HP, lalu HP menyimpan kunci publiknya. Koneksi berikutnya dari kunci yang sama diterima otomatis. Kunci privat tidak pernah dikirim.

### 6.1 Kapan Berlaku
- **Wajib** untuk koneksi yang masuk ke server TCP dari alamat selain *loopback* (Wi-Fi LAN).
- **Tidak berlaku** untuk USB AOA dan `adb forward` (*loopback*): sesi langsung dimulai dengan `CONTROL_HELLO`.
- Desktop yang menerima `CONTROL_HELLO` tanpa `PAIR_CHALLENGE` melanjutkan seperti biasa, sehingga tetap kompatibel dengan aplikasi Android lama. Desktop lama tidak mengenal `0x20` dan tidak dapat terhubung lewat Wi-Fi ke Android yang mewajibkan pairing.

### 6.2 Urutan Pesan
```text
Android                                   PC
   | -- PAIR_CHALLENGE (komitmen) -------> |
   | <- PAIR_RESPONSE (kunci, nonce PC) -- |
   | -- PAIR_REVEAL (nonce HP) ----------> |  hanya jika kunci belum dikenal
   |    (kode tampil, pengguna Izinkan)    |
   | -- PAIR_STATUS "approved" ----------> |
   | -- CONTROL_HELLO, lalu media -------> |
```

### 6.3 Payload
`PAIR_CHALLENGE`: `commitment` adalah SHA-256 (§6.4) atas `nonce` HP, yaitu 32 byte dari CSPRNG yang **baru untuk setiap koneksi** dan dirahasiakan sampai `PAIR_REVEAL`.
```json
{ "pairing_version": 1, "commitment": "<64 digit hex>" }
```
`PAIR_RESPONSE`: `public_key` adalah titik P-256 SEC1 tanpa kompresi (65 byte, diawali `04`); `client_nonce` adalah 32 byte dari CSPRNG PC, baru untuk setiap koneksi; `signature` adalah ECDSA-SHA256 dalam ASN.1 DER.
```json
{ "client_name": "fedora", "public_key": "<130 digit hex>", "client_nonce": "<64 digit hex>", "signature": "<hex>" }
```
`PAIR_REVEAL`: `nonce` HP yang dikomitmenkan. Pesan ini juga berarti HP sedang menunggu persetujuan pengguna.
```json
{ "nonce": "<64 digit hex>" }
```
`PAIR_STATUS`: `state` bernilai `approved`, `denied`, `expired`, `busy`, atau `invalid`. Nilai yang tidak dikenal **tidak boleh** dianggap sebagai persetujuan.
```json
{ "state": "approved" }
```

### 6.4 Data yang Ditandatangani dan Kode 4 Digit
`||` berarti penggabungan byte; `\0` adalah satu byte nol.
```text
commitment = SHA-256("CCFT-PAIR-COMMIT-v1\0" || nonce)
pesan      = "CCFT-PAIR-v1\0" || commitment || client_nonce || public_key
kode       = u32_be(SHA-256("CCFT-PAIR-CODE-v1\0" || nonce || client_nonce || public_key)[0..4]) mod 10000   (4 digit, diawali nol)
```
PC dan HP menampilkan kode yang sama agar pengguna yakin sedang menyetujui PC yang benar. Urutannya penting: HP terikat pada `nonce` lewat `commitment` sebelum melihat `client_nonce`, dan PC terikat pada kunci serta `client_nonce` sebelum melihat `nonce`. Karena itu tidak ada pihak, termasuk perantara, yang dapat memilih nilai setelah mengetahui kode yang dihasilkan.

Vektor uji bersama ada di `pairing.rs` dan `PairingProtocolTest.kt`.

### 6.5 Aturan Wajib
1. Sebelum `approved`, Android hanya boleh mengirim `PAIR_CHALLENGE`, `PAIR_REVEAL`, `PAIR_STATUS`, dan heartbeat. Info perangkat, video, dan audio dilarang.
2. Sebelum `approved`, Android hanya menerima `PAIR_RESPONSE` (satu kali) dan heartbeat, dengan payload maksimum **4.096 byte**. Paket lain menutup koneksi.
3. Android memverifikasi tanda tangan **sebelum** menampilkan permintaan persetujuan atau mencocokkan kunci tersimpan. Jika gagal: `invalid`, lalu koneksi ditutup.
4. Batas waktu: 10 detik untuk `PAIR_RESPONSE`, 60 detik untuk persetujuan pengguna (`expired`).
5. Hanya satu permintaan persetujuan yang boleh aktif. Permintaan lain mendapat `busy`, begitu juga PC yang baru disetujui jika PC lain lebih dulu memulai sesi; persetujuannya tetap tersimpan. Jika HP sedang dipakai sesi lain, Android mengirim `busy` **tanpa** `PAIR_CHALLENGE`; hanya dalam kasus ini desktop boleh mencoba lagi otomatis karena belum mengirim identitasnya.
6. `client_name` tidak tepercaya: buang karakter kontrol dan batasi 64 karakter sebelum ditampilkan.
7. Setelah `denied`, `expired`, atau `invalid`, desktop tidak menyambung ulang otomatis. Hal yang sama berlaku jika koneksi putus setelah `PAIR_RESPONSE` dikirim dan sebelum `approved`; tanpa aturan ini penyerang dapat mengulang diam-diam sampai kodenya cocok.
8. Android mengirim `PAIR_REVEAL` hanya setelah `PAIR_RESPONSE` lolos verifikasi, dan **bersamaan** dengan menampilkan permintaan persetujuan. Kunci dan `client_nonce` tidak boleh berubah setelahnya. Untuk kunci tersimpan, `PAIR_REVEAL` tidak dikirim.
9. Desktop memeriksa bahwa `nonce` di `PAIR_REVEAL` cocok dengan `commitment` **sebelum** menampilkan kode. Jika tidak cocok, atau `PAIR_REVEAL` datang lebih dari sekali, koneksi ditutup tanpa menampilkan kode.

### 6.6 Batasan Keamanan
Pairing mencegah perangkat lain di jaringan membuka sesi tanpa persetujuan pengguna. Perlindungan saat menyetujui bergantung pada pengguna yang benar-benar mencocokkan kode; penyerang aktif masih berpeluang 1 banding 10.000 per percobaan. Pairing **tidak** mengenkripsi video, audio, atau kontrol, tidak membuktikan identitas HP kepada PC, dan tidak melindungi dari penyerang aktif yang dapat membelokkan lalu lintas di antara keduanya.
