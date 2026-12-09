# DuoCast — Implementation Status

**Baseline:** Phase 0-5 core complete (except clap/beep and physical audio swap); Phase 6 program output, fan-out and recording are wired (2026-12-09)
**Build verified:** Windows 11 x86_64, Rust 1.100.1, GNU/MinGW local toolchain
**Scope:** Windows screen/audio capture, GPU-composited program canvas, live preview and live meters, QUIC pairing/transport, mixer, and a hardware H.264/AAC output path with one-encode fan-out to three loopback RTMP listeners, three files, and recording. External platform auth is still untested.

This report follows `16-IMPLEMENTATION-ROADMAP.md` and the Definition of Done in `17-ACCEPTANCE-CRITERIA.md`. It is deliberately conservative: a capability is listed as done only when there is a reproducible command or a captured window.

## Phase 0 — Repository safety

| Item | Status | Evidence |
|---|---|---|
| Planning docs preserved under `docs/` | Done | 18 Markdown files imported unchanged from the attached baseline |
| `.gitignore`, `rust-toolchain.toml`, workspace Cargo | Done | `Cargo.toml`, `.gitignore` |
| Workspace crates and binaries | Done | `apps/duocast`, `apps/relay`, `crates/{capture,core,protocol,storage,ui}` |
| CI skeleton | Done (not yet executed on GitHub) | `.github/workflows/ci.yml` |
| Baseline tag | Done | annotated tag `baseline` on the docs import commit |
| `cargo check --workspace` | Done | clean check; warnings fixed |
| `cargo build --release --workspace` | Done | optimized workspace build succeeded on Windows/GNU |
| MSVC toolchain build | Not verified here | This machine has no Visual Studio C++ tools; CI targets `x86_64-pc-windows-msvc` |

## Phase 1 — Foundation and protocol

| DoD item | Status | Evidence |
|---|---|---|
| App opens and role picker works | Done | `docs/screenshots/role-select.png`; `cargo run -p duocast` |
| Mode Host/Agent and settings persist | Done | `config.toml` atomic save/load; `config::tests::round_trip_save_and_load` |
| SQLite schema, migrations and profiles | Done | `storage/db.rs`; 11 tests including reopen and cascade |
| Keychain wrapper for stream keys | Done | `storage/secrets.rs`; runtime verification limited to Windows keychain availability |
| Protocol control messages + serde test vectors | Done | `protocol/control.rs`; every message round-trips, oversized/truncated frames rejected |
| X25519 / HKDF / ChaCha20-Poly1305 / SAS | Done | `protocol/crypto.rs`; fixed-key test vectors, tamper and counter tests |
| Media headers + AEAD framing + replay window | Done | `protocol/media.rs`, `protocol/replay.rs`; video/audio round-trip, direction and replay tests |
| Test pattern video + 1 kHz tone | Done | `core/test_pattern.rs`; deterministic hash, moving box, beep envelope, frequency tests |
| Config damaged fallback + backup | Done | `config::tests::damaged_file_is_backed_up_and_defaults_are_used` |
| Logging with rolling file and redaction helpers | Done | `tracing-appender` daily JSON file; `core/redact.rs` tests |
| Single instance per mode | Done | `fs2` lock; `--dev-instance` for Host+Agent on one machine |
| Headless checks for CI | Done | `cargo run -p duocast -- --no-ui`; all checks `ok: true` |
| Scene/layout foundation | Done | five presets, contain/cover/crop maths, drag/resize/snap; rendered by the Phase 3 wgpu compositor |

## Phase 2 — Windows capture + local preview

| DoD item | Status | Evidence |
|---|---|---|
| WGC monitor capture | **Done** | `--capture-test` captures `DISPLAY1` 1920×1080 (physical pixels after DPI-awareness) |
| WGC window capture | Not implemented | Monitor path is proven; a window picker is the next Phase 2 follow-up |
| D3D11 frame path | **Done** | WGC surface → `ID3D11Texture2D` → staging texture → BGRA→RGBA |
| Live preview in canvas | **Done** | [Host live screenshot](screenshots/host-live.png); program canvas label becomes `HOST · LIVE CAPTURE` |
| WASAPI microphone | **Done** | Default capture endpoint; meter active; level was 0.0 in the silent test environment |
| WASAPI system loopback | **Done** | Default render endpoint with `AUDCLNT_STREAMFLAGS_LOOPBACK`; observed system meter ≈ 0.92–1.0 during playback |
| Audio meters use real levels | **Done** | Mixer switches from test tone to `Meter live WASAPI` while capture is active |
| Consent before capture | **Done** | Capture only starts from `Mulai capture`; `--auto-capture` is a hidden dev flag |
| Stop/restart without crash | **Done** | Header and source-panel stop controls; engine joins video/audio threads; stop tested via CLI |
| Permission/error UI | Partial | Stalled/error status is surfaced; forced OS permission revocation was not yet reproduced |
| DXGI fallback | Not implemented | WGC requirement is Windows 10 1903+; fallback is a Phase 2 follow-up |
| Window picker | Not implemented | UI lists monitors only; window selection is Phase 2 follow-up |
| 60 fps preview under motion | Partial | Static desktop produced ~18 WGC frames/s; a full-screen Tk animation with a 16 ms frame throttle produced ~40 frames/s. Each staging copy measured 2–4 ms. A real game/video benchmark is still needed before claiming 60 fps |

### Capture test evidence

```bash
cargo run -p duocast -- --capture-test --capture-save ./tmp/capture.png
```

