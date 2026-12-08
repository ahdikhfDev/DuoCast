# 13 — Error Handling

## Principles

1. Error code stabil; pesan bisa berubah.
2. Tampilkan sebab + langkah perbaikan, bukan stack trace.
3. Jangan kehilangan state live karena error yang tidak fatal.
4. Retry hanya untuk operasi idempoten; pairing dengan kode salah tidak di-retry diam-diam.
5. Log lengkap untuk diagnosis; UI singkat.

## Categories

| Category | Contoh | Dampak | Retry |
|---|---|---|---|
| Local config | config rusak, folder tidak bisa ditulis | App gagal start | Perbaikan manual |
| Permission | screen recording ditolak | Capture gagal | Setelah izin |
| Capture | layar hilang, GPU sibuk | Source berhenti | Ya/tergantung |
| Audio | device hilang | Channel mute | Ya |
| Network | relay down, UDP diblokir | Agent putus | Ya |
| Pairing | kode salah/expired | Tidak terhubung | Kode baru |
| Protocol | versi beda, SAS mismatch | Sesi ditolak | Update/ulang |
| Encoder | init gagal, runtime error | Stream berhenti | Ganti encoder |
| Output | auth, disconnect | Satu output berhenti | Terbatas |
| Disk | penuh | Rekaman berhenti | Ganti folder |
| GPU | device lost | Render berhenti | Restart pipeline |

## Error code catalog

| Code | Arti | Aksi UI |
|---|---|---|
| `CONFIG_INVALID` | Config/DB tidak valid | Tawarkan reset/backup |
| `PERMISSION_DENIED` | Izin OS kurang | Tombol buka setting |
| `CAPTURE_SOURCE_LOST` | Monitor/window hilang | Pilih ulang |
| `CAPTURE_PROTECTED` | Konten DRM | Peringatan, tidak bypass |
| `CAPTURE_UNSUPPORTED` | OS/GPU tidak didukung | Tampilkan minimum |
| `AUDIO_DEVICE_LOST` | Device dicabut | Pilih device |
| `AUDIO_PERMISSION_DENIED` | Mic diblokir | Buka setting |
| `NETWORK_TIMEOUT` | Tidak ada paket 3 detik | Reconnect |
| `UDP_BLOCKED` | QUIC gagal | Saran relay/firewall |
| `RELAY_UNREACHABLE` | Health gagal | Coba lagi/LAN |
| `ROOM_NOT_FOUND` | Kode salah/expired | Kode baru |
| `ROOM_FULL` | 2 peer sudah ada | Room baru |
| `PAIR_REJECTED` | Host menolak | Kembali ke kode |
| `PAIR_TIMEOUT` | 60 detik tanpa approval | Ulangi |
| `SAS_MISMATCH` | Verifikasi kode beda | Tolak sesi |
| `PROTOCOL_MISMATCH` | Versi beda | Update aplikasi |
| `CRYPTO_FAILED` | Handshake gagal | Ulangi pairing |
| `ENCODER_INIT_FAILED` | Encoder tidak bisa dibuat | Pilih encoder lain |
| `ENCODER_RUNTIME_FAILED` | Encoder crash | Stop, tawarkan restart |
| `OUTPUT_AUTH_FAILED` | Key/URL ditolak | Perbaiki key |
| `OUTPUT_DISCONNECTED` | Koneksi platform putus | Auto reconnect |
| `OUTPUT_RATE_LIMITED` | Platform membatasi | Backoff panjang |
| `DISK_FULL` | Ruang < 500MB | Stop rekaman |
| `RECORDING_FAILED` | Muxer gagal | Stop rekaman |
| `GPU_DEVICE_LOST` | Driver reset | Inisialisasi ulang |
| `UPDATE_INVALID` | Signature/hash salah | Tolak update |
| `INTERNAL` | Bug | Diagnostics + log |

## UI behavior

| Situasi | UI |
|---|---|
| Izin kurang | Banner persisten + tombol setting; capture tidak dimulai |
| Agent putus saat live | Banner kuning + countdown reconnect; output tetap |
| Output gagal | Baris merah di output list; output lain tetap live |
| Encoder gagal | Dialog modal, stream berhenti; pilihan encoder |
| Rekaman gagal | Toast + status rekaman; stream tetap |
| Config rusak | Dialog "Pulihkan pengaturan"; backup file lama |
| GPU lost | Dialog; restart render; jika gagal, tutup dengan pesan |
| Relay down | Banner; LAN tetap; tombol coba relay |
| Pairing salah | Pesan kode salah; jangan buka detail teknis |

- Jangan memakai dialog untuk error yang bisa diabaikan (toast cukup).
- Error yang menghentikan live harus modal dan menawarkan restart.
- Sertakan tombol "Salin diagnostik" (redacted).

## Logging

- `tracing` JSON di file, text di console dev.
- Field: `ts`, `level`, `code`, `sessionId`, `component`, `durationMs`, `error`.
- Jangan log: stream key, token, frame data, audio, isi layar, email.
- Level: info untuk lifecycle, warn untuk reconnect, error untuk kegagalan.
- Rotasi 7 hari; file maks 50MB.

## Retry policy

| Operasi | Retry |
|---|---|
| Agent reconnect | 5× (1/2/4/8/8s) |
| Relay connect | 3× (2/4/8s) |
| Output reconnect | 5× (2/4/8/16/30s) |
| Key salah | Tidak |
| Pairing kode salah | Tidak otomatis; kode baru |
| Capture start | 2× (500ms) |
| Encoder init | Coba hardware lain; lalu software |
| Update download | 3× dengan resume |

## Diagnostics

- Halaman Diagnostics: versi app/OS, GPU, encoder, capture backend, relay region, RTT, log tail.
- Tombol "Ekspor laporan" membuat ZIP teks (tanpa media/key) + hash.
- Jangan kirim otomatis; pengguna memilih.

## User copy examples

- "Izin merekam layar belum aktif. Buka System Settings → Privacy & Security → Screen Recording."
- "Layar laptop terputus. Mencoba menyambung lagi (2/5)."
- "Stream key ditolak YouTube. Periksa key di Output Settings."
- "Rekaman berhenti karena disk hampir penuh. Stream tetap berjalan."
- "Versi Agent berbeda. Perbarui kedua aplikasi ke versi yang sama."

## Acceptance

- [ ] Setiap kode di katalog punya test/bukti manual.
- [ ] Error capture tidak mematikan stream output.
- [ ] Satu output gagal tidak menghentikan output lain.
- [ ] Reconnect Agent < 10 detik pada jaringan stabil.
- [ ] Config rusak tidak menghapus scene lama tanpa backup.
- [ ] Log/diagnostik tidak memuat key/frame/audio.
- [ ] Dialog error selalu punya langkah berikutnya.
