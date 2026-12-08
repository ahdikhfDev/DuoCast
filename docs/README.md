# DuoCast — Product & Engineering Brief

**Status:** Planning baseline
**Product:** DuoCast (nama kerja)
**Primary goal:** Aplikasi desktop Rust yang menampilkan layar PC dan laptop dalam satu canvas, mencampur audio dari kedua perangkat, lalu melakukan live streaming ke beberapa tujuan RTMP sekaligus — di LAN maupun lewat internet melalui relay.

## Source of truth

Tidak ada mockup atau brand reference. Arah visual ditetapkan di `02`: utilitas desktop gelap, padat, dan terbaca saat streaming, dengan aksen biru dan merah untuk status live. Nama **DuoCast** adalah nama kerja dan boleh diganti.

## Non-negotiable technical decisions

| Area | Decision |
|---|---|
| Bahasa | Rust 2024 edition, satu workspace Cargo |
| UI | `egui` + `eframe` + `wgpu` (native, bukan webview) |
| Capture | Windows Graphics Capture / DXGI, macOS ScreenCaptureKit, Linux PipeWire portal + X11 fallback |
| Transport | QUIC (`quinn`), LAN direct via mDNS; internet via relay |
| Media transport | H.264 video + Opus audio, packetized per frame; kontrol di stream reliabel terpisah |
| Enkripsi | TLS 1.3 untuk QUIC + enkripsi aplikasi X25519/ChaCha20-Poly1305 end-to-end |
| Compositor | `wgpu` render graph, canvas 1920×1080, layout preset + drag/resize |
| Encoder output | FFmpeg (LGPL) via `ffmpeg-next`; hardware NVENC/AMF/QSV/VideoToolbox, fallback OpenH264 |
| Output | Satu encode, fan-out ke maksimal 3 RTMP; rekam lokal opsional |
| Audio | `cpal` + loopback per OS, Opus 48kHz stereo untuk transport, mix 3 kanal |
| Storage | SQLite lokal (`rusqlite`) untuk profil/scene/destination; tidak ada DB cloud |
| Secrets | OS keychain (`keyring`) untuk stream key/password |
| Relay | Binary Rust terpisah (`duocast-relay`), VPS, UDP 443, tanpa penyimpanan media |
| Logging | `tracing` + rolling file, redaksi rahasia |
| Build | GitHub Actions matrix Windows/macOS/Linux; installer bertanda tangan |

**Do not add for MVP:**

- Remote control mouse/keyboard.
- Browser source, plugin marketplace, atau scripting.
- Cloud recording, cloud compositing, atau akun wajib.
- WebRTC/SFU; relay QUIC cukup.
- Multi-user co-host atau banyak agent (> 2 sumber video).
- Virtual camera output dan audio monitoring lanjutan.
- Mobile/tablet sebagai sumber.
- Auto-update diam-diam tanpa persetujuan.

## Assumptions

1. **Topologi:** satu PC sebagai Host, satu laptop sebagai Agent; masing-masing menjalankan binary yang sama dengan mode berbeda.
2. **Platform:** Windows 10/11, macOS 13+, Linux (Wayland PipeWire, X11 fallback). Windows jadi target utama; macOS/Linux menyusul dalam rilis yang sama dengan catatan risiko di `16`.
3. **Jaringan:** LAN dan internet. Internet memakai relay; tidak ada port forwarding.
4. **Output:** maksimal 3 tujuan RTMP (YouTube/Twitch/custom) dengan satu encode dan bitrate yang sama. Bandwidth upload = jumlah bitrate semua tujuan.
5. **Audio:** mic host, audio sistem host, audio sistem laptop; semua bisa di-mute/gain.
6. **Resolusi:** target 1080p60 di LAN, 1080p30/720p60 di internet; adaptif.
7. **Stream key** disimpan di OS keychain, bukan file konfigurasi.
8. **Rekaman lokal** ikut di v1 (MKV/MP4), karena murah dan berguna saat streaming gagal.
9. **Tidak ada overlay** di v1; layout dua sumber + label teks statis opsional fase 2.
10. **Relay** dijalankan sendiri di VPS; biaya bandwidth ditanggung operator.
11. **Bahasa UI:** Indonesia; istilah teknis Inggris.
12. **Lokasi:** `C:\Users\ahdik\OneDrive\Documents\Coding\duocast-planning`.

## Open questions

1. **Nama final, ikon, domain relay.** Rekomendasi: DuoCast + `relay.duocast.example`.
2. **Lisensi produk:** closed-source atau open-source? Ini menentukan boleh/tidaknya x264/GPL. Default plan: LGPL FFmpeg + hardware/OpenH264, hindari GPL untuk distribusi closed-source.
3. **Relay hosting:** VPS sendiri atau layanan? Butuh UDP 443 dan bandwidth.
4. **Kualitas target:** apakah 1080p60 wajib di kedua sumber, atau 1080p30 cukup? Memengaruhi CPU/GPU.
5. **Overlay/lower-third** perlu di v1 atau fase 2?
6. **Audio monitoring** (dengar mix di headphone) perlu? Berisiko feedback; default tidak.
7. **Linux:** apakah target utama Wayland (PipeWire) atau X11? Capture berbeda.
8. **Multi-output** butuh berapa tujuan maksimal? Plan default 3.

## How to use these documents

Baca berurutan; `17-ACCEPTANCE-CRITERIA.md` adalah daftar selesai. Konflik antar-dokumen: hentikan dan catat sebelum mengubah arah. Jangan menambah WebRTC/cloud tanpa persetujuan.

## MVP definition

Host dapat:

1. Menjalankan aplikasi sebagai Host, menampilkan kode pairing/QR.
2. Menangkap layar PC dan audio sistem PC.
3. Menerima layar + audio laptop dari Agent di LAN atau internet.
4. Melihat preview kedua sumber dan mengatur layout (side-by-side, PiP, full).
5. Melihat dan mengatur level mic, audio PC, audio laptop.
6. Memilih resolusi/FPS/encoder/bitrate dan menguji koneksi.
7. Menambahkan sampai 3 tujuan RTMP dan mulai live.
8. Merekam stream ke file lokal.
9. Melihat statistik FPS, RTT, bitrate, frame drop, dan status tiap output.
10. Memutus/menyambung ulang Agent tanpa menghentikan stream (reconnect otomatis).

Agent dapat:

11. Menjalankan mode Share, memasukkan kode, memberi izin capture.
12. Mengirim layar + audio laptop dengan enkripsi, adaptif terhadap jaringan.
13. Melihat status koneksi dan berhenti berbagi kapan saja.

**Fase lanjutan:** overlay teks/gambar, sumber ketiga, remote control, virtual camera, cloud relay terkelola, auto-update, plugin.
