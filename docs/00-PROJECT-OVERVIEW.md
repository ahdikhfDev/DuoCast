# 00 — Project Overview

## Product vision

DuoCast membuat dua komputer terasa seperti dua kamera di satu studio: layar PC dan layar laptop tampil berdampingan, audio tercampur, lalu satu klik mengirim siaran ke beberapa platform. Tidak perlu OBS terpisah di tiap mesin, tidak perlu port forwarding, dan tidak perlu upload ulang ke cloud.

## Product principles

1. **Satu aplikasi, dua peran.** Binary yang sama bisa menjadi Host (studio) atau Agent (sumber layar). Tidak ada dua produk terpisah.
2. **Capture tidak pernah diam-diam.** Agent harus menyetujui pairing dan melihat indikator merah saat layarnya sedang dikirim.
3. **LAN dulu, internet kemudian.** Di rumah, koneksi langsung; di luar, relay. Pengguna tidak perlu tahu bedanya.
4. **Satu encode, banyak tujuan.** Encoder mahal; fan-out murah. Kualitas konsisten di semua output.
5. **Latensi bisa dilihat.** Setiap sumber punya RTT, FPS, dan frame drop; angka tidak disembunyikan.
6. **Audio harus sinkron.** Beda 100ms antara bibir dan suara langsung terasa; timestamp dan jitter buffer adalah fitur inti, bukan tambahan.
7. **Gagal dengan jelas.** Jika relay mati, output putus, atau izin capture dicabut, UI mengatakan apa yang terjadi dan apa yang harus dilakukan.
8. **Rust bukan tujuan, tapi alat.** Pilihan Rust untuk kontrol memori, latensi, dan satu binary; bukan alasan menulis ulang semua library.

## User groups

| Group | Kebutuhan | Technical comfort |
|---|---|---|
| Streamer solo | Dua layar, multi-platform, kualitas stabil | Menengah |
| Podcaster / pengajar | Layar materi + layar demo, audio dua mesin | Rendah–menengah |
| Developer demo | Laptop untuk coding, PC untuk game/demo | Tinggi |
| Operator acara kecil | Setup cepat, tidak boleh crash saat live | Menengah |

## Core journeys

**Setup pertama (Host):**
`Install → pilih Host → izin screen recording + mic → tampil kode 6 digit/QR → tunggu Agent → atur layout → test stream → Go Live`

**Setup pertama (Agent):**
`Install → pilih Share → masukkan kode/scan QR → host menyetujui → pilih layar + audio → mulai kirim → indikator merah`

**Live:**
`Pilih layout → cek audio → pilih 1–3 tujuan → Go Live → monitor stats → stop`

**Internet:**
`Host dan Agent sama-sama konek ke relay → masukkan kode yang sama → relay meneruskan media terenkripsi → host decode → compose → stream`

## Source model

| Source | Asal | Format | Catatan |
|---|---|---|---|
| Host Screen | capture lokal | GPU/CPU frame | satu monitor atau seluruh desktop |
| Remote Laptop | Agent via QUIC | H.264 decoded | bisa reconnect |
| Host Mic | input audio | PCM → Opus? | untuk mix lokal |
| Host System Audio | loopback | PCM | tergantung OS |
| Laptop System Audio | Agent | Opus | dikirim bersama video |

MVP hanya mendukung **satu** Agent dan **satu** layar per Agent. Multi-monitor dipilih sebagai satu sumber (monitor tertentu), bukan digabung otomatis.

## Scope boundaries

**In scope (MVP):**

- Mode Host dan Agent dalam satu binary.
- Pairing kode/QR, persetujuan host, enkripsi end-to-end.
- Capture layar Windows/macOS/Linux + audio sistem.
- Transport LAN direct dan internet relay.
- Preview, layout preset, drag/resize, crop/fit.
- Audio mixer 3 kanal, mute/gain, limiter sederhana.
- Encoder H.264 + AAC, hardware diutamakan, fallback software.
- 1–3 output RTMP, status per output, reconnect.
- Rekaman lokal MKV/MP4.
- Statistik koneksi dan stream.
- Profil scene + destination, keychain untuk stream key.
- Installer Windows/macOS/Linux.

**Out of scope (MVP):**

- Remote control keyboard/mouse.
- Browser source, plugin, scripting, virtual camera.
- Multi-agent (lebih dari satu laptop), multi-host.
- Cloud recording / cloud compositing.
- WebRTC/SFU, TURN.
- Akun pengguna, billing, cloud sync.
- Auto-update tanpa persetujuan.
- Mobile.
- Overlay dinamis, alert, chat integration.

## Success measures

- Waktu setup pertama < 5 menit dari install ke live (dengan akun platform siap).
- Latensi glass-to-preview LAN < 150ms p95; internet < 400ms p95.
- A/V sync error < 80ms setelah 1 jam.
- Stream putus < 1× per 2 jam pada jaringan stabil.
- Frame drop < 1% pada 1080p30, bitrate 6 Mbps.
- Crash-free session > 99% (diukur setelah rilis).
- Reconnect Agent < 10 detik tanpa menghentikan output.

Angka target awal, bukan janji; ukur di lapangan.