Observed report (Windows 11, 1920×1080 display):

```json
{
  "ok": true,
  "status": "Running",
  "monitors": [{"name":"DISPLAY1","width":1920,"height":1080,"primary":true}],
  "frame": {"width":960,"height":540,"bytes":2073600,"sequence":44},
  "audio": {"mic":0.0,"system":0.95,"mic_active":true,"system_active":true}
}
```

The saved frame is [capture-frame.png](screenshots/capture-frame.png). The UI screenshot with live capture and moving meters is [host-live.png](screenshots/host-live.png).

## Phase 3 — GPU compositor and program texture

| DoD item | Status | Evidence |
|---|---|---|
| wgpu compositor crate | **Done** | `crates/compositor`; one render pass into a 1920×1080 `Rgba8Unorm` program texture |
| Source composition | **Done** | textured quads in z-order with contain/cover, crop UVs, rotation 0/90/180/270, opacity and per-item scissor |
| Program texture reused by preview | **Done** | `egui_wgpu::Renderer::register_native_texture`; the preview samples the same texture the encoder will read |
| GPU compositing for preview | **Done** | no CPU compositing and no extra readback; the shared path uploads nothing, the CPU fallback uploads 960×540 |
| Test-pattern source | **Done** | deterministic `TestPattern` uploaded at 10 Hz while capture is off; animation stops when capture is live |
| Canvas follows settings | **Done** | program texture recreated and re-registered when the canvas changes (1920×1080 / 1280×720) |
| GPU readback tests | **Done** | 4 GPU tests on Intel UHD 770 / Vulkan: side-by-side, preset gap, contain letterbox, cover clipping, rotation, D3D11 shared-handle import |
| Shared-texture zero-copy capture | **Done** (Windows + Vulkan) | WGC → D3D11 `SHARED_NTHANDLE` ring (3×1920×1080) → `wgpu::hal::vulkan::Device::texture_from_d3d11_shared_handle` → sample in the compositor |
| Capture resolution | **Done** for shared path | ring is 1920×1080, no downscale; CPU fallback keeps the old 960×540 preview frame |
| Frame hand-off safety | **Done** | D3D11 event query before publish; wgpu `on_submitted_work_done` releases a ring slot only after the compositor render finishes |
| Dynamic-content benchmark | **Partial / measured** | Tk full-window animation: UI capture rate 45.8–48.2 fps (source/WGC-bound, not 60); app CPU 14.6–15.6% vs 29.3–29.7% of one core for the CPU path over 8 s |
| DX12 / non-Vulkan fallback | **Done** | `supports_shared_host_texture()` checks the backend; otherwise capture runs the 960×540 CPU path and the UI keeps working |
| Adapter matching | Partial / heuristic | eframe uses `PowerPreference::LowPower` so Vulkan normally lands on the display adapter used by WGC; a mismatch falls back to CPU (observed with the RTX 3050 before the fix) |

GPU and shared-texture tests skip with a log line when no wgpu adapter or Vulkan external-memory feature exists, so a headless CI run cannot fake a pass.

### Compositor evidence

```bash
cargo test -p duocast-compositor -- --nocapture
```

```text
compositor GPU test adapter: Intel(R) UHD Graphics 770 (Vulkan, IntegratedGpu)
test tests::gpu_composites_host_and_agent_side_by_side ... ok
test tests::gpu_cover_is_clipped_to_item_rect ... ok
test tests::gpu_imports_d3d11_shared_texture ... ok
test tests::gpu_rotates_about_item_center ... ok
test result: ok. 7 passed; 0 failed
```

### Zero-copy evidence

```bash
cargo run -p duocast -- --shared-capture-test --shared-capture-save ./tmp/shared-frame.png
```

Observed report with a live 1920×1080 desktop and a Tk animation:

```json
{
  "ok": true,
  "platform": "windows",
  "adapter": "Intel(R) UHD Graphics 770",
  "backend": "Vulkan",
  "shared_textures": 3,
  "slot": 2,
  "sequence": 51,
  "width": 1920,
  "height": 1080,
  "lit_ratio": 0.486,
  "capture_fps": 33.25,
  "saved": "docs/screenshots/shared-frame.png"
}
```

The composited frame is [shared-frame.png](screenshots/shared-frame.png). The live UI screenshot is [host-live.png](screenshots/host-live.png), with `LIVE CAPTURE · GPU` and `Source WGC · shared`; [agent.png](screenshots/agent.png) shows the raw shared texture in the Agent source card.

In a separate 8-second UI run on the same animated window, the app used **14.6–15.6% of one core** with shared textures versus **29.3–29.7%** with `DUOCAST_FORCE_CPU_CAPTURE=1`. The capture rate was 45.8–48.2 fps in both runs because the Tk source/WGC update rate was the bottleneck, so **60 fps is still not claimed**.

The live canvas in [host-live.png](screenshots/host-live.png) is the composited program texture; `HOST · LIVE CAPTURE` and `LAPTOP · OFFLINE` are editor overlays drawn by egui and never enter the program texture.

### Verification commands

```bash
cargo +stable-x86_64-pc-windows-gnu fmt --all -- --check
cargo +stable-x86_64-pc-windows-gnu clippy --workspace --all-targets -- -D warnings
cargo +stable-x86_64-pc-windows-gnu test --workspace
cargo +stable-x86_64-pc-windows-gnu test -p duocast-compositor -- --nocapture
cargo +stable-x86_64-pc-windows-gnu run -p duocast -- --no-ui --data-dir ./tmp/duocast-check
cargo +stable-x86_64-pc-windows-gnu run -p duocast -- --capture-test
cargo +stable-x86_64-pc-windows-gnu run -p duocast -- --shared-capture-test --shared-capture-save ./tmp/shared-frame.png
cargo +stable-x86_64-pc-windows-gnu run -p duocast -- --transport-test
```

