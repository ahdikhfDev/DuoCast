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
use windows::Win32::Foundation::{CloseHandle, HANDLE, HMODULE, LPARAM};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_ASYNC_GETDATA_DONOTFLUSH, D3D11_BIND_SHADER_RESOURCE, D3D11_CPU_ACCESS_READ,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_QUERY_DESC,
    D3D11_QUERY_EVENT, D3D11_RESOURCE_MISC_SHARED, D3D11_RESOURCE_MISC_SHARED_NTHANDLE,
    D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING,
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Query, ID3D11Resource,
    ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    DXGI_SHARED_RESOURCE_READ, DXGI_SHARED_RESOURCE_WRITE, IDXGIAdapter, IDXGIDevice,
    IDXGIResource1,
};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW,
};
use windows::Win32::Media::Audio::{
    AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_LOOPBACK,
    AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, EDataFlow, IAudioCaptureClient, IAudioClient,
    IMMDeviceEnumerator, MMDeviceEnumerator, WAVEFORMATEX, eCapture, eConsole, eRender,
};
use windows::Win32::Media::Multimedia::WAVE_FORMAT_IEEE_FLOAT;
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
use windows::core::{BOOL, HSTRING, IInspectable, Interface, PCWSTR};

use crate::{
    AudioKind, AudioShared, CaptureError, FRAME_INTERVAL, FrameData, MonitorInfo, SharedFrame,
    SharedTextureInfo, VideoShared, meter_from_peak,
};
use duocast_audio::StereoResampler;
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

/// Default microphone and render endpoint ids, used to detect device changes.
pub fn default_audio_ids() -> (Option<String>, Option<String>) {
    let _com = ComGuard::new();
    (default_audio_id(eCapture), default_audio_id(eRender))
}

