<img src="assets/icon.svg" width="72" height="72" alt="DuoCast">

# DuoCast

**Dua layar. Satu studio.** A native Rust desktop app that captures a PC and a laptop, composes them on one 1920×1080 canvas, mixes their audio, and streams to up to three RTMP destinations from a single encode.

> Status: **Phase 0–3 foundation.** The native UI, Windows screen capture, WASAPI mic/loopback meters, GPU compositor/program texture, scene model, protocol/crypto, local storage and settings are implemented and tested. QUIC transport, codecs and RTMP output are the next phases and are clearly labelled inside the app. See [implementation status](docs/IMPLEMENTATION-STATUS.md).

![DuoCast Host studio with live screen capture](docs/screenshots/host-live.png)

## What works today

- **Native desktop shell** — Rust 2024, `egui` + `eframe` + `wgpu`, Indonesian UI, bundled Inter + JetBrains Mono, dark studio theme from the planning docs.
- **Windows screen capture** — Windows Graphics Capture (WGC) for a monitor, D3D11 staging path, cursor capture and DPI-aware monitor sizes. Capture starts only after the user presses **Mulai capture**.
- **GPU compositor** — a wgpu render pass composites host + laptop sources into a 1920×1080 program texture with z-order, contain/cover, crop, rotation and opacity. The preview samples that same texture through egui-wgpu, so it is not recomposited on the CPU.
- **Live system audio meters** — WASAPI microphone + default-render loopback, peak meters mapped to a −60…0 dB scale. The lab capture showed the system meter moving while audio played.
- **Host studio** — scene presets (side-by-side, PiP, focus host/laptop, stack), program canvas, drag/resize with 8 px snap, safe-area guides, keyboard shortcuts, audio mixer with gain/mute/limiter, output management, recording settings and a live status strip.
- **Agent share shell** — source preview, monitor selector, system/mic audio toggles, capture consent state, pairing code entry, relay address and a red capture indicator.
- **Pairing-ready protocol** — control messages v1 (MessagePack + `u32` framing), X25519 → HKDF → ChaCha20-Poly1305, six-character SAS, media headers for H.264/Opus, AEAD framing and a 1024-packet replay window.
- **Local-first storage** — SQLite schema + migrations, profiles/scenes/destinations, session history and settings. Stream keys go to the OS keychain only, never SQLite/TOML/logs.
- **Deterministic test source** — SMPTE-style bars, moving box, A/V sync flash, timecode and a 1 kHz beep every second, all generated in code.
- **Operational hygiene** — config repair with backup, atomic saves, single-instance lock, rolling JSON logs, redacted diagnostics, `--no-ui` headless checks and a development screenshot flag.
- **Quality gates** — 110 unit/property/GPU tests, `cargo fmt --check`, `cargo clippy -- -D warnings` and a Windows/macOS/Linux GitHub Actions matrix.

![Role picker](docs/screenshots/role-select.png)

## Not implemented yet

These are intentional Phase 3+ items, not hidden stubs:

- macOS ScreenCaptureKit and Linux PipeWire/X11 capture.
- Native-resolution shared-texture capture: WGC frames still cross a 960×540 CPU staging buffer before the GPU upload.
- QUIC transport, mDNS discovery, relay server and reconnection.
- H.264/Opus encode/decode, jitter buffer and A/V clock sync.
- RTMP muxing, fan-out, recording and connection tests.
- macOS/Linux runtime verification, installers, code signing and auto-update.

Compositing is GPU-only, but Windows capture still reads each WGC frame back through a 960×540 staging texture and uploads it once. WGC is update-driven; the lab measured ~40 fps with a synthetic full-screen animation at a 16 ms throttle, so 60 fps is not yet claimed. A real game/video benchmark is part of the next phase.

The **Go Live** and **Sambung ke Host** buttons explain which phase owns the missing behavior. No media is sent anywhere in this build.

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
  core/             config, paths, layout maths, scene model, stats, test pattern
  protocol/         control messages, crypto, media framing, replay window
  storage/          SQLite migrations/queries + OS keychain wrapper
  ui/               egui shell, theme, studio/agent screens, dialogs
docs/               planning baseline + implementation status
assets/             DuoCast icon, bundled fonts and licenses
```

The design follows the planning set's separation: capture → compose → one encode → RTMP fan-out. Windows capture currently uploads one 960×540 frame into the compositor; the GPU then composes the 1920×1080 program texture that the preview reads. Importing the WGC shared texture directly is the remaining Phase 3 performance follow-up. The UI never invents a live state; phases are surfaced in the interface and in [IMPLEMENTATION-STATUS.md](docs/IMPLEMENTATION-STATUS.md).

## Documentation

- [Planning baseline](docs/README.md) — product brief and decisions.
- [Implementation status](docs/IMPLEMENTATION-STATUS.md) — what is proven, what is not, and the next phase.
- [Acceptance criteria](docs/17-ACCEPTANCE-CRITERIA.md) — the v1 finish line.
- [Testing](docs/14-TESTING.md) — harness and lab matrix.
- [Build and release](docs/15-BUILD-AND-RELEASE.md) — signing, installers, relay deployment.

## License / third-party

Product licensing is still an open decision in the planning docs. The current repository is **proprietary placeholder**; it is not an open-source release. FFmpeg is **not linked yet**; the planned build is LGPL (no GPL/x264) with hardware encoders and OpenH264 fallback pending legal review. Inter and JetBrains Mono are bundled under the SIL Open Font License; their license texts are in [assets/licenses](assets/licenses/).