On this machine the GNU toolchain override is required because `rust-toolchain.toml` resolves `stable` to the host MSVC toolchain and Visual Studio Build Tools are absent. CI uses MSVC.

### Test result at Phase 6 output slice

```text
duocast             3 passed
duocast-capture     8 passed (video, meters, PCM decode, resampler input)
duocast-compositor  8 passed (5 of them read pixels back from a real GPU, including async readback)
duocast-core       56 passed
duocast-protocol   30 passed
duocast-storage    12 passed
duocast-output      9 passed (hardware encoder selection, container mapping, tee spec, live URL join, fatal classification, restart cap, RTMP parsing, TCP probe)
duocast-transport  10 passed (QUIC, expiry, rate limit, resume token, certificate pin, audio datagram)
duocast-session     9 passed (H.264 link, keyframe, RTT/stats, adaptive bitrate, resume, pin fallback, Opus audio, clock offset, Host-restart reconnect)
duocast-audio      18 passed (gain, mix/limit, mute fade, sine RMS, WAV, Opus, PLC, jitter, clock, drift, resampler)
duocast-ui          3 passed (monitor hotplug selection, UTC session timestamp)
total             166 passed, 0 failed
```

`cargo clippy --workspace --all-targets -- -D warnings` and `cargo fmt --all -- --check` pass.

### UI screenshots (self-captured)

- [Host studio with live GPU capture](screenshots/host-live.png)
- [Host with a live Agent link (H.264 preview)](screenshots/host-linked.png)
- [Agent connected to a Host](screenshots/agent-linked.png)
- [Agent mDNS discovery](screenshots/agent-discovery.png)
- [Zero-copy composited frame (PNG evidence)](screenshots/shared-frame.png)
- [Captured frame (CPU fallback)](screenshots/capture-frame.png)
- [Agent share with shared-texture source card](screenshots/agent.png)
- [Role picker](screenshots/role-select.png)
- [Settings](screenshots/settings.png)
- [Diagnostics](screenshots/diagnostics.png)

## Phase 4 — Host ↔ Agent link (in progress)

| DoD item | Status | Evidence |
|---|---|---|
| QUIC endpoint + TLS 1.3 | **Done** | `crates/transport`; `quinn` + rustls, ALPN `duocast/2`, self-signed cert, 10 s idle / 2 s keepalive. Version 2 separates the video and audio AEAD keys. |
| Pairing room + code gate | **Done** | `Hello` carries `roomId` + `pairCode`; wrong room → `ROOM_NOT_FOUND`, wrong code → `UNAUTHORIZED` before `HelloAck` |
| Manual `IP + 6-digit code` join | **Done** | empty room id in `Hello`; Host returns its room in `HelloAck` so both derive the same HKDF salt |
| Host approval gate | **Done** | Host panel shows device, platform, remote address and SAS with Setujui/Tolak; rejection reaches the Agent as `PAIR_REJECTED` |
| X25519 / HKDF / SAS | **Done** | host + agent derive identical keys and 6-character SAS; tests assert equality |
| Encrypted control channel | **Done** | length-prefixed MessagePack, ChaCha20-Poly1305 with per-direction counters |
| Encrypted video framing | **Done** | one uni stream per frame; `VideoFrame::seal/open`, nonce + tag, replay window |
| Session runtime | **Done** | `crates/session` turns async QUIC into pollable Host/Agent events; dedicated runtime thread per link |
| Screen preview path | **Done (H.264)** | Agent CPU capture → OpenH264 (screen-content, 4 Mbps, 15 fps) → QUIC frame envelope → Host OpenH264 decode → compositor laptop source; [host-linked.png](screenshots/host-linked.png), [agent-linked.png](screenshots/agent-linked.png) |
| H.264 encode/decode | **Done (software)** | OpenH264 BSD-2-Clause built from source; IDR/I/P flags, SPS/PPS on the keyframe, decoder size follows the stream |
| Auto-reconnect | **Done (backoff)** | Agent detects `CONNECTION_CLOSE`, retries 1/2/4/8/8 s with the same room/code; a trusted token skips approval while the Host process stays alive; test restarts the Host and receives a new frame after re-approval |
| Pairing expiry + rate limit | **Done** | Room TTL 10 min → `ROOM_EXPIRED`; 5 wrong attempts per IP in 10 min → 10 min `RATE_LIMITED` block; Host UI shows a countdown and “Kode baru”. Tests: `room_expires_after_ttl`, `five_wrong_codes_block_the_ip` |
| Trusted-session resume | **Done** | The Host issues a 32-byte token after the first approval; the Agent stores it in memory and presents it on reconnect. A matching token skips both the 10-minute code window and the approval dialog, and survives until the Host process restarts. UI shows "tersambung ulang". Tests: `resume_token_skips_a_second_approval`, `resume_token_comparison_is_exact`, `agent_resumes_without_a_second_approval` |
| TLS certificate pinning | **Done** | The first successful handshake records the Host leaf SHA-256 fingerprint (TOFU, authenticated by the code + SAS + approval). The Agent loads it from the SQLite `devices` table keyed by `IP:port` before connecting and saves it after every successful handshake. Reconnects require the same certificate; a mismatch emits `CertificateChanged`, clears the pin/token and asks for a new approval. Tests: `certificate_pin_blocks_a_different_host`, `trusted_device_fingerprint_round_trips`, `wrong_saved_pin_falls_back_to_approval` |
| mDNS discovery | **Done** | Host advertises `_duocast._udp.local.` with room/proto/host; Agent browses, prefers an address on its own subnet, and fills IP + room in the UI. Pair code is not advertised. |
| Discovery test | **Done** | `--discover-test` found `THIRTY` at `192.168.1.200:47800`, room `D6P27N4A508D`, proto 1 at the time (current protocol version is 2) |
| Monitor hotplug | **Done (logic)** | The UI re-enumerates monitors every 2 s while capture is wanted. A removed selected display falls back to the primary monitor and restarts capture; when every display is gone it waits and restarts on the next one. Tests: `monitor_resolution_keeps_the_selected_display`, `monitor_resolution_falls_back_to_primary`. A physical unplug/replug test is still pending. |
| Keyframe request | **Done** | Host sends `request_keyframe` on session start and decode error; Agent receives it on a background control task, forces an OpenH264 IDR, and the UI shows `IDR` on the next frame |
| RTT + peer stats | **Done** | Host pings once a second and derives RTT from the encrypted `Pong`; the Agent reports send bitrate/fps once a second; the Host UI shows `RTT x ms · y.y Mbps · z.z fps`, the Agent shows RTT and its encoder target |
| Hardware H.264 (NVENC/QSV/MF) | Not done | OpenH264 software currently; local FFmpeg has `h264_mf`, `h264_nvenc`, `h264_qsv`, but no FFmpeg is linked and the GPL x264 path is avoided |
| Relay forwarding | Not done | Phase 7 skeleton only |

