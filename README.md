<img src="assets/icon.svg" width="72" height="72" alt="DuoCast">

# DuoCast

**Dua layar. Satu studio.** A native Rust desktop app that captures a PC and a laptop, composes them on one 1920×1080 canvas, mixes their audio, and streams to up to three RTMP destinations from a single encode.

> Status: **Phase 0–5 core complete; Phase 6 output pipeline started.** The native UI, Windows screen capture, WASAPI PCM audio, GPU compositor/program texture, scene model, protocol/crypto, local storage and settings are implemented and tested. A Host and Agent can discover each other on the LAN with mDNS, pair with a 6-digit code, stream a live H.264 preview and Opus audio over QUIC, mix mic + PC + laptop on a 48 kHz clock, and estimate A/V skew. A new output crate drives FFmpeg's hardware H.264 encoder (h264_mf) and AAC audio to mux 1920×1080 FLV; RTMP publishing and UI Go Live are the next steps. See [implementation status](docs/IMPLEMENTATION-STATUS.md).

![DuoCast Host studio with live screen capture](docs/screenshots/host-live.png)

## What works today

- **Native desktop shell** — Rust 2024, `egui` + `eframe` + `wgpu`, Indonesian UI, bundled Inter + JetBrains Mono, dark studio theme from the planning docs.
- **Windows screen capture** - Windows Graphics Capture (WGC) for a monitor, cursor capture and DPI-aware monitor sizes. Capture starts only after the user presses **Mulai capture**. If the selected display is unplugged it falls back to the primary monitor and restarts capture; if every display is gone it waits for one to return.
- **Zero-copy capture on Vulkan** — WGC writes a 3-slot ring of 1920×1080 D3D11 shared textures; the wgpu compositor imports the NT handles and samples them directly. D3D11 event queries and wgpu submission callbacks keep producer and consumer from overwriting a slot in use. Other backends fall back to the 960×540 CPU path.
- **GPU compositor** — a wgpu render pass composites host + laptop sources into a 1920×1080 program texture with z-order, contain/cover, crop, rotation and opacity. The preview samples that same texture through egui-wgpu, so it is not recomposited on the CPU.
- **Live system audio meters** — WASAPI microphone + default-render loopback, peak meters mapped to a −60…0 dB scale. The lab capture showed the system meter moving while audio played.
- **Audio capture + mixer core** — WASAPI capture now delivers f32 stereo 48 kHz PCM (Windows auto-convert) into a 2-second ring per channel; `duocast-audio` mixes mic + PC + laptop with dB gain, 20 ms fades, a −1 dBFS ceiling, peak/RMS and a PCM16 WAV writer. The pure-Rust `opus-pure` codec encodes/decodes 20 ms stereo frames at 128 kbps, encrypted Opus packets travel over QUIC datagrams with a replay window, and a sequence-ordered jitter buffer handles late/duplicate/lost packets. The Agent UI sends its captured system audio live and the Host mixes it into the laptop channel on a **48 kHz, 10 ms block clock** with sample-slip drift correction; non-48 kHz WASAPI formats are resampled with a stateful linear resampler, and a default audio-device change restarts only the audio capture threads. Ping/Pong maps the Agent clock, video frames are held 60 ms to match the audio jitter buffer, and the estimated pipeline skew is **AV -5 ms** on loopback ([host-sync.png](docs/screenshots/host-sync.png); [host-av.png](docs/screenshots/host-av.png) shows -70 ms before the delay). [host-clock.png](docs/screenshots/host-clock.png) shows `laptop audio -15 dB · mix -20 dB`. Sequence gaps are concealed with Opus PLC and counted.
- **Host studio** — scene presets (side-by-side, PiP, focus host/laptop, stack), program canvas, drag/resize with 8 px snap, safe-area guides, keyboard shortcuts, audio mixer with gain/mute/limiter, output management, recording settings and a live status strip.
- **Agent share shell** — source preview, monitor selector, system/mic audio toggles, capture consent state, pairing code entry, relay address and a red capture indicator.
- **Pairing-ready protocol** — control messages v1 (MessagePack + `u32` framing), X25519 → HKDF → ChaCha20-Poly1305, six-character SAS, media headers for H.264/Opus, AEAD framing and a 1024-packet replay window.
- **QUIC transport core** - `quinn` + TLS 1.3 with ALPN `duocast/2`, room/pair-code gate, Host approval callback, encrypted control channel, one encrypted uni stream per video frame and Opus audio datagrams. `--transport-test` pairs Host and Agent over real UDP loopback and verifies SAS, control, a 4 KiB frame and an audio datagram.
- **Live Host ↔ Agent link** — the Agent can browse mDNS (`_duocast._udp.local`) or enter `IP:port` + 6-digit code, the Host approves the SAS, and the Agent sends 960×540 H.264 frames at 15 fps (OpenH264, 4 Mbps screen-content profile). The Host can request a fresh IDR on session start or decoder error, pings once a second for RTT, and the Agent reports its send bitrate/fps; the Host panel shows latency, bitrate and fps. An RTT/fps controller adjusts the Agent bitrate between 800 and 4000 kbps and the Agent reconfigures OpenH264 with a fresh IDR. After the first approval the Host issues a resume token, so an Agent reconnect skips the approval dialog until the Host restarts. The Agent also pins the Host TLS certificate on first use and stores the SHA-256 fingerprint in SQLite, so a restarted Agent still verifies the Host; a changed certificate on reconnect triggers a warning and a fresh approval. The Host decodes frames into the compositor's laptop source; `AGENT LIVE` and `LAPTOP · LIVE` reflect the remote session. If the Host restarts, the Agent retries with 1/2/4/8 s backoff and reconnects. See [agent-discovery.png](docs/screenshots/agent-discovery.png). See [host-linked.png](docs/screenshots/host-linked.png) and [agent-linked.png](docs/screenshots/agent-linked.png).
- **Hardware H.264 + AAC output pipeline** — `duocast-output` runs FFmpeg as a sidecar, selects `h264_mf`/`h264_qsv`/`h264_nvenc` (never x264), consumes raw RGBA over stdin and f32 stereo audio over a loopback TCP input, and muxes H.264 + AAC into FLV. `--output-test` encoded 60 frames of 1920×1080@30 (150,429 bytes) and verified both streams with ffprobe. Output is not yet wired to Go Live or RTMP.
- **Local-first storage** — SQLite schema + migrations, profiles/scenes/destinations, session history and settings. Stream keys go to the OS keychain only, never SQLite/TOML/logs.
- **Deterministic test source** — SMPTE-style bars, moving box, A/V sync flash, timecode and a 1 kHz beep every second, all generated in code.
- **Operational hygiene** — config repair with backup, atomic saves, single-instance lock, rolling JSON logs, redacted diagnostics, `--no-ui` headless checks and a development screenshot flag.
- **Pairing hygiene** — 10-minute room code, countdown + “Kode baru” in the Host panel, and a 10-minute block after five wrong codes from the same IP.
- **Quality gates** - 157 unit/property/GPU/QUIC/link/reconnect/security/audio/output tests, `cargo fmt --check`, `cargo clippy -- -D warnings` and a Windows/macOS/Linux GitHub Actions matrix.

