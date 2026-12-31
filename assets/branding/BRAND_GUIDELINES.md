# CamCraft — Panduan Logo

## 1. Konsep

Logo CamCraft adalah **tarsier**, primata kecil dari Asia Tenggara dengan mata sangat besar. Pupilnya berbentuk bilah aperture lensa kamera. Gayanya ukiran tinta hitam dan krem di atas satu warna datar, terinspirasi keluarga ikon aplikasi ArtCraft.

## 2. Varian

| Berkas (`assets/branding/svg/`) | Kegunaan |
| :--- | :--- |
| `camcraft-symbol-app-icon.svg` | Ikon utama, untuk 48 px ke atas. Ini berkas master. |
| `camcraft-symbol-small.svg` | Gambar yang disederhanakan, untuk ukuran di bawah 48 px, termasuk ikon jendela desktop |
| `camcraft-symbol-adaptive.svg` | Kanvas 108 × 108 tanpa latar, sumber ikon adaptif Android |
| `camcraft-symbol-black.svg`, `-white.svg` | Siluet satu warna |
| `camcraft-horizontal-*.svg`, `camcraft-stacked-*.svg` | Simbol dengan tulisan CamCraft |
| `camcraft-wordmark-*.svg` | Tulisan saja |
| `camcraft-readme-banner-*.svg` | Banner README untuk tema gelap dan terang |

Versi PNG ada di `png/`, ikon situs di `web/`, dan berkas `.desktop` di `linux/`.

Berkas lain yang dibuat dari logo ini harus ikut diganti saat logonya berubah:

- `desktop/crates/camcraft-gui/assets/icon-64.rgba` — ikon jendela (dari `camcraft-symbol-small.svg`)
- `desktop/crates/camcraft-gui/assets/logo-192.rgba` — logo di dalam GUI untuk 48 px ke atas (192 px dari ikon utama)
- `desktop/crates/camcraft-gui/assets/logo-face-72.rgba` — logo di dalam GUI di bawah 48 px (potongan wajah dari ikon utama, supaya bulunya tetap terlihat)
- `packaging/windows/camcraft.ico` — 16–40 px dari versi kecil, 48–256 px dari ikon utama
- `android/app/src/main/res/` — `drawable-nodpi/ic_launcher_foreground.webp`, `drawable/ic_launcher_background.xml`, `drawable/ic_launcher_monochrome.xml`, `drawable/ic_stat_camcraft.xml`, dan `drawable-nodpi/camcraft_logo.webp` (logo di dalam aplikasi, 384 px dari ikon utama)

## 3. Warna

| Nama | HEX | Peran |
| :--- | :--- | :--- |
| Biru tarsier | `#62BDF2` | Latar ikon |
| Krem | `#EEEBE0` | Bulu dan iris |
| Tinta | `#0D0D0F` | Garis ukiran dan pupil |

Tulisan CamCraft memakai `#0D0F14` di latar terang dan `#F8FAFC` di latar gelap. Untuk latar gelap, pakai varian `-dark` atau `-white`.

## 4. Ukuran dan ruang kosong

- Ikon utama minimal 48 px. Di bawah itu, pakai `camcraft-symbol-small.svg` (sampai 16 px).
- Lockup horizontal minimal selebar 160 px dan lockup bertumpuk minimal 120 px, supaya simbolnya tetap terbaca.
- Sisakan ruang kosong di sekeliling logo minimal seperempat tinggi simbol.

## 5. Tipografi

Tulisan CamCraft berasal dari **Montserrat SemiBold** (SIL Open Font License 1.1) dan sudah diubah menjadi kurva, jadi tidak memerlukan font terpasang.

## 6. Yang perlu dihindari

- Meregangkan, memutar, atau menambahkan bayangan dan gradien.
- Mengganti warna latar ikon atau memakai ikon utama di bawah 48 px.
- Mengubah jarak dan proporsi antara simbol dan tulisan.
- Menampilkan CamCraft sebagai produk resmi ArtCraft.

## 7. Merek dagang

Kemiripan dengan merek lain belum diperiksa. Lakukan penelusuran merek sebelum mendaftarkannya atau menerbitkan aplikasi di Google Play atau Flathub.