### Link evidence

Raw transport test:

```bash
cargo run -p duocast -- --transport-test
```

```json
{
  "ok": true,
  "listen": "127.0.0.1:58097",
  "sas": "ZF73S4",
  "sas_match": true,
  "frame_id": 0,
  "width": 960,
  "height": 540,
  "keyframe": true,
  "bytes": 4096,
  "bytes_match": true,
  "control_ok": true,
  "elapsed_ms": 4
}
```

UI link test with two processes (dev flags; `DUOCAST_PAIR_CODE` is a local test override):

```text
Host : --mode host  --host-pairing --auto-approve --auto-capture
Agent: --mode agent --join-host 127.0.0.1:47800 --code 246810 --auto-capture
```

Observed: Host shows `AGENT LIVE`, `LAPTOP · LIVE`, 960×540 H.264 frames, Agent shows `TERSAMBUNG`, SAS `P90 97A`, and “Mengirim 960×540 · 221 B” for a P-frame. Screenshots: [host-linked.png](screenshots/host-linked.png), [agent-linked.png](screenshots/agent-linked.png).

Reconnect test: `agent_reconnects_after_host_restart` starts a Host, pairs an Agent, delivers a frame, drops the Host, starts a new Host on the same UDP address with the same room, waits for the Agent’s backoff reconnect, re-approves and delivers another frame.

mDNS evidence:

```bash
# Host running with pairing
cargo run -p duocast -- --discover-test
```

```json
{
  "ok": true,
  "count": 1,
  "hosts": [{
    "addr": "192.168.1.200:47800",
    "instance": "DuoCast-D6P27N4A508D._duocast._udp.local.",
    "name": "THIRTY",
    "proto": 1,
    "room": "D6P27N4A508D"
  }]
}
```

The Agent UI screenshot with the discovered Host list and auto-filled address is [agent-discovery.png](screenshots/agent-discovery.png).

## Phase 5 - Audio pipeline (in progress)

