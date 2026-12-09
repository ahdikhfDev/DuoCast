# 11 — Protocol Specification

## Versioning

- `protoVersion = 2`; ditempel di `hello` dan header media. Versi 2 memisahkan kunci AEAD video dan audio (nonce video dan audio tidak boleh berbagi kunci).
- Perubahan breaking menaikkan versi mayor; klien menolak versi yang tidak dikenal dengan `PROTOCOL_MISMATCH`.
- Penambahan field opsional memakai serde default; jangan mengubah arti field lama.
- Relay tetap meneruskan versi apa pun (opaque), tetapi room hanya menerima versi yang sama.

## Control channel

- Satu bidirectional QUIC stream; setiap pesan: `u32 length` (big-endian) + MessagePack payload.
- Maksimum pesan 64KB; lebih besar ditolak.
- Semua pesan dienkripsi AEAD setelah handshake; sebelum handshake, hanya `hello`/`approve` yang diizinkan (di dalam TLS).
- Timeout handshake 15 detik.

### Messages

| Type | Arah | Field wajib | Tujuan |
|---|---|---|---|
| `hello` | Agent→Host | `proto`, `roomId`, `deviceName`, `platform`, `pubkey`; `resumeToken?` | Meminta pairing / resume |
| `hello_ack` | Host→Agent | `proto`, `hostName`, `pubkey`, `sas` | Menerima, memberi kunci |
| `approve` | Host→Agent | `approved: true`; `resumeToken?`, `resumed` | Persetujuan pengguna + token resume |
| `reject` | Host→Agent | `code`, `message` | Ditolak |
| `start_media` | Host→Agent | `video`, `audio` config | Mulai kirim |
| `stop_media` | Host→Agent | `reason` | Berhenti kirim |
| `request_keyframe` | Host→Agent | `reason` | Minta IDR |
| `set_video_bitrate` | Host→Agent | `bitrate_kbps`, `reason` | Ubah target bitrate |
| `source_state` | Agent→Host | `state`, `error?` | capture hidup/mati |
| `stats` | Agent→Host | `rttMs`, `lossPct`, `sendBitrate`, `fps`, `queueMs` | Adaptasi |
| `audio_config` | Host→Agent | `codec`, `bitrate`, `channels` | Konfigurasi |
| `ping` / `pong` | dua arah | `t0`, `t1`, `t2` | Clock sync |
| `error` | dua arah | `code`, `message`, `fatal` | Kesalahan |
| `bye` | dua arah | `reason` | Menutup sesi |

Contoh `hello`:

```json
{
  "type": "hello",
  "proto": 2,
  "roomId": "R7K2M9QX4A1B",
  "deviceName": "Laptop-Andi",
  "platform": "windows",
  "pubkey": "base64..."
}
```

## Crypto handshake

1. Kedua sisi punya X25519 keypair sementara per sesi.
2. `shared = X25519(priv, peerPub)`; `salt = roomId || hostPub || agentPub`.
3. `HKDF-SHA256(shared, salt)` → `controlKey` (32B), `mediaKey` (32B), `sasKey` (16B).
4. `sas = base32(HMAC(sasKey, "duocast-sas"))[0..6]` (6 karakter, tanpa ambigu).
5. Nonce: 12 byte = `direction(1) || counter(4) || 0(7)`; counter per kunci, tidak pernah dipakai ulang.
6. AEAD ChaCha20-Poly1305; AAD = header tanpa tag.
7. Replay: jendela 1024 sequence; frame di luar jendela ditolak.

## Media framing

### Video frame

| Field | Size | Notes |
|---|---|---|
| magic | 2 | `0xDC01` |
| version | 1 | 1 |
| flags | 1 | keyframe=1, config=2, end=4 |
| frameId | 4 | uint32, naik |
| timestampUs | 8 | monotonic Agent |
| width | 2 | |
| height | 2 | |
| payloadLen | 4 | |
| nonce | 12 | atau derive |
| ciphertext | n | H.264 Annex B |
| tag | 16 | |

- Dikirim di uni stream baru; stream ditutup setelah frame.
- `config` membawa SPS/PPS; dikirim sebelum keyframe pertama.
- Frame > 8MB ditolak (indikasi bug/encoder).

### Audio packet

| Field | Size |
|---|---|
| magic | 2 (`0xDA01`) |
| version | 1 |
| flags | 1 |
| seq | 4 |
| timestampUs | 8 |
| payloadLen | 2 |
| nonce | 12 |
| ciphertext | n (Opus) |
| tag | 16 |

- Dikirim sebagai QUIC datagram; jika > `max_datagram_size`, turunkan bitrate (audio harus < 1200B).
- Jitter buffer Host memakai `seq` + timestamp.

## Relay API

### HTTPS

| Method | Endpoint | Body | Response |
|---|---|---|---|
| POST | `/rooms` | `{ hostName, proto }` | `{ roomId, pairCode, roomToken, expiresAt }` |
| GET | `/health` | — | `{ status, rooms, version }` |
| GET | `/metrics` | — | Prometheus (opsional) |

### QUIC (ALPN `duocast-relay/1`)

| Message | Isi |
|---|---|
| `join` | roomId, token, role, proto |
| `joined` | peerId, expiresAt |
| `peer_ready` | peerId, pubkey? (tidak; E2E lewat forward) |
| `forward` | opaque bytes |
| `peer_left` | peerId, reason |
| `heartbeat` | ts |
| `error` | code, message |

- Relay tidak mem-parsing header media.
- Forward memakai uni stream per frame/datagram; relay meneruskan tanpa buffer besar.
- Jika peer lambat, relay boleh drop datagram; stream kontrol tetap.

## Error codes (protocol)

`PROTOCOL_MISMATCH`, `ROOM_NOT_FOUND`, `ROOM_FULL`, `ROOM_EXPIRED`, `UNAUTHORIZED`, `PAIR_REJECTED`, `PAIR_TIMEOUT`, `CRYPTO_FAILED`, `SAS_MISMATCH`, `CAPTURE_DENIED`, `ENCODER_FAILED`, `NETWORK_TIMEOUT`, `RATE_LIMITED`, `INTERNAL`.

## Compatibility rules

- Versi 2 hanya mendukung 1 Agent, 1 video stream, 1 audio stream, 1 kontrol stream.
- Menambah sumber video harus menaikkan versi minor + field `sourceId`; jangan memakai ulang `frameId` global tanpa `sourceId`.
- Jangan mengubah format header tanpa versi baru; relay boleh meneruskan, peer lama akan menolak dengan `PROTOCOL_MISMATCH`.

## Test vectors

- Handshake dengan keypair tetap (test-only) → shared key & SAS harus sama di kedua sisi.
- Frame video kecil (1KB) dan keyframe 200KB → decoder menerima utuh.
- Audio 20ms Opus → timestamp/seq benar.
- Replay frame dengan sequence lama → ditolak.
- Room join dengan token salah → `UNAUTHORIZED`.
