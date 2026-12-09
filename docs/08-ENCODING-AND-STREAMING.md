# 08 — Encoding & Streaming Outputs

> Status (2026-12-09): `crates/output` implements the FFmpeg sidecar, hardware `h264_mf`/`h264_qsv`/`h264_nvenc` selection (no x264), raw RGBA stdin, f32 stereo audio over a loopback TCP input, and FLV/MKV/MP4 muxing. The UI Go Live path reads the composed program texture asynchronously and pairs each frame with `MixClock` stereo audio; encoded-packet fan-out means one H.264/AAC encode feeds 2-4 `-c copy` muxers, with a cached GOP for per-output reconnects. `--program-test` verified three byte-identical 1920x1080@30 files (61 frames each, zero drops); `--rtmp-fanout-test` sent the same encode to three RTMP listeners (61 frames each); `--rtmp-test` published to RTMP plus a local MKV with a deliberately dead slave; UI Go Live recorded a 1920x1080@60 MKV. External platform auth remains untested.

## Goal

Satu komposisi video + satu mix audio di-encode sekali, lalu dikirim ke sampai tiga tujuan RTMP sekaligus dengan status dan pemulihan per tujuan.

## Encoder pipeline

```text
program_texture (1920x1080, 60fps)
   → color convert NV12 (GPU)
   → H.264 encoder (hardware / software)
   → encoded packets (Annex B / AVCC)
   → fan-out: RTMP muxer 1..3 + recorder

audio_mix (48kHz stereo)
   → AAC encoder 160kbps
   → packets → fan-out
```

- Satu encoder video, satu encoder audio per sesi.
- Packet video/audio digabung oleh tiap muxer; timestamp PTS/DTS konsisten.
- Encoder hanya dijalankan saat live atau record; preview tidak mengencode.

### Implemented sidecar slice (2026-12-09)

- `duocast-output::LiveSession` uses encoded-packet fan-out when 2-4 endpoints are active: one `EncodedStream` encodes H.264/AAC once and writes FLV to stdout; Rust parses the tags, caches the codec headers + latest GOP, and feeds one `-c copy` muxer per output. Three 1080p30 files were byte-identical.
- The UI readback is asynchronous: one copy/map is in flight, polled with `PollType::Poll`, and the frame is submitted on a later UI tick. Audio is captured when the copy is submitted so the pair stays aligned; the synchronous `read_program_rgba` remains for CLI/tests.
- A single endpoint keeps the independent publisher (one FFmpeg, per-output reconnect). A shared session reuses the one encoder for every output; a writer that fails restarts from the cached GOP, and a recording writer is never retried (a restart would truncate it).
- The UI submit queue is two frames deep; the copy writer queue is 256 tags. A slow writer is restarted from the cached GOP instead of blocking the encoder, and the UI drops frames rather than growing latency.
- Network failures retry with 1/2/4/8/15 s backoff and stop after 5 attempts; missing FFmpeg, no hardware encoder, and local recording failures are fatal.
- Recording container follows the extension: `.mkv` (matroska), `.mp4` (fragmented MP4 with `+frag_keyframe+empty_moov`), otherwise FLV. RTMP always uses FLV.
- Go Live reads destinations and stream keys from SQLite + the OS keychain; the URL is `rtmp_url + "/" + key`. A missing key is reported and that destination is skipped.
- `--rtmp-test` proves the network mux path without a platform key: one shared encode goes to an FFmpeg RTMP listener, an intentionally dead RTMP slave, and a local MKV. On 2026-12-09 the good RTMP received 61 H.264 frames + AAC 48 kHz stereo (165,823 bytes), the recording had 61 frames (164,417 bytes), and the dead slave was flagged by its copy writer while the other two kept running.
- `--rtmp-fanout-test` starts three FFmpeg RTMP listeners on ports 19400-19402, publishes one shared encode to all three, and verifies each received 61 H.264 frames + AAC 48 kHz stereo (167,225 bytes). This is the Phase 6 three-output requirement over the real RTMP/FLV path.

## Encoder selection

| Priority | Encoder | Platform | Catatan |
|---|---|---|---|
| 1 | NVENC | Windows/Linux NVIDIA | H.264, low latency, `zerolatency`, tanpa B-frame |
| 2 | AMF | Windows AMD | H.264 |
| 3 | QSV | Windows/Linux Intel | H.264 |
| 4 | VideoToolbox | macOS | H.264 |
| 5 | OpenH264 | semua | Software fallback, CPU tinggi |

- Auto: coba hardware yang tersedia, uji 1 detik encode; jika gagal, fallback.
- Jika hardware gagal saat live, **jangan** ganti encoder diam-diam (stream restart); hentikan output dengan error dan tawarkan retry.
- Tampilkan encoder terpilih + alasan ("NVENC tidak tersedia, memakai OpenH264").
- Jangan memakai `libx264` pada build closed-source (GPL); lihat `01` dan `15`.

## Video settings

| Setting | Default | Opsi |
|---|---|---|
| Resolusi | 1920×1080 | 1280×720 |
| FPS | 60 (LAN) / 30 (internet) | 30, 60 |
| Bitrate | 6000 kbps | 1500–12000 |
| Keyframe | 2 detik | 1–4 |
| Profile | High | Baseline/Main/High |
| Rate control | CBR | CBR only di MVP |
| B-frame | 0 | — |
| Lookahead | off | — |
| Tune | zerolatency | — |
| Color | sRGB, BT.709 | — |

- GOP = `fps × 2`; IDR saat start dan saat diminta.
- Bitrate total upload = `bitrate × jumlah output`; UI menghitung dan memperingatkan jika melebihi 80% upload terukur.
- Jangan memakai VBR karena platform RTMP lebih stabil dengan CBR.