![Role picker](docs/screenshots/role-select.png)

## Not implemented yet

These are intentional Phase 3+ items, not hidden stubs:

- macOS ScreenCaptureKit and Linux PipeWire/X11 capture.
- Shared-texture import on DX12/non-Vulkan backends; those machines currently use the 960×540 CPU fallback.
- Relay server, two-machine LAN validation and a physical monitor unplug test.
- Hardware H.264 for the live Agent preview; the output path uses `h264_mf` via FFmpeg, while the preview still uses software OpenH264.
- RTMP publishing/fan-out, recording and connection tests; FFmpeg is an external sidecar.
- Bundling an LGPL FFmpeg build with notices/source offer.
- Clap/beep A/V validation and a physical audio-device swap test.
- macOS/Linux runtime verification, installers, code signing and auto-update.

Compositing is GPU-only and Windows capture imports native 1920×1080 shared textures on Vulkan. In an 8-second Tk animation benchmark the app used 14.6–15.6% of one core with shared textures versus 29.3–29.7% with the CPU fallback; both captured at 45.8–48.2 fps because WGC/source updates were the bottleneck. 60 fps is not yet claimed and a real game/video benchmark is still part of the next phase.

The **Go Live** and **Sambung ke Host** buttons explain which phase owns the missing behavior. No media leaves the LAN in this build.

## Run

