//! Screen and audio capture for DuoCast.
//!
//! Phase 2 scope: Windows Graphics Capture for a monitor, plus WASAPI microphone
//! and system-loopback levels. Frames are downscaled and converted to RGBA for the
//! egui preview; the Phase 3 wgpu compositor will consume the GPU texture directly.
//! Non-Windows platforms return a clear `CAPTURE_UNSUPPORTED` until macOS/Linux
//! capture lands in Phase 8.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use duocast_core::error::ErrorCode;

pub const PREVIEW_MAX_WIDTH: u32 = 960;
pub const FRAME_INTERVAL: Duration = Duration::from_millis(16);
pub const STALL_AFTER: Duration = Duration::from_secs(3);
/// PCM pushed by the audio threads is always stereo f32 at this rate.
pub const PCM_SAMPLE_RATE: u32 = 48_000;
/// Two seconds of stereo audio per channel ring.
const MAX_PCM_SAMPLES: usize = (PCM_SAMPLE_RATE as usize) * 2 * 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonitorInfo {
    pub index: usize,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub primary: bool,
}

#[derive(Debug)]
pub struct FrameData {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub sequence: u64,
}

/// Number of D3D11 textures in the shared ring. Three slots give the GPU time
/// to finish reading one while the next frame is copied.
pub const SHARED_TEXTURE_SLOTS: usize = 3;

/// One D3D11 NT shared handle owned by the capture engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SharedTextureInfo {
    pub handle: isize,
    pub width: u32,
    pub height: u32,
}

/// Index and sequence of the most recent shared frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SharedFrame {
    pub slot: usize,
    pub sequence: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AudioLevels {
    pub mic: f32,
    pub system: f32,
    pub mic_active: bool,
    pub system_active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CaptureStatus {
    Starting,
    Running,
    Stalled,
    Error { code: ErrorCode, message: String },
    Stopped,
}

#[derive(Debug, Clone, thiserror::Error)]
#[error("{code}: {message}")]
pub struct CaptureError {
    pub code: ErrorCode,
    pub message: String,
}

impl CaptureError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    #[allow(dead_code)]
    fn unsupported(platform: &str) -> Self {
        Self::new(
            ErrorCode::CaptureUnsupported,
            format!("Capture layar belum tersedia di {platform}; Phase 2 fokus Windows."),
        )
    }
}

struct VideoShared {
    latest: std::sync::Mutex<Option<Arc<FrameData>>>,
    last_frame: std::sync::Mutex<Option<Instant>>,
    error: std::sync::Mutex<Option<CaptureError>>,
    running: std::sync::atomic::AtomicBool,
    shared_textures: std::sync::Mutex<Vec<SharedTextureInfo>>,
    shared_frame: std::sync::Mutex<Option<SharedFrame>>,
    slot_free: Arc<Vec<std::sync::atomic::AtomicBool>>,
}

impl VideoShared {
    fn new(shared_mode: bool) -> Self {
        let slots = if shared_mode { SHARED_TEXTURE_SLOTS } else { 0 };
        Self {
            latest: std::sync::Mutex::new(None),
            last_frame: std::sync::Mutex::new(None),
            error: std::sync::Mutex::new(None),
            running: std::sync::atomic::AtomicBool::new(true),
            shared_textures: std::sync::Mutex::new(Vec::new()),
            shared_frame: std::sync::Mutex::new(None),
            slot_free: Arc::new(
                (0..slots)
                    .map(|_| std::sync::atomic::AtomicBool::new(true))
                    .collect(),
            ),
        }
    }

    fn publish(&self, frame: FrameData) {
        let mut latest = self.latest.lock().unwrap_or_else(|e| e.into_inner());
        *latest = Some(Arc::new(frame));
        *self.last_frame.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
    }

    fn publish_shared_textures(&self, textures: Vec<SharedTextureInfo>) {
        *self
            .shared_textures
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = textures;
    }

    fn publish_shared(&self, frame: SharedFrame) {
        *self.shared_frame.lock().unwrap_or_else(|e| e.into_inner()) = Some(frame);
        *self.last_frame.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
    }