fn default_audio_id(flow: EDataFlow) -> Option<String> {
    let enumerator: IMMDeviceEnumerator = unsafe {
        CoCreateInstance(
            &MMDeviceEnumerator,
            None::<&windows::core::IUnknown>,
            CLSCTX_ALL,
        )
    }
    .ok()?;
    let device = unsafe { enumerator.GetDefaultAudioEndpoint(flow, eConsole) }.ok()?;
    let id = unsafe { device.GetId() }.ok()?;
    let text = unsafe { id.to_string() }.ok();
    unsafe { CoTaskMemFree(Some(id.0 as *const std::ffi::c_void)) };
    text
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

pub fn run_video(
    monitor_index: usize,
    shared: Arc<VideoShared>,
    stop: Arc<AtomicBool>,
    shared_mode: bool,
) {
    let _com = ComGuard::new();
    if let Err(error) = run_video_inner(monitor_index, Arc::clone(&shared), stop, shared_mode) {
        shared.fail(error);
    }
    shared.running.store(false, Ordering::Relaxed);
}

fn run_video_inner(
    monitor_index: usize,
    shared: Arc<VideoShared>,
    stop: Arc<AtomicBool>,
    shared_mode: bool,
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
    if let Ok(adapter) = unsafe { dxgi_device.GetAdapter() }
        && let Ok(desc) = unsafe { adapter.GetDesc() }
    {
        let name = String::from_utf16_lossy(
            &desc.Description[..desc
                .Description
                .iter()
                .position(|c| *c == 0)
                .unwrap_or(desc.Description.len())],
        );
        tracing::info!(adapter = %name, vendor = desc.VendorId, device = desc.DeviceId, "D3D11 capture adapter");
    }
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
        shared_mode,
        shared_textures: Mutex::new(None),
        shared_handles: Mutex::new(Vec::new()),
        shared_query: Mutex::new(None),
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
    shared_mode: bool,
    shared_textures: Mutex<Option<Vec<ID3D11Texture2D>>>,
    shared_handles: Mutex<Vec<isize>>,
    shared_query: Mutex<Option<ID3D11Query>>,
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

        if self.shared_mode {
            return self.copy_frame_shared(&texture, desc.Width, desc.Height);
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

    fn copy_frame_shared(
        &self,
        source: &ID3D11Texture2D,
        width: u32,
        height: u32,
    ) -> Result<(), CaptureError> {
        let flags = self.shared.slot_flags();
        if flags.is_empty() {
            return Ok(());
        }
        self.ensure_shared_ring(width, height)?;

        // Pick a slot the UI has released. If all slots are still in flight,
        // drop this frame instead of overwriting a texture the GPU is reading.
        let start = self.sequence.load(Ordering::Relaxed) as usize;
        let mut chosen = None;
        for offset in 0..flags.len() {
            let index = (start + offset) % flags.len();
            if flags[index].swap(false, Ordering::AcqRel) {
                chosen = Some(index);
                break;
            }
        }
        let Some(slot) = chosen else {
            tracing::debug!("shared capture ring busy; frame dropped");
            return Ok(());
        };
        let mut release = SlotRelease {
            flag: &flags[slot],
            armed: true,
        };

        let ring = self
            .shared_textures
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let Some(textures) = ring.as_ref() else {
            return Ok(());
        };
        let Some(destination) = textures.get(slot) else {
            return Ok(());
        };

        let destination_resource: ID3D11Resource = destination
            .cast()
            .map_err(|err| capture_error("Shared texture bukan resource", err))?;
        let source_resource: ID3D11Resource = source
            .cast()
            .map_err(|err| capture_error("Frame texture bukan resource", err))?;
        unsafe {
            self.context
                .CopyResource(&destination_resource, &source_resource);
        }

        // D3D11 and Vulkan use different queues. Wait on the copy event before
        // publishing so the importer never samples a half-written frame.
        let query = self.ensure_shared_query()?;
        unsafe {
            self.context.End(&query);
            self.context.Flush();
        }
        let deadline = Instant::now() + Duration::from_millis(100);
        loop {
            let result = unsafe {
                self.context
                    .GetData(&query, None, 0, D3D11_ASYNC_GETDATA_DONOTFLUSH.0 as u32)
            };
            if result.is_ok() {
                break;
            }
            if Instant::now() >= deadline {
                return Err(CaptureError::new(
                    ErrorCode::CaptureSourceLost,
                    "Copy texture bersama tidak selesai dalam 100 ms.",
                ));
            }
            std::thread::sleep(Duration::from_micros(200));
        }
        drop(ring);

        release.armed = false;
        let sequence = self.sequence.fetch_add(1, Ordering::Relaxed) + 1;
        self.shared.publish_shared(SharedFrame { slot, sequence });
        tracing::debug!(slot, sequence, "shared capture frame published");
        Ok(())
    }

    fn ensure_shared_ring(&self, width: u32, height: u32) -> Result<(), CaptureError> {
        let mut ring = self
            .shared_textures
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let compatible = ring
            .as_ref()
            .and_then(|textures| textures.first())
            .is_some_and(|texture| {
                let mut desc = D3D11_TEXTURE2D_DESC::default();
                unsafe { texture.GetDesc(&mut desc) };
                desc.Width == width && desc.Height == height
            });
        if compatible {
            return Ok(());
        }

        let slots = self.shared.slot_flags().len().max(1);
        let mut textures = Vec::with_capacity(slots);
        let mut infos = Vec::with_capacity(slots);
        let mut handles = Vec::with_capacity(slots);
        for _ in 0..slots {
            let texture = create_shared_texture(&self.device, width, height)?;
            let handle = shared_handle(&texture)?;
            let raw = handle.0 as isize;
            infos.push(SharedTextureInfo {
                handle: raw,
                width,
                height,
            });
            handles.push(raw);
            textures.push(texture);
        }
        *ring = Some(textures);
        {
            let mut stored = self
                .shared_handles
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            for handle in stored.drain(..) {
                unsafe {
                    let _ = CloseHandle(HANDLE(handle as *mut _));
                }
            }
            *stored = handles;
        }
        self.shared.publish_shared_textures(infos);
        for flag in self.shared.slot_flags().iter() {
            flag.store(true, Ordering::Release);
        }
        tracing::info!(width, height, slots, "shared capture ring created");
        Ok(())
    }

    fn ensure_shared_query(&self) -> Result<ID3D11Query, CaptureError> {
        let mut stored = self.shared_query.lock().unwrap_or_else(|e| e.into_inner());
        if stored.is_none() {
            let desc = D3D11_QUERY_DESC {
                Query: D3D11_QUERY_EVENT,
                MiscFlags: 0,
            };
            let mut query = None;
            unsafe { self.device.CreateQuery(&desc, Some(&mut query)) }
                .map_err(|err| capture_error("Query sinkronisasi GPU gagal dibuat", err))?;
            *stored = query;
        }
        stored
            .clone()
            .ok_or_else(|| CaptureError::new(ErrorCode::Internal, "Query GPU kosong"))
    }
}

/// Release a ring slot if the copy path returns early or fails.
struct SlotRelease<'a> {
    flag: &'a AtomicBool,
    armed: bool,
}

impl Drop for SlotRelease<'_> {
    fn drop(&mut self) {
        if self.armed {
            self.flag.store(true, Ordering::Release);
        }
    }
}