## Multi-output fan-out

- Maksimal 3 tujuan aktif.
- Setiap tujuan punya `OutputSession`: URL, stream key (keychain), status, reconnect count, bytes sent, last error.
- Semua tujuan menerima packet yang sama; tidak ada transcoding per tujuan.
- Jika satu muxer lambat, buffer per output maksimal 2 detik; setelah itu putuskan dan reconnect (jangan memperlambat encoder global).
- Jika satu key salah (401/403), jangan retry otomatis; tandai `auth_failed` dan minta perbaiki.
- Platform preset: YouTube (RTMP URL), Twitch (ingest terdekat), Custom. UI tidak menjamin URL selalu benar; pengguna bisa mengubah.
- Stream key disimpan di OS keychain dengan key `destination/<profileId>/<destinationId>`; tidak pernah di config/TOML/log.
- Tes koneksi: buka koneksi RTMP, kirim header, lalu tutup tanpa data (atau 1 frame hitam); jangan kirim ke platform saat tes? **Keputusan:** tes hanya DNS/TCP/TLS + `connect`, tidak publish; jika platform menolak key saat tes, tampilkan error.

Implemented on 2026-12-09: 2-4 endpoints use encoded-packet fan-out. One `EncodedStream` writes FLV; Rust caches the header/codec headers/latest GOP and feeds each output a `-c copy` muxer. A failed RTMP writer restarts from the cached GOP using the same encoder; healthy outputs are unaffected. `--recovery-test` killed and restarted a listener mid-stream: both outputs ended with 211 frames and no error. A recording writer is never retried (a restart would truncate it). Explicit 401/403/Unauthorized responses are treated as fatal (wrong key does not loop); a platform auth test is still pending.

Connection test: the destination row has a `Tes` button and `--connection-test <url>` resolves the host and opens a TCP connection with a 3 s timeout. It never sends the RTMP handshake, so it publishes nothing and does not validate the key. Closing the window while live is refused and the window stays visible: hiding/minimizing throttles the eframe render loop and would make the stream slow-motion, so a tray/background pipeline is future work.

## Recording

- Format: MKV default (aman crash), MP4 fragmented opsional.
- Codec: H.264 + AAC, sama dengan stream; tidak ada encode kedua.
- Path default: `Videos/DuoCast/YYYY-MM-DD_HH-MM-SS.mkv`.
- Jika disk < 5GB: warning; < 500MB: stop recording, stream tetap.
- Rekaman bisa dimulai sebelum live dan berlanjut saat live; satu file per sesi.
- Jika encoder gagal, rekaman ikut berhenti.

Implemented on 2026-12-09: container follows `.mkv`/`.mp4`/`.flv`; the file name is `duocast-<unix>.{mkv,mp4}` in the configured folder; Windows free space is checked (<5 GB warns, <500 MB skips recording but keeps streaming); Stop or window close finalizes the file and writes a `sessions` row. In shared mode the recording is one more `-c copy` writer, so a broken recording is flagged while the other outputs keep running (`--output-fail-test`: 92 frames to the healthy file). MP4 uses `+frag_keyframe+empty_moov`, so it stays playable after a crash. A clean automatic stop of only the recording writer when free space runs out is still pending.

## Reconnect and error mapping

| Error | Aksi |
|---|---|
| DNS gagal | Retry 3×, lalu `network` |
| TCP/TLS gagal | Retry 3× |
| RTMP handshake ditolak | `auth_failed` (key/URL) |
| Koneksi putus saat live | Reconnect 5× (2/4/8/16/30s) |
| Platform rate limit | Backoff lebih panjang; tampilkan pesan |
| Encoder error | Hentikan semua output; tawarkan ganti encoder |
| Disk penuh | Stop rekaman; stream lanjut |

- Reconnect memakai keyframe baru; penonton melihat buffering singkat.
- Jangan mencampur status output: satu error tidak menghentikan yang lain kecuali encoder gagal.

## Stats

- Encoder: fps, bitrate, dropped frames, queue, CPU/GPU%.
- Output: status, bytes sent, current bitrate, reconnect count, last error.
- Network: upload estimate, RTT relay, loss.
- Tampilkan di status bar + halaman Diagnostics; simpan ringkasan sesi ke SQLite.

## Latency

- Encoder tune zerolatency; tidak ada frame reordering.
- Total glass-to-platform latency tidak dikendalikan DuoCast (platform punya buffer); target internal < 100ms encode.
- Jangan menambah buffer besar untuk "kualitas"; prioritaskan stabilitas.

## Licensing / FFmpeg build

- Build FFmpeg LGPL tanpa GPL; hanya komponen yang dibutuhkan (libavcodec, libavformat, libavutil, libswscale, libswresample).
- Hardware encoder via FFmpeg/native SDK; jika SDK butuh lisensi terpisah, patuhi.
- OpenH264 untuk fallback; review royalti AVC sebelum distribusi komersial.
- AAC encoder native FFmpeg; jangan memakai encoder berbayar tanpa lisensi.
- Semua keputusan lisensi wajib lolos review di `15`.

## Testing

- Encode 1080p60 2 jam; tidak ada memory leak; dropped < 1%.
- Tiga output simultan; cek packet identik dan status independen.
- Matikan satu platform saat live; dua lainnya tetap.
- Key salah; error `auth_failed`, tidak retry loop.
- Disk penuh saat rekam; stream tetap.
- Encoder hardware dicabut/driver crash; error jelas.
- Bandwidth 20 Mbps; 3×6 Mbps stabil; 3×12 Mbps ditolak dengan peringatan.
