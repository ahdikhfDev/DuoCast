# 02 — UI/UX System

## Design direction

Alat studio desktop, bukan website. Gelap, rapat, dan tenang; warna hanya untuk status. Pengguna harus bisa membaca keadaan siaran dalam satu pandangan: sumber mana yang hidup, audio mana yang terbuka, output mana yang sehat.

## Design tokens

| Token | Value | Usage |
|---|---|---|
| `--bg` | `#0B0E14` | Latar jendela |
| `--panel` | `#121722` | Panel utama |
| `--panel-2` | `#171D2A` | Kartu, header panel |
| `--panel-3` | `#1E2635` | Input, hover |
| `--line` | `#263041` | Border/divider |
| `--text` | `#E6EAF2` | Teks utama |
| `--muted` | `#8C97A8` | Label, metadata |
| `--accent` | `#4F8CFF` | Aksi utama, seleksi, fokus |
| `--accent-soft` | `#1C2C4A` | Latar seleksi |
| `--live` | `#FF4D4F` | Live, rekam, sumber aktif |
| `--success` | `#2FBF71` | Terhubung, output sehat |
| `--warning` | `#F5A623` | Degradasi, bitrate turun |
| `--danger` | `#E5484D` | Error, putus |
| `--radius-sm` | `6px` | Input, badge |
| `--radius-md` | `10px` | Kartu, panel |
| `--radius-lg` | `14px` | Dialog, kanvas |
| `--ui-scale` | 1.0 (0.9–1.3) | Preferensi pengguna |

Kontras teks utama di `bg` = 15.8:1; muted di `bg` = 6.1:1. Jangan memakai merah untuk teks biasa, hanya status/aksi live.

## Typography

| Role | Font | Size | Weight |
|---|---|---|---|
| App title | Inter | 16/20 | 700 |
| Panel heading | Inter | 13/18, uppercase tracking .04em | 600 |
| Body | Inter | 13/18 | 400 |
| Label | Inter | 12/16 | 500 |
| Numeric/stat | JetBrains Mono | 12/16 tabular | 500 |
| Pairing code | JetBrains Mono | 32/40, tracking .18em | 700 |

Font dibundel di `assets/fonts` (tidak fetch internet). UI scale mengubah semua ukuran, bukan hanya teks.

## Window shell

```text
┌──────────────────────────────────────────────────────────────┐
│ Logo  DuoCast   [Host ●] [Agent ○]     [Preview] [Go Live]  │  top bar 52px
├───────────────┬──────────────────────────────┬───────────────┤
│ SCENES        │                              │ AUDIO MIXER   │
│ [Layout 1]    │        PROGRAM CANVAS        │ Mic   ▮▮▮▮    │
│ [Layout 2]    │        16:9, hitam           │ PC    ▮▮▮▮    │
│               │                              │ Laptop▮▮▮▮    │
│ SOURCES       │                              │               │
│ Host Screen ● │                              │ OUTPUTS       │
│ Laptop ●      │                              │ YouTube  ●    │
│               │                              │ Twitch   ●    │
├───────────────┴──────────────────────────────┴───────────────┤
│ FPS 59.8  RTT 18ms  Bitrate 6.0M  Drop 0  CPU 22%  GPU 41%   │  status 28px
└──────────────────────────────────────────────────────────────┘
```

- Lebar minimum 1024×700; default 1280×800; panel kiri 240px, kanan 260px, keduanya bisa collapse.
- Kanvas program selalu 16:9, letterbox di panel; zoom fit/100%.
- Saat live, top bar menampilkan timer dan indikator merah berdenyut halus (dapat dimatikan).
- Preview/program: MVP hanya satu kanvas program; tombol "Preview" opsional menampilkan sumber mentah berdampingan di dialog.

## Required screens

### Onboarding

1. **Pilih peran** — dua kartu besar: "Jadikan PC ini studio (Host)" dan "Bagikan layar laptop ini (Agent)". Penjelasan singkat + ilustrasi.
2. **Izin sistem (Host)** — daftar izin: screen recording, microphone, akses jaringan lokal/firewall. Tombol "Buka Pengaturan" per OS + status centang.
3. **Izin sistem (Agent)** — screen recording + audio sistem + jaringan.
4. **Pairing** — Host menampilkan kode 6 digit besar + QR; daftar perangkat yang menunggu; tombol Setujui/Tolak. Agent memasukkan kode/scan QR.
5. **Tes pertama** — Host melihat preview; tombol "Mulai stream" atau "Lewati".

### Host — studio

6. **Studio utama** — panel scene/source, kanvas, mixer, output, stats.
7. **Layout picker** — preset: Side-by-side, PiP kanan bawah, Fokus Host, Fokus Laptop, Stack atas-bawah; plus "Custom".
8. **Canvas editor** — drag/resize sumber, snap grid 8px, crop/fit, reset layout, lock.
9. **Audio mixer** — 3 channel: Mic, Audio PC, Audio Laptop; fader, mute, solo? (solo tidak di MVP), level meter, limiter master.
10. **Output settings** — daftar tujuan (maks 3), platform preset, nama, RTMP URL, stream key (password field), tes koneksi, status.
11. **Stream settings** — resolusi, FPS, encoder (Auto/NVENC/AMF/QSV/VideoToolbox/OpenH264), bitrate, keyframe, audio bitrate; peringatan bandwidth total.
12. **Rekaman** — folder, format (MKV default, MP4 opsi), mulai/stop, ruang disk.
13. **Diagnostics** — log live, uji jaringan (RTT/loss/upload), info GPU/encoder, ekspor laporan.
14. **Pengaturan** — umum, jaringan/relay, capture, audio, tampilan, penyimpanan, privasi.