    fn shared_textures(&self) -> Vec<SharedTextureInfo> {
        self.shared_textures
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn shared_frame(&self) -> Option<SharedFrame> {
        *self.shared_frame.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn slot_flags(&self) -> Arc<Vec<std::sync::atomic::AtomicBool>> {
        Arc::clone(&self.slot_free)
    }

    fn fail(&self, error: CaptureError) {
        *self.error.lock().unwrap_or_else(|e| e.into_inner()) = Some(error);
        self.running
            .store(false, std::sync::atomic::Ordering::Relaxed);
    }

    fn status(&self) -> CaptureStatus {
        if let Some(error) = self.error.lock().unwrap_or_else(|e| e.into_inner()).clone() {
            return CaptureStatus::Error {
                code: error.code,
                message: error.message,
            };
        }
        if !self.running.load(std::sync::atomic::Ordering::Relaxed) {
            return CaptureStatus::Stopped;
        }
        match *self.last_frame.lock().unwrap_or_else(|e| e.into_inner()) {
            None => CaptureStatus::Starting,
            Some(last) if last.elapsed() > STALL_AFTER => CaptureStatus::Stalled,
            Some(_) => CaptureStatus::Running,
        }
    }
}

struct AudioShared {
    mic: std::sync::atomic::AtomicU32,
    system: std::sync::atomic::AtomicU32,
    mic_active: std::sync::atomic::AtomicBool,
    system_active: std::sync::atomic::AtomicBool,
    mic_pcm: Mutex<VecDeque<f32>>,
    system_pcm: Mutex<VecDeque<f32>>,
}

impl AudioShared {
    fn new() -> Self {
        Self {
            mic: std::sync::atomic::AtomicU32::new(0),
            system: std::sync::atomic::AtomicU32::new(0),
            mic_active: std::sync::atomic::AtomicBool::new(false),
            system_active: std::sync::atomic::AtomicBool::new(false),
            mic_pcm: Mutex::new(VecDeque::with_capacity(MAX_PCM_SAMPLES)),
            system_pcm: Mutex::new(VecDeque::with_capacity(MAX_PCM_SAMPLES)),
        }
    }

    fn set(&self, kind: AudioKind, level: f32) {
        let bits = level.clamp(0.0, 1.0).to_bits();
        match kind {
            AudioKind::Mic => self.mic.store(bits, std::sync::atomic::Ordering::Relaxed),
            AudioKind::System => self
                .system
                .store(bits, std::sync::atomic::Ordering::Relaxed),
        }
    }

    fn set_active(&self, kind: AudioKind, active: bool) {
        match kind {
            AudioKind::Mic => self
                .mic_active
                .store(active, std::sync::atomic::Ordering::Relaxed),
            AudioKind::System => self
                .system_active
                .store(active, std::sync::atomic::Ordering::Relaxed),
        }
    }

    fn levels(&self) -> AudioLevels {
        AudioLevels {
            mic: f32::from_bits(self.mic.load(std::sync::atomic::Ordering::Relaxed)),
            system: f32::from_bits(self.system.load(std::sync::atomic::Ordering::Relaxed)),
            mic_active: self.mic_active.load(std::sync::atomic::Ordering::Relaxed),
            system_active: self
                .system_active
                .load(std::sync::atomic::Ordering::Relaxed),
        }
    }

    fn push_pcm(&self, kind: AudioKind, samples: &[f32]) {
        let ring = match kind {
            AudioKind::Mic => &self.mic_pcm,
            AudioKind::System => &self.system_pcm,
        };
        let mut ring = ring.lock().unwrap_or_else(|poison| poison.into_inner());
        ring.extend(samples.iter().copied());
        let excess = ring.len().saturating_sub(MAX_PCM_SAMPLES);
        if excess > 0 {
            let _ = ring.drain(..excess);
        }
    }

    fn take_pcm(&self, kind: AudioKind) -> Vec<f32> {
        let ring = match kind {
            AudioKind::Mic => &self.mic_pcm,
            AudioKind::System => &self.system_pcm,
        };
        let mut ring = ring.lock().unwrap_or_else(|poison| poison.into_inner());
        let samples: Vec<f32> = ring.iter().copied().collect();
        ring.clear();
        samples
    }

    fn reset(&self) {
        self.mic.store(0, std::sync::atomic::Ordering::Relaxed);
        self.system.store(0, std::sync::atomic::Ordering::Relaxed);
        self.mic_active
            .store(false, std::sync::atomic::Ordering::Relaxed);
        self.system_active
            .store(false, std::sync::atomic::Ordering::Relaxed);
        self.mic_pcm
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clear();
        self.system_pcm
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clear();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioKind {
    Mic,
    System,
}

pub struct CaptureEngine {
    video: Arc<VideoShared>,
    audio: Arc<AudioShared>,
    stop: Arc<std::sync::atomic::AtomicBool>,
    audio_stop: Arc<std::sync::atomic::AtomicBool>,
    video_thread: Option<std::thread::JoinHandle<()>>,
    audio_threads: Vec<std::thread::JoinHandle<()>>,
    monitor: MonitorInfo,
    shared_mode: bool,
    slot_free: Arc<Vec<std::sync::atomic::AtomicBool>>,
}

impl CaptureEngine {
    pub fn list_monitors() -> Vec<MonitorInfo> {
        platform::list_monitors()
    }

    /// Default microphone and render endpoint ids, used to detect hotplug.
    pub fn audio_device_ids() -> (Option<String>, Option<String>) {
        platform::default_audio_ids()
    }

    pub fn start(
        monitor_index: usize,
        with_microphone: bool,
        with_system_audio: bool,
    ) -> Result<Self, CaptureError> {
        Self::start_with(monitor_index, with_microphone, with_system_audio, false)
    }

    /// Start capture with a D3D11 shared-texture ring instead of the CPU RGBA
    /// readback. The caller imports the handles into wgpu and must release each
    /// slot after the GPU is done reading it.
    pub fn start_shared(
        monitor_index: usize,
        with_microphone: bool,
        with_system_audio: bool,
    ) -> Result<Self, CaptureError> {
        Self::start_with(monitor_index, with_microphone, with_system_audio, true)
    }

    fn start_with(
        monitor_index: usize,
        with_microphone: bool,
        with_system_audio: bool,
        shared_mode: bool,
    ) -> Result<Self, CaptureError> {
        let monitors = Self::list_monitors();
        let monitor = monitors
            .get(monitor_index)
            .cloned()
            .or_else(|| monitors.first().cloned())
            .ok_or_else(|| {
                CaptureError::new(
                    ErrorCode::CaptureSourceLost,
                    "Tidak ada monitor yang bisa ditangkap.",
                )
            })?;

        let video = Arc::new(VideoShared::new(shared_mode));
        let audio = Arc::new(AudioShared::new());
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let audio_stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let slot_free = video.slot_flags();

        let video_thread = {
            let video = Arc::clone(&video);
            let stop = Arc::clone(&stop);
            let index = monitor.index;
            std::thread::Builder::new()
                .name("duocast-capture".into())
                .spawn(move || platform::run_video(index, video, stop, shared_mode))
                .map_err(|err| {
                    CaptureError::new(
                        ErrorCode::Internal,
                        format!("Gagal membuat thread capture: {err}"),
                    )
                })?
        };

        let mut audio_threads = Vec::new();
        if with_microphone {
            match spawn_audio(AudioKind::Mic, Arc::clone(&audio), Arc::clone(&audio_stop)) {
                Ok(handle) => audio_threads.push(handle),
                Err(error) => tracing::warn!(%error, "microphone capture unavailable"),
            }
        }
        if with_system_audio {
            match spawn_audio(
                AudioKind::System,
                Arc::clone(&audio),
                Arc::clone(&audio_stop),
            ) {
                Ok(handle) => audio_threads.push(handle),
                Err(error) => tracing::warn!(%error, "system audio capture unavailable"),
            }
        }

        tracing::info!(
            monitor = %monitor.name,
            width = monitor.width,
            height = monitor.height,
            microphone = with_microphone,
            system_audio = with_system_audio,
            shared_textures = shared_mode,
            "capture started"
        );

        Ok(Self {
            video,
            audio,
            stop,
            audio_stop,
            video_thread: Some(video_thread),
            audio_threads,
            monitor,
            shared_mode,
            slot_free,
        })
    }

    pub fn monitor(&self) -> &MonitorInfo {
        &self.monitor
    }

    pub fn latest_frame(&self) -> Option<Arc<FrameData>> {
        self.video
            .latest
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn is_shared(&self) -> bool {
        self.shared_mode
    }

    pub fn shared_textures(&self) -> Vec<SharedTextureInfo> {
        self.video.shared_textures()
    }

    pub fn latest_shared_frame(&self) -> Option<SharedFrame> {
        self.video.shared_frame()
    }

    /// Slots become `false` when the capture thread writes them and must be set
    /// back to `true` by the consumer after the GPU finished sampling them.
    pub fn shared_slot_flags(&self) -> Arc<Vec<std::sync::atomic::AtomicBool>> {
        Arc::clone(&self.slot_free)
    }

    pub fn audio_levels(&self) -> AudioLevels {
        self.audio.levels()
    }

    /// Drain the PCM captured since the last call: interleaved stereo f32 at
    /// [`PCM_SAMPLE_RATE`]. Empty when the device format is not convertible.
    pub fn take_audio_pcm(&self, kind: AudioKind) -> Vec<f32> {
        self.audio.take_pcm(kind)
    }

    pub fn status(&self) -> CaptureStatus {
        self.video.status()
    }

    pub fn video_running(&self) -> bool {
        self.video
            .running
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Restart only the audio threads (video keeps running) after a default
    /// device change or an endpoint failure.
    pub fn restart_audio(&mut self, with_microphone: bool, with_system_audio: bool) {
        self.audio_stop
            .store(true, std::sync::atomic::Ordering::Release);
        for handle in self.audio_threads.drain(..) {
            let _ = handle.join();
        }
        self.audio_stop
            .store(false, std::sync::atomic::Ordering::Release);
        self.audio.reset();
        if with_microphone {
            match spawn_audio(
                AudioKind::Mic,
                Arc::clone(&self.audio),
                Arc::clone(&self.audio_stop),
            ) {
                Ok(handle) => self.audio_threads.push(handle),
                Err(error) => tracing::warn!(%error, "microphone capture unavailable"),
            }
        }
        if with_system_audio {
            match spawn_audio(
                AudioKind::System,
                Arc::clone(&self.audio),
                Arc::clone(&self.audio_stop),
            ) {
                Ok(handle) => self.audio_threads.push(handle),
                Err(error) => tracing::warn!(%error, "system audio capture unavailable"),
            }
        }
        tracing::info!(
            microphone = with_microphone,
            system_audio = with_system_audio,
            "audio capture restarted"
        );
    }

    pub fn stop(&mut self) {
        if self.video_thread.is_none() && self.audio_threads.is_empty() {
            return;
        }
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        self.audio_stop
            .store(true, std::sync::atomic::Ordering::Relaxed);
        if let Some(handle) = self.video_thread.take() {
            let _ = handle.join();
        }
        for handle in self.audio_threads.drain(..) {
            let _ = handle.join();
        }
        self.video
            .running
            .store(false, std::sync::atomic::Ordering::Relaxed);
        tracing::info!(monitor = %self.monitor.name, "capture stopped");
    }
}

impl Drop for CaptureEngine {
    fn drop(&mut self) {
        self.stop();
    }
}

fn spawn_audio(
    kind: AudioKind,
    shared: Arc<AudioShared>,
    stop: Arc<std::sync::atomic::AtomicBool>,
) -> Result<std::thread::JoinHandle<()>, CaptureError> {
    std::thread::Builder::new()
        .name(match kind {
            AudioKind::Mic => "duocast-mic".into(),
            AudioKind::System => "duocast-loopback".into(),
        })
        .spawn(move || platform::run_audio(kind, shared, stop))
        .map_err(|err| {
            CaptureError::new(
                ErrorCode::Internal,
                format!("Gagal membuat thread audio: {err}"),
            )
        })
}

/// Nearest-neighbour BGRA → RGBA conversion used by the preview path.
///
/// `row_pitch` is the staging texture's row pitch, which can be larger than
/// `src_width * 4` because D3D11 pads rows.
pub fn bgra_to_rgba(
    src: &[u8],
    src_width: u32,
    src_height: u32,
    row_pitch: usize,
    target_width: u32,
    target_height: u32,
) -> Vec<u8> {
    let target_width = target_width.max(1);
    let target_height = target_height.max(1);
    let mut rgba = vec![0u8; target_width as usize * target_height as usize * 4];
    if src_width == 0 || src_height == 0 || row_pitch < src_width as usize * 4 {
        return rgba;
    }
    let x_offsets: Vec<usize> = (0..target_width)
        .map(|x| (x as u64 * src_width as u64 / target_width as u64) as usize * 4)
        .collect();
    for y in 0..target_height {
        let sy = (y as u64 * src_height as u64 / target_height as u64) as usize;
        let row_start = sy.saturating_mul(row_pitch);
        if row_start >= src.len() {
            break;
        }
        let row = &src[row_start..];
        let dst_start = y as usize * target_width as usize * 4;
        for (x, source_offset) in x_offsets.iter().copied().enumerate() {
            if source_offset + 4 > row.len() {
                break;
            }
            let dst = dst_start + x * 4;
            rgba[dst] = row[source_offset + 2];
            rgba[dst + 1] = row[source_offset + 1];
            rgba[dst + 2] = row[source_offset];
            rgba[dst + 3] = 255;
        }
    }
    rgba
}

/// Convert a peak amplitude to a meter value on a -60..0 dB scale.
pub fn meter_from_peak(peak: f32) -> f32 {
    if peak <= 0.001 {
        return 0.0;
    }
    let db = 20.0 * peak.clamp(0.001, 1.0).log10();
    ((db + 60.0) / 60.0).clamp(0.0, 1.0)
}

#[cfg(not(windows))]
mod platform {
    use super::*;

    pub fn list_monitors() -> Vec<MonitorInfo> {
        Vec::new()
    }

    pub fn default_audio_ids() -> (Option<String>, Option<String>) {
        (None, None)
    }

    pub fn run_video(
        _monitor_index: usize,
        video: Arc<VideoShared>,
        _stop: Arc<std::sync::atomic::AtomicBool>,
        _shared_mode: bool,
    ) {
        video.fail(CaptureError::unsupported(std::env::consts::OS));
    }

    pub fn run_audio(
        _kind: AudioKind,
        audio: Arc<AudioShared>,
        _stop: Arc<std::sync::atomic::AtomicBool>,
    ) {
        audio.set_active(_kind, false);
    }
}

#[cfg(windows)]
mod platform;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meter_maps_db_range() {
        assert_eq!(meter_from_peak(0.0), 0.0);
        assert!(meter_from_peak(0.001) < 0.01);
        assert!((meter_from_peak(1.0) - 1.0).abs() < f32::EPSILON);
        let mid = meter_from_peak(0.0316);
        assert!((mid - 0.5).abs() < 0.02, "mid={mid}");
    }

    #[test]
    fn status_starts_then_runs_when_a_frame_arrives() {
        let video = VideoShared::new(false);
        assert_eq!(video.status(), CaptureStatus::Starting);
        video.publish(FrameData {
            width: 2,
            height: 2,
            rgba: vec![0; 16],
            sequence: 1,
        });
        assert_eq!(video.status(), CaptureStatus::Running);
    }

    #[test]
    fn bgra_to_rgba_swaps_channels_and_samples_nearest() {
        // 2x2 BGRA: blue, green / red, white.
        let src = [
            255, 0, 0, 255, 0, 255, 0, 255, // row 0
            0, 0, 255, 255, 255, 255, 255, 255, // row 1
        ];
        let rgba = bgra_to_rgba(&src, 2, 2, 8, 2, 2);
        assert_eq!(
            rgba,
            vec![
                0, 0, 255, 255, 0, 255, 0, 255, 255, 0, 0, 255, 255, 255, 255, 255,
            ]
        );
        let down = bgra_to_rgba(&src, 2, 2, 8, 1, 1);
        assert_eq!(down, vec![0, 0, 255, 255]);
    }

    #[test]
    fn shared_frame_updates_status_and_slot_flags() {
        let video = VideoShared::new(true);
        assert_eq!(video.slot_flags().len(), SHARED_TEXTURE_SLOTS);
        video.publish_shared(SharedFrame {
            slot: 2,
            sequence: 7,
        });
        assert_eq!(video.status(), CaptureStatus::Running);
        assert_eq!(
            video.shared_frame(),
            Some(SharedFrame {
                slot: 2,
                sequence: 7
            })
        );
    }

    #[test]
    fn failure_is_a_stable_error_status() {
        let video = VideoShared::new(false);
        video.fail(CaptureError::new(ErrorCode::CaptureSourceLost, "gone"));
        assert!(matches!(
            video.status(),
            CaptureStatus::Error {
                code: ErrorCode::CaptureSourceLost,
                ..
            }
        ));
    }
}
