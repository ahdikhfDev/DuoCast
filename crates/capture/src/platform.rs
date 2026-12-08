//! Windows implementation of the Phase 2 capture backend.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{
    Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::{IDirect3DDevice, IDirect3DSurface};
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::Foundation::{HMODULE, LPARAM};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
    D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Resource, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{IDXGIAdapter, IDXGIDevice};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW,
};
use windows::Win32::Media::Audio::{
    AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK, IAudioCaptureClient, IAudioClient,
    IMMDeviceEnumerator, MMDeviceEnumerator, WAVEFORMATEX, eCapture, eConsole, eRender,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize,
};
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::System::WinRT::RoGetActivationFactory;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::core::{BOOL, HSTRING, IInspectable, Interface};

use crate::{
    AudioKind, AudioShared, CaptureError, FRAME_INTERVAL, FrameData, MonitorInfo, VideoShared,
    meter_from_peak,
};
use duocast_core::error::ErrorCode;

const MONITORINFOF_PRIMARY: u32 = 1;
const CAPTURE_CLASS: &str = "Windows.Graphics.Capture.GraphicsCaptureItem";

#[derive(Clone)]
struct RawMonitor {
    info: MonitorInfo,
    hmonitor: isize,
}

struct ComGuard {
    initialized: bool,
}

impl ComGuard {
    fn new() -> Self {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        Self {
            initialized: hr.is_ok(),
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.initialized {
            unsafe { CoUninitialize() };
        }
    }
}

pub fn list_monitors() -> Vec<MonitorInfo> {
    ensure_dpi_awareness();
    raw_monitors().into_iter().map(|raw| raw.info).collect()
}

/// The CLI runs without a window, so Windows would otherwise virtualize monitor
/// dimensions (for example 1536×864 instead of 1920×1080 at 125% scaling).
fn ensure_dpi_awareness() {
    static INIT: std::sync::Once = std::sync::Once::new();
    INIT.call_once(|| unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    });
}

fn raw_monitors() -> Vec<RawMonitor> {
    let mut monitors: Vec<RawMonitor> = Vec::new();
    let lparam = LPARAM(&mut monitors as *mut Vec<RawMonitor> as isize);
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(monitor_callback), lparam);
    }
    monitors.sort_by_key(|m| {
        (
            !m.info.primary,
            m.info.name.clone(),
            m.info.width,
            m.info.height,
        )
    });
    for (index, monitor) in monitors.iter_mut().enumerate() {
        monitor.info.index = index;
    }
    monitors
}

