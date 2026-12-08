# 12 — Security & Privacy

## Baseline

Aplikasi melihat seluruh layar dan audio pengguna. Kepercayaan adalah fitur utama: capture harus disetujui, terlihat, terenkripsi, dan berhenti saat diminta.

## Capture consent

- Agent tidak pernah mengirim layar sebelum Host menyetujui dan Agent menekan "Mulai berbagi".
- Indikator merah permanen di Agent + tray selama capture aktif.
- Agent bisa berhenti kapan saja; Host tidak bisa memaksa melanjutkan.
- Izin OS (screen recording/microphone) diminta saat dibutuhkan, bukan saat install.
- Jangan menangkap layar sebelum preview lokal ditampilkan ke pengguna.

## Encryption

- QUIC TLS 1.3 untuk semua koneksi (LAN dan relay).
- E2E tambahan: X25519 + HKDF + ChaCha20-Poly1305 untuk kontrol dan media.
- Relay hanya meneruskan ciphertext; tidak memegang `mediaKey`.
- Stream key RTMP disimpan di OS keychain; tidak pernah di config, log, atau UI penuh (mask).
- Sertifikat self-signed untuk LAN di-pin per device; jangan menerima sertifikat berubah tanpa persetujuan ulang.
- SAS 6 karakter ditampilkan untuk verifikasi opsional; jika pengguna membandingkan dan beda, sesi harus ditolak.

## Pairing threats

| Ancaman | Mitigasi |
|---|---|
| Kode ditebak | 6 digit + expiry 10 menit + rate limit 5×/10 menit + approval Host |
| Host palsu di LAN | Nama Host + fingerprint + approval; mDNS bukan autentikasi |
| MITM | TLS pin + X25519 + SAS; relay tidak bisa menyisipkan |
| Replay handshake | Nonce acak + sequence window + TLS |
| Room hijack | Token 32 byte; room sekali pakai |
| Agent berbahaya | Host melihat device + harus approve; tidak ada auto-approve publik |
| Relay jahat | E2E; relay hanya melihat metadata |
| Keychain dicuri | OS keychain + akses user; tidak ada plaintext |

## Stream keys and secrets

- Simpan di `keyring`; nama unik per profil/destination.
- Jangan menampilkan key penuh setelah disimpan; tampilkan 4 karakter terakhir.
- Jangan kirim key ke relay atau log.
- Tes koneksi tidak boleh mencetak URL/key di log.
- Rotasi key = edit destination, simpan baru, hapus lama.

## Local security

- Config/DB permission user-only (`0600`/`0700`).
- Jangan menulis rekaman/log ke folder world-readable.
- Log redaksi: token, key, password, IP penuh (hash/truncate).
- Crash dump opt-in; tidak memuat frame/audio.
- Update ditandatangani; verifikasi signature + HTTPS sebelum install.
- Installer Windows ditandatangani; macOS notarized + hardened runtime; Linux AppImage dengan signature/checksum.

## OS permissions

| OS | Permission | Catatan |
|---|---|---|
| Windows | Microphone, firewall UDP | Screen capture tidak butuh izin khusus |
| macOS | Screen Recording, Microphone, Local Network, Accessibility (hotkey) | Butuh restart setelah izin layar |
| Linux | Portal ScreenCast, Mic | Wayland bisa mencabut per sesi |

- Jelaskan mengapa izin dibutuhkan; tautan langsung ke setting.
- Jika izin dicabut saat live, hentikan capture dan tampilkan banner; jangan crash.
- Jangan meminta izin yang tidak dipakai.

## Relay privacy

- Relay menyimpan metadata room in-memory: IP, waktu, byte count, device name? **Keputusan:** device name tidak dikirim ke relay; hanya room/role.
- Tidak ada media, frame, audio, atau file yang disimpan.
- Log retensi 7 hari, IP disamarkan.
- Kebijakan privasi menjelaskan relay dan batasannya.
- Telemetry aplikasi: tidak ada di MVP.

## Screen content privacy

- Konten DRM/protected bisa hitam; jangan mencoba bypass.
- Jangan mengunggah frame ke cloud/AI.
- Rekaman hanya ke disk lokal yang dipilih pengguna.
- Notifikasi saat capture dimulai dan saat berhenti.
- Jika Host meminta source saat Agent mengunci layar, tampilkan layar kunci; jangan menembus.

## Update and supply chain

- Dependency pin + `cargo audit` di CI.
- Build reproducible sedapat mungkin; artefak ditandatangani.
- Update manifest: versi, hash, signature, URL HTTPS.
- Tolak update jika signature/hash tidak cocok.
- Jangan auto-install saat live.
- Review lisensi FFmpeg/OpenH264 sebelum distribusi.

## Threat model

| Ancaman | Dampak | Mitigasi |
|---|---|---|
| Screen capture tanpa izin | Privasi bocor | Approval + indikator + stop |
| Relay membaca layar | Kebocoran | E2E encryption |
| Stream key dicuri | Siaran dibajak | Keychain + redaksi + mask |
| Kode pairing ditebak | Agent jahat masuk | Expiry + rate limit + approval |
| MITM di LAN | Sesi disadap | TLS pin + X25519 + SAS |
| Rekaman bocor | Data sensitif | Folder user + permission |
| Update palsu | RCE | Signature + HTTPS + hash |
| Malicious dependency | RCE | `cargo audit`, lockfile, review |
| Config manipulation | Arah capture salah | Validasi schema + approval |
| Disk penuh | Rekaman rusak | Cek ruang + MKV |
| GPU driver exploit | Crash/RCE | Update driver; sandbox proses capture (fase 2) |

## Incident response

1. Hentikan sesi live dan capture.
2. Rotasi stream key/relay token jika dicurigai.
3. Simpan log (redacted) + versi aplikasi.
4. Identifikasi apakah media pernah dikirim ke relay/host yang salah.
5. Rilis patch + notifikasi pengguna jika perlu.
6. Perbarui dokumentasi dan test.

## Acceptance

- [ ] Tidak ada capture sebelum approval + tombol mulai.
- [ ] Indikator capture selalu terlihat selama aktif.
- [ ] Media terenkripsi E2E; relay tidak bisa decode (uji dengan relay debug).
- [ ] Kode salah 5× diblokir.
- [ ] Stream key tidak muncul di log/TOML/SQLite.
- [ ] Update tanpa signature ditolak.
- [ ] Izin dicabut saat live menghentikan capture dengan pesan jelas.
- [ ] Installer ditandatangani di ketiga OS.