| DoD item | Status | Evidence |
|---|---|---|
| Mixer core | **Done** | New `duocast-audio` crate: 3-channel interleaved stereo f32 at 48 kHz, dB gain, 20 ms gain/mute fade, -1 dBFS ceiling limiter, peak/RMS and a PCM16 WAV writer. The limiter is a hard clamp for now (lookahead is future work). |
| PCM capture + ring buffer | **Done** | WASAPI asks Windows for f32 stereo 48 kHz with `AUTOCONVERTPCM`; each capture thread pushes into a 2-second ring. The mix test captured 91,680 system frames and 77,280 mic frames in 2 s, mixed peak 0.241, RMS 0.066, and wrote a 378,284-byte WAV. The mic was silent (peak 0) on this machine. Tests: 16-bit/float/mono decode, wrong-rate rejection. |
| Deterministic mix check | **Done** | `cargo run -p duocast -- --audio-mix-test --audio-mix-save ./tmp/audio-mix.wav` mixes 440 Hz mic + 880 Hz PC at -6 dB: peak 0.643, RMS 0.203, 96,044-byte WAV. |
| Resampler for non-48 kHz devices | **Done (linear)** | `StereoResampler` keeps phase/previous frame across blocks and converts any input rate to 48 kHz. WASAPI decodes the native rate and resamples before the PCM ring; 44.1 kHz test resampled 1 s to within 200 frames of 48,000 with peak 0.5. Rubato/sinc quality is future work. |
| Opus encode/decode | **Done** | `opus-pure` (BSD-3, pure Rust) wrapper in `duocast-audio`: 48 kHz stereo, 20 ms / 960-sample frames, 128 kbps target. `--audio-opus-test` round-tripped 1 s of a 1 kHz tone: 50 packets, 16,370 bytes = 130.96 kbps, decoded peak 0.504, RMS 0.352. |
| Audio transport envelope | **Done** | Encrypted `AudioPacket` over QUIC datagrams (`send_audio`/`recv_audio`, audio replay window, `recv_media`). `--audio-link-test` sent 50 Opus packets through real QUIC: 50 received, 0 gaps, 130.96 kbps, decoded RMS 0.352. |
| Jitter buffer | **Done (core)** | Sequence-ordered buffer with 60 ms startup depth, late/duplicate drop and gap skipping. Tests: out-of-order startup, lost packet, late/duplicate/excess frames. |
| Audio device hotplug | **Done (restart)** | The UI polls default microphone/render endpoint ids every 2 s; a change restarts only the audio threads via `CaptureEngine::restart_audio`, leaving video running. `--audio-restart-test`: video sequence 3→8 with mic+system active after the restart. A physical device swap is not tested. |
| Live UI audio | **Done** | Agent UI sends captured system PCM to `AgentLink`; the async loop encodes 20 ms Opus frames at 50 Hz with sample-clock timestamps. Host `recv_media` decodes through the jitter buffer and exposes `audio_level`/`take_audio_pcm`; the Host mixer includes mic + PC + laptop. Evidence: [host-clock.png](screenshots/host-clock.png) shows `laptop audio -15 dB · mix -20 dB`. Test: `agent_sends_opus_audio_to_host`. |
| Packet-loss concealment | **Done (gap PLC)** | Opus PLC decodes an empty packet to a 20 ms concealed frame. `HostLink` tracks audio sequence numbers, feeds gaps (capped at 5 frames) to PLC and counts `audio_plc_frames`. Test: `opus_plc_produces_a_frame_after_loss`. End-to-end packet-loss injection is not automated. |
| Clock-paced playback | **Done (10 ms blocks)** | `MixClock` advances on a monotonic clock and mixes exactly 480 stereo frames per 10 ms, catching up up to 5 blocks per UI frame. Short input queues are silence-padded and counted; excess queues are capped at 2 s. Tests: `mixes_exact_blocks_on_the_clock`, `catches_up_and_pads_underruns`, `drops_excess_input_instead_of_growing_forever`. Evidence: [host-clock.png](screenshots/host-clock.png) shows `laptop audio -15 dB · mix -20 dB`. |
| Drift correction | **Done (sample-slip)** | `MixClock` keeps the laptop handoff queue near 20 ms with a 5 ms deadband; one frame is repeated when shallow and up to 10 ms dropped when deep. Tests: `drift_controller_drops_a_deep_laptop_queue`, `drift_controller_repeats_a_shallow_laptop_queue`. No timestamp-based resampling yet. |
| Clock offset + video delay | **Partial** | Ping/Pong derives the Agent-minus-Host clock offset. Video frames are held 60 ms and popped by `HostLink::take_frame()`; `av_skew_us()` adds that delay to the measured arrival skew. Loopback: AV -70 ms before the delay, -5 ms after ([host-av.png](screenshots/host-av.png), [host-sync.png](screenshots/host-sync.png)). The clap/beep acceptance test is not done. |
| Three-channel mix with the laptop over QUIC | **Done** | Mic + PC + Opus laptop are mixed in `MixClock`; live screenshot shows the laptop channel. |

## Phase 6 - Outputs and recording (in progress)

| DoD item | Status | Evidence |
|---|---|---|
| Hardware H.264 encode | **Partial (output + UI)** | `duocast-output` runs FFmpeg as a sidecar and selects `h264_mf`/`h264_qsv`/`h264_nvenc` (no x264). With more than one endpoint it uses one FFmpeg tee process, so the program is encoded once and the same packets are muxed to every target. `--program-test` produced three byte-identical files from one encode: 60 frames each, H.264 + AAC, 154,183 bytes, 0 dropped. The UI now reads the program texture back asynchronously (one copy in flight, polled without blocking). The Agent preview still uses OpenH264. |
| RTMP publish | **Partial (loopback proven)** | Go Live builds `rtmp_url + "/" + key` from SQLite/keychain destinations. `--rtmp-test` runs one shared encode to a real FFmpeg RTMP listener, a deliberately dead RTMP slave, and a local MKV: the dead slave was flagged while the good RTMP and recording stayed live. `--rtmp-fanout-test` sent one encode to **three** RTMP listeners (ports 19400-19402): each received 60 H.264 frames + AAC 48 kHz stereo (about 154,098 bytes), 0 dropped. Explicit 401/403/Unauthorized log responses are classified fatal so a wrong key stops instead of retrying; an external platform auth test is still missing. |
| Connection test | **Done (TCP only)** | `--connection-test <url>` and the per-destination "Tes" button resolve the ingest and open a TCP connection with a 3 s timeout; the RTMP handshake is never sent, so nothing is published and the key is not verified. `--connection-self-test` proved a reachable local listener and rejected a closed port. |
| Audio AAC + mux | **Done (file + UI)** | `Publisher::start_with_audio` feeds 48 kHz stereo f32 over a loopback TCP input; FFmpeg encodes AAC 160 kbps and muxes it with H.264. `--output-test` produces H.264 + AAC; `--program-test` produced 2 s of 48 kHz stereo AAC; UI Go Live recorded 54 video frames + 48 kHz stereo AAC. In shared mode the same AAC packets go to all tee slaves. |
| 3-output fan-out + status/reconnect | **Partial** | `LiveSession` uses FFmpeg tee for 2-4 endpoints: one H.264/AAC encode, RTMP slaves with `onfail=ignore`, 2-frame queue, per-output status rows, session-level reconnect with 1-15 s backoff (5 attempts). Verified with three byte-identical files and with three loopback RTMP listeners (60 frames each). A failed RTMP slave is detected from the tee log and gets its own recovery publisher (a second encode only for that output); the healthy outputs stay on the shared encode. `--recovery-test` killed one listener mid-stream and restarted it: the healthy output kept 210 frames, the recovered one received 150 frames. A single endpoint keeps the independent publisher. Shared sessions that include a recording still do not retry the whole tee automatically (a restart would truncate the file). |
| Recording MKV/MP4 + disk checks | **Partial** | Container follows the extension: `.mkv` -> matroska, `.mp4` -> fragmented MP4 (`+frag_keyframe+empty_moov`, playable after a crash), `.flv` -> flv. UI Go Live wrote a 0.92 s 1920x1080@60 MKV (54 frames, AAC 48 kHz stereo, 75,521 bytes). Free space is checked before recording (<5 GB warns, <500 MB skips recording) and every 5 s while live (<5 GB warns once, <500 MB logs `RECORDING_DISK_LOW`). A broken recording slave is isolated by `onfail=ignore` (`--output-fail-test`), so a disk-full file failure does not stop the stream. A clean runtime stop of just the recording slave is still pending. |
| Session stats/history | **Done (basic)** | Go Live calls `start_session` on success and `finish_session` on Stop or window close (Drop finalizes the recording). `avg_fps`, target bitrate, dropped frames and output errors are stored; each output error is logged as a `session_events` row. Diagnostics now shows the last 8 sessions and the latest session events (the window scrolls). |