impl Drop for FrameSink {
    fn drop(&mut self) {
        let handles = self
            .shared_handles
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        for handle in handles.iter().copied() {
            unsafe {
                let _ = CloseHandle(HANDLE(handle as *mut _));
            }
        }
    }
}

fn create_shared_texture(
    device: &ID3D11Device,
    width: u32,
    height: u32,
) -> Result<ID3D11Texture2D, CaptureError> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width.max(1),
        Height: height.max(1),
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: (D3D11_RESOURCE_MISC_SHARED.0 | D3D11_RESOURCE_MISC_SHARED_NTHANDLE.0) as u32,
    };
    let mut texture = None;
    unsafe { device.CreateTexture2D(&desc, None, Some(&mut texture)) }
        .map_err(|err| capture_error("Shared capture texture gagal dibuat", err))?;
    texture.ok_or_else(|| CaptureError::new(ErrorCode::Internal, "Shared texture kosong"))
}

fn shared_handle(texture: &ID3D11Texture2D) -> Result<HANDLE, CaptureError> {
    let resource: IDXGIResource1 = texture
        .cast()
        .map_err(|err| capture_error("Shared texture bukan DXGI resource", err))?;
    unsafe {
        resource.CreateSharedHandle(
            None,
            DXGI_SHARED_RESOURCE_READ.0 | DXGI_SHARED_RESOURCE_WRITE.0,
            PCWSTR::null(),
        )
    }
    .map_err(|err| capture_error("Shared texture handle gagal dibuat", err))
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
    let stream_flags = if kind == AudioKind::System {
        AUDCLNT_STREAMFLAGS_LOOPBACK
    } else {
        0
    };
    // Ask Windows to convert to f32 stereo 48 kHz so the mixer gets one
    // format from every device. If the engine refuses, fall back to the mix
    // format and only expose PCM when it already matches.
    let desired = WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_IEEE_FLOAT as u16,
        nChannels: 2,
        nSamplesPerSec: 48_000,
        nAvgBytesPerSec: 48_000 * 8,
        nBlockAlign: 8,
        wBitsPerSample: 32,
        cbSize: 0,
    };
    let convert_flags =
        stream_flags | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
    let format_info = match unsafe {
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            convert_flags,
            10_000_000,
            0,
            &desired,
            None,
        )
    } {
        Ok(()) => desired,
        Err(error) => {
            tracing::warn!(?kind, %error, "audio auto-convert unavailable; using mix format");
            let format = unsafe { client.GetMixFormat() }
                .map_err(|err| capture_error("Format audio campuran tidak tersedia", err))?;
            let info = unsafe { *format };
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
            info
        }
    };
    let rate = format_info.nSamplesPerSec;
    let channels = format_info.nChannels;
    let tag = format_info.wFormatTag;
    let bits = format_info.wBitsPerSample;
    let pcm_supported = rate > 0
        && (1..=2).contains(&channels)
        && (tag == WAVE_FORMAT_IEEE_FLOAT as u16 || tag == 1);
    if !pcm_supported {
        tracing::warn!(
            ?kind,
            rate,
            channels,
            tag,
            bits,
            "audio format is not PCM-convertible; meters only"
        );
    }
    let mut resampler = StereoResampler::new(rate);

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
            let decoded = if silent || data.is_null() {
                None
            } else {
                unsafe { decode_stereo(data, frames, &format_info) }
            };
            let peak = match &decoded {
                Some(samples) => peak_of_samples(samples),
                None if silent || data.is_null() => 0.0,
                None => unsafe { peak_of(data, frames, &format_info) },
            };
            shared.set(kind, meter_from_peak(peak));
            if let Some(samples) = decoded {
                if rate == 48_000 {
                    shared.push_pcm(kind, &samples);
                } else {
                    shared.push_pcm(kind, &resampler.process(&samples));
                }
            } else if silent && pcm_supported {
                // Keep the ring continuous through silent packets.
                let silence = vec![0.0f32; frames as usize * 2];
                if rate == 48_000 {
                    shared.push_pcm(kind, &silence);
                } else {
                    shared.push_pcm(kind, &resampler.process(&silence));
                }
            }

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

fn peak_of_samples(samples: &[f32]) -> f32 {
    samples
        .iter()
        .fold(0.0f32, |peak, sample| peak.max(sample.abs()))
}

