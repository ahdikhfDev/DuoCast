# DuoCast — Implementation Status

**Baseline:** Phase 0–2 (2026-12-09)
**Build verified:** Windows 11 x86_64, Rust 1.100.1, GNU/MinGW local toolchain
**Scope:** Windows screen/audio capture, live preview and live meters. Transport, codecs and RTMP output are still future phases.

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
| Scene/layout foundation | Done (UI preview only) | five presets, contain/cover/crop maths, drag/resize/snap; no wgpu compositor yet |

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

### Verification commands

```bash
cargo +stable-x86_64-pc-windows-gnu fmt --all -- --check
cargo +stable-x86_64-pc-windows-gnu clippy --workspace --all-targets -- -D warnings
cargo +stable-x86_64-pc-windows-gnu test --workspace
cargo +stable-x86_64-pc-windows-gnu run -p duocast -- --no-ui --data-dir ./tmp/duocast-check
cargo +stable-x86_64-pc-windows-gnu run -p duocast -- --capture-test
```

On this machine the GNU toolchain override is required because `rust-toolchain.toml` resolves `stable` to the host MSVC toolchain and Visual Studio Build Tools are absent. CI uses MSVC.

### Test result at baseline

```text
duocast          3 passed
duocast-capture  4 passed
duocast-core    56 passed
duocast-protocol 30 passed
duocast-storage 11 passed
total           104 passed, 0 failed
```

`cargo clippy --workspace --all-targets -- -D warnings` and `cargo fmt --all -- --check` pass.

### UI screenshots (self-captured)

- [Host studio with live capture](screenshots/host-live.png)
- [Captured frame (PNG evidence)](screenshots/capture-frame.png)
- [Agent share](screenshots/agent.png)
- [Role picker](screenshots/role-select.png)
- [Settings](screenshots/settings.png)
- [Diagnostics](screenshots/diagnostics.png)

## What is deliberately not done

| Area | State | Owner phase |
|---|---|---|
| macOS ScreenCaptureKit / Linux PipeWire/X11 | Not started | Phase 8 |
| wgpu render graph / program texture | Not started (egui vector preview + captured texture) | Phase 3 |
| Full-resolution GPU capture path | Not started; preview uses staging readback at 960×540 | Phase 3 |
| QUIC server/client, mDNS, pairing approval | Not started | Phase 4 |
| Opus transport, jitter buffer, clock sync, mixer DSP | Capture levels only; no encoded media or mix | Phase 5 |
| H.264/AAC encode, RTMP fan-out, recording | UI scaffolding only | Phase 6 |
| Relay rooms / forwarding | Skeleton refuses to run; health-check only | Phase 7 |
| Installers, signing, notarization, auto-update | Not started | Phase 9 |

The app labels these boundaries. **Go Live** explains that encoder/RTMP are Phase 6; **Sambung ke Host** explains that pairing/transport are Phase 4. The test pattern remains the deterministic fallback when capture is off.

## Risks / decisions to revisit

1. **Frame rate** — WGC is update-driven. A static desktop produced ~18 frames/s; a synthetic full-screen animation with a 16 ms throttle produced ~40 frames/s. Staging copy takes 2–4 ms. Do not claim 1080p60 capture until a real game/video benchmark is recorded.
2. **Staging readback** — the preview is downscaled to 960×540 and copied through a staging texture. Phase 3 must share the program texture with wgpu/encoder to avoid CPU readback.
3. **DPI awareness** — the CLI now sets per-monitor DPI awareness before enumerating monitors; the eframe process is already aware. Verify mixed-DPI multi-monitor behavior later.
4. **Permission revocation** — a stalled stream is surfaced, but forcing Windows capture permission revocation and monitor hotplug needs a manual test.
5. **Audio format** — the meter parser handles 16/24-bit PCM and 32-bit float mix formats. WASAPI mix format is normally float; unusual devices still need testing.
6. **MSVC vs GNU** — local builds use MinGW because no Visual Studio C++ tools are installed. CI must prove the MSVC build before calling the build portable.
7. **FFmpeg licensing** — no FFmpeg is linked yet. The planned LGPL-only build, hardware encoders and OpenH264 fallback still need legal and distribution review (docs `01`, `15`).
8. **Keychain runtime** — wrapper validation is covered; Windows Credential Manager was not exercised with a real stream key in automated tests.

## Next phase — Phase 3 (suggested)

1. Replace staging readback with a wgpu program texture; composite captured textures on the GPU.
2. Program canvas at 1920×1080/60 fps, preview zero-copy where possible.
3. Add dynamic-content capture benchmark (game/video) to prove frame rate and GPU budget.
4. Add monitor hotplug/source-lost recovery while the output stays alive.
5. Keep the test-pattern and WASAPI paths for deterministic CI.
