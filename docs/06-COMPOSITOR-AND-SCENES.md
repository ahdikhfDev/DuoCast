# 06 — Compositor & Scenes

## Goal

Menggabungkan layar PC dan laptop menjadi satu frame 16:9 yang tajam dan konsisten, lalu mengirim frame yang sama ke preview dan encoder tanpa membaca ulang data dari sumber.

## Canvas

- Resolusi program: 1920×1080 default; opsi 1280×720.
- Format: sRGB, 8-bit per channel, `Rgba8UnormSrgb`; HDR diturunkan sebelum komposisi.
- Latar: hitam pekat `#000000`; tidak ada wallpaper default.
- Safe area 5% ditampilkan sebagai garis bantu di editor, tidak dirender ke output.
- Frame rate program = target output (60/30); komposisi mengikuti frame pace, bukan refresh monitor.

## Scene model

```text
Scene {
  id, name,
  items: [ { sourceId, x, y, w, h, rotation?, crop?, fit, z, opacity? } ]
}
```

- Koordinat dalam piksel canvas 1920×1080, disimpan sebagai integer; UI drag memakai grid 8px.
- `fit`: `contain` (letterbox dalam kotak) atau `cover` (crop). MVP tidak ada stretch bebas? Stretch diizinkan via resize, tetapi default contain.
- `crop`: fraksi kiri/atas/kanan/bawah (0–1), diterapkan sebelum scaling.
- Z-order: urutan array; sumber atas menutupi bawah.
- Rotasi 0/90/180/270 (MVP), bukan sudut bebas.
- Tidak ada mask, blend mode, atau efek di MVP.

## Layout presets

| Preset | Posisi |
|---|---|
| Side-by-side | Host kiri 0..50%, Laptop kanan 50..100%, gap 8px |
| PiP kanan bawah | Host full, Laptop 32% lebar di kanan bawah, margin 32px |
| Fokus Host | Host full, Laptop kecil di kiri bawah |
| Fokus Laptop | Laptop full, Host kecil di kanan bawah |
| Stack | Host atas 50%, Laptop bawah 50% |

- Preset mengisi posisi item; pengguna bisa mengubah lalu menyimpan sebagai custom scene.
- Tombol "Reset layout" mengembalikan preset.
- Saat Agent tidak terhubung, slot laptop menampilkan placeholder (bukan hitam total) di preview; output menampilkan hitam.

## Render graph

```text
1. Frame sources:
   - host_texture (wgpu texture)
   - remote_texture (upload dari decoder)
2. For each scene item (z-order):
   - bind source texture
   - vertex quad (NDC) + UV crop
   - fragment: sample with linear filter, alpha blend
3. Render to program_texture (1920x1080)
4. Preview: egui paint callback samples program_texture (no readback)
5. Encode:
   - hardware: share program_texture / copy to encoder surface
   - software: readback NV12 (async, 2-frame ring)
```

- `wgpu` device dipilih sekali; jangan membuat device per source.
- Textures di-upload/di-copy di queue yang sama; hindari `device.poll` sinkron.
- Preview dan encode memakai frame yang sama; jangan komposisi dua kali.
- Jika encoder membutuhkan format berbeda, konversi di GPU shader.

### Status implementasi Phase 3

- `crates/compositor` menjalankan satu render pass ke `program_texture` 1920×1080; source host/agent adalah tekstur terpisah dengan bind group masing-masing.
- Preview memakai `egui_wgpu::Renderer::register_native_texture`, bukan paint callback, dan tidak melakukan komposisi kedua atau readback tambahan.
- Capture Windows memakai ring 3 tekstur D3D11 `SHARED_NTHANDLE` 1920×1080. WGC menyalin frame ke slot, menunggu event query D3D11, lalu Vulkan mengimpor handle lewat `texture_from_d3d11_shared_handle`; tidak ada readback CPU pada jalur ini.
- Slot yang sudah dipakai preview dilepas lagi lewat `on_submitted_work_done`, jadi capture tidak menimpa tekstur yang masih dibaca GPU.
- Jika backend bukan Vulkan atau adapter Vulkan berbeda dari adapter D3D11, import gagal dan capture otomatis restart memakai staging RGBA 960×540 (fallback, bukan jalur utama).
- Format program saat ini `Rgba8Unorm` (bukan `Rgba8UnormSrgb`) agar byte sRGB dari capture lewat tanpa konversi gamma ganda di preview. Evaluasi ulang saat encoder/NV12 masuk.
- Cover di-clip dengan scissor per item; contain dan gap preset dibiarkan hitam. Ketiganya diverifikasi lewat readback GPU di `crates/compositor`.
- Benchmark Tk animation: capture 45.8–48.2 fps (source-bound), CPU app 14.6–15.6% vs 29.3–29.7% of one core untuk jalur CPU. 60 fps belum diklaim.
- Frame pacing masih mengikuti repaint egui (16 ms); scheduler komposisi/encoder tetap tugas Phase 6.

