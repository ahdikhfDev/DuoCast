# 04 — Capture Engine

## Goal

Mengambil frame layar dan audio sistem dari tiga OS dengan latency rendah, tanpa membocorkan konten yang dilindungi, dan dengan penanganan izin yang jelas.

## Capture sources

| Source | Windows | macOS | Linux |
|---|---|---|---|
| Layar penuh/monitor | Windows Graphics Capture (WGC) | ScreenCaptureKit | PipeWire ScreenCast portal (Wayland), XShm (X11) |
| Window | WGC window picker | SCK window filter | Portal window / X11 window |
| Cursor | WGC `IsCursorCaptureEnabled` | SCK cursor | Portal metadata / X11 |
| Audio sistem | WASAPI loopback | SCK audio capture | PipeWire monitor / PulseAudio monitor |
| Mic | WASAPI capture | CoreAudio | PipeWire/Pulse |

Fallback: DXGI Desktop Duplication (Windows, untuk GPU/driver yang tidak mendukung WGC), XComposite (X11). Fallback tidak wajib sempurna; jika gagal, tampilkan error yang jelas.

## Permission flow

**Windows:** tidak ada prompt izin layar khusus; first capture memicu firewall prompt untuk UDP 47800. Mic memakai izin Privacy → Microphone. Aplikasi menampilkan status dan tautan `ms-settings:privacy-microphone`.

**macOS:** Screen Recording + Microphone + Local Network. Aplikasi memanggil SCK; jika `CGPreflightScreenCaptureAccess` false, tampilkan tombol "Buka System Settings" dan restart capture setelah izin diberikan (macOS sering butuh restart proses).

**Linux Wayland:** portal `org.freedesktop.portal.ScreenCast` memunculkan dialog pemilihan layar; izin bersifat per sesi dan bisa dicabut. X11: tidak ada portal; capture langsung.

Aturan:

- Jangan meminta izin di awal sebelum pengguna menekan "Mulai".
- Jika izin dicabut saat live, hentikan capture dan tampilkan banner; jangan crash.
- Jangan menyimpan keputusan izin sendiri; OS adalah sumber kebenaran.

## Frame format and pipeline

- Output capture: GPU texture (BGRA8 sRGB) bila memungkinkan; fallback CPU buffer BGRA.
- Konversi ke NV12 untuk encoder hardware; konversi warna di GPU shader.
- Frame membawa `timestamp` monotonic (`Instant` → microseconds), `sequence`, `dirtyRects?` (diabaikan MVP), `isHdr`.
- SDR: sRGB → linear saat komposisi → sRGB output. HDR: tone map sederhana (Reinhard) ke SDR; MVP tidak mengirim HDR ke platform.
- Resolusi capture mengikuti monitor; downscale ke canvas 1080p dengan filter linear (bicubic shader fase 2).
- Frame rate capture = min(monitor refresh, target FPS); frame duplikat dibuang sebelum encode.
- Cursor wajib terlihat; kursor host digambar oleh OS capture, bukan overlay manual.

## Host vs Agent path

**Host local source:**
`capture → GPU texture → compositor → preview + encoder`.
Tidak ada encode/decode perantara; ini jalur tercepat.

**Agent source:**
`capture → GPU/CPU frame → H.264 encode → QUIC → Host decode → GPU texture → compositor`.
Agent mengencode agar bandwidth LAN/internet wajar. Encode Agent memakai hardware jika ada; jika tidak, OpenH264 720p30.

## Multi-monitor and windows

- Agent memilih satu monitor atau satu window; tidak menggabungkan beberapa monitor dalam satu source.
- Host dapat memilih monitor PC sendiri dengan cara yang sama.
- Mengganti monitor saat live: capture di-restart, frame hitam sebentar, output tetap.
- Window capture: jika window ditutup/minimized, frame terakhir dibekukan maksimal 2 detik lalu placeholder.
- Protected content (DRM, Netflix, bank) bisa hitam; aplikasi menampilkan peringatan "Konten ini dilindungi sistem" dan tidak mencoba bypass.

## Performance budgets

| Metric | Target |
|---|---|
| Capture latency (frame ready) | < 16ms p95 |
| CPU capture 1080p60 | < 8% core |
| GPU copy per frame | < 2ms |
| Frame drop capture | < 0.5% |
| Memory buffer | ≤ 3 frame per source |

- Gunakan pool buffer; jangan alokasi per frame.
- Jangan membaca GPU→CPU kecuali untuk encoder software.
- Jika capture > 2 frame tertinggal, drop frame tertua, bukan mengantre.

## Error handling

| Error | Arti | Aksi |
|---|---|---|
| `CAPTURE_PERMISSION_DENIED` | Izin layar belum ada | Buka setting OS; coba ulang |
| `CAPTURE_SOURCE_LOST` | Monitor/window hilang | Pilih ulang; placeholder |
| `CAPTURE_PROTECTED` | Konten DRM | Peringatan; jangan bypass |
| `CAPTURE_DEVICE_BUSY` | GPU/driver sibuk | Coba DXGI fallback / restart |
| `CAPTURE_UNSUPPORTED` | API tidak tersedia | Tampilkan OS minimum |
| `AUDIO_DEVICE_LOST` | Headset dicabut | Ganti device; audio lain tetap |

## Platform notes

**Windows:** WGC memberi frame D3D11; untuk `wgpu` (DX12) perlu shared texture atau readback. MVP: readback NV12 untuk jalur CPU, optimasi shared handle fase 2. Uji NVIDIA/AMD/Intel dan laptop hybrid GPU.

**macOS:** SCK mengirim IOSurface; bagikan ke Metal/wgpu bila memungkinkan; fallback readback. Butuh macOS 13+. Apple Silicon dan Intel.

**Linux:** Wayland portal bisa memilih monitor/window; PipeWire memberi DMA-BUF (zero-copy) atau shared memory. X11 memakai XShm. Uji GNOME/KDE, XWayland.

## Testing matrix

- Windows 10 22H2, Windows 11 23H2/24H2; NVIDIA/AMD/Intel; single + dual monitor; 100%/150% DPI.
- macOS 13/14/15; Intel + Apple Silicon; Retina scaling.
- Ubuntu 24.04 Wayland + X11; Fedora 40; NVIDIA + Intel.
- Fullscreen game, browser video, PowerPoint, protected video, window minimized.
- Capture saat monitor dicabut, resolusi berubah, HDR aktif.
