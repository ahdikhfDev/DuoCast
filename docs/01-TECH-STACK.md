# 01 — Tech Stack

## Required stack

| Layer | Choice | Responsibility |
|---|---|---|
| Language | Rust 2024 edition | Seluruh aplikasi + relay |
| UI | `egui` + `eframe` + `egui_dock` | Panel, dialog, settings, preview kanvas |
| GPU | `wgpu` + `egui-wgpu` paint callback | Komposisi, scaling, preview zero-copy sebisa mungkin |
| Async runtime | `tokio` | Jaringan, timer, channel |
| Transport | `quinn` (QUIC) + `rustls` | Media + kontrol, LAN dan relay |
| Discovery | `mdns-sd` | Iklan Host di LAN |
| Capture Windows | `windows` crate (WGC, DXGI, WASAPI) | Layar, cursor, audio loopback |
| Capture macOS | `objc2`, `block2`, `core-media`, `screen-capture-kit` bindings | Layar + audio sistem (SCK) |
| Capture Linux | `pipewire`, `ashpd` (portal), `x11rb`/XShm | Wayland + X11 |
| Audio | `cpal` + `rubato` + `opus` | Device, resample, encode/decode |
| Video codec | `ffmpeg-next` (FFmpeg LGPL build) | Decode remote, encode H.264, mux RTMP/recording |
| Compositor | `wgpu` custom render graph | Canvas 1920×1080, layout, crop |
| Storage | `rusqlite` (SQLite) | Profil, scene, device, destination, riwayat |
| Secrets | `keyring` | Stream key, password relay |
| Crypto | `x25519-dalek`, `chacha20poly1305`, `ed25519-dalek` | Pairing + enkripsi media E2E |
| Logging | `tracing`, `tracing-subscriber`, `tracing-appender` | Log file + console |
| Config | `serde`, `toml`, `directories` | Config non-rahasia |
| Error | `thiserror` (library), `anyhow` (binary) | Error terstruktur |
| Test | `cargo test`, `insta`, `proptest`, `criterion` | Unit, snapshot, properti, benchmark |
| E2E | `cargo nextest` + harness dua proses + Playwright? | Lihat `14` (tanpa browser) |
| Relay | `tokio` + `quinn` + `axum` (health/metrics) | Room matching, forward opaque |
| Packaging | `cargo-dist` atau `cargo-bundle` + GitHub Actions | MSI/DMG/AppImage |

Versi crate dikunci saat implementasi; jangan menganggap angka versi di dokumen ini final.

## Reference architectures

Riset DeepWiki 8 Desember 2026. Sumber sekunder AI; pola yang diambil, bukan kode. Detail meragukan ditandai **verify during implementation**.

| Repo | DeepWiki | What we took | Adopt / adapt / reject |
|---|---|---|---|
| obsproject/obs-studio | https://deepwiki.com/obsproject/obs-studio | `libobs` memisahkan source, scene compositing, encoder, dan output; encoder dipilih terpisah dari tujuan; recording dan streaming adalah output terpisah; audio punya timestamp/mix sendiri | **Adopt** pemisahan source → compose → encode → output. **Adapt** ke satu canvas dua sumber dan multi-RTMP. **Reject** plugin system, browser source, dan libobs (GPL/complexity) |
| rustdesk/rustdesk | https://deepwiki.com/rustdesk/rustdesk | Capture di `libs/scrap`, service server, transport TCP/KCP/WebRTC, rendezvous + relay fallback, sesi terenkripsi | **Adopt** capture/service split, relay fallback, pairing + E2E. **Reject** remote input, WebRTC, rendezvous kompleks. **Adapt** QUIC + relay sendiri |
| quinn-rs/quinn | https://deepwiki.com/quinn-rs/quinn | Connection → stream/datagram; kontrol reliabel di stream terpisah; congestion control berlaku satu koneksi; datagram tidak retry; 0-RTT ada risiko replay | **Adopt** QUIC + kontrol stream terpisah. **Adapt** media datagrams + fragmentasi. **Reject** 0-RTT untuk operasi sensitif |

**Yang tidak diambil:** libobs, plugin ABI, WebRTC/SFU, TURN, rendezvous server publik, remote control, dan cloud recording. Untuk dua mesin, semuanya menambah permukaan bug.

## Architecture decision

