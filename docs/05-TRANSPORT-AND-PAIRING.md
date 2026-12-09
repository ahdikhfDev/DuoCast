# 05 — Transport & Pairing

## Goal

Mengirim video/audio laptop ke Host dengan aman, urutan yang jelas, dan latency yang bisa diprediksi — di LAN maupun lewat relay internet — tanpa port forwarding.

## Topology

| Mode | Jalur | Kapan |
|---|---|---|
| LAN | Agent → Host langsung via UDP QUIC | Kedua perangkat di subnet yang sama, mDNS menemukan Host |
| Internet | Agent → Relay → Host | Berbeda jaringan/NAT, atau LAN gagal |
| Loopback | Agent dan Host di mesin yang sama | Testing/development |

Host tidak membuka port publik untuk mode internet; kedua sisi melakukan outbound QUIC ke relay.

## Discovery (LAN)

- Host mengiklankan `_duocast._udp.local` via mDNS: `roomId`, `port`, `protoVersion`, `hostName`.
- Agent browse 3 detik; daftar Host ditampilkan.
- Jika mDNS diblokir (Wi-Fi publik, VLAN), pengguna memasukkan `IP:port` manual atau memakai relay.
- Host hanya menerima IP privat/RFC1918 di mode LAN; IP publik diarahkan ke relay.

## Pairing

1. Host membuat `roomId` (12 karakter) + `pairCode` (6 digit) + `roomToken` (32 byte), berlaku 10 menit.
2. Host menampilkan kode/QR (`duocast://join?code=...&room=...&relay=...`).
3. Agent mengirim `hello` berisi `roomId`, device name, platform, public key X25519, protocol version.
4. Host memverifikasi room, menampilkan approval (nama + fingerprint 4 karakter).
5. Host menyetujui → mengirim public key + SAS (6 karakter dari hash kedua key).
6. Kedua sisi menghitung shared secret X25519 → HKDF → dua kunci: `controlKey`, `mediaKey`.
7. Semua pesan kontrol dan media dienkripsi AEAD ChaCha20-Poly1305 dengan nonce sequence + direction.
8. SAS ditampilkan di kedua sisi; pengguna boleh membandingkan (opsional; tidak wajib).

Aturan:

- Approval Host adalah gerbang utama; `pairCode` hanya untuk menemukan room.
- Salah kode 5× / 10 menit → blokir IP sementara.
- Kode kedaluwarsa setelah 10 menit atau setelah paired.
- Device yang pernah disetujui bisa "trusted" untuk reconnect tanpa dialog selama Host masih hidup; kode baru/Host restart membatalkan token.
- Jangan pernah menerima capture tanpa indikator di Agent.

### Status implementasi Phase 4 (core)

- `crates/transport` sudah menjalankan QUIC (`quinn`, TLS 1.3, ALPN `duocast/2`), room code + approval, X25519 → HKDF → ChaCha20-Poly1305, control terenkripsi, satu uni stream per frame video dan datagram Opus untuk audio.
- `crates/session` menyambungkan transport ke UI: Host mendengarkan di UDP 47800, Agent connect dengan `IP:port` + 6 digit, Host menampilkan device/SAS untuk Setujui/Tolak.
- Jalur preview sudah hidup: capture CPU Agent → OpenH264 15 fps (4 Mbps, screen content) → QUIC → Host decode → source laptop di compositor. Screenshot: [host-linked.png](screenshots/host-linked.png), [agent-linked.png](screenshots/agent-linked.png).
- `--transport-test` membuktikan Host + Agent di satu mesin: SAS sama, 4 KiB frame terenkripsi diterima utuh, ping kontrol terenkripsi, sekitar 4 ms di loopback.
- mDNS sudah jalan: Host mengiklankan `_duocast._udp.local.` (room/proto/host, tanpa pair code), Agent browse dan memilih alamat di subnet yang sama.
- Kode pairing berlaku 10 menit; 5 percobaan salah per IP dalam 10 menit memblokir IP itu selama 10 menit. UI Host menampilkan countdown dan tombol “Kode baru”. Block list masih in-memory dan hilang saat Host restart.
- Keyframe request sudah jalan: Host meminta saat sesi mulai/decode error, Agent memaksa IDR lewat OpenH264. RTT dan statistik peer sudah jalan: Host ping 1 detik sekali, Agent membalas `Pong` dan mengirim `Stats` berisi bitrate/fps; UI Host menampilkan RTT/Mbps/fps dan UI Agent menampilkan RTT. Trusted-session resume sudah jalan: token 32 byte dikirim saat approval, Agent menyimpannya di memori dan memakainya saat reconnect; token yang cocok melewati dialog approval dan masa berlaku kode, tetapi hilang saat Host restart. TLS pinning juga sudah jalan: fingerprint SHA-256 sertifikat Host disimpan di tabel SQLite `devices` (key `IP:port`) setelah handshake sukses dan diverifikasi saat reconnect; sertifikat berubah memicu warning + approval baru. Koneksi pertama ke alamat baru tetap TOFU. Adaptive bitrate sudah jalan (heuristik RTT/fps/bitrate, 800–4000 kbps, encoder OpenH264 dibuat ulang + IDR saat target berubah). Relay belum. Encode H.264 masih software (OpenH264), belum NVENC/QSV/Media Foundation.
- Sertifikat TLS masih self-signed. Koneksi pertama memakai TOFU: kode + SAS + approval adalah autentikasi sebenarnya, lalu fingerprint leaf di-pin di SQLite `devices` dan diverifikasi saat reconnect. Belum ada validasi CA chain; alamat Host baru tetap TOFU.

