# DuoCast — Implementation Status

**Baseline:** Phase 0–1 (2026-12-09)
**Build verified:** Windows 11 x86_64, Rust 1.100.1, GNU/MinGW local toolchain
**Scope:** foundation only. No screen capture, transport, codec or RTMP output is implemented yet.

This report follows `16-IMPLEMENTATION-ROADMAP.md` and the Definition of Done in `17-ACCEPTANCE-CRITERIA.md`. It is intentionally conservative: a capability is listed as done only when there is a reproducible command or a captured window.

## Phase 0 — Repository safety

| Item | Status | Evidence |
|---|---|---|
| Planning docs preserved under `docs/` | Done | 18 Markdown files imported unchanged from the attached baseline |
| `.gitignore`, `rust-toolchain.toml`, workspace Cargo | Done | `Cargo.toml`, `.gitignore` |
| Workspace crates and binaries | Done | `apps/duocast`, `apps/relay`, `crates/{core,protocol,storage,ui}` |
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

### Verification commands

```bash
cargo +stable-x86_64-pc-windows-gnu fmt --all -- --check
cargo +stable-x86_64-pc-windows-gnu clippy --workspace --all-targets -- -D warnings
cargo +stable-x86_64-pc-windows-gnu test --workspace
cargo +stable-x86_64-pc-windows-gnu run -p duocast -- --no-ui --data-dir ./tmp/duocast-check
```

On this machine the GNU toolchain override is required because `rust-toolchain.toml` resolves `stable` to the host MSVC toolchain and Visual Studio Build Tools are absent. CI uses MSVC.

### Test result at baseline

```text
duocast        3 passed
duocast-core   56 passed
duocast-protocol 30 passed
duocast-storage 11 passed
total          100 passed, 0 failed
```

`cargo clippy --workspace --all-targets -- -D warnings` and `cargo fmt --all -- --check` pass.

### UI screenshots (self-captured, 125% DPI window)

- [Host studio](screenshots/host.png)
- [Agent share](screenshots/agent.png)
- [Role picker](screenshots/role-select.png)
- [Settings](screenshots/settings.png)
- [Diagnostics](screenshots/diagnostics.png)

## What is deliberately not done

| Area | State | Owner phase |
|---|---|---|
| Windows WGC/DXGI capture, WASAPI loopback | Not started | Phase 2 |
| macOS ScreenCaptureKit / Linux PipeWire/X11 | Not started | Phase 8 |
| wgpu render graph / program texture | Not started (egui vector preview only) | Phase 3 |
| QUIC server/client, mDNS, pairing approval | Not started | Phase 4 |
| Opus transport, jitter buffer, clock sync, mixer DSP | UI scaffolding only | Phase 5 |
| H.264/AAC encode, RTMP fan-out, recording | UI scaffolding only | Phase 6 |
| Relay rooms / forwarding | Skeleton refuses to run; health-check only | Phase 7 |
| Installers, signing, notarization, auto-update | Not started | Phase 9 |

The app labels these boundaries. **Go Live** explains that encoder/RTMP are Phase 6; **Sambung ke Host** explains that pairing/transport are Phase 4. The test pattern is a deterministic preview source, not a capture claim.

## Risks / decisions to revisit

1. **egui 0.38 API** — panels now render inside the root `Ui`; the shell was adapted and visually verified, but future egui upgrades may touch layout APIs.
2. **MSVC vs GNU** — local builds use MinGW because no Visual Studio C++ tools are installed. The product target remains MSVC in CI; a CI run is required before calling the build portable.
3. **FFmpeg licensing** — no FFmpeg is linked yet. The planned LGPL-only build, hardware encoders and OpenH264 fallback still need legal and distribution review (docs `01`, `15`).
4. **Keychain runtime** — the `keyring` wrapper compiles and validation is covered; Windows Credential Manager behavior was not exercised with a real stream key in automated tests to avoid writing to the developer's keychain.
5. **DPI/window size** — the shell was captured at 1100×660 logical on a 125%-scaled 1440×900 display. The planned 1280×800 layout and 1024×700 minimum still need a dedicated layout test on 1080p/100%.
6. **UI preview vs compositor** — the canvas uses egui vector drawing for Phase 1. It must be replaced by the wgpu program texture in Phase 3 before any quality/latency claim.

## Next phase — Phase 2 (suggested)

1. Windows Graphics Capture for monitor/window + DXGI fallback.
2. WASAPI mic + system loopback, device hotplug.
3. Frame pool + timestamps; show real capture in the existing canvas.
4. Permission/error banners wired to the existing error catalogue.
5. Add capture integration tests with a synthetic surface and keep the test-pattern path for CI.

**Do not** mark Phase 2 complete without a real Windows capture test, audio meter movement and a permission-revocation test on this machine.
