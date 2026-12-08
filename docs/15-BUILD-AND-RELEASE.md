# 15 — Build, Release & Deployment

## Targets

| Platform | Arsitektur | Artefak |
|---|---|---|
| Windows 10/11 | x86_64 | `.msi` + portable `.zip` |
| macOS 13+ | universal (arm64 + x86_64) | `.dmg` + `.app` |
| Linux | x86_64 | `.AppImage` + `.deb` |
| Relay | x86_64 Linux | binary + systemd unit |

MVP tidak membangun ARM Windows/Linux; Apple Silicon tercakup di universal macOS.

## Build

```bash
cargo build --release --workspace
cargo dist build          # atau cargo-bundle + scripts
```

- Binary utama `duocast`; relay `duocast-relay`.
- FFmpeg **shared libraries** dibundel di folder app; jangan mengandalkan FFmpeg sistem (versi berbeda).
- Build FFmpeg LGPL tanpa GPL; simpan `LICENSE` + `COPYING.LGPL` + daftar komponen di `THIRD_PARTY_NOTICES`.
- OpenH264 dibundel dengan lisensi Cisco; verifikasi kewajiban atribusi.
- Runtime VC++/MSVC di Windows: static CRT atau bundel redistributable sesuai lisensi.
- Ikon, font, dan aset di `assets/`; tidak ada download saat runtime.

## CI matrix

```yaml
strategy:
  matrix:
    include:
      - os: windows-2022
        target: x86_64-pc-windows-msvc
      - os: macos-14
        target: universal-apple-darwin
      - os: ubuntu-24.04
        target: x86_64-unknown-linux-gnu
steps:
  - checkout
  - install Rust + cargo-nextest
  - cache cargo
  - fmt + clippy + test
  - build release
  - package + sign
  - upload artifacts
```

- Build macOS universal dengan dua target lalu `lipo`.
- Linux AppImage memakai `linuxdeploy` atau `appimagetool`.
- Simpan checksum SHA-256 per artefak.

## Code signing

**Windows:**

- Code signing certificate (EV atau OV + reputation) atau Azure Trusted Signing.
- Tanda tangani `.exe`, `.msi`, dan uninstaller.
- Timestamp server agar signature tetap valid.

**macOS:**

- Developer ID Application certificate.
- Hardened runtime + entitlements: screen capture, microphone, network client.
- Notarisasi via `notarytool`; staple tiket ke `.app`/`.dmg`.
- Uji di mesin baru: Gatekeeper harus membuka tanpa bypass.

**Linux:**

- AppImage checksum + signature (minisign/GPG); `.deb` signed repository bila mendistribusikan via apt.

## Auto-update

- Manifest JSON di HTTPS: `version`, `platform`, `url`, `sha256`, `signature`, `notes`, `minVersion`.
- Aplikasi memverifikasi signature (Ed25519 public key di binary) + hash sebelum install.
- Update tidak auto-install saat live; tawarkan setelah stop.
- Rollback: simpan installer versi sebelumnya; config migration harus kompatibel atau backup.
- Channel `stable` dan `beta`; default stable.

## Release checklist

- [ ] Semua quality gate `14` hijau.
- [ ] Uji installer di mesin bersih (tanpa Rust/FFmpeg).
- [ ] Windows SmartScreen tidak memblokir (reputation/signing).
- [ ] macOS Gatekeeper/notarisasi lulus.
- [ ] AppImage berjalan di Ubuntu 24.04 + Fedora.
- [ ] Capture + audio + stream 10 menit di tiap OS.
- [ ] Relay production sehat; room creation/join diuji.
- [ ] Lisensi FFmpeg/OpenH264 ditinjau.
- [ ] Changelog + known issues.
- [ ] Checksum + signature dipublikasikan.
- [ ] Rollback artifact tersedia.

## Relay deployment

- VPS Ubuntu 24.04, 2 vCPU/2GB, UDP 443.
- systemd unit `duocast-relay`; restart otomatis.
- Caddy untuk `https://relay.../rooms` + `/health`.
- Firewall UDP/TCP 443; SSH terbatas.
- Metrics + alert (room count, bandwidth, join failure).
- Deploy relay lebih dulu dari app versi baru jika protokol berubah; relay harus meneruskan versi lama selama transisi.

## Versioning

- Semver `MAJOR.MINOR.PATCH`.
- `MAJOR`: protokol/format config breaking.
- `MINOR`: fitur kompatibel.
- `PATCH`: bugfix.
- Host dan Agent harus mendukung `protoVersion` yang sama; UI menyarankan update jika beda.

## Crash reporting

- Opt-in saat first run; default off.
- Jika aktif: kirim stack trace + versi + OS + GPU, **tanpa** frame/audio/key.
- Endpoint menerima dan menyimpan 30 hari; hapus otomatis.
- Jangan mengirim saat live.

## Rollback

1. Hentikan distribusi manifest versi baru.
2. Publikasikan versi sebelumnya di manifest.
3. Pengguna dapat memilih "Downgrade" di About (jika config kompatibel).
4. Jika config tidak kompatibel, backup + reset; beri tahu.
5. Relay tetap kompatibel dengan versi lama selama masa transisi.

## Cost and capacity

- Relay bandwidth adalah biaya utama; lihat `10`.
- Build/sign macOS butuh akun Apple Developer (biaya tahunan).
- Code signing Windows butuh sertifikat (biaya tahunan) atau layanan signing.
- Tidak ada server aplikasi selain relay dan update manifest.