### Program output evidence

```bash
cargo run -p duocast -- --program-test \
  --program-test-save ./tmp/program-test.flv \
  --program-test-fanout ./tmp/program-test-fanout.flv \
  --program-test-extra ./tmp/program-test-3.flv \
  --program-test-seconds 2
```

Observed on Windows 11 / Intel UHD 770 / Vulkan:

```json
{
  "adapter": "Intel(R) UHD Graphics 770",
  "backend": "Vulkan",
  "frames": 60,
  "submitted": 60,
  "dropped": 0,
  "shared": true,
  "identical_bytes": true,
  "audio_samples": 192000,
  "readback_bytes": 497664000,
  "outputs": [
    { "label": "Utama", "encoder": "h264_mf", "frames": 60, "fatal": false },
    { "label": "Fan-out 1", "encoder": "h264_mf", "frames": 60, "fatal": false },
    { "label": "Fan-out 2", "encoder": "h264_mf", "frames": 60, "fatal": false }
  ],
  "files": [
    { "codec": "h264", "audio_codec": "aac", "width": 1920, "height": 1080, "frames": 60, "audio_rate": 48000, "audio_channels": 2, "bytes": 154183, "ok": true },
    { "codec": "h264", "audio_codec": "aac", "width": 1920, "height": 1080, "frames": 60, "audio_rate": 48000, "audio_channels": 2, "bytes": 154183, "ok": true },
    { "codec": "h264", "audio_codec": "aac", "width": 1920, "height": 1080, "frames": 60, "audio_rate": 48000, "audio_channels": 2, "bytes": 154183, "ok": true }
  ],
  "ok": true
}
```

The same command with `.mkv` and `.mp4` primary outputs also passed 30 frames with AAC 48 kHz stereo, proving container selection. Two fragmented MP4 outputs were byte-identical (`+frag_keyframe+empty_moov`), so the file remains playable if the process dies before a clean stop.

RTMP publish over the real network stack (FFmpeg RTMP listener on loopback):

```bash
cargo run -p duocast -- --rtmp-test
```

Observed: `rtmp://127.0.0.1:19350/live/duocast`, one shared `h264_mf` encode (`shared: true`), 60 submitted frames, 0 dropped. The good listener received an FLV with H.264 1920x1080 + AAC 48 kHz stereo (131,577 bytes); the MKV recorded from the same encode had 60 frames (130,183 bytes). A third, deliberately unreachable RTMP slave (`127.0.0.1:1`) was detected from the tee log and marked failed without stopping the other two outputs. The listener's `Error during demuxing: I/O error` is the expected RTMP unpublish/EOF message.

Three RTMP outputs from one encode:

```bash
cargo run -p duocast -- --rtmp-fanout-test
```

Observed: `shared: true`, 60 submitted frames, 0 dropped. Three listeners on `127.0.0.1:19400-19402` each received 1920x1080 H.264 + AAC 48 kHz stereo, 60 frames, about 154,098 bytes, and exited normally; all three reports were `ok: true`. This is the Phase 6 three-output requirement exercised over the real RTMP/FLV network path, still without an external platform account.

Recording failure isolation:

```bash
cargo run -p duocast -- --output-fail-test
```

Observed: one deliberately broken recording slave (a directory path) was flagged `rekaman gagal; stream tetap berjalan (tmp)`, while the healthy recording still received 30 frames (H.264 + AAC, 59,954 bytes). This covers the "disk/recording failure must not stop the stream" requirement at the tee level; a clean automatic stop of only the recording slave at the 500 MB threshold is still pending.

Per-output recovery:

```bash
cargo run -p duocast -- --recovery-test
```

Observed: the healthy RTMP output received all 210 frames with no error. The second listener was killed at 1.5 s and restarted at 3.5 s; the recovery publisher took over (`recovered: true`), and the restarted listener received 150 frames with no error. This is the first end-to-end proof of per-output reconnect while the healthy output stays on the one shared encode.

