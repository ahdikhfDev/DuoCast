# 10 — Relay Server

## Purpose

Menghubungkan Host dan Agent yang berada di jaringan berbeda tanpa port forwarding. Relay hanya **mencocokkan dan meneruskan** paket; tidak mendekode, menyimpan, atau merekam media.

## Topology

```text
Host ──QUIC 443──► Relay ◄──QUIC 443── Agent
                     │
                     └─ metadata room in-memory only
```

- Satu relay region cukup untuk MVP (mis. Jakarta/Singapore).
- Host dan Agent memilih region otomatis berdasarkan RTT health check; fallback manual.
- Tidak ada TURN/WebRTC.

## Room lifecycle

1. Host membuat room:
   - `POST https://relay/rooms` dengan `hostToken` (atau tanpa auth di MVP) → `roomId`, `pairCode`, `roomToken`, `expiresAt`.
   - `roomId` 12 karakter; `pairCode` 6 digit; `roomToken` 32 byte.
2. Host connect QUIC ke relay, `join(roomId, roomToken, role=host)`.
3. Agent memasukkan `pairCode`; relay resolve ke room; `join(roomId, agentToken, role=agent)`.
4. Relay mengirim `peer_ready`; kedua peer melakukan E2E handshake lewat jalur relay.
5. Media mengalir opaque; relay tidak punya `mediaKey`.
6. Room berakhir saat: salah satu disconnect, 30 detik tanpa heartbeat, atau 2 jam.
7. Room dihapus dari memori; tidak ada replay.

**Rate limit join:** 10/menit/IP; 5 kode salah/10 menit → blok 15 menit. Kode 6 digit hanya berlaku 10 menit, jadi brute force tidak praktis.

## Protocol (ringkas)

| Arah | Pesan | Isi |
|---|---|---|
| Client→Relay | `join` | roomId, token, role, protocolVersion |
| Relay→Client | `joined` | peerId, expiresAt |
| Relay→Client | `peer_ready` / `peer_left` | peerId |
| Client→Relay | `forward` | streamId/datagram bytes opaque |
| Relay→Peer | `forward` | bytes opaque |
| Client→Relay | `heartbeat` | ts |
| Relay→Client | `error` | code, message |

- Relay tidak mem-parsing header media; hanya frame relay.
- Frame relay memakai QUIC stream/datagram sendiri; jangan menambah latency buffer.
- Backpressure: jika peer lambat, drop datagram audio/video (bukan buffer tak terbatas); stream kontrol tetap.

## Deployment

- VPS Ubuntu 24.04, 2 vCPU/2GB, bandwidth sesuai (1 stream 1080p30 ≈ 6 Mbps per arah; 2 arah = 12 Mbps; 10 sesi = 120 Mbps).
- Binary `duocast-relay` via systemd; Caddy untuk HTTPS health/rooms API; QUIC UDP 443 langsung.
- Firewall: UDP 443, TCP 443, SSH terbatas.
- Health: `/health` (proses, room count, CPU, bandwidth); Prometheus text endpoint opsional.
- Logging: metadata room (tanpa isi media), IP hash/truncated, error. Retensi 7 hari.
- Metrics: rooms active, joins/min, bytes forwarded, peer failures, RTT.

## Scaling

- Satu proses menangani ~200 room aktif (estimasi, uji beban).
- Scale horizontal dengan region + anycast/DNS; room tidak migrasi antar-relay di MVP.
- Jika CPU/bandwidth penuh, tolak room baru dengan `RELAY_FULL` (bukan degradasi diam-diam).
- Jangan menjalankan relay dan app di VPS yang sama dengan produksi lain tanpa isolasi.

## Security and privacy

- TLS 1.3 untuk QUIC; token room 32 byte; kode 6 digit hanya discovery.
- E2E encryption di aplikasi; relay tidak bisa membaca media.
- Relay tidak menyimpan media/frame/audio; metadata in-memory.
- Jangan log token; log IP disamarkan.
- Rate limit dan abuse detection (room churn, bytes anomali).
- Jika token bocor, room bisa diambil; approval Host tetap jadi gerbang.
- Relay operator tetap bisa melihat metadata (waktu, IP, volume); jelaskan di kebijakan privasi.

## Failure handling

| Kejadian | Aksi |
|---|---|
| Relay down | Host/Agent reconnect; LAN tetap |
| Room penuh | `ROOM_FULL`; buat room baru |
| Token salah | `UNAUTHORIZED`; jangan retry diam-diam |
| Peer hilang | `peer_left`; Host placeholder, Agent berhenti |
| Bandwidth relay penuh | Tolak room baru; pesan |
| Heartbeat hilang | Putus setelah 30 detik |

## Cost model (ilustrasi, verifikasi)

- 1 sesi 1080p30 ≈ 6 Mbps video satu arah (Agent→Host); relay melihat ± 12 Mbps trafik masuk+keluar, dan biasanya menagih egress ± 6 Mbps.
- 1 jam ≈ 2,7 GB egress; 10 jam/hari × 30 hari ≈ 810 GB/bulan untuk satu sesi aktif terus.
- Harga bandwidth VPS bervariasi; hitung sebelum menetapkan harga langganan (jika ada).
- Relay tidak dipakai saat LAN; biaya nol.

## Operations checklist

- [ ] Domain + sertifikat TLS.
- [ ] UDP 443 terbuka; health check.
- [ ] Token/room expiry diuji.
- [ ] Rate limit join.
- [ ] Metrics + alert (CPU, bandwidth, room failure).
- [ ] Log tanpa token/media.
- [ ] Uji 2 jam sesi; memory stabil.
- [ ] Uji 50 room paralel (load test).

## Out of scope

- Transcoding, recording, cloud compositing.
- Multi-region room migration.
- Akun/billing pengguna.
- TURN/WebRTC.
