# 17 — Acceptance Criteria

Daftar selesai untuk v1. Centang hanya setelah diuji di build yang sama dengan yang dirilis; setiap item harus bisa diamati.

## Install & onboarding

- [ ] Installer tersedia untuk Windows, macOS, Linux dan berjalan di mesin bersih tanpa Rust/FFmpeg.
- [ ] Aplikasi membuka layar pilih peran Host/Agent.
- [ ] Wizard izin menampilkan status tiap izin dan tombol ke setting OS.
- [ ] Capture tidak dimulai sebelum pengguna menekan tombol mulai dan Host menyetujui.
- [ ] Indonesia menjadi bahasa default; tidak ada teks Inggris yang tidak disengaja.
- [ ] UI dapat diskalakan 0.9–1.3 tanpa layout pecah di 1024×700.

## Capture

- [ ] Host menangkap monitor/window di Windows, macOS, Linux.
- [ ] Agent menangkap monitor/window dan audio sistem di ketiga OS.
- [ ] Cursor terlihat; resolusi/DPI scaling tidak mengubah aspect ratio.
- [ ] Capture 1080p60 berjalan < 8% CPU core dan < 0.5% frame drop.
- [ ] Fullscreen game, browser video, dan PowerPoint bisa ditangkap.
- [ ] Konten DRM/protected tidak dipaksa; UI memberi peringatan.
- [ ] Izin dicabut saat live menghentikan capture dengan banner, bukan crash.
- [ ] Monitor dicabut/resolusi berubah: capture restart, stream tetap.
- [ ] Window ditutup: frame terakhir maksimal 2 detik, lalu placeholder.

## Pairing & keamanan koneksi

- [ ] Host menampilkan kode 6 digit + QR; kode berlaku 10 menit.
- [ ] Agent bisa connect via LAN (mDNS) dan internet (kode).
- [ ] Host melihat nama + fingerprint perangkat dan harus menyetujui.
- [ ] Tanpa approval, tidak ada frame/audio yang dikirim.
- [ ] Kode salah 5× dalam 10 menit diblokir sementara.
- [ ] SAS ditampilkan di kedua sisi; mismatch menolak sesi.
- [ ] Media terenkripsi E2E; relay tidak bisa mendekode.
- [ ] Agent bisa berhenti kapan saja; Host tidak bisa memaksa.
- [ ] Indikator capture (merah + tray) terlihat selama aktif.

## Transport

- [ ] LAN latency glass-to-preview < 150ms p95.
- [ ] Internet latency < 400ms p95 pada RTT 80ms.
- [ ] Agent reconnect < 10 detik setelah putus; stream output tetap.
- [ ] Relay mati: banner muncul, LAN tetap berfungsi, app tidak crash.
- [ ] UDP diblokir: error jelas + saran relay/firewall.
- [ ] Kode room expired/penuh menghasilkan pesan spesifik.
- [ ] Bitrate turun saat loss/RTT tinggi dan naik kembali saat stabil.
- [ ] Audio dan video tidak saling memblokir (audio datagram, video stream).

## Compositor

- [ ] Canvas 1920×1080; dua sumber tampil bersamaan.
- [ ] Preset side-by-side, PiP, fokus Host, fokus Laptop, stack.
- [ ] Drag/resize/crop/fit/z-order berfungsi; snap 8px.
- [ ] Layout tersimpan per scene; reset mengembalikan preset.
- [ ] Source yang hilang menampilkan placeholder, bukan crash.
- [ ] Compose 1080p60 < 4ms GPU (hardware).
- [ ] Preview dan output memakai frame yang sama.
- [ ] Warna tidak berubah dua kali; teks tetap tajam.
- [ ] HDR ditone-map dengan peringatan.

## Audio

- [ ] Mic host, audio sistem host, audio laptop tampil sebagai 3 channel.
- [ ] Gain/mute/limiter bekerja; mute memakai fade tanpa pop.
- [ ] Semua audio di-resample ke 48kHz sebelum mix.
- [ ] A/V sync < 80ms p95; tidak drift > 200ms setelah 2 jam.
- [ ] Device dicabut saat live: channel mute + banner; audio lain tetap.
- [ ] Remote audio gap > 1 detik: fade-in, tidak click.
- [ ] Recording memuat audio mix yang sama dengan stream.
- [ ] Tidak ada feedback monitoring (fitur monitoring tidak aktif).

## Encoding & output