Connection test (no publish):

```bash
cargo run -p duocast -- --connection-self-test
```

Observed: the reachable local listener reported `ok: true`, `127.0.0.1:50988`, 0 ms; the closed port reported `ok: false` with `actively refused`; the self-test overall was `ok: true`. The UI exposes the same check as a "Tes" button on each destination row; it tests TCP reachability only and never sends the RTMP handshake or the stream key.

UI Go Live path (recording only, no external destination):

```bash
cargo run -p duocast -- --mode host --auto-live \
  --screenshot docs/screenshots/host-live-output.png \
  --screenshot-frames 150 --data-dir ./tmp/live-shot
```

[host-live-output.png](screenshots/host-live-output.png) shows `LIVE 00:01 · 1/1`, the per-output `Rekaman · h264_mf · 52 frame` row and the Stop button. The finalized MKV was 1920x1080 H.264 + AAC 48 kHz stereo, 54 frames in 0.92 s (60 fps), 75,521 bytes. The screenshot/dev close finalized the recording and wrote a `sessions` row (`avg_fps` 39.5, target 6000 kbps, 0 dropped, 0 output errors); a normal window close while live is refused until Stop because hiding/minimizing would throttle the render loop.

## What is deliberately not done

| Area | State | Owner phase |
|---|---|---|
| macOS ScreenCaptureKit / Linux PipeWire/X11 | Not started | Phase 8 |
| Shared-texture import on DX12/non-Vulkan | Only the Vulkan D3D11 import is implemented; other backends use the 960×540 CPU path | Phase 3 follow-up |
| Adapter LUID matching | `PowerPreference::LowPower` is a heuristic; mismatched wgpu/WGC adapters fall back to CPU | Phase 3 follow-up |
| Window capture / DXGI fallback | Monitor WGC only, unchanged from Phase 2 | Phase 2/4 follow-up |
| Hardware H.264 for the Agent preview | Output uses the FFmpeg `h264_mf` sidecar; the Agent preview still uses OpenH264 software | Phase 6 follow-up |
| Relay forwarding across NAT | Skeleton only | Phase 7 |
| Program output on macOS/Linux | The FFmpeg sidecar path exists but hardware selection was only verified on Windows | Phase 8 |
| Real RTMP publish + 3 remote outputs | Three loopback RTMP outputs and a dead-slave test are proven; external platform auth/ingest is untested | Phase 6 follow-up |
| System tray / background streaming | Not implemented; hiding or minimizing the window throttles the render loop and would slow the stream | Phase 6 follow-up |
| Relay rooms / forwarding | Skeleton refuses to run; health-check only | Phase 7 |
| Installers, signing, notarization, auto-update | Not started | Phase 9 |

The app labels these boundaries: **Go Live** now starts the encoder and shows per-output status; **Sambung ke Host** explains that pairing/transport are Phase 4. The test pattern remains the deterministic fallback when capture is off.

## Risks / decisions to revisit