unsafe extern "system" fn monitor_callback(
    hmonitor: HMONITOR,
    _hdc: HDC,
    _rect: *mut windows::Win32::Foundation::RECT,
    lparam: LPARAM,
) -> BOOL {
    let monitors = unsafe { &mut *(lparam.0 as *mut Vec<RawMonitor>) };
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    if unsafe { GetMonitorInfoW(hmonitor, &mut info.monitorInfo) }.as_bool() {
        let end = info
            .szDevice
            .iter()
            .position(|c| *c == 0)
            .unwrap_or(info.szDevice.len());
        let raw_name = String::from_utf16_lossy(&info.szDevice[..end]);
        let name = raw_name
            .strip_prefix(r"\\.\")
            .unwrap_or(&raw_name)
            .to_owned();
        let rc = info.monitorInfo.rcMonitor;
        monitors.push(RawMonitor {
            info: MonitorInfo {
                index: monitors.len(),
                name,
                width: (rc.right - rc.left).max(1) as u32,
                height: (rc.bottom - rc.top).max(1) as u32,
                primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
            },
            hmonitor: hmonitor.0 as isize,
        });
    }
    BOOL(1)
}

pub fn run_video(monitor_index: usize, shared: Arc<VideoShared>, stop: Arc<AtomicBool>) {
    let _com = ComGuard::new();
    if let Err(error) = run_video_inner(monitor_index, Arc::clone(&shared), stop) {
        shared.fail(error);
    }
    shared.running.store(false, Ordering::Relaxed);
}

fn run_video_inner(
    monitor_index: usize,
    shared: Arc<VideoShared>,
    stop: Arc<AtomicBool>,
) -> Result<(), CaptureError> {
    ensure_dpi_awareness();
    let monitors = raw_monitors();
    let monitor = monitors
        .get(monitor_index)
        .or_else(|| monitors.first())
        .ok_or_else(|| {
            CaptureError::new(
                ErrorCode::CaptureSourceLost,
                "Tidak ada monitor yang tersedia untuk capture.",
            )
        })?;

    let supported = GraphicsCaptureSession::IsSupported()
        .map_err(|err| capture_error("Windows Graphics Capture tidak didukung", err))?;
    if !supported {
        return Err(CaptureError::new(
            ErrorCode::CaptureUnsupported,
            "Windows Graphics Capture tidak didukung oleh sistem ini.",
        ));
    }

    let mut device: Option<ID3D11Device> = None;
    let mut context: Option<ID3D11DeviceContext> = None;
    unsafe {
        D3D11CreateDevice(
            None::<&IDXGIAdapter>,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )
    }
    .map_err(|err| capture_error("Gagal membuat D3D11 device", err))?;
    let device =
        device.ok_or_else(|| CaptureError::new(ErrorCode::Internal, "D3D11 device kosong"))?;
    let context =
        context.ok_or_else(|| CaptureError::new(ErrorCode::Internal, "D3D11 context kosong"))?;

    let dxgi_device: IDXGIDevice = device
        .cast()
        .map_err(|err| capture_error("D3D11 device bukan DXGI device", err))?;
    let inspectable = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi_device) }
        .map_err(|err| capture_error("Gagal membungkus D3D11 device", err))?;
    let winrt_device: IDirect3DDevice = inspectable
        .cast()
        .map_err(|err| capture_error("Gagal membuat WinRT D3D11 device", err))?;

    let interop: IGraphicsCaptureItemInterop =
        unsafe { RoGetActivationFactory(&HSTRING::from(CAPTURE_CLASS)) }
            .map_err(|err| capture_error("GraphicsCaptureItem tidak tersedia", err))?;
    let hmonitor = HMONITOR(monitor.hmonitor as *mut std::ffi::c_void);
    let item: GraphicsCaptureItem = unsafe { interop.CreateForMonitor(hmonitor) }
        .map_err(|err| capture_error("Monitor tidak bisa ditangkap", err))?;
    let size = item
        .Size()
        .map_err(|err| capture_error("Ukuran capture tidak diketahui", err))?;
    if size.Width <= 0 || size.Height <= 0 {
        return Err(CaptureError::new(
            ErrorCode::CaptureSourceLost,
            "Monitor capture memiliki ukuran nol.",
        ));
    }

    let frame_pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
        &winrt_device,
        DirectXPixelFormat::B8G8R8A8UIntNormalized,
        2,
        size,
    )
    .map_err(|err| capture_error("Frame pool capture gagal dibuat", err))?;
    let session = frame_pool
        .CreateCaptureSession(&item)
        .map_err(|err| capture_error("Session capture gagal dibuat", err))?;
    let _ = session.SetIsCursorCaptureEnabled(true);
    let _ = session.SetIsBorderRequired(false);

    let sink = Arc::new(FrameSink {
        device,
        context,
        d3d: Mutex::new(()),
        staging: Mutex::new(None),
        shared: Arc::clone(&shared),
        stop: Arc::clone(&stop),
        sequence: AtomicU64::new(0),
        last_copy: Mutex::new(None),
    });

    let handler_sink = Arc::clone(&sink);
    let handler =
        TypedEventHandler::<Direct3D11CaptureFramePool, IInspectable>::new(move |sender, _| {
            if handler_sink.stop.load(Ordering::Relaxed) {
                return Ok(());
            }
            let Ok(pool) = sender.ok() else {
                return Ok(());
            };
            while let Ok(frame) = pool.TryGetNextFrame() {
                let _ = handler_sink.copy_frame(&frame);
                let _ = frame.Close();
            }
            Ok(())
        });
    let token = frame_pool
        .FrameArrived(&handler)
        .map_err(|err| capture_error("Gagal mendaftarkan frame handler", err))?;

    session
        .StartCapture()
        .map_err(|err| capture_error("Capture layar gagal dimulai", err))?;

    // Keep the session and frame pool alive until the user stops sharing.
    while !stop.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(50));
    }

    let _ = frame_pool.RemoveFrameArrived(token);
    let _ = session.Close();
    let _ = frame_pool.Close();
    shared.running.store(false, Ordering::Relaxed);
    tracing::info!(
        monitor = %monitor.info.name,
        width = monitor.info.width,
        height = monitor.info.height,
        "WGC session closed"
    );
    Ok(())
}

