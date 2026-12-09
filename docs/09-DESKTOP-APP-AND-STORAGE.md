# 09 — Desktop App, State & Local Storage

## Binary and modes

Satu binary `duocast` dengan flag:

```bash
duocast --mode host
duocast --mode agent
duocast --mode agent --code 123456
duocast --diagnostics
```

- Default tanpa flag: layar pemilihan peran.
- Single instance per mode: lock file + fokus jendela yang sudah ada (bukan membuka dua studio).
- Host dan Agent **boleh** berjalan di mesin yang sama untuk testing (port dan storage dipisah dengan `--dev-instance`).

## Application state

```text
AppState:
  Idle → PermissionSetup → Ready → Pairing → Connected → Live
                                  ↘ Reconnecting
  Live → Stopping → Ready
  Any → Error (dengan recovery)
```

- State disimpan di memori + snapshot ringan ke SQLite setiap 5 detik (scene, output config tanpa key, live flag).
- Saat crash saat live, buka dengan dialog "Sesi terakhir berakhir tidak normal"; tawarkan pulihkan scene, **tidak** auto go live.
- State machine tidak boleh memiliki dua transisi bersamaan; semua aksi lewat command queue tunggal.

## Local storage

**Lokasi config:**

| OS | Path |
|---|---|
| Windows | `%APPDATA%\DuoCast\` |
| macOS | `~/Library/Application Support/DuoCast/` |
| Linux | `~/.config/duocast/` |

File:

- `config.toml` — preferensi non-rahasia (UI scale, bahasa, paths, relay URL default).
- `duocast.db` — SQLite profil/scene/destination/device/session.
- `logs/duocast-YYYY-MM-DD.log` — tracing, rotasi 7 hari.
- `crash/` — dump ringan bila diaktifkan.

**Keychain** (`keyring` crate): stream keys, relay token, optional proxy password. Nama key: `duocast/<profileId>/<destinationId>`.

## SQLite schema (local)

```sql
profiles(id, name, mode, created_at, updated_at)
scenes(id, profile_id, name, layout_preset, canvas_w, canvas_h, updated_at)
scene_items(id, scene_id, source_id, x, y, w, h, crop_l, crop_t, crop_r, crop_b, fit, z, rotation)
sources(id, profile_id, kind, name, monitor_id, audio_device_id, config_json)
destinations(id, profile_id, name, platform, rtmp_url, enabled, created_at)
devices(id, device_id, name, platform, fingerprint, trusted_at, last_seen_at)
sessions(id, profile_id, started_at, ended_at, duration_s, avg_fps, avg_bitrate, dropped_frames, output_errors)
session_events(id, session_id, ts, level, code, message)
settings(key, value, updated_at)
schema_migrations(version, applied_at)
```

Aturan:

- Stream key **tidak** ada di SQLite; hanya referensi keychain.
- `devices.fingerprint` menyimpan SHA-256 sertifikat TLS Host (key `device_id` = `IP:port`); ini bukan secret dan dipakai untuk pinning saat reconnect.
- `config_json` tidak boleh memuat token; validasi schema saat load.
- Migrasi versi dengan tabel `schema_migrations`; backup DB sebelum migrasi.
- Jangan menyimpan frame, audio, atau isi layar.

## Settings

| Setting | Default |
|---|---|
| Bahasa | Indonesia |
| UI scale | 1.0 |
| Theme | Dark (light fase 2) |
| Relay URL | `https://relay.duocast.example` |
| LAN port | 47800 / auto |
| Canvas | 1920×1080 |
| FPS | 60 LAN, 30 internet |
| Bitrate | 6000 kbps |
| Encoder | Auto |
| Audio device | default |
| Recording path | Videos/DuoCast |
| Start minimized | false |
| Telemetry | off (tidak ada di MVP) |
| Auto-update | tanya dulu |

## Tray and background

- Menutup jendela saat live → minimize ke tray, stream tetap; dialog konfirmasi hanya untuk "Keluar".
- Tray menu: Show, Go Live/Stop, Mute mic, Quit.
- Indikator tray merah saat live.
- Jangan berjalan di background tanpa indikator.

## Hotkeys

- Global hotkey hanya untuk Go Live/Stop dan mute (butuh izin OS).
- Hotkey lokal saat jendela fokus untuk layout.
- Konflik hotkey ditolak; pengguna memilih kombinasi lain.
- macOS butuh Accessibility permission untuk global hotkey; jelaskan.

## Logging and diagnostics

- `tracing` level info; debug hanya diaktifkan lewat Diagnostics.
- Log memuat: versi, OS, GPU, encoder, event koneksi, error code. Tidak memuat stream key, frame, audio, atau isi layar.
- Diagnostics screen: pilih komponen, salin laporan (redacted) ke clipboard.
- Crash dump opt-in; tidak dikirim otomatis.

## Updates

- Update manual/notifikasi; tidak auto-install diam-diam.
- Manifest update ditandatangani; aplikasi memverifikasi signature + HTTPS.
- Sebelum update, cek tidak sedang live; jika live, tunda.
- Rollback: installer versi sebelumnya tersedia; config tetap kompatibel (migrasi mundur tidak dijamin, backup dulu).

## File paths and permissions

- Jangan menulis ke folder instalasi; gunakan AppData/Application Support.
- Rekaman default di folder Videos pengguna; minta izin jika folder tidak bisa ditulis.
- Log rotation 7 hari; hapus crash dump > 30 hari.
- Jangan menyimpan capture frame ke disk kecuali rekaman yang diminta.

## CLI (untuk testing/dukungan)

```bash
duocast --mode host --room-code 123456 --no-ui
duocast --mode agent --code 123456 --monitor 2
duocast --diagnostics --export report.zip
duocast --version
```

- `--no-ui` hanya untuk harness test/CI, bukan fitur pengguna.
- Jangan mencetak stream key di CLI/log.

## Acceptance

- [ ] Dua instance mode berbeda bisa jalan bersamaan di satu mesin untuk test.
- [ ] Single instance mencegah dua studio.
- [ ] Config rusak tidak membuat aplikasi crash; fallback ke default + backup.
- [ ] Stream key hanya di keychain, tidak di SQLite/TOML.
- [ ] Crash saat live tidak menghapus scene; tawarkan pemulihan.
- [ ] Log tidak memuat data layar/audio/key.