1. **Frame rate** — WGC is update-driven. A static desktop produced ~18 frames/s; the animated shared-texture run produced 45.8–48.2 fps in the UI and 33.2 fps in the headless CLI (console partially covering the animation). The source update rate is the bottleneck. Do not claim 1080p60 capture until a real game/video benchmark is recorded.
2. **Zero-copy is Vulkan-only** — the import uses `VK_KHR_external_memory_win32`. eframe is steered to Vulkan with `PowerPreference::LowPower` so the wgpu adapter normally matches the display adapter used by WGC. If a machine picks DX12 or a different GPU, the app logs the failure and restarts capture on the 960×540 CPU path instead of showing a black preview.
3. **Program texture format** — the compositor uses `Rgba8Unorm`, not `Rgba8UnormSrgb`, so captured sRGB bytes pass through without a double gamma conversion in the egui preview. Revisit when the encoder/NV12 path defines its transfer function.
4. **DPI awareness** — the CLI now sets per-monitor DPI awareness before enumerating monitors; the eframe process is already aware. Verify mixed-DPI multi-monitor behavior later.
5. **Permission revocation** — a stalled stream is surfaced, but forcing Windows capture permission revocation and monitor hotplug needs a manual test.
6. **Audio format** — the meter parser handles 16/24-bit PCM and 32-bit float mix formats. WASAPI mix format is normally float; unusual devices still need testing.
7. **MSVC vs GNU** — local builds use MinGW because no Visual Studio C++ tools are installed. CI must prove the MSVC build before calling the build portable.
8. **FFmpeg licensing** — no FFmpeg is linked yet. The planned LGPL-only build, hardware encoders and OpenH264 fallback still need legal and distribution review (docs `01`, `15`).
9. **GPU test skip** — 4 compositor tests skip when no adapter or Vulkan external-memory feature is present. A passing CI run without a GPU driver proves compilation, not pixels; the pixel proof above is from the local Intel UHD 770.
10. **Static-screen stall** — WGC is update-driven, so a completely static desktop can deliver no frames for seconds. The current 3 s `CAPTURE_STALLED` warning may fire during normal idle use; the UI animation in the benchmark hides it. Treat "no update" as idle rather than a fault in a later pass.
11. **TLS pinning is TOFU** — the first handshake accepts the self-signed Host certificate because the code + SAS + approval authenticate it, then the leaf SHA-256 is pinned in the SQLite `devices` table (keyed by `IP:port`). A changed certificate triggers a warning and a fresh approval. There is no CA chain validation; the first-ever connection to a new address is still trust-on-first-use.
12. **Reject flush** — a rejected handshake sleeps 100 ms so the QUIC rejection reaches the Agent before the connection closes. This is a small fix; a proper acknowledgment or connection-close frame is cleaner.
13. **H.264 is software-only** — OpenH264 encodes/decodes on the CPU. The local FFmpeg has Media Foundation/NVENC/QSV encoders, but no FFmpeg is linked; the shipped build must use an LGPL-compatible path (no GPL x264). Pairing expiry/rate limiting are now in memory; a Host restart clears the block list.
14. **Agent preview is CPU-bound** — the Agent captures 960×540 RGBA and converts to YUV/H.264 at 15 fps. The shared GPU texture is not yet fed into a hardware encoder. Expect higher CPU on the Agent than the Host until GPU encode lands. OpenH264 source builds may also need nasm/cmake on the macOS/Linux CI runners.
15. **Discovery depends on multicast** — mDNS needs UDP 5353 multicast; public Wi-Fi/VLANs may block it. Manual `IP + code` remains the fallback. The Host binds `0.0.0.0:47800` and Windows Firewall must allow both mDNS and the QUIC port.
16. **Trusted resume is process-scoped** — a matching token skips the approval dialog and the expired code window, but only while the same Host process runs. A Host restart clears the token and the Agent falls back to the 6-digit code + approval. The token lives only in Agent memory, so an Agent restart also requires approval. Rate-limit blocks are per Host process and reset on restart.
17. **Adaptive bitrate is heuristic** — it reacts to RTT, fps and the Agent's reported send bitrate, not measured packet loss or an explicit bandwidth probe, and it recreates the OpenH264 encoder on each change. Validate the policy on a real two-machine LAN before trusting the numbers.
18. **Audio capture is Windows-only and partially validated** — WASAPI auto-convert provides f32 stereo 48 kHz, and the two-second ring test captured 91,680 system frames (played tone) and 77,280 mic frames (silent). Non-48 kHz formats now go through a linear resampler; audio hotplug restarts the audio threads when the default endpoint changes, but a physical device swap is untested. Opus, QUIC datagrams, jitter, gap PLC and the live Agent→Host mixer are validated (`--audio-link-test`, `agent_sends_opus_audio_to_host`, host-clock.png); the mix is clock-paced and sample-slip drift-corrected. Ping/Pong maps the Agent clock, video is held 60 ms, and the estimated A/V skew is -5 ms on loopback, but the clap/beep validation is not done; packet-loss injection is also not tested end-to-end.
19. **FFmpeg is a sidecar dependency** — the output pipeline needs an external FFmpeg with `h264_mf`/`h264_qsv`/`h264_nvenc`. This lab used `C:\Users\ahdik\.local\bin\ffmpeg.exe`; a shipped build must bundle an LGPL build with notices/source offer or link FFmpeg/Media Foundation. No GPL x264 is selected.
20. **Program readback is asynchronous but still on the UI thread** — one copy/map is in flight; the UI polls with `PollType::Poll` and submits the frame on a later tick, so it no longer calls `device.poll(wait)` for every live frame. Audio is captured when the copy is submitted, keeping the pair aligned. The UI run recorded 51 frames in 0.87 s (~59 fps effective). A dedicated readback thread/fence is still a possible optimization for slower GPUs. The audio path uses a loopback TCP input to FFmpeg (f32le → AAC). Free-space checks use `GetDiskFreeSpaceExW` on Windows; other platforms skip the guard.
21. **Shared tee mode trades per-output recovery for one encode** - with 2-4 endpoints, one FFmpeg process encodes once and tee muxes the packets; three file outputs were byte-identical and RTMP + recording worked. A failed RTMP slave is detected from the tee log and gets a recovery publisher (a second encoder only for that output), so the healthy outputs keep the shared encode; `--recovery-test` proved a killed listener reconnects. A recording slave is never retried. External platform auth and three remote RTMP targets outside loopback remain unverified.
22. **Close while live is refused** - hiding or minimizing the window throttles eframe's render loop, which turns the stream into slow motion; the app therefore cancels the close and keeps the window visible until Stop. A system-tray/background pipeline that does not depend on window repaints is not implemented. The connection test only proves TCP reachability; it does not negotiate TLS or validate the stream key.

## Next — Phase 6 outputs

1. Replace the recovery publisher's second encode with encoded-packet fan-out (one encode even while a slave recovers), and add segment-based retry for recordings.
2. Publish to an external platform with a throwaway key and verify 401/403 handling; loopback already covers three concurrent outputs and a killed/restarted listener.
3. Move the live pipeline to a background thread so close-to-tray/background streaming keeps full frame rate (hiding/minimizing currently throttles the UI render loop), and add a clean runtime stop for only the recording slave.
4. Bundle or link an LGPL FFmpeg build; remove the PATH dependency.
5. Measure async readback on slower GPUs and consider a dedicated readback thread/fence; the UI path no longer blocks per frame.
6. Hardware H.264 for the Agent preview remains separate (OpenH264 software today).

## Validation remaining

1. Validate A/V sync with a clap/beep test; the 60 ms video presentation delay is in place and estimated skew is -5 ms on loopback.
2. Physically test an audio device swap/fallback and monitor unplug/replug.
3. Run a real two-machine LAN test (latency p95, loss, audio/video behavior).
4. Run the GitHub CI matrix on Windows/macOS/Linux; local builds use GNU/MinGW.
5. Optional: replace the linear resampler with sinc/rubato if quality demands it.