- [ ] Encoder hardware terdeteksi dan dipakai (NVENC/AMF/QSV/VideoToolbox).
- [ ] Fallback OpenH264 bekerja saat hardware tidak ada.
- [ ] H.264 High, CBR, 2s keyframe, tanpa B-frame, zerolatency.
- [ ] 1–3 output RTMP dapat live bersamaan dari satu encode.
- [ ] Total upload ditampilkan sebelum Go Live.
- [ ] Satu output putus tidak menghentikan output lain.
- [ ] Key salah → `auth_failed`, tidak retry loop.
- [ ] Reconnect output 5× dengan backoff; status terlihat.
- [ ] Tes koneksi tidak mempublish stream.
- [ ] Stream key hanya di keychain; UI menampilkan mask.
- [ ] Rekaman MKV/MP4 valid dan bisa diputar; disk penuh menghentikan rekaman, bukan stream.
- [ ] Go Live gagal jika tidak ada source video/output valid.

## UI/UX

- [ ] Studio menampilkan scene, source, canvas, mixer, output, stats.
- [ ] Status live jelas (merah + timer); status degradasi kuning.
- [ ] Diagnostics menampilkan versi, GPU, encoder, RTT, log tail.
- [ ] Hotkey Go Live/Stop, record, mute berfungsi; konflik ditolak.
- [ ] Menutup jendela saat live minimize ke tray, bukan stop.
- [ ] Dialog keluar saat live menjelaskan konsekuensi.
- [ ] Error selalu punya langkah berikutnya + tombol diagnostik.
- [ ] Tidak ada UI yang hanya mengandalkan warna.

## Reliability

- [ ] 2 jam 1080p60 + 3 output + record tanpa crash/leak.
- [ ] Reconnect Agent 10× dalam satu sesi; output tetap.
- [ ] Host crash saat live: scene dapat dipulihkan; recording MKV valid.
- [ ] Config rusak: fallback + backup, tidak menghapus scene.
- [ ] GPU device lost: dialog + restart pipeline/stream berhenti jelas.
- [ ] Relay 50 room paralel (load test) tidak error.
- [ ] Restart relay tidak merusak room lain.

## Security & privacy

- [ ] Installer Windows ditandatangani; macOS notarized; AppImage checksum.
- [ ] Semua update diverifikasi signature + hash.
- [ ] Relay hanya melihat metadata; uji dengan build debug.
- [ ] Tidak ada stream key/token/frame/audio di log atau DB.
- [ ] Permission diminta saat dibutuhkan; penjelasan jelas.
- [ ] Crash report opt-in dan tanpa media.
- [ ] Kode pairing tidak bisa dipakai setelah expiry.
- [ ] File rekaman/log permission user-only.

## Performance

- [ ] CPU Host < 25% (2 source, hardware encode, 1080p60).
- [ ] GPU Host < 60%.
- [ ] Memory < 1.5GB.
- [ ] Startup < 2s; Go Live < 3s.
- [ ] Frame drop < 1% LAN; audio xrun 0.
- [ ] Latensi encode internal < 100ms.

## Build & release

- [ ] CI matrix Windows/macOS/Linux hijau (fmt, clippy, test, build).
- [ ] Artefak: MSI + zip, DMG universal, AppImage + deb.
- [ ] FFmpeg LGPL + notices disertakan; lisensi OpenH264 ditinjau.
- [ ] Relay binary + systemd + Caddy health.
- [ ] Manifest update + signature dipublikasikan.
- [ ] Rollback ke versi sebelumnya diuji.
- [ ] Changelog + known issues.

## Traceability matrix

| MVP item (README) | Flow | Domain | Roadmap | Acceptance |
|---|---|---|---|---|
| Mode Host/Agent | 03 first run | 02, 09 | 1 | Onboarding |
| Pairing LAN/internet | 03 pairing | 05, 10, 11 | 4, 7 | Pairing |
| Capture layar + audio | 03 audio | 04, 07 | 2, 8 | Capture, Audio |
| Preview dua sumber | 03 live | 06 | 3, 4 | Compositor |
| Layout & drag | 03 live | 06 | 3 | Compositor |
| Audio mixer 3 kanal | 03 audio | 07 | 5 | Audio |
| Encoder H.264/AAC | 03 live | 08 | 6 | Output |
| Multi-output RTMP | 03 live | 08 | 6 | Output |
| Rekaman lokal | 03 recording | 08 | 6 | Output |
| Stats & diagnostics | 03 live | 02, 09, 13 | 6, 9 | UI, Reliability |
| Reconnect Agent | 03 reconnect | 05 | 4 | Transport |
| E2E encryption | 03 pairing | 05, 11, 12 | 4, 7 | Security |
| Installer 3 OS | — | 15 | 8, 9 | Build |

Jika ada baris tanpa bukti di kolom mana pun, item belum selesai.
