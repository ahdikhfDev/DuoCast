# 16 — Implementation Roadmap

Build in vertical slices. Setiap fase harus menghasilkan aplikasi yang bisa dijalankan dan diuji, bukan modul yatim, dan punya **Definition of Done** yang bisa diamati. Estimasi satu developer berpengalaman Rust/media; total 75–90 hari kerja. Tambah 30–40% jika baru pertama kali menangani capture/codec.

## Phase 0 — Repository safety (1 hari)

- Periksa folder; jangan menimpa file user.
- `git init`, `.gitignore` (target, build, *.db, logs, fixtures besar).
- Commit dokumen planning; tag `baseline`.
- Siapkan `rust-toolchain.toml`, workspace Cargo, CI skeleton.

**DoD:** repo bersih, `cargo check` workspace kosong sukses, baseline ter-tag.

## Phase 1 — Foundation & protocol (5–6 hari)

- Workspace crate: core, protocol, ui, storage.
- `egui` window + tema + mode select + settings dummy.
- SQLite schema + migrasi + keychain wrapper.
- Protocol types + serde + test vectors; crypto primitives (X25519/HKDF/AEAD).
- Logging `tracing`, config load/save, error types.
- Test pattern source (bars + tone) tanpa capture.

**DoD:** app membuka, pilih mode, simpan profil; protocol round-trip test; config rusak fallback; crypto vector lulus.

## Phase 2 — Windows capture + local preview (7–8 hari)

- WGC capture monitor/window; fallback DXGI.
- Frame pool + timestamp; GPU texture upload.
- Preview kanvas sederhana (satu sumber) + stats FPS.
- Permissions/error UI.
- WASAPI mic + loopback (dasar).
- Unit/integration test pattern.

**DoD:** layar Windows tampil di preview 60fps; audio meter bergerak; izin dicabut tidak crash.

## Phase 3 — Compositor & layouts (7–8 hari)

- Dua source texture, render graph, program texture.
- Layout preset + drag/resize/crop/fit/z-order.
- Canvas 1080p/720p, preview zoom.
- Snapshot test render.
- Frame pacing + placeholder.

**DoD:** dua sumber (host + test source) tampil berdampingan; layout tersimpan; render < 10ms; snapshot lulus.

## Phase 4 — LAN transport & Agent (10–12 hari)

- QUIC server/client (quinn), mDNS, pairing UI + approval.
- Frame header + uni stream per frame; H.264 encode/decode (FFmpeg).
- Agent capture Windows + test source; Host decode + render.
- Keyframe request, stats, reconnect.
- E2E crypto handshake + SAS.

**DoD:** dua proses di mesin yang sama dan dua mesin LAN mengirim layar; <150ms; putus/sambung <10s; tanpa approval tidak ada media.

## Phase 5 — Audio pipeline (8–10 hari)

- Opus encode/decode; datagram audio; jitter buffer.
- Clock sync ping/pong; A/V mapping.
- Mixer 3 kanal, gain/mute/limiter/meter.
- Device hotplug.
- Sync test <80ms.

**DoD:** audio PC + laptop + mic tercampur; sync <80ms; device dicabut tidak crash; xrun 0.

## Phase 6 — Outputs & recording (8–10 hari)

- FFmpeg H.264/AAC encode; hardware selection + fallback.
- RTMP output 1; fan-out 3; status/reconnect.
- Tes koneksi; keychain untuk key.
- Recording MKV/MP4; disk checks.
- Stats sesi + simpan.

**DoD:** 3 output live simultan; satu putus tidak menghentikan lain; rekaman valid; key tidak bocor.

## Phase 7 — Relay & internet (8–10 hari)

- Relay binary: room create/join, forward, heartbeat, rate limit.
- Host/Agent relay client; E2E lewat relay.
- Health check + fallback LAN→relay.
- Deploy relay dev; network tests loss/latency.
- Room expiry/full/error UI.

**DoD:** dua jaringan berbeda terhubung lewat relay; media terenkripsi; relay tidak bisa decode; 2 jam stabil.

## Phase 8 — macOS & Linux capture (14–18 hari)

- macOS ScreenCaptureKit + VideoToolbox + SCK audio + permissions/notarization test.
- Linux PipeWire portal + X11 + VAAPI + monitor audio.
- UI platform differences; hotkeys/tray.
- Lab matrix test.

**DoD:** capture/audio/encode jalan di macOS dan Linux; installer dibuka; tidak ada crash permission; performa dalam budget.

## Phase 9 — Hardening, beta, release (10–12 hari)

- Semua quality gate `14`; network chaos; long-run.
- Installer/signing/notarization/AppImage; auto-update signed.
- Diagnostics, crash opt-in, docs, onboarding copy.
- Closed beta 5–10 pengguna; fix blocker.
- Tag v1.0.0; publikasi manifest.

**DoD:** installer bersih di 3 OS; 10 stream nyata; 2 jam tanpa crash; rollback tersedia.

## Dependency order

```text
0 → 1 → 2 → 3 → 4 → 5 → 6 → 7 → 8 → 9
              │     │
              │     └── 5 butuh 4 (transport) + 2 (audio)
              └── 4 butuh 3 (canvas) + 2 (capture)
```

Relay (7) boleh paralel dengan output (6) jika tim > 1 orang.

## Risk register

| Risiko | Dampak | Mitigasi |
|---|---|---|
| Capture macOS/Linux tidak seragam | Rilis terlambat | Windows dulu; feature flag; uji lab awal |
| Codec/lisensi FFmpeg | Tidak bisa distribusi | LGPL build + review legal; hardware encoder |
| Latency internet | Pengalaman buruk | Relay dekat, ABR, jitter buffer |
| GPU compatibility | Crash/black frame | Fallback software; matriks GPU |
| Multi-output bandwidth | Stream drop | Peringatan total upload; batas 3 |
| A/V drift | Keluhan | Clock sync + drift test 2 jam |
| Relay biaya | Rugi | LAN default; batas bitrate; monitor |
| Sertifikat signing | SmartScreen blokir | Beli lebih awal; uji installer |

## Instructions for the AI coding agent

1. Baca 00–15; audit folder; jangan menimpa.
2. Buat branch per fase; commit kecil; tag checkpoint.
3. Jangan mengganti stack (egui/quinn/ffmpeg) tanpa persetujuan.
4. Implementasikan test pattern lebih dulu agar pipeline bisa diuji tanpa layar nyata.
5. Jangan mengklaim capture/encode jalan tanpa uji di OS nyata.
6. Jaga protocol version dan header; perubahan breaking butuh versi baru.
7. Jangan log frame/key/audio.
8. Laporkan: fase, test, OS yang diuji, yang belum, risiko.