struct FrameSink {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    /// D3D11 immediate contexts are not safe for concurrent calls.
    d3d: Mutex<()>,
    staging: Mutex<Option<(u32, u32, ID3D11Texture2D)>>,
    shared: Arc<VideoShared>,
    stop: Arc<AtomicBool>,
    sequence: AtomicU64,
    last_copy: Mutex<Option<Instant>>,
}

impl FrameSink {
    fn copy_frame(&self, frame: &Direct3D11CaptureFrame) -> Result<(), CaptureError> {
        let copy_start = Instant::now();
        let _d3d = self.d3d.lock().unwrap_or_else(|e| e.into_inner());
        {
            let mut last = self.last_copy.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(last) = *last
                && last.elapsed() < FRAME_INTERVAL
            {
                return Ok(());
            }
            *last = Some(Instant::now());
        }

        let surface: IDirect3DSurface = frame
            .Surface()
            .map_err(|err| capture_error("Frame capture tanpa surface", err))?;
        let access: IDirect3DDxgiInterfaceAccess = surface
            .cast()
            .map_err(|err| capture_error("Surface bukan DXGI surface", err))?;
        let texture: ID3D11Texture2D = unsafe { access.GetInterface() }
            .map_err(|err| capture_error("Surface bukan texture D3D11", err))?;

        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { texture.GetDesc(&mut desc) };
        if desc.Width == 0 || desc.Height == 0 {
            return Ok(());
        }

        let mut staging = self.staging.lock().unwrap_or_else(|e| e.into_inner());
        let needs_new = staging
            .as_ref()
            .map(|(w, h, _)| *w != desc.Width || *h != desc.Height)
            .unwrap_or(true);
        if needs_new {
            let staging_desc = D3D11_TEXTURE2D_DESC {
                Width: desc.Width,
                Height: desc.Height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
            };
            let mut created: Option<ID3D11Texture2D> = None;
            unsafe {
                self.device
                    .CreateTexture2D(&staging_desc, None, Some(&mut created))
            }
            .map_err(|err| capture_error("Staging texture gagal dibuat", err))?;
            let created = created
                .ok_or_else(|| CaptureError::new(ErrorCode::Internal, "Staging texture kosong"))?;
            *staging = Some((desc.Width, desc.Height, created));
        }

        let (_, _, staging_texture) = staging.as_ref().expect("staging texture");
        let staging_resource: ID3D11Resource = staging_texture
            .cast()
            .map_err(|err| capture_error("Staging texture bukan resource", err))?;
        let texture_resource: ID3D11Resource = texture
            .cast()
            .map_err(|err| capture_error("Frame texture bukan resource", err))?;
        unsafe {
            self.context
                .CopyResource(&staging_resource, &texture_resource)
        };

        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            self.context
                .Map(&staging_resource, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
        }
        .map_err(|err| capture_error("Staging texture gagal dipetakan", err))?;

        let width = desc.Width;
        let height = desc.Height;
        let target_width = width.clamp(1, crate::PREVIEW_MAX_WIDTH);
        let target_height =
            ((height as f64 * target_width as f64 / width as f64).round() as u32).max(1);
        let rgba = if mapped.pData.is_null() {
            Vec::new()
        } else {
            let row_pitch = mapped.RowPitch as usize;
            let src = unsafe {
                std::slice::from_raw_parts(
                    mapped.pData as *const u8,
                    row_pitch.saturating_mul(height as usize),
                )
            };
            crate::bgra_to_rgba(src, width, height, row_pitch, target_width, target_height)
        };
        unsafe { self.context.Unmap(&staging_resource, 0) };
        if rgba.len() != target_width as usize * target_height as usize * 4 {
            return Ok(());
        }

        let sequence = self.sequence.fetch_add(1, Ordering::Relaxed) + 1;
        self.shared.publish(FrameData {
            width: target_width,
            height: target_height,
            rgba,
            sequence,
        });
        tracing::debug!(
            elapsed_us = copy_start.elapsed().as_micros() as u64,
            sequence,
            "capture frame copied"
        );
        Ok(())
    }
}

pub fn run_audio(kind: AudioKind, shared: Arc<AudioShared>, stop: Arc<AtomicBool>) {
    let _com = ComGuard::new();
    if let Err(error) = run_audio_inner(kind, Arc::clone(&shared), stop) {
        tracing::warn!(?kind, code = error.code.as_str(), message = %error.message, "audio capture stopped");
        shared.set_active(kind, false);
    }
}