```bash
# Role picker
cargo run -p duocast

# Start directly as Host or Agent
cargo run -p duocast -- --mode host
cargo run -p duocast -- --mode agent --code 123456

# Headless foundation checks (CI/support; no window)
cargo run -p duocast -- --no-ui --data-dir ./tmp/duocast-check

# Phase 2 capture check: primary monitor + WASAPI levels for ~2 seconds
cargo run -p duocast -- --capture-test --capture-save ./tmp/capture.png

# Phase 3 zero-copy check: shared D3D11 → wgpu, composited readback
cargo run -p duocast -- --shared-capture-test --shared-capture-save ./tmp/shared-frame.png

# Phase 4 transport check: Host + Agent over QUIC loopback
cargo run -p duocast -- --transport-test

# Phase 5 mixer check: 440 Hz + 880 Hz at -6 dB, peak/RMS + WAV
cargo run -p duocast -- --audio-mix-test --audio-mix-save ./tmp/audio-mix.wav

# Phase 5 Opus check: 20 ms stereo frames, bitrate + decoded RMS
cargo run -p duocast -- --audio-opus-test --audio-opus-save ./tmp/audio-opus.wav

# Phase 5 link check: Opus over QUIC datagrams + jitter buffer
cargo run -p duocast -- --audio-link-test --audio-link-save ./tmp/audio-link.wav

# Phase 5 capture check: WASAPI PCM + mixer for ~2 seconds
cargo run -p duocast -- --audio-capture-test --audio-capture-seconds 2 --audio-capture-save ./tmp/audio-capture.wav

# Phase 5 audio restart check: keep video running while audio threads restart
cargo run -p duocast -- --audio-restart-test

# Phase 6 output check: hardware H.264 + FLV mux via FFmpeg
cargo run -p duocast -- --output-test --output-test-save ./tmp/output-test.flv

# mDNS discovery check (run while a Host is pairing)
cargo run -p duocast -- --discover-test

# Redacted diagnostics
cargo run -p duocast -- --diagnostics
```

On this development machine the default host toolchain is GNU/MinGW; CI uses MSVC. If both are installed and the project file resolves to MSVC without Visual Studio, run the same command with `cargo +stable-x86_64-pc-windows-gnu ...`.

Data lives in `%APPDATA%\DuoCast\` on Windows, `~/Library/Application Support/DuoCast/` on macOS, and `$XDG_CONFIG_HOME/duocast/` on Linux. Use `--data-dir` to isolate a test instance.

## Test and lint

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release --workspace
```

## Architecture

```text
apps/
  duocast/          native binary, CLI, logging, single-instance lock
  relay/            relay skeleton (Phase 7)
crates/
  capture/          Windows WGC/D3D11 capture + WASAPI mic/loopback meters
  compositor/       wgpu program-texture compositor, fit/crop/rotation, GPU tests
  audio/            48 kHz stereo mixer, gain/fade, limiter, meters, Opus codec
  output/           FFmpeg sidecar: hardware H.264 + FLV/RTMP mux
  core/             config, paths, layout maths, scene model, stats, test pattern
  protocol/         control messages, crypto, media framing, replay window
  transport/        QUIC pairing/session, TLS, encrypted control + video streams
  session/          Host/Agent runtime, mDNS discovery, approval, H.264 preview
  storage/          SQLite migrations/queries + OS keychain wrapper
  ui/               egui shell, theme, studio/agent screens, dialogs
docs/               planning baseline + implementation status
assets/             DuoCast icon, bundled fonts and licenses
```

The design follows the planning set's separation: capture → compose → one encode → RTMP fan-out. On Windows/Vulkan, WGC frames stay on the GPU and feed the compositor through a shared-texture ring; when the backend or adapter cannot import them, the app falls back to one 960×540 upload per frame. The GPU then composes the 1920×1080 program texture that the preview reads. On the Agent side, OpenH264 encodes the CPU capture and sends it over the encrypted QUIC frame envelope; the Host decodes it into the laptop source. mDNS finds the Host on the LAN, and the Agent auto-reconnects with backoff if the Host restarts. Hardware encode is deferred to the FFmpeg/Phase 6 integration. The UI never invents a live state; phases are surfaced in the interface and in [IMPLEMENTATION-STATUS.md](docs/IMPLEMENTATION-STATUS.md).

## Documentation

- [Planning baseline](docs/README.md) — product brief and decisions.
- [Implementation status](docs/IMPLEMENTATION-STATUS.md) — what is proven, what is not, and the next phase.
- [Acceptance criteria](docs/17-ACCEPTANCE-CRITERIA.md) — the v1 finish line.
- [Testing](docs/14-TESTING.md) — harness and lab matrix.
- [Build and release](docs/15-BUILD-AND-RELEASE.md) — signing, installers, relay deployment.

## License / third-party

Product licensing is still an open decision in the planning docs. The current repository is **proprietary placeholder**; it is not an open-source release. FFmpeg is **not linked yet**; the planned build is LGPL (no GPL/x264) with hardware encoders and OpenH264 fallback pending legal review. Inter and JetBrains Mono are bundled under the SIL Open Font License; their license texts are in [assets/licenses](assets/licenses/).
