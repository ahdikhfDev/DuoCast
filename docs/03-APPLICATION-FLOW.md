# 03 — Application Flow

Semua waktu lokal perangkat. "Host" = PC studio; "Agent" = laptop sumber. Satu binary, dua mode.

## First run — Host

1. Aplikasi dibuka → layar **Pilih peran**.
2. Pilih **Host**. Wizard izin muncul:
   - Windows: screen capture (tanpa prompt khusus untuk WGC, tetapi firewall untuk UDP), microphone (WASAPI), akses jaringan privat.
   - macOS: Screen Recording, Microphone, Local Network; pengguna diarahkan ke System Settings.
   - Linux: portal ScreenCast (PipeWire) + Microphone; X11 memakai izin biasa.
3. Aplikasi memeriksa kemampuan: capture layar, loopback audio, encoder hardware, relay reachability.
4. Host membuat room: `roomId` acak 12 karakter + **kode 6 digit**, berlaku 10 menit.
5. Layar **Pairing** menampilkan kode + QR + daftar perangkat.
6. Agent terhubung → Host menampilkan nama perangkat + fingerprint; Host klik **Setujui**.
7. Kanal aman terbentuk; Host menerima layar pertama; preview muncul.
8. Host memilih layout default (side-by-side) dan menyimpan profil.

**Selesai bila:** preview laptop muncul < 5 detik setelah disetujui, audio meter bergerak, dan status capture hijau.

## First run — Agent

1. Buka aplikasi → **Bagikan layar laptop**.
2. Pilih koneksi:
   - **LAN:** aplikasi mencari Host via mDNS; daftar Host muncul; pilih.
   - **Internet:** masukkan kode 6 digit; aplikasi join room relay.
   - **QR:** scan dari layar Host (kamera atau salin kode).
3. Pilih layar (monitor/window) dan audio sistem.
4. Kirim permintaan; Host menyetujui.
5. Indikator merah + timer "Layar dibagikan" muncul; Agent bisa berhenti kapan saja.
6. Jika Host menolak/timeout 60 detik: kembali ke layar kode dengan pesan.

## Pairing — LAN

```mermaid
sequenceDiagram
    participant H as Host
    participant M as mDNS
    participant A as Agent

    H->>H: buat room + kode 6 digit
    H->>M: advertise _duocast._udp.local (roomId, port)
    A->>M: browse Host
    M-->>A: daftar Host
    A->>H: QUIC connect (UDP 47800) + roomId
    H->>A: TLS 1.3 (self-signed, pin)
    A->>H: device info + X25519 pubkey
    H->>H: tampilkan approval
    H-->>A: approve + X25519 pubkey + SAS
    A->>A: verifikasi SAS (opsional)
    H->>A: mulai media (encrypted)
```

- Host hanya menerima koneksi dengan `roomId` yang cocok dan berasal dari LAN (cek IP privat + mDNS).
- `roomId` bukan rahasia; approval Host adalah gerbang utama.
- Port default UDP 47800; jika bentrok, Host memilih port acak dan mengiklankannya.

## Pairing — internet (relay)

```mermaid
sequenceDiagram
    participant H as Host
    participant R as Relay
    participant A as Agent

    H->>R: join(roomId, role=host, authToken)
    A->>R: join(roomId, role=agent, authToken)
    R-->>H: peer joined
    R-->>A: peer joined
    H->>A: end-to-end handshake via relay (opaque)
    A->>H: approval request
    H-->>A: approve
    H->>A: media encrypted (relay forwards)
```

- Kode room dibuat Host; Agent memasukkan kode.
- Relay hanya mencocokkan dua peer; tidak bisa membaca media (E2E).
- Jika room penuh (2 peer) atau kode salah → tolak.
- Relay memilih jalur terdekat; tidak ada penyimpanan.

## Main flow — mulai live

1. Host memastikan source Host Screen + Agent hidup.
2. Pilih layout; cek audio meter; mute yang tidak perlu.
3. Buka **Output**, tambah tujuan (maks 3), isi URL + key; **Tes Koneksi**.
4. Pilih resolusi/FPS/encoder/bitrate; UI menampilkan total upload (`3 × 6 Mbps = 18 Mbps`) dan peringatan.
5. Klik **Go Live**:
   - encoder dibuat (hardware dulu; fallback jika gagal);
   - semua output dibuka paralel;
   - status per output `connecting` → `live`;
   - timer mulai; tombol berubah **Stop**.
6. Jika satu output gagal, stream lain tetap; output gagal menampilkan reconnect.
7. Selama live, Host bisa mengganti layout, mute audio, dan reconnect Agent tanpa stop.
8. **Stop** menutup encoder, mengirim EOS ke output, menutup rekaman, dan menyimpan statistik sesi.

**Aturan:** Go Live tidak boleh dimulai jika tidak ada source video atau tidak ada output valid. Audio boleh kosong dengan peringatan.