fn run_audio_inner(
    kind: AudioKind,
    shared: Arc<AudioShared>,
    stop: Arc<AtomicBool>,
) -> Result<(), CaptureError> {
    let enumerator: IMMDeviceEnumerator = unsafe {
        CoCreateInstance(
            &MMDeviceEnumerator,
            None::<&windows::core::IUnknown>,
            CLSCTX_ALL,
        )
    }
    .map_err(|err| capture_error("Audio device enumerator gagal dibuat", err))?;

    let device = unsafe {
        enumerator.GetDefaultAudioEndpoint(
            if kind == AudioKind::Mic {
                eCapture
            } else {
                eRender
            },
            eConsole,
        )
    }
    .map_err(|err| capture_error("Perangkat audio default tidak ditemukan", err))?;

    let client: IAudioClient = unsafe { device.Activate(CLSCTX_ALL, None) }
        .map_err(|err| capture_error("Audio client gagal diaktifkan", err))?;
    let format = unsafe { client.GetMixFormat() }
        .map_err(|err| capture_error("Format audio campuran tidak tersedia", err))?;

    let format_info = unsafe { *format };
    let stream_flags = if kind == AudioKind::System {
        AUDCLNT_STREAMFLAGS_LOOPBACK
    } else {
        0
    };
    let init_result = unsafe {
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            stream_flags,
            10_000_000,
            0,
            format,
            None,
        )
    };
    unsafe { CoTaskMemFree(Some(format as *const std::ffi::c_void)) };
    init_result.map_err(|err| capture_error("Audio client gagal diinisialisasi", err))?;

    let capture: IAudioCaptureClient = unsafe { client.GetService() }
        .map_err(|err| capture_error("Audio capture service tidak tersedia", err))?;
    unsafe { client.Start() }.map_err(|err| capture_error("Audio capture gagal dimulai", err))?;
    shared.set_active(kind, true);

    while !stop.load(Ordering::Relaxed) {
        let mut packet = unsafe { capture.GetNextPacketSize() }
            .map_err(|err| capture_error("Audio packet size gagal dibaca", err))?;
        while packet > 0 {
            let mut data: *mut u8 = std::ptr::null_mut();
            let mut frames = 0u32;
            let mut flags = 0u32;
            unsafe { capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None) }
                .map_err(|err| capture_error("Audio buffer gagal dibaca", err))?;

            let silent = flags & 0x2 != 0;
            let peak = if silent || data.is_null() {
                0.0
            } else {
                unsafe { peak_of(data, frames, &format_info) }
            };
            shared.set(kind, meter_from_peak(peak));

            unsafe { capture.ReleaseBuffer(frames) }
                .map_err(|err| capture_error("Audio buffer gagal dilepas", err))?;
            packet = unsafe { capture.GetNextPacketSize() }
                .map_err(|err| capture_error("Audio packet size gagal dibaca", err))?;
        }
        std::thread::sleep(Duration::from_millis(10));
    }

    unsafe { client.Stop() }.ok();
    shared.set_active(kind, false);
    Ok(())
}

unsafe fn peak_of(data: *const u8, frames: u32, format: &WAVEFORMATEX) -> f32 {
    let channels = format.nChannels as usize;
    let block_align = format.nBlockAlign as usize;
    let bytes_per_sample = (format.wBitsPerSample / 8) as usize;
    if channels == 0 || block_align == 0 || bytes_per_sample == 0 {
        return 0.0;
    }
    let total = frames as usize * block_align;
    let samples = unsafe { std::slice::from_raw_parts(data, total) };
    let mut peak = 0.0f32;
    let sample_count = frames as usize * channels;
    for index in 0..sample_count {
        let offset = index * bytes_per_sample;
        if offset + bytes_per_sample > samples.len() {
            break;
        }
        let value = match bytes_per_sample {
            2 => {
                let raw = i16::from_le_bytes([samples[offset], samples[offset + 1]]);
                (raw as f32 / 32768.0).abs()
            }
            3 => {
                let raw = i32::from_le_bytes([
                    samples[offset],
                    samples[offset + 1],
                    samples[offset + 2],
                    0,
                ]) << 8;
                (raw as f32 / 2_147_483_648.0).abs()
            }
            4 => {
                let raw = f32::from_le_bytes([
                    samples[offset],
                    samples[offset + 1],
                    samples[offset + 2],
                    samples[offset + 3],
                ]);
                raw.abs()
            }
            _ => 0.0,
        };
        peak = peak.max(value);
    }
    peak
}

fn capture_error(message: &str, error: windows::core::Error) -> CaptureError {
    CaptureError::new(ErrorCode::CaptureSourceLost, format!("{message}: {error}"))
}