## Scaling and sharpness

- Filter default linear; untuk teks 1080p→1080p tanpa scaling.
- Downscale 4K→1080p memakai shader bicubic ringan (opsional; biaya GPU).
- Upscale 720p→1080p linear; jangan memakai sharpening berlebihan.
- Jangan mengubah aspect ratio sumber; contain/cover menjaga.
- 1px border tipis opsional di sekitar sumber (fitur fase 2).

## Frame pacing and drop policy

- Scheduler berjalan di thread render; target `1/fps` dengan toleransi 2ms.
- Jika frame source belum siap, ulangi frame terakhir maksimal 200ms; setelah itu placeholder.
- Jika komposisi > budget (16.6ms untuk 60fps), turunkan FPS program ke 30 dan beri tahu UI.
- Frame yang telat dari Agent (> 200ms) dibuang; jangan menumpuk antrean.
- Frame drop dihitung dan ditampilkan; bukan disembunyikan.

## Performance budgets

| Metric | Target 1080p60 |
|---|---|
| Compose GPU | < 4ms |
| Upload remote frame | < 2ms |
| Readback NV12 (software encode) | < 6ms |
| Total render thread | < 10ms p95 |
| Memory texture pool | ≤ 6 frame 1080p |

- Gunakan texture pool; recycle setelah encoder selesai.
- Jangan alokasi `Vec` per frame; pakai buffer tetap.
- Untuk hardware encode, hindari readback; bagikan texture via native handle jika memungkinkan (fase 2), MVP boleh copy ke encoder surface.

## Color and HDR

- Capture HDR (Windows HDR/EDR, macOS EDR) ditone-map ke SDR menggunakan kurva sederhana; UI memberi peringatan "HDR dinonaktifkan untuk stream".
- Jangan mengirim metadata HDR ke RTMP; platform belum konsisten.
- Pastikan warna tidak berubah dua kali (sRGB→linear→sRGB).
- Test dengan konten gelap/terang, chart warna, dan teks putih di hitam.

## Preview integration

- `egui-wgpu` callback menggambar program texture ke area kanvas; skala fit.
- Zoom 50–200%, pan saat zoom >100%.
- Klik item → seleksi; drag/resize dengan handle; keyboard panah menggeser 1px (Shift 10px).
- Overlay editor (garis bantu, label sumber) hanya di preview, tidak masuk output.
- Tombol "Preview source" menampilkan sumber mentah di jendela kecil (opsional).

## Audio-video relationship

- Compositor hanya video; audio dicampur terpisah (`07`) dengan timestamp yang sama.
- Saat frame video dijatuhkan, audio tetap berjalan; sync dijaga oleh timestamp, bukan jumlah frame.
- Saat Agent reconnect, video keyframe baru; audio buffer di-reset jika gap > 1 detik.

## Error states

| Error | UI |
|---|---|
| GPU device lost | Dialog "GPU bermasalah"; coba init ulang; stream berhenti |
| Texture upload gagal | Frame placeholder; log; coba lagi |
| Resolusi canvas tidak didukung | Turunkan ke 720p; beri tahu |
| Shader compile gagal | Fallback pipeline sederhana; laporkan |
| Encoder surface tidak kompatibel | Fallback readback; performa turun |

## Testing

- Unit: layout math, crop/cover/contain, coordinate conversion, z-order.
- Snapshot: render frame uji (dua warna + teks) ke PNG; bandingkan dengan `insta`.
- GPU: uji di NVIDIA/AMD/Intel/Apple/llvmpipe; cek tidak ada validation error.
- Visual: teks 12px tetap terbaca setelah downscale; tidak ada tearing.
- Long-run: 2 jam 1080p60, memory stabil.