```mermaid
flowchart LR
    subgraph Laptop["Agent (laptop)"]
        LC[Screen capture] --> LE[H.264 encoder]
        LA[System audio] --> LO[Opus encoder]
        LE --> LT[QUIC sender]
        LO --> LT
    end

    subgraph Net["Jaringan"]
        LAN[(LAN direct<br/>mDNS + QUIC)]
        RELAY[(Relay VPS<br/>QUIC room)]
    end

    subgraph PC["Host (PC)"]
        HT[QUIC receiver] --> HD[H.264 decoder]
        HD --> COMP[wgpu compositor<br/>canvas 1920x1080]
        HC[Host screen capture] --> COMP
        HA[Host mic + system audio] --> MIX[Audio mixer]
        HD --> MIX
        COMP --> ENC[H.264/AAC encoder]
        MIX --> ENC
        ENC --> FAN[RTMP fan-out x3]
        ENC --> REC[Local recorder]
        COMP --> PREVIEW[Preview UI]
    end

    LT --> LAN --> HT
    LT --> RELAY --> HT
    FAN --> YT[YouTube]
    FAN --> TW[Twitch]
    FAN --> CUSTOM[Custom RTMP]
```

**Why this shape:**

- Host mengapit semua komponen mahal (decode, compose, encode) sehingga Agent cukup capture + encode ringan.
- Satu encoder output memberi kualitas dan timestamp yang sama ke semua tujuan.
- QUIC memberi multiplexing, TLS 1.3, dan datagram tanpa membangun WebRTC.
- Relay hanya meneruskan paket terenkripsi; tidak menyimpan atau mendekode media.
- `wgpu` dipakai untuk komposisi dan preview, bukan UI, agar jalur video tetap GPU.
- SQLite lokal cukup untuk profil; tidak ada akun/cloud.

## Why egui instead of Tauri

- Preview video 60fps butuh akses tekstur GPU; webview menyulitkan embedding dua video native.
- Satu bahasa (Rust) untuk UI + pipeline mengurangi batas FFI.
- `egui` cepat untuk tool teknis dan punya docking/panel.
- Konsekuensi: UI kurang "polished" dibanding web; diterima untuk utility desktop. Jika kelak butuh UI mewah, port UI ke Tauri tanpa mengubah core pipeline.

## Project layout

```text
duocast/
├─ Cargo.toml                     # workspace
├─ apps/
│  ├─ duocast/                    # binary Host + Agent (mode via flag)
│  │  ├─ src/main.rs
│  │  └─ src/cli.rs
│  └─ relay/                      # binary relay
│     └─ src/main.rs
├─ crates/
│  ├─ core/                       # config, IDs, scene model, clock, errors
│  ├─ protocol/                   # message types, framing, versioning
│  ├─ capture/                    # platform capture traits + impl
│  ├─ audio/                      # devices, loopback, resample, opus
│  ├─ transport/                  # quinn, pairing, relay client, crypto
│  ├─ compositor/                 # wgpu render graph, layouts
│  ├─ codec/                      # ffmpeg decode/encode wrappers
│  ├─ output/                     # RTMP fan-out, recorder, reconnect
│  ├─ ui/                         # egui screens, widgets, theme
│  └─ storage/                    # sqlite, profiles, keychain
├─ assets/                        # ikon, font, preset layout
├─ tests/                         # harness dua proses, network sim
├─ scripts/                       # build installer, sign, notarize
└─ .github/workflows/
```

## Development commands (target)

```bash
cargo run -p duocast -- --mode host
cargo run -p duocast -- --mode agent
cargo run -p duocast-relay
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo nextest run --workspace
cargo build --release
cargo bench -p compositor
```

## Platform matrix

| Platform | Capture | Audio loopback | Encoder HW | Status target |
|---|---|---|---|---|
| Windows 10/11 | WGC + DXGI fallback | WASAPI loopback | NVENC/AMF/QSV | Primary |
| macOS 13+ | ScreenCaptureKit | SCK audio / CoreAudio | VideoToolbox | Secondary |
| Linux Wayland | PipeWire portal | PipeWire monitor | VAAPI/NVENC | Secondary, best effort |
| Linux X11 | XShm/XComposite | PulseAudio monitor | VAAPI/NVENC | Secondary |

## Licensing and distribution constraints

- FFmpeg harus dibangun **LGPL** tanpa `--enable-gpl` dan tanpa `libx264` agar binary closed-source aman. **Verify with legal before release.**
- Encoder hardware (NVENC/AMF/QSV/VideoToolbox) tidak terkena GPL komponen FFmpeg.
- Fallback software: OpenH264 (BSD, Cisco) dengan pertimbangan royalti AVC; jangan menganggap gratis untuk komersial tanpa review.
- AAC encoder FFmpeg native (LGPL) dipakai untuk output RTMP; Opus untuk transport.
- Jika proyek open-source GPL, batasan berubah; keputusan lisensi produk ada di README open questions.