## Main flow — audio

1. Saat Host start, buka device mic + loopback sistem.
2. Agent capture audio sistem dan encode Opus 20ms.
3. Host decoder menaruh frame di jitter buffer; mixer menyelaraskan timestamp.
4. Mixer menghasilkan satu stereo 48kHz; limiter mencegah clipping.
5. Encoder output meng-encode AAC 160kbps.
6. Meter menunjukkan peak per channel; mute memakai fade 20ms untuk menghindari pop.
7. Jika device hilang (headset dicabut), Host menampilkan error dan menawarkan device lain; audio lain tetap.

## Reconnect Agent

1. Koneksi QUIC putus (timeout 3 detik tanpa paket).
2. Host menandai source `reconnecting`, **tidak** menghentikan output; frame terakhir tetap tampil dengan overlay "Laptop terputus" (opsional, default tidak; kanvas menampilkan placeholder).
3. Agent otomatis mencoba koneksi ulang 5× dengan backoff 1/2/4/8/8 detik.
4. Jika berhasil, handshake ulang + keyframe request; source kembali < 10 detik.
5. Jika gagal, Host menampilkan tombol "Coba lagi" dan opsi ganti layout satu sumber.
6. Output stream tetap berjalan; penonton melihat placeholder/layar PC saja.

## Output failure and reconnect

- Satu output error (401 key salah, koneksi putus, platform menolak) → status merah + pesan spesifik.
- Reconnect otomatis maksimal 5× (2/4/8/16/30 detik); jika tetap gagal, output berhenti dan tidak menghambat output lain.
- Stream key salah tidak di-retry otomatis (fatal); minta perbaiki.
- Bitrate turun serentak untuk semua output karena satu encoder; UI menjelaskan.

## Recording

1. Pilih folder + format (MKV default; MP4 fragmented opsional).
2. Mulai rekam: muxer menerima packet yang sama dengan output.
3. Jika disk < 5GB, peringatan; jika < 500MB, rekaman berhenti otomatis, stream tetap.
4. Stop: finalisasi file; jika crash, MKV bisa dipulihkan.
5. Tidak ada rekaman terpisah per sumber di MVP.

## Permission revoked / capture stopped

- OS mencabut izin layar saat live → capture error.
- Host: source menjadi abu-abu, output tetap mengirim frame terakhir? **Keputusan:** kanvas menampilkan placeholder "Layar tidak tersedia"; audio tetap.
- Agent: capture berhenti, mengirim status `capture_stopped`; Host menampilkan banner.
- UI menawarkan "Buka Pengaturan Izin" dan "Pilih layar ulang".

## Relay down

1. Health check relay gagal 3× (5 detik interval).
2. Host menampilkan banner "Relay tidak terjangkau"; koneksi LAN tetap bisa.
3. Agent di internet mencoba reconnect; jika relay pulih < 60 detik, sesi lanjut.
4. Jika tidak, Agent berhenti; Host tetap live dengan sumber lokal.
5. Tidak ada fallback otomatis ke server relay lain di MVP.

## Crash recovery

- Host menyimpan state terakhir (scene, output config tanpa key, apakah sedang live) setiap 5 detik.
- Jika aplikasi crash saat live: saat dibuka, tawarkan "Pulihkan sesi" — tetapi tidak otomatis go live; stream sudah putus di platform.
- Rekaman MKV dipulihkan; MP4 fragmented dipindai.
- Agent yang kehilangan Host kembali ke layar kode.

## Profiles and scenes

- Profil menyimpan: layout, source config, audio gain/mute, output list (tanpa key), encoder, bitrate.
- Stream key disimpan di keychain dengan nama profil; tidak pernah di file.
- Duplikat profil membuat salinan scene tanpa key.
- Hapus profil tidak menghapus keychain secara otomatis? **Keputusan:** hapus keychain terkait setelah konfirmasi.

## Failure flows (ringkas)

| Kejadian | Perilaku |
|---|---|
| Agent tidak ditemukan di LAN | Tampilkan tips firewall/Wi-Fi + opsi kode manual |
| Kode salah/expired | Tolak, minta kode baru; rate limit 5/10 menit |
| Host menolak | Agent kembali ke kode; tidak retry diam-diam |
| Relay penuh | "Room sedang dipakai"; buat room baru |
| Encoder hardware gagal | Fallback OpenH264; beri tahu kualitas CPU naik |
| Satu output gagal | Output lain tetap; reconnect terbatas |
| Disk penuh | Rekaman berhenti; stream tetap |
| Mic tidak ada | Stream jalan tanpa mic; banner peringatan |
| Clock drift audio | Resample/drop 1ms; jika > 200ms, restart audio pipeline |
| Agent sleep/lid | Koneksi putus; reconnect saat bangun |
| GPU driver crash | Aplikasi menampilkan error; capture/encoder di-restart; sesi mungkin berakhir |