### Agent

15. **Share screen** — pilih monitor/window, pilih audio sistem, tombol "Mulai berbagi".
16. **Connection status** — kode room, kualitas, RTT, bitrate, tombol berhenti; indikator merah "Layar sedang dibagikan".
17. **Agent settings** — relay, batas bitrate, monitor, audio, izin.

### System dialogs

18. **Konfirmasi keluar saat live** — "Streaming masih berjalan. Hentikan dan keluar?".
19. **Error/reconnect** — modal dengan langkah perbaikan.
20. **Update** — versi baru, changelog, tombol nanti/unduh.

## Components

| Component | Rules |
|---|---|
| `SourceCard` | Ikon, nama, status dot, resolusi/FPS, tombol mute/putus; klik = pilih |
| `SceneThumb` | Thumbnail 16:9, nama layout, aktif border accent |
| `Canvas` | Hitam, border, sumber dengan label kecil saat hover; klik = seleksi; drag/resize |
| `MixerChannel` | Label, fader vertikal, meter peak, mute; nilai dB |
| `OutputRow` | Platform, status (idle/connecting/live/error), bitrate, tombol tes |
| `StatPill` | Monospace, label + nilai, warna warning jika di luar target |
| `PermissionBanner` | Muncul di atas konten; tombol buka setting OS |
| `PairingCode` | 6 digit monospace besar, tombol salin; QR di kanan |
| `Toast` | Maks 1 baris, 4 detik; error penting tetap di panel |
| `DangerDialog` | Untuk stop live/keluar/putus agent saat live |

## States

| State | Tampilan |
|---|---|
| Belum ada Host | Kanvas placeholder "Jalankan mode Host untuk mulai" |
| Agent belum terhubung | Kartu source "Menunggu laptop…" + kode pairing |
| Connecting | Spinner kecil + "Menghubungkan ke 192.168.1.8…" + tombol batal |
| Reconnecting | Banner kuning "Koneksi terputus. Mencoba lagi (2/5)…" + countdown |
| Live | Top bar merah + timer; status bar normal |
| Live degradasi | Kuning: "Bitrate turun ke 3.2 Mbps karena jaringan" |
| Output error | Merah di `OutputRow` + tombol reconnect; stream lain tetap |
| Izin ditolak | Banner + tombol "Buka Pengaturan Layar" |
| Capture berhenti | Source abu-abu "Layar tidak tersedia" + CTA pilih ulang |
| Relay offline | Banner "Relay tidak terjangkau. Gunakan LAN atau coba lagi." |
| Disk penuh | Rekaman berhenti, stream tetap; dialog pilih folder/hapus |
| Encoder gagal | Dialog pilih encoder lain; stream tidak dimulai |

## Keyboard shortcuts

| Shortcut | Aksi |
|---|---|
| `Ctrl/Cmd + Enter` | Go Live / Stop |
| `Ctrl/Cmd + R` | Mulai/stop rekaman |
| `F9` | Mute mic |
| `F10` | Mute audio PC |
| `F11` | Mute audio laptop |
| `1`–`5` | Pilih layout |
| `Ctrl/Cmd + ,` | Pengaturan |
| `Esc` | Tutup dialog |
| `Space` | Play/pause preview? tidak ada; jangan pakai |

Shortcut bisa diubah di pengaturan; konflik ditolak.

## Streaming-safe UI

- Mode "Compact" menyembunyikan panel kiri/kanan, menyisakan kanvas + stats.
- Jendela bisa dipindah ke monitor kedua; fullscreen kanvas dengan `F11` (bukan Go Live).
- Saat live, dialog konfirmasi selalu di atas kanvas, tidak menutupi status output.

## Accessibility

- Semua kontrol bisa keyboard; urutan fokus jelas; fokus ring accent 2px.
- `egui` accessibility feature diaktifkan; label tombol ikon punya tooltip + nama.
- Jangan hanya warna: status selalu teks ("Live", "Error", "Menunggu").
- UI scale 0.9–1.3; layout tidak pecah di 1024px.
- Mode reduced motion: hilangkan pulse/animasi meter.
- Teks tidak lebih kecil dari 12px efektif.
- Kontras minimal 4.5:1 untuk teks.

## Copy style

- Bahasa Indonesia, singkat, tindakan jelas.
- "Go Live" dan "Streaming" boleh tetap Inggris (istilah umum); tombol lain Indonesia.
- Error menyebut sebab + langkah: "Layar laptop tidak tersedia. Pastikan Agent masih berjalan dan izin layar aktif."
- Jangan menyalahkan pengguna; jangan menampilkan kode error mentah kecuali di Diagnostics.
