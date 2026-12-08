# DuoCast — Implementation Status

**Baseline:** Phase 0–3 (2026-12-09)
**Build verified:** Windows 11 x86_64, Rust 1.100.1, GNU/MinGW local toolchain
**Scope:** Windows screen/audio capture, GPU-composited program canvas, live preview and live meters. Transport, codecs and RTMP output are still future phases.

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
```

On this machine the GNU toolchain override is required because `rust-toolchain.toml` resolves `stable` to the host MSVC toolchain and Visual Studio Build Tools are absent. CI uses MSVC.

### Test result at Phase 3

```text
duocast             3 passed
duocast-capture     5 passed
duocast-compositor  7 passed (4 of them read pixels back from a real GPU)
duocast-core       56 passed
duocast-protocol   30 passed
duocast-storage    11 passed
total             112 passed, 0 failed
```

`cargo clippy --workspace --all-targets -- -D warnings` and `cargo fmt --all -- --check` pass.

### UI screenshots (self-captured)

- [Host studio with live GPU capture](screenshots/host-live.png)
- [Zero-copy composited frame (PNG evidence)](screenshots/shared-frame.png)
- [Captured frame (CPU fallback)](screenshots/capture-frame.png)
- [Agent share with shared-texture source card](screenshots/agent.png)
- [Role picker](screenshots/role-select.png)
- [Settings](screenshots/settings.png)
- [Diagnostics](screenshots/diagnostics.png)

## What is deliberately not done

| Area | State | Owner phase |
|---|---|---|
| macOS ScreenCaptureKit / Linux PipeWire/X11 | Not started | Phase 8 |
| Shared-texture import on DX12/non-Vulkan | Only the Vulkan D3D11 import is implemented; other backends use the 960×540 CPU path | Phase 3 follow-up |
| Adapter LUID matching | `PowerPreference::LowPower` is a heuristic; mismatched wgpu/WGC adapters fall back to CPU | Phase 3 follow-up |
| Window capture / DXGI fallback | Monitor WGC only, unchanged from Phase 2 | Phase 2/4 follow-up |
| QUIC server/client, mDNS, pairing approval | Not started | Phase 4 |
| Opus transport, jitter buffer, clock sync, mixer DSP | Capture levels only; no encoded media or mix | Phase 5 |
| H.264/AAC encode, RTMP fan-out, recording | UI scaffolding only | Phase 6 |
| Relay rooms / forwarding | Skeleton refuses to run; health-check only | Phase 7 |
| Installers, signing, notarization, auto-update | Not started | Phase 9 |

The app labels these boundaries. **Go Live** explains that encoder/RTMP are Phase 6; **Sambung ke Host** explains that pairing/transport are Phase 4. The test pattern remains the deterministic fallback when capture is off.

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

## Next phase — Phase 4 (transport)

1. Start Phase 4: QUIC server/client, mDNS discovery, pairing approval and relay health.
2. Add monitor hotplug/source-lost recovery while the output stays alive.
3. Keep the test-pattern and WASAPI paths for deterministic CI.
4. Optional Phase 3 follow-up: match the Vulkan and D3D11 adapters by LUID and/or add a DX12 import so zero-copy is not Vulkan-only.
5. Optional Phase 3 follow-up: record a real game/video benchmark before making a 1080p60 claim.
