# 07 — Audio Engine

> Status (2026-12-09): the mixer core exists in `crates/audio` (3-channel 48 kHz stereo f32, dB gain, 20 ms fades, −1 dBFS ceiling, peak/RMS, PCM16 WAV evidence). WASAPI now delivers f32 stereo 48 kHz PCM through `AUTOCONVERTPCM` into 2-second rings; `--audio-capture-test` captured and mixed system + mic frames. The Opus codec wrapper (pure-Rust `opus-pure`, 20 ms stereo, 128 kbps) round-trips a tone, encrypted packets travel over QUIC datagrams, and a sequence-ordered jitter buffer handles late/duplicate/lost packets. The Agent UI now sends live system audio and the Host mixer includes it (`laptop audio -18 dB · mix -19 dB`). The limiter is a hard clamp; gap PLC, the 10 ms clock, sample-slip drift correction and a linear 48 kHz resampler are in place. Default audio-device changes restart the audio threads without stopping video. Ping/Pong maps the Agent clock, video is held 60 ms, and estimated A/V skew is -5 ms on loopback; the clap/beep validation is next.

## Channels

| Channel | Sumber | Format internal | Default |
|---|---|---|---|
| Mic | Mic host | mono 48kHz f32 | gain 0 dB, tidak mute |
| PC | Audio sistem host (loopback) | stereo 48kHz f32 | -6 dB |
| Laptop | Audio sistem Agent via Opus | stereo 48kHz f32 | -6 dB |

Master mix: stereo 48kHz f32 → limiter → AAC 160kbps untuk output.

## Capture per OS

**Windows:** WASAPI capture untuk mic; WASAPI loopback untuk audio sistem (default device atau device pilihan). Format campuran dinormalisasi ke 48kHz stereo; exclusive mode tidak dipakai.

**macOS:** CoreAudio untuk mic; ScreenCaptureKit audio untuk audio sistem (macOS 13+). Jika SCK audio tidak tersedia, tampilkan opsi "audio sistem tidak didukung".

**Linux:** PipeWire/Pulse source untuk mic; monitor source untuk audio sistem (mis. `@DEFAULT_MONITOR@`). Wayland menyediakan via portal; X11 via Pulse.

Aturan:

- Jangan meng-capture audio ke speaker sendiri untuk monitoring (feedback).
- Jika device default berubah (headset dicolok), tangkap event dan tawarkan pindah; jangan diam-diam pindah saat live.
- Mic permission dicabut → channel mute + banner.

## Processing chain

```text
capture → resample (rubato) → mono/stereo mapping → gain
        → drift correction → mix (sum) → limiter (lookahead 5ms) → AAC encode
```

- Semua channel di-resample ke 48kHz sebelum mix; tidak ada resample setelah mix. Implementasi MVP memakai resampler linear stateful; rubato/sinc adalah peningkatan kualitas.
- Gain dalam dB, diubah ke linear; clamp -60..+12 dB.
- Mute memakai fade 20ms (bukan potong langsung) untuk menghindari pop.
- Limiter mencegah sample > -1 dBFS; tidak ada kompresor multi-band di MVP.
- Meter: peak + RMS per channel, update 20Hz; peak hold 1.5s.

## Remote audio

- Agent capture audio sistem, encode Opus 48kHz stereo, 20ms frame, 128kbps (bisa turun 96kbps). Codec + encrypted QUIC datagram + jitter buffer sudah tervalidasi lewat `--audio-link-test` (50/50 paket, 0 gap, RMS 0.352); playback ber-clock dan PLC belum.
- Dikirim bersama video lewat QUIC; timestamp monotonic.
- Host jitter buffer adaptif 40–200ms; target 60ms LAN / 120ms internet.
- Packet loss: Opus PLC; FEC opsional fase 2.
- Gap > 1 detik (reconnect): kosongkan buffer, tunggu 2 frame, fade-in 20ms.
- Drift: bandingkan timestamp dengan jam host; resample ±50ppm; jika > 200ms, restart pipeline dan beri tahu.

## A/V synchronization

- Video frame timestamp dan audio sample timestamp berasal dari jam monotonic yang sama di Agent.
- Host menghitung offset jam via ping/pong (`05`), lalu memetakan timestamp Agent ke jam Host.
- Audio buffer target = jitter; video ditampilkan pada timestamp yang sama.
- Toleransi sync: < 80ms p95; jika > 120ms selama 5 detik, koreksi dengan drop/insert 10ms (tidak terdengar) atau geser buffer.
- Saat mulai live, tunggu 3 frame video + 3 paket audio sebelum mengirim ke encoder, agar awal tidak kosong.

## Monitoring

- Tidak ada monitoring ke speaker/headphone di MVP (risiko feedback dan latency).
- Jika nanti ditambahkan: hanya headphone, dengan warning, dan mute otomatis jika device default adalah speaker.

## Audio device changes

| Kejadian | Aksi |
|---|---|
| Device default berubah | Tampilkan pilihan; tetap device lama sampai pengguna memilih |
| Device hilang | Channel mute, error banner, fallback ke device lain hanya jika dikonfigurasi |
| Sample rate berubah | Rebuild resampler; gap < 100ms |
| Permission dicabut | Mute channel; minta izin ulang |

## Performance

- Buffer 10ms; total latency capture+encode < 30ms.
- CPU audio < 3% core.
- Jangan alokasi di callback audio; gunakan ring buffer lock-free.
- Mixer berjalan di thread audio realtime; logging tidak boleh di thread ini.

## Testing

- Unit: gain conversion, limiter, resampler, timestamp mapping, drift.
- Loopback test: mainkan sine 1kHz di PC/laptop; rekam output; ukur frekuensi/level.
- Sync test: video clap + audio beep; ukur offset < 80ms.
- Device hotplug: cabut/colok headset saat live.
- Long-run 2 jam: tidak ada drift > 200ms, tidak ada xrun.
- Platform: WASAPI, CoreAudio, PipeWire, Pulse; mono/stereo; 44.1/48/96kHz.