## QUIC configuration

| Parameter | Nilai awal |
|---|---|
| Library | `quinn` + `rustls` (TLS 1.3) |
| ALPN | `duocast/2` |
| Port LAN | UDP 47800 (fallback acak) |
| Port relay | UDP 443 |
| Idle timeout | 10 detik |
| Keepalive | 2 detik |
| Max UDP payload | 1200 byte (aman) |
| Datagram | diaktifkan untuk audio |
| Stream limits | 256 concurrent bidi, 1024 uni |
| Congestion | Cubic default; BBR fase 2 |
| 0-RTT | Tidak untuk pairing/control; hanya reconnect dengan data non-sensitif, jika diaktifkan |

- Satu koneksi QUIC per sesi; kontrol dan media berbagi congestion control (batasan QUIC).
- Video dan audio tidak boleh saling memblokir: video di uni stream per frame, audio di datagram.
- Jangan memakai satu stream besar untuk video (head-of-line blocking).

## Media framing

### Video

- Setiap frame dikirim pada **unidirectional stream baru** (`open_uni`), panjang frame di header.
- Header (little-endian):

| Field | Size | Isi |
|---|---|---|
| magic | 2 | `0xDC01` |
| version | 1 | 1 |
| flags | 1 | bit0 keyframe, bit1 config, bit2 end |
| frameId | 4 | increment per frame |
| timestampUs | 8 | monotonic capture time |
| width, height | 2+2 | piksel |
| payloadLen | 4 | byte H.264 |
| nonce | 12 | untuk AEAD (atau derive dari frameId) |
| tag | 16 | Poly1305 |

- Payload: H.264 Annex B (start codes) agar decoder mudah; SPS/PPS dikirim pada keyframe.
- Keyframe diminta setiap 2 detik atau saat loss; Host mengirim `request_keyframe`.
- Frame yang terlambat > 200ms dibuang oleh Host (late frame), bukan ditampilkan.
- Jika stream gagal, frame hilang; tidak ada retransmisi aplikasi (QUIC menangani di dalam stream).

### Audio

- Opus 48kHz, 20ms/frame, stereo; dikirim sebagai QUIC **datagram**.
- Header: magic 2, version 1, flags 1, seq 4, timestampUs 8, payloadLen 2, nonce 12, tag 16.
- Jitter buffer Host 40–200ms adaptif; packet loss → PLC/Opus FEC; tidak retransmisi.
- Audio dan video memakai jam monotonic masing-masing; Host menyelaraskan dengan offset dari `ping/pong`.

### Control

- Satu bidirectional stream, pesan length-prefixed (u32) + MessagePack.
- Pesan: `hello`, `approve`, `reject`, `start_media`, `stop_media`, `request_keyframe`, `stats`, `ping`, `pong`, `source_config`, `audio_config`, `error`, `bye`.
- Semua kontrol dienkripsi dan diurutkan; timeout 5 detik untuk handshake.

## Clock sync and A/V sync

