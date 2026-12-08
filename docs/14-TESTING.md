# 14 — Testing

## Strategy

Pipeline media tidak bisa diuji hanya dengan unit test. Butuh tiga lapis: unit untuk logika, harness dua proses untuk pipeline, dan lab hardware untuk codec/OS. Gunakan **test pattern** deterministik (color bars + tone 1kHz) agar hasil bisa dibandingkan tanpa capture layar nyata.

## Layers

| Layer | Tool | Cakupan |
|---|---|---|
| Unit | `cargo test` | layout math, protocol serde, crypto vectors, bitrate, clock sync |
| Property | `proptest` | layout bounds, timestamp ordering, sequence window |
| Integration | harness dua proses + `--test-pattern` | capture→encode→QUIC→decode→compose→encode |
| Output | fake RTMP server | fan-out, reconnect, packet order |
| Network | `tc netem` / toxiproxy | loss, latency, jitter, bandwidth |
| E2E | skrip harness | Host+Agent loopback, 3 output, record |
| Manual | lab matrix | OS/GPU/capture/permission |

## Test modes (wajib ada di binary)

```bash
duocast --mode host --test-pattern bars --no-ui
duocast --mode agent --test-pattern bars --no-ui --code <code>
duocast --mode relay --dev
```

- `--test-pattern` menggantikan capture dengan frame sintetis 1080p60 (moving box + timestamp text) dan audio sine 1kHz.
- `--no-ui` menjalankan headless untuk CI.
- `--dump-stats` menulis JSON statistik sesi.
- Jangan mengirim test mode ke production build tanpa flag eksplisit.

## Unit tests

- Layout: contain/cover, crop, DPI scaling, coordinate round-trip, z-order.
- Protocol: encode/decode semua message, versi salah, payload > 64KB.
- Crypto: X25519 test vector, HKDF, AEAD encrypt/decrypt, nonce reuse ditolak, replay window.
- Framing: header size, frame besar, fragmentasi?
- Bitrate: hitung total upload 1–3 output, warning threshold.
- Clock: offset/RTT, timestamp mapping, drift.
- State machine: transisi legal/ilegal, single instance.
- Storage: migrasi SQLite, config invalid fallback.
- Error mapping: setiap code punya pesan UI.

## Integration harness

1. Jalankan relay lokal (`--dev`).
2. Jalankan Host headless dengan test pattern + 1 output ke fake RTMP.
3. Jalankan Agent headless dengan test pattern.
4. Pairing otomatis dengan kode test.
5. Mulai stream; tunggu 10 detik; stop.
6. Verifikasi:
   - Host menerima frame Agent (stats `frames_received > 0`);
   - output menerima packet (fake server mencatat);
   - rekaman file bisa dibuka `ffprobe`;
   - A/V sync dari pattern timestamp;
   - tidak ada panic/error.

## Fake providers

- **Relay:** binary yang sama `--dev`, room in-memory.
- **RTMP:** `ffmpeg -listen 1 -i rtmp://...` atau server `nginx-rtmp`/`mediamtx` lokal; verifikasi stream diterima.
- **Capture:** test pattern (bukan layar nyata).
- **Audio:** sine tone.
- **Network:** `toxiproxy`/`tc netem` untuk latency/loss/bandwidth.

## Network testing matrix

| Skenario | Parameter | Ekspektasi |
|---|---|---|
| LAN ideal | 1ms, 0% loss | 1080p60, <150ms |
| LAN buruk | 20ms, 2% loss | bitrate turun, <1% drop |
| Internet baik | 40ms, 0.5% loss | 1080p30 stabil |
| Internet buruk | 120ms, 5% loss | 720p30, reconnect tidak loop |
| Bandwidth 3 Mbps | 3 Mbps | 720p30, tidak freeze |
| Putus 5 detik | drop | reconnect <10s, output lanjut |
| Relay mati | kill relay | banner, LAN tetap, tidak crash |
| UDP diblokir | drop QUIC | error jelas |

## A/V sync test

- Test pattern menampilkan kotak yang berubah + audio beep pada timestamp yang sama.
- Rekam output 60 detik, ekstrak audio/video, ukur offset visual vs beep.
- Target < 80ms p95; > 120ms = gagal.
- Ulangi setelah 1 jam untuk drift.

## Hardware / OS lab

| Platform | Wajib diuji |
|---|---|
| Windows 11 NVIDIA | WGC, NVENC, WASAPI loopback |
| Windows 11 AMD | WGC, AMF |
| Windows 10 Intel | WGC, QSV |
| macOS Apple Silicon | SCK, VideoToolbox, SCK audio |
| macOS Intel | SCK, VideoToolbox |
| Ubuntu Wayland | PipeWire portal, VAAPI |
| Ubuntu X11 | XShm, PulseAudio |
| Fedora KDE | PipeWire, portal |

Uji: single/dual monitor, 100%/150% scaling, fullscreen game, protected video, monitor hotplug, HDR, sleep/lid.

## Multi-output tests

- 3 output simultan, packet count sebanding, semua live.
- Matikan satu server → hanya output itu error/reconnect.
- Key salah → `auth_failed`, tidak retry loop.
- Bandwidth 20 Mbps → 3×6 Mbps stabil; 3×12 Mbps ditolak dengan peringatan.
- Recording bersamaan → file valid + stream stabil.

## Long-run

- 2 jam 1080p60 + 3 output + record.
- RSS stabil (< +10%), GPU memori stabil, tidak ada file handle leak.
- Frame drop < 1%, audio xrun 0.
- Reconnect Agent 10× selama sesi; output tetap.

## Security tests

- Pairing tanpa approval ditolak.
- Kode salah 5× diblokir.
- Relay debug tidak bisa membaca payload.
- Stream key tidak muncul di log/DB/TOML.
- Update manifest tanpa signature ditolak.
- Config path traversal ditolak.

## Performance budgets

| Metric | Target |
|---|---|
| CPU Host 1080p60 2 source | < 25% (hardware encode) |
| GPU Host | < 60% |
| End-to-end LAN latency | < 150ms p95 |
| End-to-end internet | < 400ms p95 |
| Memory | < 1.5GB |
| Startup | < 2s |
| Go Live | < 3s |

## Quality gates

Setiap PR/fase:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo nextest run --workspace
cargo build --release
```

E2E harness wajib lulus untuk perubahan pipeline. Hardware test manual dicatat di PR.

## Manual UAT sebelum rilis

- [ ] Dua laptop/PC nyata di LAN; pairing, capture, audio, 1 output.
- [ ] Jaringan berbeda lewat relay; pairing, media, 3 output.
- [ ] YouTube/Twitch test stream (unlisted/private) 10 menit.
- [ ] Rekaman diputar ulang; sync audio/video.
- [ ] Agent ditutup saat live; Host reconnect.
- [ ] Cabut izin layar saat live.
- [ ] Fullscreen game + browser video.
- [ ] Installer di mesin bersih (tanpa Rust/FFmpeg terpasang).
- [ ] Update dari versi sebelumnya.