unsafe fn decode_stereo(data: *const u8, frames: u32, format: &WAVEFORMATEX) -> Option<Vec<f32>> {
    let channels = format.nChannels as usize;
    if !(1..=2).contains(&channels) || format.nSamplesPerSec == 0 {
        return None;
    }
    let block_align = format.nBlockAlign as usize;
    let bytes_per_sample = (format.wBitsPerSample / 8) as usize;
    if block_align == 0 || !matches!(bytes_per_sample, 2..=4) {
        return None;
    }
    let is_float = format.wFormatTag == WAVE_FORMAT_IEEE_FLOAT as u16;
    if bytes_per_sample == 4 && !is_float && format.wFormatTag != 1 {
        return None;
    }
    let total = frames as usize * block_align;
    if total == 0 {
        return Some(Vec::new());
    }
    let data = unsafe { std::slice::from_raw_parts(data, total) };
    let mut out = Vec::with_capacity(frames as usize * 2);
    for frame in 0..frames as usize {
        let base = frame * block_align;
        let left = sample_at(data, base, bytes_per_sample, is_float);
        let right = if channels > 1 {
            sample_at(data, base + bytes_per_sample, bytes_per_sample, is_float)
        } else {
            left
        };
        out.push(left);
        out.push(right);
    }
    Some(out)
}

fn sample_at(data: &[u8], offset: usize, bytes: usize, is_float: bool) -> f32 {
    if offset + bytes > data.len() {
        return 0.0;
    }
    match bytes {
        2 => {
            let raw = i16::from_le_bytes([data[offset], data[offset + 1]]);
            f32::from(raw) / 32_768.0
        }
        3 => {
            let raw =
                i32::from_le_bytes([data[offset], data[offset + 1], data[offset + 2], 0]) << 8;
            raw as f32 / 2_147_483_648.0
        }
        4 if is_float => f32::from_le_bytes([
            data[offset],
            data[offset + 1],
            data[offset + 2],
            data[offset + 3],
        ]),
        4 => {
            let raw = i32::from_le_bytes([
                data[offset],
                data[offset + 1],
                data[offset + 2],
                data[offset + 3],
            ]);
            raw as f32 / 2_147_483_648.0
        }
        _ => 0.0,
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn format(tag: u16, channels: u16, rate: u32, bits: u16, block_align: u16) -> WAVEFORMATEX {
        WAVEFORMATEX {
            wFormatTag: tag,
            nChannels: channels,
            nSamplesPerSec: rate,
            nAvgBytesPerSec: rate * u32::from(block_align),
            nBlockAlign: block_align,
            wBitsPerSample: bits,
            cbSize: 0,
        }
    }

    #[test]
    fn decodes_16_bit_stereo_to_f32() {
        let mut data = Vec::new();
        for sample in [0i16, 16_384, -16_384, 32_767] {
            data.extend_from_slice(&sample.to_le_bytes());
        }
        let format = format(1, 2, 48_000, 16, 4);
        let decoded = unsafe { decode_stereo(data.as_ptr(), 2, &format) }.expect("decode");
        assert_eq!(decoded.len(), 4);
        assert!((decoded[0]).abs() < 1e-6);
        assert!((decoded[1] - 0.5).abs() < 1e-4);
        assert!((decoded[2] + 0.5).abs() < 1e-4);
        assert!((decoded[3] - 0.999_97).abs() < 1e-4);
    }

    #[test]
    fn duplicates_mono_and_decodes_other_rates() {
        let mut data = Vec::new();
        for sample in [8_192i16, -8_192] {
            data.extend_from_slice(&sample.to_le_bytes());
        }
        let mono = format(1, 1, 48_000, 16, 2);
        let decoded = unsafe { decode_stereo(data.as_ptr(), 2, &mono) }.expect("mono");
        assert_eq!(decoded.len(), 4);
        assert_eq!(decoded[0], decoded[1]);
        assert_eq!(decoded[2], decoded[3]);

        let other_rate = format(1, 1, 44_100, 16, 2);
        let decoded = unsafe { decode_stereo(data.as_ptr(), 2, &other_rate) }.expect("44.1k");
        assert_eq!(decoded.len(), 4);
    }

    #[test]
    fn decodes_float_stereo() {
        let mut data = Vec::new();
        for sample in [0.25f32, -0.25] {
            data.extend_from_slice(&sample.to_le_bytes());
        }
        let format = format(3, 2, 48_000, 32, 8);
        let decoded = unsafe { decode_stereo(data.as_ptr(), 1, &format) }.expect("float");
        assert_eq!(decoded, vec![0.25, -0.25]);
    }
}