- Setiap 1 detik Host mengirim `ping` dengan `t0`; Agent membalas `pong` (`t0`, `t1`, `t2`); Host menghitung offset + RTT (NTP-like).
- Timestamp media dikonversi ke jam Host: `hostTs = remoteTs + offset`.
- Audio buffer target = `max(40ms, 1.5 × jitter)`; video ditampilkan pada `hostTs` yang sama.
- Drift audio diukur per 5 detik; resample ±50ppm; jika drift > 200ms, restart audio pipeline.
- Target sync A/V < 80ms p95.

## Adaptive bitrate

- Agent mengukur RTT, loss, dan send queue; Host mengirim `stats` tiap 1 detik.
- Aturan: loss > 3% atau RTT > 150ms (LAN) / 300ms (internet) → turunkan bitrate 20% (min 1.5 Mbps); loss < 1% dan RTT stabil 10 detik → naik 10% (max 12 Mbps LAN / 6 Mbps internet).
- Resolusi/FPS turun ke 720p30 jika bitrate < 2.5 Mbps.
- Perubahan encoder butuh keyframe; beri tahu UI "kualitas disesuaikan".
- Jangan menurunkan bitrate output RTMP karena adaptasi Agent; output tetap sesuai setting pengguna.

## Relay protocol

1. Host `POST https://relay/rooms` (HTTPS) → `{ roomId, joinToken, expiresAt }`; atau room dibuat via QUIC `hello`.
2. Host connect QUIC ke relay, kirim `join(roomId, joinToken, role=host)`.
3. Agent memasukkan 6 digit → `resolve` ke room (relay memetakan kode → room, rate limit) → `join(role=agent, token)`.
4. Relay mengirim `peer_ready` ke keduanya, lalu meneruskan byte QUIC stream/datagram secara **opaque** setelah E2E handshake.
5. Relay tidak memegang `mediaKey`; tidak bisa decode.
6. Sesi berakhir saat salah satu disconnect atau 30 detik tanpa heartbeat.

Batasan relay MVP:

- 2 peer per room; room maks 2 jam.
- Forwarding saja; tidak ada transcoding/recording.
- Rate limit join 10/menit/IP; kode salah 5×/10 menit → blok.
- Metadata disimpan in-memory 2 jam, tanpa media.

## Ports and firewall

- LAN: UDP 47800 inbound di Host (firewall prompt). Agent outbound.
- Internet: UDP 443 outbound di kedua sisi ke relay.
- Fallback TCP 443 untuk relay hanya untuk control/health; media tetap QUIC (jika UDP diblokir, tampilkan error; TCP relay media fase 2).
- Jangan meminta port forwarding ke pengguna.

## Reconnect

- Deteksi putus: tidak ada paket 3 detik / QUIC idle.
- Agent reconnect 5× (1/2/4/8/8 detik) dengan `roomId` + session resume token.
- Host menyimpan source state, menampilkan placeholder; output tidak berhenti.
- Keyframe diminta segera setelah reconnect.
- Jika relay pindah/putus, sesi baru butuh kode baru; tidak ada migrasi transparan di MVP.

## Bandwidth budget

| Skenario | Video | Audio | Total per source |
|---|---|---|---|
| LAN 1080p60 | 8–12 Mbps | 128 kbps | ~12 Mbps |
| Internet 1080p30 | 4–6 Mbps | 128 kbps | ~6 Mbps |
| Internet 720p30 | 2–3 Mbps | 96 kbps | ~3 Mbps |

Output RTMP menambah upload Host: `jumlah tujuan × bitrate output` (mis. 3 × 6 Mbps = 18 Mbps). UI wajib menampilkan total.

## Failure matrix

| Kejadian | Deteksi | Aksi |
|---|---|---|
| UDP diblokir | QUIC handshake timeout | Saran LAN/manual IP atau relay; error jelas |
| Relay unreachable | Health 3× | Banner; LAN tetap |
| Room penuh | Join ditolak | Buat room baru |
| Kode expired | Join ditolak | Kode baru dari Host |
| TLS pin mismatch | Handshake gagal | Tolak; jangan fallback diam-diam |
| Packet loss tinggi | Stats | Turunkan bitrate; UI warning |
| Agent sleep | Idle timeout | Reconnect saat bangun |
| Host restart | Koneksi putus | Agent kembali ke kode |
